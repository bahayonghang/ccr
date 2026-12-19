#![allow(clippy::unwrap_used)]

use super::*;
use ccr_db::database::{self, DbAccess, repositories::checkin_repo};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct Site {
    root: TempDir,
    listener: TcpListener,
    provider: CheckinProvider,
    id: String,
}

impl Site {
    async fn new() -> Self {
        Self::with_ids(None).await
    }

    async fn with_ids(ids: Option<(&str, &str)>) -> Self {
        let root = TempDir::new().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut provider = CheckinProvider::new(
            "Fixture".into(),
            format!("http://{}", listener.local_addr().unwrap()),
        );
        let encrypted =
            ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
                Ok(CryptoManager::new(&root.path().to_path_buf()).unwrap())
            })
            .unwrap()
            .encrypt(r#"{"session":"synthetic-credential"}"#)
            .unwrap();
        let mut account =
            crate::CheckinAccount::new(provider.id.clone(), "A".into(), encrypted, "7".into());
        if let Some((site_id, account_id)) = ids {
            provider.id = site_id.into();
            account.provider_id = site_id.into();
            account.id = account_id.into();
        }
        provider.created_at = chrono::DateTime::UNIX_EPOCH;
        account.created_at = chrono::DateTime::UNIX_EPOCH;
        let site = Self {
            root,
            listener,
            provider,
            id: account.id.clone(),
        };
        let conn = site.connection();
        conn.execute_batch(database::schema::CREATE_TABLES_SQL)
            .unwrap();
        checkin_repo::insert_provider(&conn, &site.provider).unwrap();
        checkin_repo::insert_account(&conn, &account).unwrap();
        site
    }

    fn connection(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.root.path().join("site.db")).unwrap()
    }

    fn client(&self) -> CheckinService {
        let pool = database::create_pool(&self.root.path().join("site.db"), None).unwrap();
        CheckinService::with_loopback_fixture(
            self.root.path().to_path_buf(),
            DbAccess::Pool(pool),
            self.provider.clone(),
        )
        .unwrap()
    }

    async fn receive(&self) -> (String, TcpStream) {
        let (headers, stream) = self.headers().await;
        (
            headers.split_whitespace().next().unwrap().to_owned(),
            stream,
        )
    }
    async fn headers(&self) -> (String, TcpStream) {
        let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), self.listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            headers.push(stream.read_u8().await.unwrap());
        }
        (String::from_utf8(headers).unwrap(), stream)
    }

    async fn exchange<T>(&self, call: impl Future<Output = T>, responses: &[(&str, &str)]) -> T {
        let mut replies = responses.iter();
        let mut call = Box::pin(call);
        loop {
            tokio::select! {
                (headers,stream) = self.headers() => {
                    let (route,body) = replies.next().expect("unexpected request");
                    assert!(headers.starts_with(route));
                    let lower = headers.to_ascii_lowercase();
                    assert!(lower.contains(&format!("\r\nauthorization: bearer nap_{}\r\n", "a".repeat(43))));
                    assert!(lower.contains("\r\nnew-api-user: 7\r\n"));
                    assert!(!lower.contains("\r\ncookie:"));
                    for header in ["user-agent", "accept-language", "referer", "origin", "sec-fetch-site", "x-requested-with"] {
                        assert!(lower.contains(&format!("\r\n{header}: ")), "missing {header}");
                    }
                    if route == &SUBMIT {
                        assert!(lower.contains("\r\ncontent-type: application/json\r\n"));
                    }
                    reply(stream,body).await;
                }
                result = &mut call => {
                    assert!(replies.next().is_none(), "expected a scoped token request");
                    return result;
                },
            }
        }
    }

    async fn execute(
        &self,
        client: &CheckinService,
        probe: &str,
        submission: &str,
    ) -> (CheckinExecutionResult, Vec<String>) {
        self.execute_with_followup(client, probe, submission, probe)
            .await
    }

    async fn execute_with_followup(
        &self,
        client: &CheckinService,
        probe: &str,
        submission: &str,
        followup: &str,
    ) -> (CheckinExecutionResult, Vec<String>) {
        let mut requests = Vec::new();
        let mut checkin = Box::pin(client.checkin(&self.id));
        loop {
            tokio::select! {
                (method, stream) = self.receive() => {
                    reply(stream, if method == "POST" { submission } else if requests.is_empty() { probe } else { followup }).await;
                    requests.push(method);
                }
                result = &mut checkin => return (result.unwrap(), requests),
            }
        }
    }
}

const READY: &str = r#"{"success":true,"data":{"id":7,"check_in_today":false}}"#;

#[tokio::test]
async fn recovery_never_inherits_the_previous_site_user_or_business_day() {
    let site = Site::new().await;
    let now = chrono::DateTime::parse_from_rfc3339("2026-09-02T14:00:00Z")
        .unwrap()
        .to_utc();
    let client = site.client().with_fixture_day(move || now, None);
    let (failed, requests) = site.execute(&client, "503 Unavailable\n{}", SIGNED).await;
    assert_eq!(requests, ["GET"]);
    assert!(failed.retryable());
    let db = site.connection();
    let accounts = checkin_repo::get_all_accounts(&db).unwrap();
    let sites = checkin_repo::get_all_providers(&db).unwrap();
    let summary =
        crate::overview::Overview::read(&db, now.with_timezone(&Local), &accounts, &sites).unwrap();
    let recovery = summary.recovery(&site.id).unwrap();
    let tomorrow = site
        .client()
        .with_fixture_day(move || now + chrono::Duration::days(1), None);
    for (client, user) in [(&tomorrow, "7"), (&client, "8")] {
        db.execute("UPDATE checkin_accounts SET api_user=?1", [user])
            .unwrap();
        let mut balance = BalanceIdentity::default();
        tokio::select! {
            _ = site.receive() => panic!("stale attempt contacted provider"),
            result = client.recover_checkin(&site.id, recovery, || true, || {}, &mut balance) =>
                assert_eq!(result.unwrap().skip_reason.as_deref(), Some("attempt_changed")),
        }
    }
}

#[tokio::test]
async fn recovery_cannot_resubmit_after_a_newer_refusal_during_preflight() {
    let site = Site::new().await;
    let client = site.client();
    let (failed, requests) = site.execute(&client, "503 Unavailable\n{}", SIGNED).await;
    assert_eq!(requests, ["GET"]);
    assert!(failed.retryable());
    let db = site.connection();
    let accounts = checkin_repo::get_all_accounts(&db).unwrap();
    let sites = checkin_repo::get_all_providers(&db).unwrap();
    let summary = crate::overview::Overview::read(&db, Local::now(), &accounts, &sites).unwrap();
    let recovery = summary.recovery(&site.id).unwrap();
    let mut balance = BalanceIdentity::default();
    let mut retry =
        Box::pin(client.recover_checkin(&site.id, recovery, || true, || {}, &mut balance));
    let (method, stream) = tokio::select! {
        request = site.receive() => request,
        _ = &mut retry => panic!("expected a status read"),
    };
    assert_eq!(method, "GET");
    let denial = CheckinRecord::failed(
        site.id.clone(),
        "Denied".into(),
        Some("wallet_write_denied".into()),
    );
    checkin_repo::insert_record(&db, &denial).unwrap();
    reply(stream, READY).await;
    tokio::select! {
        _ = site.receive() => panic!("stale preflight authorized a submission"),
        result = &mut retry => assert_eq!(result.unwrap().skip_reason.as_deref(), Some("attempt_changed")),
    }
    assert_eq!(
        checkin_repo::get_today_records(&db, &site.id)
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn new_api_token_cannot_enter_verification_caches_or_reach_cookie_requests() {
    let site = Site::new().await;
    let client = site.client();
    let manager = WafCookieManager::with_db(client.db.clone());
    let escaped = format!(r#"{{"cf_clearance":"nap\u005f{}"}}"#, "k".repeat(43));
    let cookies: HashMap<String, String> = serde_json::from_str(&escaped).unwrap();
    let provider = &site.provider.id;
    assert!(
        manager
            .save_checked(provider, cookies.clone(), |_| true)
            .is_err()
    );
    assert!(manager.save(provider, cookies).is_err());
    let now = chrono::Utc::now();
    for key in [provider.clone(), CheckinService::cf_cache_key(provider)] {
        assert!(manager.get_valid(&key).unwrap().is_none());
        checkin_repo::upsert_waf_cookies(
            &site.connection(),
            &key,
            &escaped,
            now,
            now + chrono::Duration::hours(1),
        )
        .unwrap();
        assert!(manager.get_valid(&key).unwrap().is_none());
    }
    let (result, _) = tokio::join!(client.test_connection(&site.id), async {
        let (headers, stream) = site.headers().await;
        assert!(headers.contains("session=synthetic-credential"));
        assert!(!headers.contains("nap_"));
        reply(stream, READY).await;
    });
    assert!(result.is_ok());
}
const SIGNED: &str = r#"{"success":true,"data":{"reward":"1 USD"}}"#;
const ME: (&str, &str) = (
    "GET /api/user/self ",
    "200 OK\r\nSet-Cookie: session=ignored\n{\"success\":true,\"data\":{\"id\":7,\"quota\":100,\"used_quota\":22}}",
);
const WALLET: (&str, &str) = (
    "GET /api/user/checkin ",
    r#"{"success":true,"data":{"enabled":true,"stats":{"checked_in_today":false}}}"#,
);
const SUBMIT: &str = "POST /api/user/checkin ";
const SIGNED_TOKEN: &str =
    r#"{"success":true,"data":{"checkin_date":"2099-12-17","quota_awarded":50}}"#;
const WRONG_USER: &str =
    r#"{"id":7,"success":true,"data":{"id":8,"enabled":true,"stats":{"checked_in_today":true}}}"#;

fn token_client(site: &Site) -> (CheckinService, String) {
    let account = AccountManager::with_db(site.root.path(), site.client().db)
        .create_token_checked(token_request(site), |_| true)
        .unwrap();
    let client = site
        .client()
        .with_account_identity(AccountIdentity::capture(&account, Some(&site.provider)))
        .with_fixture_day(
            || "2099-12-17T10:00:00Z".parse().unwrap(),
            Some(chrono::NaiveTime::MIN),
        );
    (client, account.id)
}

fn conflicting_replies(body: &str) -> Vec<String> {
    ["", "data", "stats"]
        .into_iter()
        .map(|layer| {
            let mut json: serde_json::Value = serde_json::from_str(body).unwrap();
            match layer {
                "" => json["message"] = "权限不足".into(),
                "data" => json["data"]["msg"] = "Permission denied".into(),
                _ => json["data"]["stats"]["message"] = "权限不足".into(),
            }
            json.to_string()
        })
        .collect()
}

#[tokio::test]
async fn new_api_preflight_refusals_are_not_retryable_or_waived_by_other_fields() {
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    for (body, code) in [
        (
            "503 Unavailable\n{\"data\":{\"stats\":{\"message\":\"Turnstile令牌为空\"}}}",
            "cf_blocked",
        ),
        ("503 Unavailable\nTurnstile check failed", "cf_blocked"),
        (
            "503 Unavailable\n{\"message\":\"Turnstile challenge passed. Permission denied.\"}",
            "api_error",
        ),
        (
            "503 Unavailable\n{\"code\":\"ACCESS_TOKEN_EXPIRED\"}",
            "token_invalid",
        ),
        ("503 Unavailable\n{}", "temporary"),
    ] {
        for responses in [vec![(ME.0, body)], vec![ME, (WALLET.0, body)]] {
            let result = site
                .exchange(client.checkin(&id), &responses)
                .await
                .unwrap();
            assert_eq!(result.error_code.as_deref(), Some(code));
            assert_eq!(result.retryable(), code == "temporary");
        }
    }
    let profile = r#"{"success":true,"message":"Turnstile challenge passed. No further action required.","data":{"id":7,"nickname":"权限不足"}}"#;
    let status = r#"{"success":true,"data":{"enabled":true,"stats":{"message":"不需要人机验证","checked_in_today":false}}}"#;
    let receipt = r#"{"success":true,"data":{"checkin_date":"2099-12-17","quota_awarded":50,"stats":{"message":"No Turnstile challenge required"}}}"#;
    let result = site
        .exchange(
            client.checkin(&id),
            &[(ME.0, profile), (WALLET.0, status), (SUBMIT, receipt)],
        )
        .await
        .unwrap();
    assert_eq!(result.status, CheckinStatus::Success);
    assert!(result.reward.is_some());
}

#[tokio::test]
async fn new_api_challenge_blocks_reads_and_cannot_confirm_a_conflicting_post() {
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    let draft = token_request(&site);
    let profile = r#"{"success":true,"message":"Turnstile token is empty","data":{"id":7,"quota":100,"used_quota":22}}"#;
    let status = r#"{"success":true,"data":{"enabled":true,"stats":{"msg":"Turnstile token is empty","checked_in_today":false}}}"#;
    let replies = [(ME.0, profile)];
    for error in [
        site.exchange(client.test_token_enrollment(&draft.token, "7"), &replies)
            .await
            .unwrap_err(),
        site.exchange(client.test_connection(&id), &replies)
            .await
            .unwrap_err(),
        site.exchange(client.query_balance(&id), &replies)
            .await
            .unwrap_err(),
    ] {
        assert_eq!(error.error_code(), "cf_blocked");
    }
    assert!(client.get_latest_balance(&id).unwrap().is_none());
    for responses in [vec![(ME.0, profile)], vec![ME, (WALLET.0, status)]] {
        let result = site
            .exchange(client.checkin(&id), &responses)
            .await
            .unwrap();
        assert_eq!(result.error_code.as_deref(), Some("cf_blocked"));
        assert!(!result.retryable());
    }
    let receipt = r#"{"success":true,"message":"Turnstile token is empty","data":{"checkin_date":"2099-12-17","quota_awarded":50}}"#;
    for responses in [
        vec![ME, WALLET, (SUBMIT, receipt), ME, WALLET],
        vec![ME, WALLET],
    ] {
        let pending = site
            .exchange(client.checkin(&id), &responses)
            .await
            .unwrap();
        assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
        assert!(pending.reward.is_none());
        assert!(!pending.retryable());
    }
}

#[tokio::test]
async fn new_api_contradictions_cannot_verify_a_profile_or_save_a_balance() {
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    let draft = token_request(&site);
    for profile in
        conflicting_replies(r#"{"success":true,"data":{"id":7,"quota":100,"used_quota":22}}"#)
    {
        let replies = [(ME.0, profile.as_str())];
        let verified = site
            .exchange(client.test_token_enrollment(&draft.token, "7"), &replies)
            .await;
        let balance = site.exchange(client.query_balance(&id), &replies).await;
        assert!(verified.is_err());
        assert!(balance.is_err());
        assert!(client.get_latest_balance(&id).unwrap().is_none());
        let result = site.exchange(client.checkin(&id), &replies).await.unwrap();
        assert_eq!(result.status, CheckinStatus::Failed);
    }
}

#[tokio::test]
async fn new_api_contradictions_cannot_authorize_submission() {
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    for status in conflicting_replies(WALLET.1) {
        let result = site
            .exchange(client.checkin(&id), &[ME, (WALLET.0, &status)])
            .await
            .unwrap();
        assert_eq!(result.status, CheckinStatus::Failed);
        assert!(result.reward.is_none());
    }
}

#[tokio::test]
async fn new_api_contradictions_cannot_award_or_clear_a_pending_submission() {
    for receipt in conflicting_replies(SIGNED_TOKEN) {
        let site = Site::new().await;
        let (client, id) = token_client(&site);
        let pending = site
            .exchange(
                client.checkin(&id),
                &[ME, WALLET, (SUBMIT, &receipt), ME, WALLET],
            )
            .await
            .unwrap();
        assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
        assert!(pending.reward.is_none());
        for status in conflicting_replies(&WALLET.1.replace("false", "true")) {
            let result = site
                .exchange(client.checkin(&id), &[ME, (WALLET.0, &status)])
                .await
                .unwrap();
            assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
            assert!(result.reward.is_none());
        }
    }
}

#[tokio::test]
async fn new_api_mismatched_status_does_not_authorize_submission() {
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    let profile = r#"{"success":true,"data":{"id":7,"check_in_today":true}}"#;
    let conflict = site
        .exchange(client.checkin(&id), &[(ME.0, profile), WALLET])
        .await
        .unwrap();
    assert_eq!(conflict.status, CheckinStatus::Failed);
    assert!(conflict.reward.is_none());
    for body in [
        r#"{"success":true,"data":{"enabled":true,"check_in_today":true,"stats":{"checked_in_today":false}}}"#,
        r#"{"success":true,"checkin_status":"not_checked","data":{"enabled":true,"stats":{"checked_in_today":true}}}"#,
        r#"{"success":true,"data":{"enabled":true,"stats":{"is_checked_in":"bad","checked_in_today":false}}}"#,
        WRONG_USER,
        r#"{"success":true,"data":{"enabled":true,"stats":{"user_id":8,"checked_in_today":false}}}"#,
    ] {
        let result = site
            .exchange(client.checkin(&id), &[ME, (WALLET.0, body)])
            .await
            .unwrap();
        assert_eq!(result.status, CheckinStatus::Failed);
        assert!(result.reward.is_none());
    }
}

#[tokio::test]
async fn new_api_cookie_conflicting_stats_cannot_clear_pending_or_record_a_duplicate() {
    for body in [
        r#"{"success":false,"data":{"stats":{"id":8,"is_checked_in":false,"message":"今日已签到"}}}"#,
        r#"{"success":false,"message":"今日已签到","data":{"stats":{"id":8}}}"#,
        r#"{"success":false,"message":"今日已签到","data":{"stats":{"user_id":8}}}"#,
        r#"{"success":false,"message":"今日已签到","data":{"stats":{"checked_in_today":false}}}"#,
        r#"{"success":false,"message":"今日已签到","data":{"stats":{"is_checked_in":false}}}"#,
    ] {
        let site = Site::new().await;
        let client = site.client();
        let (pending, requests) = site.execute(&client, READY, body).await;
        assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
        assert!(pending.reward.is_none());
        assert_eq!(requests, ["GET", "POST", "GET"]);
        for probe in [
            r#"{"success":true,"data":{"id":7,"check_in_today":true,"stats":{"id":8}}}"#,
            r#"{"success":true,"data":{"id":7,"check_in_today":true,"stats":{"checked_in_today":false}}}"#,
            READY,
        ] {
            let (result, requests) = site.execute(&client, probe, SIGNED).await;
            assert_eq!(requests, ["GET"]);
            assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
        }
    }
}

#[tokio::test]
async fn new_api_stats_denials_cannot_submit_or_confirm_pending_attempts() {
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    let status = |fields: &str, checked| {
        format!(
            r#"{{"success":true,"data":{{"enabled":true,"stats":{{{fields},"checked_in_today":{checked}}}}}}}"#
        )
    };
    let denials = [
        r#""success":false,"status":"denied""#,
        r#""code":403"#,
        r#""ret":0"#,
        r#""status":false"#,
        r#""status":0"#,
        r#""error":"Unauthorized request""#,
        r#""msg":"gateway timeout""#,
        r#""message":"Turnstile token is empty""#,
        r#""enabled":false"#,
        r#""checkin_date":"2099-12-16""#,
    ];
    for fields in denials.into_iter().chain([r#""msg":"今日已签到""#]) {
        let body = status(fields, false);
        let result = site
            .exchange(client.checkin(&id), &[ME, (WALLET.0, &body)])
            .await
            .unwrap();
        assert_eq!(result.status, CheckinStatus::Failed, "{fields}");
        assert!(result.reward.is_none());
    }
    let result = site
        .exchange(
            client.checkin(&id),
            &[ME, WALLET, (SUBMIT, "{}"), ME, WALLET],
        )
        .await
        .unwrap();
    assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
    for fields in denials {
        let body = status(fields, true);
        let result = site
            .exchange(client.checkin(&id), &[ME, (WALLET.0, &body)])
            .await
            .unwrap();
        assert_eq!(
            result.error_code.as_deref(),
            Some("result_unknown"),
            "{fields}"
        );
        assert!(result.reward.is_none());
    }
    let verified = status(
        r#""success":true,"user_id":7,"checkin_date":"2099-12-17""#,
        true,
    );
    let result = site
        .exchange(client.checkin(&id), &[ME, (WALLET.0, &verified)])
        .await
        .unwrap();
    assert_eq!(result.status, CheckinStatus::AlreadyCheckedIn);
    assert!(result.reward.is_none());
}

#[tokio::test]
async fn new_api_conflicting_receipt_layers_do_not_grant_a_reward_or_allow_a_retry() {
    for body in [
        r#"{"success":true,"data":{"quota_awarded":50,"checkin_date":"2099-12-17","stats":{"enabled":false}}}"#,
        r#"{"success":true,"data":{"quota_awarded":50,"checkin_date":"2099-12-17","stats":{"success":false}}}"#,
        r#"{"success":true,"data":{"quota_awarded":50,"checkin_date":"2099-12-17","stats":{"msg":"今日已签到"}}}"#,
        r#"{"success":true,"data":{"quota_awarded":50,"checkin_date":"2099-12-17","stats":{"checkin_date":"2099-12-16"}}}"#,
        r#"{"success":true,"checkin_date":"2099-12-16","data":{"quota_awarded":50,"checkin_date":"2099-12-17"}}"#,
        r#"{"success":true,"data":{"quota_awarded":50,"checkin_date":"2099-12-17","stats":{"quota_awarded":60}}}"#,
        r#"{"success":false,"data":{"stats":{"ret":1}}}"#,
        r#"{"success":false,"data":{"stats":{"quota_awarded":50}}}"#,
        r#"{"success":false,"checkin_date":"2099-12-17"}"#,
        r#"{"success":false,"data":{"stats":{"user_id":8}}}"#,
    ] {
        let site = Site::new().await;
        let (client, id) = token_client(&site);
        for replies in [
            vec![ME, WALLET, (SUBMIT, body), ME, WALLET],
            vec![ME, WALLET],
        ] {
            let result = site.exchange(client.checkin(&id), &replies).await.unwrap();
            assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
            assert!(result.reward.is_none());
        }
    }
}

#[tokio::test]
async fn new_api_uncertain_receipts_retain_the_gate_across_wrong_user_verification() {
    for body in [
        SIGNED_TOKEN.replace(
            "\"quota_awarded\"",
            "\"is_checked_in\":false,\"quota_awarded\"",
        ),
        r#"{"success":false,"data":{"check_in_today":true}}"#.into(),
        r#"{"success":false,"data":{"stats":{"checked_in_today":true}}}"#.into(),
        r#"{"success":false,"message":"今日已签到"}"#.into(),
        SIGNED_TOKEN.replace("2099-12-17", "2099-12-16"),
        SIGNED_TOKEN.replace("2099-12-17", "2099-12-18"),
        SIGNED_TOKEN.replace("\"quota_awarded\"", "\"id\":8,\"quota_awarded\""),
        format!("403 Forbidden\n{SIGNED_TOKEN}"),
        format!("401 Unauthorized\n{SIGNED_TOKEN}"),
        "403 Forbidden\n<html>unknown gateway</html>".into(),
        "500 Server Error\n{\"success\":false,\"message\":\"Turnstile verification required\"}"
            .into(),
        SIGNED_TOKEN.replace(
            "\"quota_awarded\"",
            "\"message\":\"Turnstile verification required\",\"quota_awarded\"",
        ),
    ] {
        let site = Site::new().await;
        let (client, id) = token_client(&site);
        for replies in [
            vec![
                ME,
                WALLET,
                (SUBMIT, body.as_str()),
                ME,
                (WALLET.0, WRONG_USER),
            ],
            vec![
                ME,
                (
                    WALLET.0,
                    r#"{"success":true,"data":{"enabled":true,"check_in_today":false,"stats":{"checked_in_today":true}}}"#,
                ),
            ],
            vec![ME, WALLET],
        ] {
            let result = site.exchange(client.checkin(&id), &replies).await.unwrap();
            assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
            assert!(result.reward.is_none());
        }
    }
}

#[tokio::test]
async fn new_api_credentials_scope_and_business_failures_are_distinct() {
    use crate::record_manager::AccountDay;
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    for (body, expected, day) in [
        (
            r#"{"success":false,"message":"not enabled"}"#,
            "api_error",
            AccountDay::Failed,
        ),
        (
            "403 Forbidden\n{\"success\":false,\"message\":\"forbidden\"}",
            "api_error",
            AccountDay::Failed,
        ),
        (
            "403 Forbidden\n{\"success\":false,\"code\":\"ACCESS_TOKEN_SCOPE_DENIED\"}",
            "wallet_write_denied",
            AccountDay::Failed,
        ),
        (
            "401 Unauthorized\n{\"success\":false,\"message\":\"unauthorized\"}",
            "token_invalid",
            AccountDay::Credentials,
        ),
        (
            "401 Unauthorized\n{\"success\":false,\"code\":\"ACCESS_TOKEN_EXPIRED\"}",
            "token_invalid",
            AccountDay::Credentials,
        ),
        (
            r#"{"success":false,"message":"Turnstile token is empty"}"#,
            "cf_blocked",
            AccountDay::Verification,
        ),
    ] {
        let result = site
            .exchange(client.checkin(&id), &[ME, WALLET, (SUBMIT, body)])
            .await
            .unwrap();
        assert_eq!(result.error_code.as_deref(), Some(expected));
        assert_eq!(
            AccountDay::classify(result.status, result.error_code.as_deref()),
            day
        );
    }
    let me = (
        ME.0,
        r#"{"success":true,"data":{"id":7,"name":"turnstile"}}"#,
    );
    let mut submitted = false;
    let result = site
        .exchange(
            client.checkin_controlled(
                &id,
                || false,
                || submitted = true,
                &mut BalanceIdentity::default(),
            ),
            &[me, WALLET],
        )
        .await
        .unwrap();
    assert_eq!(result.skip_reason.as_deref(), Some("stopped"));
    assert!(!submitted);
}

#[tokio::test]
async fn legacy_reward_tokens_never_supply_digits_to_the_dashboard() {
    let site = Site::new().await;
    let client = site.client();
    let suffix = format!("123{}", "x".repeat(40));
    let escaped = format!(r#"nap\u005f{suffix}"#);
    let at = Local::now() - ChronoDuration::days(1);
    for reward in [
        format!("nap_{suffix}"),
        format!(r#"{{"reward":"{escaped}","reward":"ok"}}"#),
        escaped,
    ] {
        let mut record = CheckinRecord::success(site.id.clone(), None, Some(reward.clone()));
        record.checked_in_at = at.to_utc();
        checkin_repo::insert_record(&site.connection(), &record).unwrap();
        let view = client
            .get_account_dashboard(&site.id, at.year(), at.month(), 3)
            .unwrap();
        let day = &view.calendar.days[at.day0() as usize];
        assert!(day.is_checked_in);
        assert_eq!(day.reward_amount, None);
        assert_eq!(day.income_increment, None);
        assert_eq!(view.calendar.month_stats.total_quota_increment, 0.);
        let point = view
            .trend
            .data_points
            .iter()
            .find(|point| point.date == day.date)
            .unwrap();
        assert!(point.is_checked_in);
        assert_eq!((point.reward_amount, point.income_increment), (0., 0.));
        assert_eq!(redact_provider_feedback(&reward), "****");
        assert_eq!(crate::access::display_label(&reward), "****");
    }
}

#[tokio::test]
async fn new_api_dashboard_keeps_quota_units_out_of_unitless_rewards() {
    use chrono::TimeZone;
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    let conn = site.connection();
    let unit = format!("quota · {}", site.provider.base_url);
    let amount = format!("50 {unit}");
    for (day, currency, reward) in [
        (1, "USD", Some("2 USD")),
        (2, unit.as_str(), None),
        (3, unit.as_str(), Some(amount.as_str())),
        (4, unit.as_str(), None),
    ] {
        let total = f64::from(day) * 100.;
        let mut balance = BalanceSnapshot::new(id.clone(), total, 0., total, currency.into());
        balance.recorded_at = chrono::Utc
            .with_ymd_and_hms(2026, 2, day, 12, 0, 0)
            .unwrap();
        checkin_repo::insert_balance(&conn, &balance).unwrap();
        let mut record = CheckinRecord::success(id.clone(), None, reward.map(String::from));
        record.checked_in_at = Local
            .with_ymd_and_hms(2026, 2, day, 12, 0, 0)
            .unwrap()
            .to_utc();
        checkin_repo::insert_record(&conn, &record).unwrap();
    }
    let view = client.get_account_dashboard(&id, 2026, 2, 7).unwrap();
    assert_eq!(
        view.account.balance_currency.as_deref(),
        Some(unit.as_str())
    );
    assert_eq!(view.account.latest_balance, Some(400.));
    assert_eq!(view.calendar.days[0].reward_amount, Some(2.));
    for day in &view.calendar.days[1..4] {
        assert!(day.is_checked_in);
        assert_eq!(day.reward_amount, None);
        assert_eq!(day.income_increment, None);
    }
    assert_eq!(view.calendar.month_stats.total_quota_increment, 2.);
    let records = RecordManager::with_db(client.db)
        .get_by_account(&id, None)
        .unwrap();
    assert_eq!(records.records[1].reward.as_deref(), Some(amount.as_str()));
}

#[tokio::test]
async fn new_api_separates_profile_status_and_submission_and_retains_the_gate() {
    let site = Site::new().await;
    let (client, ref id) = token_client(&site);
    let balance = site
        .exchange(client.query_balance(id), &[ME])
        .await
        .unwrap();
    let unit = format!("quota · {}", site.provider.base_url);
    assert_eq!(balance.currency, unit);
    let denied = "403 Forbidden\n{\"success\":false,\"code\":\"ACCESS_TOKEN_SCOPE_DENIED\",\"message\":\"do-not-show\"}";
    for (expected, responses) in [
        ("profile_denied", vec![(ME.0, denied)]),
        ("wallet_read_denied", vec![ME, (WALLET.0, denied)]),
        ("wallet_write_denied", vec![ME, WALLET, (SUBMIT, denied)]),
        (
            "cf_blocked",
            vec![
                ME,
                WALLET,
                (
                    SUBMIT,
                    r#"{"success":false,"message":"Turnstile verification required"}"#,
                ),
            ],
        ),
    ] {
        let result = site.exchange(client.checkin(id), &responses).await.unwrap();
        assert_eq!(result.error_code.as_deref(), Some(expected));
        assert!(!format!("{result:?}").contains("do-not-show"));
    }
    let result = site
        .exchange(client.checkin(id), &[ME, WALLET, (SUBMIT, SIGNED_TOKEN)])
        .await
        .unwrap();
    assert_eq!(result.status, CheckinStatus::Success);
    assert_eq!(result.reward, Some(format!("50 {unit}")));
    assert_eq!(
        site.exchange(client.checkin(id), &[]).await.unwrap().status,
        CheckinStatus::AlreadyCheckedIn
    );
}

fn token_request(site: &Site) -> crate::access::TokenEnrollment {
    crate::access::TokenEnrollment {
        provider_id: site.provider.id.clone(),
        name: "Token user".into(),
        token: format!("nap_{}", "a".repeat(43)).into(),
        user: "7".into(),
        profile: "{}".into(),
    }
}

#[tokio::test]
async fn new_api_tokens_are_redacted_after_decode_and_before_saving_cookie_receipts() {
    let site = Site::new().await;
    let draft = token_request(&site);
    let raw = draft.token.expose();
    let escaped = format!(r#"{{"x":"{}"}}"#, raw.replace('_', r#"\u005f"#));
    assert!(!redact_provider_feedback(&escaped).contains(raw));
    let body =
        serde_json::json!({"success":true,"message":raw,"data":{"reward":escaped}}).to_string();
    let (result, _) = site.execute(&site.client(), READY, &body).await;
    assert_eq!(result.status, CheckinStatus::Success);
    let records = checkin_repo::get_records_by_account(&site.connection(), &site.id, 1).unwrap();
    for value in [
        &records[0].message,
        &records[0].reward,
        &result.message,
        &result.reward,
    ] {
        assert!(!value.as_deref().unwrap_or_default().contains(raw));
    }
}

#[tokio::test]
async fn new_api_personal_tokens_do_not_enter_cookie_fields_or_visible_feedback() {
    let site = Site::new().await;
    let request = token_request(&site);
    let raw = request.token.expose();
    let misplaced = format!(r#"{{"session":"{raw}"}}"#);
    assert!(CheckinService::validate_enrollment(&misplaced.into(), "7").is_err());
    assert!(CheckinService::validate_enrollment(&r#"{"session":"any"}"#.into(), raw).is_err());
    assert!(!redact_provider_feedback(&format!("denied {raw}")).contains(raw));
    for misplaced in [
        format!(r#"{{"session":"{raw}"}}"#),
        format!(r#"{{"{raw}":"value"}}"#),
    ] {
        let escaped = misplaced.replace('_', r#"\u005f"#);
        assert!(CheckinService::validate_enrollment(&escaped.clone().into(), "7").is_err());
        let mut account = checkin_repo::get_account_by_id(&site.connection(), &site.id)
            .unwrap()
            .unwrap();
        account.cookies_json_encrypted = CryptoManager::load_existing(site.root.path())
            .unwrap()
            .encrypt(&escaped)
            .unwrap();
        checkin_repo::update_account(&site.connection(), &account).unwrap();
        assert!(
            site.exchange(site.client().test_connection(&site.id), &[])
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn new_api_does_not_forward_a_token_or_confirm_the_wrong_user() {
    let mut site = Site::new().await;
    let sink = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", sink.local_addr().unwrap());
    let redirect = format!("302 Found\r\nLocation: {url}/leak\n{{}}");
    let mut request = token_request(&site);
    for response in [
        redirect.as_str(),
        r#"{"success":true,"data":{"id":8}}"#,
        r#"{"success":true,"data":{"quota":1}}"#,
        r#"{"success":true,"data":{"id":7,"status":2}}"#,
    ] {
        let client = site.client();
        assert!(
            site.exchange(
                client.test_token_enrollment(&request.token, "7"),
                &[(ME.0, response)]
            )
            .await
            .is_err()
        );
    }
    let accounts = AccountManager::with_db(site.root.path(), site.client().db);
    let token = accounts
        .create_token_checked(request.clone(), |_| true)
        .unwrap();
    request.user = "8".into();
    let mut other = accounts.create_token_checked(request, |_| true).unwrap();
    other.cookies_json_encrypted = token.cookies_json_encrypted.clone();
    checkin_repo::update_account(&site.connection(), &other).unwrap();
    let client = site
        .client()
        .with_account_identity(AccountIdentity::capture(&other, Some(&site.provider)));
    assert!(
        site.exchange(client.test_connection(&other.id), &[])
            .await
            .is_err()
    );
    site.provider.base_url = url;
    checkin_repo::update_provider(&site.connection(), &site.provider).unwrap();
    let current = checkin_repo::get_provider_by_id(&site.connection(), &site.provider.id)
        .unwrap()
        .unwrap();
    site.provider = current;
    let client = site
        .client()
        .with_account_identity(AccountIdentity::capture(&token, Some(&site.provider)));
    assert!(client.query_balance(&token.id).await.is_err());
    assert!(
        tokio::time::timeout(Duration::from_millis(30), sink.accept())
            .await
            .is_err()
    );
    let mut request = token_request(&site);
    request.token = "sk-invalid".into();
    assert!(accounts.create_token_checked(request, |_| true).is_err());
    assert!(accounts.get_cookies_json(&site.id).is_ok());
}

#[tokio::test]
async fn new_api_token_is_never_a_cookie_and_replacement_preserves_other_accounts() {
    let site = Site::new().await;
    let db = site.client().db;
    let accounts = AccountManager::with_db(site.root.path(), db);
    let original = accounts.get(&site.id).unwrap();
    let token = accounts
        .create_token_checked(token_request(&site), |_| true)
        .unwrap();
    assert!(!token.cookies_json_encrypted.contains("nap_"));
    assert!(accounts.get_cookies_json(&token.id).is_err());
    let key = CryptoManager::load_existing(site.root.path()).unwrap();
    assert!(key.decrypt(&token.cookies_json_encrypted).is_err());
    assert!(
        key.decrypt(token.cookies_json_encrypted.split_once(':').unwrap().1)
            .is_err()
    );
    let exported = crate::ExportManager::with_db(site.root.path(), site.client().db)
        .export(&crate::ExportOptions::default())
        .unwrap();
    assert_eq!(exported.accounts.len(), 1);
    assert_eq!(exported.accounts[0].id, site.id);
    let legacy = CheckinService::with_db_and_client(
        site.root.path().into(),
        site.client().db,
        provider_client_builder().no_proxy().build().unwrap(),
    );
    assert!(legacy.query_balance(&token.id).await.is_err());
    assert!(legacy.test_connection(&token.id).await.is_err());
    assert!(legacy.checkin(&token.id).await.is_err());
    assert!(
        tokio::time::timeout(Duration::from_millis(30), site.listener.accept())
            .await
            .is_err()
    );
    assert!(crate::device_key_verifier(site.root.path())(
        &token.cookies_json_encrypted
    ));
    let identity = AccountIdentity::capture(&token, Some(&site.provider));
    let replace = |value| accounts.change_token(&token.id, &identity, value);
    assert!(replace(Some("sk-not-a-personal-token".into())).is_err());
    let next = replace(Some(format!("nap_{}", "b".repeat(43)).into())).unwrap();
    assert_ne!(next.cookies_json_encrypted, token.cookies_json_encrypted);
    let backup = std::fs::read_dir(site.root.path().join("backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let restored = site.root.path().join("restored.db");
    std::fs::copy(backup, &restored).unwrap();
    let pool = database::create_pool(&restored, None).unwrap();
    let restored_accounts = AccountManager::with_db(site.root.path(), DbAccess::Pool(pool));
    assert_eq!(
        restored_accounts
            .get(&token.id)
            .unwrap()
            .cookies_json_encrypted,
        token.cookies_json_encrypted
    );
    assert_eq!(
        restored_accounts
            .get_cookies_json(&site.id)
            .unwrap()
            .0
            .expose(),
        r#"{"session":"synthetic-credential"}"#
    );
    assert!(
        restored_accounts
            .change_token(&token.id, &identity, None)
            .is_ok()
    );
    assert!(replace(None).is_err());
    let next_identity = AccountIdentity::capture(&next, Some(&site.provider));
    let forgotten = accounts
        .change_token(&next.id, &next_identity, None)
        .unwrap();
    assert!(!forgotten.enabled);
    assert!(accounts.get_cookies_json(&next.id).is_err());
    assert_eq!(
        std::fs::read_dir(site.root.path().join("backups"))
            .unwrap()
            .count(),
        3
    );
    let old_key = std::fs::read(key.key_path()).unwrap();
    std::fs::write(
        key.key_path(),
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
    .unwrap();
    assert!(!crate::device_key_verifier(site.root.path())(
        &token.cookies_json_encrypted
    ));
    assert!(
        accounts
            .create_token_checked(token_request(&site), |_| true)
            .is_err()
    );
    std::fs::write(key.key_path(), old_key).unwrap();
    assert_eq!(
        accounts.get(&site.id).unwrap().cookies_json_encrypted,
        original.cookies_json_encrypted
    );
}

#[tokio::test]
async fn scheduled_token_only_retries_timeouts_before_submission() {
    assert_scheduled_timeouts(
        token_client,
        &[ME, WALLET],
        &[
            (ME.0, None, "network_error"),
            (SUBMIT, None, "result_unknown"),
            (SUBMIT, Some("403 Forbidden"), "result_unknown"),
            (ME.0, None, "temporary"),
            (WALLET.0, Some("200 OK"), "temporary"),
            (ME.0, Some("401 Unauthorized"), "api_error"),
            (WALLET.0, Some("403 Forbidden"), "api_error"),
            (ME.0, Some("404 Not Found"), "api_error"),
            (ME.0, Some("408 Request Timeout"), "temporary"),
            (WALLET.0, Some("429 Too Many Requests"), "temporary"),
        ],
    )
    .await;
}

#[tokio::test]
async fn scheduled_cookie_preserves_denials_when_reading_the_body_times_out() {
    assert_scheduled_timeouts(
        |site| {
            let client = site.client().with_fixture_day(
                || "2099-12-17T10:00:00Z".parse().unwrap(),
                Some(chrono::NaiveTime::MIN),
            );
            (client, site.id.clone())
        },
        &[(ME.0, READY)],
        &[
            (ME.0, Some("403 Forbidden"), "cookie_expired"),
            (ME.0, Some("401 Unauthorized"), "cookie_expired"),
            (ME.0, Some("404 Not Found"), "api_error"),
            (ME.0, None, "temporary"),
            (ME.0, Some("200 OK"), "temporary"),
            (ME.0, Some("408 Request Timeout"), "temporary"),
            (ME.0, Some("429 Too Many Requests"), "temporary"),
            (SUBMIT, Some("403 Forbidden"), "result_unknown"),
        ],
    )
    .await;
}

async fn assert_scheduled_timeouts(
    setup: fn(&Site) -> (CheckinService, String),
    reads: &[(&str, &str)],
    cases: &[(&str, Option<&str>, &str)],
) {
    use crate::schedule::{Edit, Preview, Schedule, Trigger};
    for &(route, headers, code) in cases {
        let site = Site::new().await;
        let (client, id) = setup(&site);
        let db = site.connection();
        let now = client.clock.now();
        let plan = |minutes| {
            Preview::read(
                &db,
                now + chrono::Duration::minutes(minutes),
                &checkin_repo::get_all_accounts(&db).unwrap(),
                std::slice::from_ref(&site.provider),
                |_| Some(chrono::NaiveTime::MIN),
            )
            .unwrap()
        };
        plan(0)
            .book
            .save(
                &client.db,
                &Edit::Global(Schedule {
                    enabled: true,
                    ..Default::default()
                }),
            )
            .unwrap();
        let permit = plan(0).permit(&id, Trigger::RunNow).unwrap();
        let scheduled = client.with_schedule(permit, || true);
        let serve = async {
            let receive = async |expected: &str| {
                let (headers, stream) = site.headers().await;
                assert!(headers.starts_with(expected));
                stream
            };
            for (path, body) in reads.iter().copied().take_while(|(path, _)| *path != route) {
                reply(receive(path).await, body).await;
            }
            let mut stream = receive(route).await;
            if code == "network_error" {
                return None;
            }
            if let Some(status) = headers {
                stream
                    .write_all(
                        format!("HTTP/1.1 {status}\r\nContent-Length: 99\r\n\r\n{{").as_bytes(),
                    )
                    .await
                    .unwrap();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            // 请求已到达回环站点，保持连接并越过两种客户端的超时期限。
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(31)).await;
            tokio::time::resume();
            if route == SUBMIT {
                for &(path, body) in reads {
                    reply(receive(path).await, body).await;
                }
            }
            Some(stream)
        };
        let (result, _) = tokio::join!(scheduled.checkin(&id), serve);
        let result = result.unwrap();
        assert!(plan(4).permit(&id, Trigger::RunNow).is_none());
        let after = plan(5);
        assert_eq!(
            after.permit(&id, Trigger::RunNow).is_some(),
            code == "temporary",
            "{route} {headers:?} recorded {:?}",
            result.error_code
        );
        if code != "temporary" {
            assert!(after.permit(&id, Trigger::Due).is_none());
            // 即使旧任务携带之前的许可再次醒来，也不得重发请求。
            let stale = scheduled
                .with_fixture_day(move || after.now.to_utc(), Some(chrono::NaiveTime::MIN));
            let skipped = stale.checkin(&id).await.unwrap();
            assert_eq!(skipped.skip_reason.as_deref(), Some("policy_changed"));
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(30), site.listener.accept())
                .await
                .is_err()
        );
        assert_eq!(
            result.error_code.as_deref(),
            Some(code),
            "{route} {headers:?}"
        );
        assert_eq!(result.retryable(), code == "temporary");
        if matches!(code, "api_error" | "cookie_expired") {
            let status = headers.unwrap().split_whitespace().next().unwrap();
            assert!(
                result
                    .message
                    .as_deref()
                    .unwrap()
                    .contains(&format!("HTTP {status}"))
            );
        }
    }
}

#[tokio::test]
async fn scheduled_token_cancellation_during_identity_stops_the_next_status_request() {
    use crate::schedule::{Edit, Preview, Schedule, Trigger};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    for submitted in [false, true] {
        let site = Site::new().await;
        let (client, id) = token_client(&site);
        let db = site.connection();
        let now = client.clock.now();
        let plan = || {
            Preview::read(
                &db,
                now,
                &checkin_repo::get_all_accounts(&db).unwrap(),
                std::slice::from_ref(&site.provider),
                |_| Some(chrono::NaiveTime::MIN),
            )
            .unwrap()
        };
        plan()
            .book
            .save(
                &client.db,
                &Edit::Global(Schedule {
                    enabled: true,
                    ..Default::default()
                }),
            )
            .unwrap();
        let permit = plan().permit(&id, Trigger::RunNow).unwrap();
        let active = Arc::new(AtomicBool::new(true));
        let running = Arc::clone(&active);
        let scheduled = client.with_schedule(permit, move || running.load(Ordering::SeqCst));
        let mut expected = if submitted {
            vec![ME, WALLET, (SUBMIT, "{}"), ME]
        } else {
            vec![ME]
        }
        .into_iter();
        let mut operation = Box::pin(scheduled.checkin(&id));
        let result = loop {
            tokio::select! {
                (headers, stream) = site.headers() => {
                    let (route, body) = expected.next().expect("request after cancellation");
                    assert!(headers.starts_with(route));
                    if expected.len() == 0 {
                        active.store(false, Ordering::SeqCst);
                    }
                    reply(stream, body).await;
                }
                result = &mut operation => break result.unwrap(),
            }
        };
        assert_eq!(expected.len(), 0);
        if submitted {
            assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
            assert!(plan().permit(&id, Trigger::RunNow).is_none());
        } else {
            assert_eq!(result.status, CheckinStatus::Skipped);
            assert!(scheduled.get_all_records(None).unwrap().records.is_empty());
        }
    }
}

#[tokio::test]
async fn scheduled_restart_uses_the_same_attempts_for_budget_and_history() {
    use crate::schedule::{Edit, Preview, Schedule, Trigger};
    let site = Site::new().await;
    let start = Local::now()
        .date_naive()
        .and_hms_opt(13, 0, 0)
        .unwrap()
        .and_local_timezone(Local)
        .earliest()
        .unwrap();
    let plan = |minutes| {
        let db = site.connection();
        Preview::read(
            &db,
            start + chrono::Duration::minutes(minutes),
            &checkin_repo::get_all_accounts(&db).unwrap(),
            std::slice::from_ref(&site.provider),
            |_| None,
        )
        .unwrap()
    };
    plan(0)
        .book
        .save(
            &site.client().db,
            &Edit::Global(Schedule {
                enabled: true,
                ..Default::default()
            }),
        )
        .unwrap();
    for (at, next) in [(0, 5), (5, 20), (20, 65)] {
        let preview = plan(at);
        let permit = preview.permit(&site.id, Trigger::Due).unwrap();
        let client = site
            .client()
            .with_fixture_day(move || preview.now.to_utc(), None)
            .with_schedule(permit, || true);
        let (failed, calls) = site.execute(&client, "503 Unavailable\n{}", SIGNED).await;
        assert!(failed.retryable());
        assert_eq!(calls, ["GET"]);
        assert!(plan(next - 1).permit(&site.id, Trigger::RunNow).is_none());
        assert!(plan(next - 1).permit(&site.id, Trigger::Due).is_none());
    }
    assert!(plan(90).permit(&site.id, Trigger::Due).is_none());
    assert_eq!(plan(90).recent.len(), 3);
    assert_eq!(plan(90).recent[0].reason, Some("temporary"));
    assert_eq!(
        plan(90).recent[0].at,
        start.to_utc() + chrono::Duration::minutes(20)
    );
    assert!(plan(1440).permit(&site.id, Trigger::Due).is_some());
    let tomorrow = plan(1440);
    let now = tomorrow.now.to_utc();
    let client = site
        .client()
        .with_fixture_day(move || now, None)
        .with_schedule(tomorrow.permit(&site.id, Trigger::Due).unwrap(), || true);
    let (_, calls) = site
        .execute(
            &client,
            "429 Too Many Requests\n{\"message\":\"Turnstile verification required\"}",
            SIGNED,
        )
        .await;
    assert_eq!(calls, ["GET"]);
    assert_eq!(plan(1500).recent[0].reason, Some("cf_blocked"));
    assert!(plan(1500).permit(&site.id, Trigger::Due).is_none());
    site.connection()
        .execute(
            "UPDATE checkin_records SET error_code='session=synthetic-credential'",
            [],
        )
        .unwrap();
    assert!(plan(1500).recent.iter().all(|r| r.reason.is_none()));
}

#[tokio::test]
async fn scheduled_without_catchup_expires_in_the_queue_and_during_preflight() {
    use crate::schedule::{Edit, Policy, Preview, Schedule, Trigger};
    use std::sync::atomic::{AtomicBool, Ordering};
    let site = Site::new().await;
    let at = Local::now()
        .date_naive()
        .and_hms_opt(8, 0, 0)
        .unwrap()
        .and_local_timezone(Local)
        .earliest()
        .unwrap();
    let db = site.connection();
    let plan = || {
        Preview::read(
            &db,
            at,
            &checkin_repo::get_all_accounts(&db).unwrap(),
            std::slice::from_ref(&site.provider),
            |_| None,
        )
        .unwrap()
    };
    plan()
        .book
        .save(
            &site.client().db,
            &Edit::Global(Schedule {
                enabled: true,
                policy: Policy {
                    start: 480,
                    end: 481,
                    catch_up: false,
                    ..Default::default()
                },
                ..Default::default()
            }),
        )
        .unwrap();
    let expired = std::sync::Arc::new(AtomicBool::new(true));
    let clock = expired.clone();
    let client = site
        .client()
        .with_fixture_day(
            move || {
                at.to_utc()
                    + chrono::Duration::seconds(if clock.load(Ordering::SeqCst) { 60 } else { 59 })
            },
            None,
        )
        .with_schedule(plan().permit(&site.id, Trigger::Due).unwrap(), || true);
    let (result, requests) = site.execute(&client, READY, SIGNED).await;
    assert!(requests.is_empty(), "{requests:?}");
    assert_eq!(result.status, CheckinStatus::Skipped);
    expired.store(false, Ordering::SeqCst);
    let mut request = Box::pin(client.checkin(&site.id));
    let result = loop {
        tokio::select! {
            (method, stream) = site.receive() => {
                assert_eq!(method,"GET");
                expired.store(true, Ordering::SeqCst);
                reply(stream,READY).await;
            }
            result = &mut request => break result.unwrap(),
        }
    };
    assert_eq!(result.status, CheckinStatus::Skipped);
    assert!(client.get_all_records(None).unwrap().records.is_empty());
}

#[tokio::test]
async fn scheduled_preflight_rechecks_policy_under_the_submission_lock() {
    use crate::schedule::{Edit, Preview, Schedule, Trigger};
    let site = Site::new().await;
    let at = Local::now()
        .date_naive()
        .and_hms_opt(13, 0, 0)
        .unwrap()
        .and_local_timezone(Local)
        .earliest()
        .unwrap();
    let client = site.client().with_fixture_day(move || at.to_utc(), None);
    let db = site.connection();
    let plan = || {
        Preview::read(
            &db,
            at,
            &checkin_repo::get_all_accounts(&db).unwrap(),
            std::slice::from_ref(&site.provider),
            |_| None,
        )
        .unwrap()
    };
    assert!(plan().permit(&site.id, Trigger::Due).is_none());
    plan()
        .book
        .save(
            &client.db,
            &Edit::Global(Schedule {
                enabled: true,
                ..Default::default()
            }),
        )
        .unwrap();
    let permit = plan().permit(&site.id, Trigger::Due).unwrap();
    let scheduled = client.with_schedule(permit, || true);
    let (result, ()) = tokio::join!(scheduled.checkin(&site.id), async {
        let (method, stream) = site.receive().await;
        assert_eq!(method, "GET");
        plan()
            .book
            .save(&scheduled.db, &Edit::Global(Schedule::default()))
            .unwrap();
        reply(stream, READY).await;
    });
    assert_eq!(result.unwrap().status, CheckinStatus::Skipped);
    assert!(scheduled.get_all_records(None).unwrap().records.is_empty());
    assert_eq!(
        scheduled.checkin(&site.id).await.unwrap().status,
        CheckinStatus::Skipped
    );
}

#[test]
fn checkin_and_balance_logs_exclude_legacy_credentials_and_response_keys() {
    use std::io::{Read, Seek};

    // tracing 的调用点缓存属于进程。精确匹配的子进程独占订阅器，不影响并行测试。
    const NAME: &str = "services::checkin_service::execution_tests::checkin_and_balance_logs_exclude_legacy_credentials_and_response_keys";
    let args = ["--exact", NAME, "--skip", "export_bindings"];
    if !std::env::args_os().skip(1).eq(args) {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(args)
            .output()
            .unwrap();
        // 不回显子进程输出。名称变更导致匹配零项时也须失败。
        assert!(
            output.status.success(),
            "isolated trace test failed. Inspect with --exact {NAME} --skip export_bindings"
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;"),
            "expected one successful trace test"
        );
        return;
    }

    let mut capture = tempfile::tempfile().unwrap();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(capture.try_clone().unwrap())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();
    // 让另一个线程首次触发真实调用点，回归线程局部订阅器漏记事件的情况。
    std::thread::spawn(checkin_and_balance_exchange)
        .join()
        .unwrap();
    capture.rewind().unwrap();
    let mut logs = String::new();
    capture.read_to_string(&mut logs).unwrap();
    for event in [
        "签到响应已接收",
        "余额响应已接收",
        "余额响应不是合法 JSON",
        "Inserted balance snapshot",
    ] {
        assert!(logs.contains(event), "missing event {event}");
    }
    for secret in [
        "private-account",
        "private-site",
        "private-key",
        "private-malformed",
        "synthetic-credential",
    ] {
        assert!(!logs.contains(secret), "sensitive field in trace");
    }
}

#[tokio::main(flavor = "current_thread")]
async fn checkin_and_balance_exchange() {
    let site = Site::with_ids(Some((
        "cf_clearance=private-site",
        "session=private-account",
    )))
    .await;
    let client = site.client();
    let (receipt, requests) = site.execute(&client, READY, SIGNED).await;
    assert_eq!(requests, ["GET", "POST"]);
    assert_eq!(receipt.status, CheckinStatus::Success);
    assert_eq!(receipt.account_id, site.id);

    for body in [
        r#"{"success":true,"session=private-key":42,"data":{"id":7,"balance":3}}"#,
        r#"{"success":true,"private-key":42,"data":{"id":7,"quota":500000,"used_quota":0}}"#,
        "private-malformed",
    ] {
        let (result, ()) = tokio::join!(client.query_balance(&site.id), async {
            let (method, stream) = site.receive().await;
            assert_eq!(method, "GET");
            reply(stream, body).await;
        });
        if body.starts_with('{') {
            assert_eq!(result.unwrap().account_id, site.id);
        } else {
            assert!(result.is_err());
        }
    }
    let db = site.connection();
    let account = checkin_repo::get_account_by_id(&db, &site.id)
        .unwrap()
        .unwrap();
    assert_eq!(account.provider_id, site.provider.id);
    assert_eq!(
        checkin_repo::get_latest_balance(&db, &site.id)
            .unwrap()
            .unwrap()
            .account_id,
        site.id
    );
}

#[tokio::test]
async fn unpinned_balance_rejects_an_account_replaced_while_the_request_was_in_flight() {
    let site = Site::new().await;
    let client = site.client();
    let db = site.connection();
    let (result, ()) = tokio::join!(client.query_balance(&site.id), async {
        let (method, stream) = site.receive().await;
        assert_eq!(method, "GET");
        db.execute(
            "UPDATE checkin_accounts SET api_user='8' WHERE id=?1",
            [&site.id],
        )
        .unwrap();
        let replacement = checkin_repo::get_account_by_id(&db, &site.id)
            .unwrap()
            .unwrap();
        let identity = AccountIdentity::capture(&replacement, Some(&site.provider));
        crate::balance_policy::Policy::default()
            .threshold(&site.id, &identity, "USD", Some(10.))
            .unwrap()
            .save(&client.db)
            .unwrap();
        reply(stream, r#"{"success":true,"data":{"id":7,"balance":0}}"#).await;
    });
    assert!(
        result.is_err(),
        "old request must not save a new user's balance"
    );
    assert!(
        checkin_repo::get_latest_balance(&db, &site.id)
            .unwrap()
            .is_none()
    );
    assert!(
        checkin_repo::get_account_by_id(&db, &site.id)
            .unwrap()
            .unwrap()
            .last_balance_check_at
            .is_none()
    );
    let limits = checkin_repo::balance_policy::limits(&db, Some(&site.id)).unwrap();
    assert_eq!(limits.len(), 1);
    assert!(limits[0].since.is_none());
}

#[tokio::test]
async fn new_api_threshold_uses_the_bound_site_and_the_unrounded_sample() {
    use crate::balance_policy::Policy;
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    let db = site.connection();
    let accounts = checkin_repo::get_all_accounts(&db).unwrap();
    let token = accounts.iter().find(|a| a.id == id).unwrap();
    let cookie = accounts.iter().find(|a| a.id == site.id).unwrap();
    let policy = Policy::read(
        &db,
        chrono::Utc::now(),
        &accounts,
        std::slice::from_ref(&site.provider),
        &HashMap::new(),
    )
    .unwrap();
    let identity = AccountIdentity::capture(token, Some(&site.provider));
    let unit = format!("quota · {}", site.provider.base_url);
    for invalid in [
        "quota · https://foreign.invalid",
        "quota · https://name:pass@site.invalid",
        "quota · https://site.invalid/page",
    ] {
        assert!(
            policy
                .threshold(&id, &identity, invalid, Some(1.))
                .is_none()
        );
    }
    let cookie_identity = AccountIdentity::capture(cookie, Some(&site.provider));
    assert!(
        policy
            .threshold(&site.id, &cookie_identity, &unit, Some(1.))
            .is_none()
    );
    policy
        .threshold(&id, &identity, &unit, Some(100.001))
        .unwrap()
        .save(&client.db)
        .unwrap();
    let sample = site
        .exchange(client.query_balance(&id), &[ME])
        .await
        .unwrap();
    assert_eq!((sample.remaining_quota, sample.used_quota), (100., 22.));
    let now = sample.recorded_at;
    let samples = HashMap::from([(id.clone(), Some(sample.clone()))]);
    let read = |provider: &CheckinProvider| {
        Policy::read(
            &db,
            now,
            &accounts,
            std::slice::from_ref(provider),
            &samples,
        )
        .unwrap()
    };
    let armed = read(&site.provider);
    assert_eq!(armed.low_since(&id), Some(now));
    assert_eq!(armed.limits(&id).next(), Some((&unit, &100.001)));
    let mut moved = site.provider.clone();
    moved.base_url = "https://foreign.invalid".into();
    assert!(read(&moved).limits(&id).next().is_none());
    assert!(read(&moved).low_since(&id).is_none());
    let remove = armed.threshold(&id, &identity, &unit, None).unwrap();
    checkin_repo::update_provider(&db, &moved).unwrap();
    assert!(remove.save(&client.db).is_err());
}

#[tokio::test]
async fn balance_limits_compare_unrounded_quota_on_both_sides_of_a_cent() {
    for (quota, threshold, expected, low) in [
        (499_999, 1., 0.999_998, true),
        (500_000, 1., 1., false),
        (1_000, 0.001, 0.002, false),
        (0, 0.001, 0., true),
    ] {
        let site = Site::new().await;
        let client = site.client();
        let db = site.connection();
        let account = checkin_repo::get_account_by_id(&db, &site.id)
            .unwrap()
            .unwrap();
        let identity = AccountIdentity::capture(&account, Some(&site.provider));
        crate::balance_policy::Policy::default()
            .threshold(&site.id, &identity, "USD", Some(threshold))
            .unwrap()
            .save(&client.db)
            .unwrap();
        let (result, ()) = tokio::join!(client.query_balance(&site.id), async {
            let (_, stream) = site.receive().await;
            let body =
                serde_json::json!({"success":true,"data":{"id":7,"quota":quota,"used_quota":1}});
            reply(stream, &body.to_string()).await;
        });
        let sample = result.unwrap();
        let limits = checkin_repo::balance_policy::limits(&db, Some(&site.id)).unwrap();
        assert_eq!(limits[0].since.is_some(), low, "quota {quota}");
        assert_eq!(sample.remaining_quota, expected);
        assert_eq!(sample.used_quota, 0.000_002);
        assert_eq!(
            checkin_repo::get_latest_balance(&db, &site.id).unwrap(),
            Some(sample)
        );
    }
}

#[tokio::test]
async fn balance_refresh_rolls_back_ignored_or_modified_writes() {
    let site = Site::new().await;
    let client = site.client();
    let db = site.connection();
    let account = checkin_repo::get_account_by_id(&db, &site.id)
        .unwrap()
        .unwrap();
    let identity = AccountIdentity::capture(&account, Some(&site.provider));
    crate::balance_policy::Policy::default()
        .threshold(&site.id, &identity, "USD", Some(10.))
        .unwrap()
        .save(&client.db)
        .unwrap();
    let previous = BalanceSnapshot::new(site.id.clone(), 12., 1., 11., "USD".into());
    checkin_repo::insert_balance(&db, &previous).unwrap();
    let limits = || checkin_repo::balance_policy::limits(&db, Some(&site.id)).unwrap();
    let expected = limits();
    for trigger in [
        "BEFORE INSERT ON checkin_balances BEGIN SELECT RAISE(IGNORE); END",
        "AFTER INSERT ON checkin_balances BEGIN UPDATE checkin_balances SET remaining_quota=11 WHERE id=NEW.id; END",
        "AFTER UPDATE ON checkin_accounts BEGIN UPDATE checkin_accounts SET last_balance_check_at=NULL; END",
        "AFTER UPDATE ON checkin_accounts BEGIN UPDATE checkin_balance_limits SET sample=NULL; END",
        "AFTER UPDATE ON checkin_accounts BEGIN DELETE FROM checkin_balances; END",
    ] {
        db.execute_batch(&format!("CREATE TRIGGER interfere {trigger};"))
            .unwrap();
        let (result, ()) = tokio::join!(client.query_balance(&site.id), async {
            let (_, stream) = site.receive().await;
            reply(stream, r#"{"success":true,"data":{"id":7,"balance":0}}"#).await;
        });
        assert!(result.is_err(), "{trigger}");
        assert_eq!(
            checkin_repo::get_latest_balance(&db, &site.id)
                .unwrap()
                .as_ref(),
            Some(&previous)
        );
        assert_eq!(
            checkin_repo::get_account_by_id(&db, &site.id)
                .unwrap()
                .unwrap()
                .last_balance_check_at,
            None
        );
        assert!(limits() == expected);
        db.execute_batch("DROP TRIGGER interfere;").unwrap();
    }
}

#[tokio::test]
async fn balance_limit_rejects_trigger_changes_after_save_and_delete() {
    let site = Site::new().await;
    let client = site.client();
    let db = site.connection();
    let account = checkin_repo::get_account_by_id(&db, &site.id)
        .unwrap()
        .unwrap();
    let identity = AccountIdentity::capture(&account, Some(&site.provider));
    let policy = crate::balance_policy::Policy::default();
    let edit = |unit| {
        policy
            .threshold(&site.id, &identity, unit, Some(1.))
            .unwrap()
    };
    edit("USD").save(&client.db).unwrap();
    db.execute_batch(
        "CREATE TRIGGER tamper AFTER INSERT ON checkin_balance_limits
        BEGIN UPDATE checkin_balance_limits SET amount=3 WHERE unit=NEW.unit; END;",
    )
    .unwrap();
    assert!(edit("CNY").save(&client.db).is_err());
    db.execute_batch("DROP TRIGGER tamper;
        CREATE TRIGGER restore_limit AFTER DELETE ON checkin_balance_limits
        BEGIN INSERT INTO checkin_balance_limits VALUES(OLD.account_id,OLD.identity,OLD.unit,OLD.amount,NULL,NULL); END;").unwrap();
    let policy = crate::balance_policy::Policy::read(
        &db,
        chrono::Utc::now(),
        &[account],
        std::slice::from_ref(&site.provider),
        &Default::default(),
    )
    .unwrap();
    assert!(
        policy
            .threshold(&site.id, &identity, "USD", None)
            .unwrap()
            .save(&client.db)
            .is_err()
    );
    let saved = checkin_repo::balance_policy::limits(&db, Some(&site.id)).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].amount, 1.);
}

#[tokio::test]
async fn completed_or_waived_turnstile_checks_are_not_rejections() {
    for message in [
        "Turnstile challenge passed",
        "Turnstile check passed",
        "No Turnstile check required",
        "Turnstile challenge passed, no further action required",
        "Turnstile challenge passed. No further action required.",
        "No Turnstile challenge required",
        "No Turnstile verification required.",
        "Verification passed. No error.",
        "Turnstile verification passed with no errors",
        "No verification error.",
        "Turnstile challenge passed, error-free.",
        "Turnstile 验证通过。无需完成人机验证。",
        "不需要人机验证",
        "无需完成人机验证",
        "Turnstile challenge not required",
    ] {
        let site = Site::new().await;
        let client = site.client();
        let body = serde_json::json!({
            "success":true, "message":message,
            "data":{"id":7,"nickname":"Turnstile token is empty","reward":"1 USD"}
        })
        .to_string();
        let (result, requests) = site.execute(&client, &body, &body).await;
        assert_eq!(requests, ["GET", "POST"], "{message}");
        assert_eq!(result.reward.as_deref(), Some("1 USD"), "{message}");
    }
}

#[tokio::test]
async fn an_explicit_turnstile_rejection_after_submission_offers_verification() {
    let site = Site::new().await;
    let (result, requests) = site
        .execute(
            &site.client(),
            READY,
            r#"{"success":false,"message":"Turnstile token is empty"}"#,
        )
        .await;
    assert_eq!(requests, ["GET", "POST"]);
    assert_eq!(result.error_code.as_deref(), Some("cf_blocked"));
    assert!(!result.retryable());
}

#[tokio::test]
async fn explicit_refusal_overrides_a_successful_balance_sample() {
    let site = Site::new().await;
    let client = site.client();
    let db = site.connection();
    let saved = BalanceSnapshot::new(site.id.clone(), 12., 2., 10., "USD".into());
    checkin_repo::insert_balance(&db, &saved).unwrap();
    for (body, code) in [
        (
            r#"{"success":true,"message":"Turnstile令牌为空","data":{"id":7,"balance":0}}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Turnstile challenge passed. Permission denied.","data":{"id":7,"balance":0}}"#,
            "api_error",
        ),
        (
            r#"{"success":true,"message":"Turnstile token is empty","data":{"id":7,"balance":0}}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"data":{"id":7,"balance":0,"stats":{"msg":"Turnstile 令牌为空"}}}"#,
            "cf_blocked",
        ),
        (
            r#"{"code":200,"message":"Turnstile verification required","data":{"id":7,"balance":0}}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"data":{"id":7,"balance":0,"stats":{"msg":"权限不足"}}}"#,
            "api_error",
        ),
        (
            r#"{"status":"success","data":{"id":7,"balance":0,"error":{"code":"ACCESS_TOKEN_SCOPE_DENIED"}}}"#,
            "api_error",
        ),
        (
            r#"{"ret":1,"data":{"id":7,"balance":0,"stats":{"code":"ACCESS_TOKEN_EXPIRED"}}}"#,
            "cookie_expired",
        ),
    ] {
        let (result, ()) = tokio::join!(client.query_balance(&site.id), async {
            let (method, stream) = site.receive().await;
            assert_eq!(method, "GET");
            reply(stream, body).await;
        });
        assert_eq!(result.unwrap_err().error_code(), code);
        assert_eq!(
            checkin_repo::get_latest_balance(&db, &site.id)
                .unwrap()
                .unwrap()
                .id,
            saved.id
        );
        assert!(
            checkin_repo::get_account_by_id(&db, &site.id)
                .unwrap()
                .unwrap()
                .last_balance_check_at
                .is_none()
        );
    }
}

#[tokio::test]
async fn explicit_refusal_does_not_confirm_an_enrollment_or_connection() {
    let site = Site::new().await;
    let client = site.client();
    let cookie = ccr_core::Secret::from(r#"{"session":"synthetic"}"#);
    for (body, expected) in [
        (
            r#"{"success":true,"message":"Turnstile check failed","data":{"id":7}}"#,
            Err("cf_blocked"),
        ),
        (
            r#"{"success":true,"message":"Turnstile令牌为空","data":{"id":7}}"#,
            Err("cf_blocked"),
        ),
        (
            r#"{"success":true,"message":"Turnstile challenge passed. Permission denied.","data":{"id":7}}"#,
            Ok(None),
        ),
        (
            r#"{"success":true,"message":"No Turnstile challenge required.","data":{"id":7}}"#,
            Ok(Some(7)),
        ),
        (
            r#"{"success":true,"message":"Turnstile token is empty","data":{"id":7}}"#,
            Err("cf_blocked"),
        ),
        (
            r#"{"success":true,"message":"Turnstile 令牌为空","data":{"id":7}}"#,
            Err("cf_blocked"),
        ),
        (
            r#"{"success":true,"message":"Turnstile challenge passed","data":{"id":7,"msg":"不需要人机验证"}}"#,
            Ok(Some(7)),
        ),
        (
            r#"{"success":true,"message":"Turnstile verification required","data":{"id":7}}"#,
            Err("cf_blocked"),
        ),
        (
            r#"{"success":true,"data":{"id":7,"msg":"权限不足"}}"#,
            Ok(None),
        ),
        (
            r#"{"success":true,"data":{"id":7,"stats":{"msg":"ACCESS_TOKEN_SCOPE_DENIED"}}}"#,
            Ok(None),
        ),
        (
            r#"{"success":true,"message":"Verification passed","data":{"id":7,"display_name":"权限不足","nickname":"Turnstile verification required"}}"#,
            Ok(Some(7)),
        ),
    ] {
        let respond = || async {
            let (method, stream) = site.receive().await;
            assert_eq!(method, "GET");
            reply(stream, body).await;
        };
        let (identity, ()) = tokio::join!(client.test_enrollment(&cookie, "7"), respond());
        assert_eq!(identity.map_err(|e| e.error_code()), expected);
        let (confirmed, ()) = tokio::join!(client.test_connection(&site.id), respond());
        assert_eq!(
            confirmed.map_err(|e| e.error_code()),
            expected.map(|id| id.is_some())
        );
    }
}

#[tokio::test]
async fn explicit_refusal_conflicting_with_submission_stays_pending() {
    for body in [
        r#"{"success":true,"message":"Turnstile令牌为空","data":{"id":7}}"#,
        r#"{"success":true,"message":"Turnstile check failed","data":{"id":7}}"#,
        r#"{"success":true,"message":"Turnstile challenge passed. Permission denied."}"#,
        r#"{"success":true,"message":"Turnstile 验证通过。权限不足。"}"#,
        r#"{"success":true,"message":"No Turnstile challenge required. Turnstile token is empty."}"#,
        r#"{"success":true,"message":"Turnstile token is empty","data":{"id":7}}"#,
        r#"{"success":true,"message":"Turnstile 令牌为空","data":{"id":7}}"#,
        r#"{"success":true,"message":"Turnstile challenge passed","data":{"msg":"Turnstile verification failed"}}"#,
        r#"{"success":true,"message":"Turnstile challenge passed; permission denied"}"#,
        r#"{"code":200,"message":"Turnstile verification required"}"#,
        r#"{"code":"200","message":"权限不足"}"#,
        r#"{"code":"200","message":"permission denied"}"#,
        r#"{"code":0,"data":"access denied: verification required"}"#,
        r#"{"success":true,"data":{"msg":"请先完成人机验证","reward":1}}"#,
        r#"{"status":"success","data":{"stats":{"error":{"code":"ACCESS_TOKEN_SCOPE_DENIED"}}}}"#,
        r#"{"ret":1,"data":{"stats":{"msg":"ACCESS_TOKEN_EXPIRED"}}}"#,
        r#"{"success":false,"message":"今日已签到","data":{"stats":{"msg":"权限不足"}}}"#,
    ] {
        assert_unknown_after_restart(body).await;
    }
    let site = Site::new().await;
    let body = r#"{"code":200,"message":"Turnstile verification passed","data":{"id":7,"nickname":"权限不足","display_name":"Turnstile verification required","reward":"1 USD"}}"#;
    let (result, requests) = site.execute(&site.client(), READY, body).await;
    assert_eq!(requests, ["GET", "POST"]);
    assert_eq!(result.reward.as_deref(), Some("1 USD"));
}

#[tokio::test]
async fn invalid_balance_units_preserve_the_api_error_code_and_last_sample() {
    let site = Site::new().await;
    let client = site.client();
    let db = site.connection();
    let saved = BalanceSnapshot::new(site.id.clone(), 12., 2., 10., "USD".into());
    checkin_repo::insert_balance(&db, &saved).unwrap();
    for body in [
        r#"{"success":true,"data":{"id":7,"balance":0,"currency":"WAF"}}"#,
        r#"{"success":true,"currency":"USD","data":{"id":7,"balance":0,"currency":"CNY"}}"#,
        r#"{"success":true,"data":{"id":7,"quota":0,"used_quota":1,"currency":"CNY"}}"#,
    ] {
        let (result, ()) = tokio::join!(client.query_balance(&site.id), async {
            let (_, stream) = site.receive().await;
            reply(stream, body).await;
        });
        assert_eq!(result.unwrap_err().error_code(), "api_error");
        assert_eq!(
            checkin_repo::get_latest_balance(&db, &site.id)
                .unwrap()
                .unwrap()
                .id,
            saved.id
        );
    }
}

#[tokio::test]
async fn missing_balance_error_never_echoes_provider_field_names() {
    let site = Site::new().await;
    let client = site.client();
    for key in ["session=private-key", "WAF", "cookie"] {
        let body = serde_json::json!({"success":true,"data":{(key):1}}).to_string();
        let (result, ()) = tokio::join!(client.query_balance(&site.id), async {
            let (method, stream) = site.receive().await;
            assert_eq!(method, "GET");
            reply(stream, &body).await;
        });
        let error = result.unwrap_err();
        assert_eq!(error.error_code(), "api_error", "field: {key}");
        let message = error.to_string();
        assert!(message.contains("quota/used_quota/balance"));
        assert!(!message.contains(key));
        assert!(!message.contains("private-key"));
    }
}

#[tokio::test]
async fn business_credential_denials_retain_the_repair_code_before_and_after_submission() {
    for body in [
        r#"{"code":401}"#,
        r#"{"code":"403"}"#,
        r#"{"status":"unauthorized"}"#,
        r#"{"code":200,"message":"unauthorized"}"#,
        r#"{"code":200,"msg":"Unauthorized"}"#,
        r#"{"code":200,"data":"unauthorized"}"#,
        r#"{"code":200,"message":"Unauthorized request"}"#,
        r#"{"code":200,"message":"ok","data":{"msg":"Unauthorized request"}}"#,
        r#"{"code":200,"error":"token invalid"}"#,
        r#"{"code":200,"msg":"session expired"}"#,
        r#"{"code":200,"message":"Cookie 无效"}"#,
        r#"{"code":200,"message":"cookie missing in request"}"#,
        r#"{"code":200,"message":"HTTP 401: 签到失败"}"#,
        r#"{"code":200,"message":"HTTP 403 Forbidden"}"#,
    ] {
        let site = Site::new().await;
        let client = site.client();
        let (failure, requests) = site.execute(&client, body, SIGNED).await;
        assert_eq!(requests, ["GET"], "{body}");
        assert_eq!(
            failure.error_code.as_deref(),
            Some("cookie_expired"),
            "{body}"
        );
        let (failure, requests) = site.execute(&client, READY, body).await;
        assert_eq!(requests, ["GET", "POST"], "{body}");
        assert_eq!(
            failure.error_code.as_deref(),
            Some("cookie_expired"),
            "{body}"
        );
        let rows = client.get_all_records(None).unwrap().records;
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|r| r.error_code.as_deref() == Some("cookie_expired") && r.reward.is_none())
        );
    }
}

#[tokio::test]
async fn envelope_codes_do_not_authorize_a_denied_or_timed_out_preflight() {
    for body in [
        r#"{"code":200,"message":"Unauthorized request"}"#,
        r#"{"code":200,"message":"unauthorized"}"#,
        r#"{"success":true,"data":{"msg":"Permission denied"}}"#,
        r#"{"ret":1,"message":"Gateway timeout"}"#,
        r#"{"success":true,"status":"timeout"}"#,
        r#"{"code":200,"status":"pending"}"#,
    ] {
        let site = Site::new().await;
        let (failure, requests) = site.execute(&site.client(), body, SIGNED).await;
        assert_eq!(requests, ["GET"], "{body}");
        assert_eq!(failure.status, CheckinStatus::Failed);
    }
}

#[tokio::test]
async fn rejection_conflicting_with_completion_cannot_release_the_gate() {
    for body in [
        r#"{"success":false,"data":{"check_in_today":true}}"#,
        r#"{"ret":0,"check_in_today":true}"#,
        r#"{"status":"failed","checkin_status":"checked"}"#,
        r#"{"success":true,"message":"unauthorized","data":{"reward":1}}"#,
        r#"{"success":true,"message":"ok","data":"Unauthorized request"}"#,
        r#"{"code":200,"message":"今日已签到","data":"Unauthorized request"}"#,
        r#"{"code":200,"message":"Gateway timeout"}"#,
        r#"{"code":200,"status":"pending"}"#,
        r#"{"code":200,"status":504}"#,
    ] {
        assert_unknown_after_restart(body).await;
    }
}

#[tokio::test]
async fn ambiguous_or_contradictory_http_errors_cannot_release_the_gate() {
    for body in [
        "400 Bad Request\n{\"code\":504}",
        "409 Conflict\n{\"success\":true,\"check_in_today\":true}",
        "400 Bad Request\n{\"success\":true,\"data\":{\"reward\":1}}",
        "409 Conflict\n{\"code\":null}",
    ] {
        assert_unknown_after_restart(body).await;
    }
}

const OTHER_USER: &str = r#"{"success":true,"data":{"id":8,"check_in_today":true,"reward":9}}"#;
const SAME_USER: &str = r#"{"success":true,"data":{"id":"7","check_in_today":true}}"#;

async fn site_without_api_user() -> Site {
    let site = Site::new().await;
    site.connection()
        .execute("UPDATE checkin_accounts SET api_user=''", [])
        .unwrap();
    site
}

#[tokio::test]
async fn cookie_only_checkin_binds_the_first_user_through_post_and_followup() {
    for submission in [OTHER_USER, "{}"] {
        let site = site_without_api_user().await;
        let client = site.client();
        let (pending, requests) = site
            .execute_with_followup(&client, READY, submission, OTHER_USER)
            .await;
        assert_eq!(
            pending.error_code.as_deref(),
            Some("result_unknown"),
            "{submission}"
        );
        assert_eq!(requests, ["GET", "POST", "GET"]);
        assert_eq!(pending.reward, None);
        assert_eq!(client.get_today_stats().unwrap().pending_confirmation, 1);
        let (verified, requests) = site.execute(&client, SAME_USER, SIGNED).await;
        assert_eq!(requests, ["GET"]);
        assert_eq!(verified.status, CheckinStatus::AlreadyCheckedIn);
        assert_eq!(verified.reward, None);
    }
}

#[tokio::test]
async fn cookie_only_attempt_does_not_adopt_the_first_user_seen_after_restart() {
    let site = site_without_api_user().await;
    let (pending, requests) = site.execute(&site.client(), READY, "{}").await;
    assert_eq!(requests, ["GET", "POST", "GET"]);
    assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
    let restarted = site.client();
    for probe in [OTHER_USER, r#"{"success":true,"check_in_today":true}"#] {
        let (pending, requests) = site.execute(&restarted, probe, SIGNED).await;
        assert_eq!(requests, ["GET"]);
        assert_eq!(
            pending.error_code.as_deref(),
            Some("result_unknown"),
            "{probe}"
        );
    }
    let (verified, requests) = site.execute(&restarted, SAME_USER, SIGNED).await;
    assert_eq!(requests, ["GET"]);
    assert_eq!(verified.status, CheckinStatus::AlreadyCheckedIn);
    assert_eq!(restarted.get_all_records(None).unwrap().records.len(), 1);
}

#[tokio::test]
async fn a_cookie_only_attempt_without_a_probe_id_cannot_adopt_a_later_id() {
    let site = site_without_api_user().await;
    let anonymous = r#"{"success":true,"check_in_today":false}"#;
    let (pending, requests) = site
        .execute_with_followup(&site.client(), anonymous, OTHER_USER, OTHER_USER)
        .await;
    assert_eq!(requests, ["GET", "POST", "GET"]);
    assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
    let (pending, requests) = site.execute(&site.client(), OTHER_USER, SIGNED).await;
    assert_eq!(requests, ["GET"]);
    assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
    assert_eq!(pending.reward, None);
}

#[tokio::test]
async fn preflight_needs_positive_evidence_and_no_nested_denial() {
    let site = Site::new().await;
    let client = site.client();
    for probe in [
        "{}",
        r#"{"error":"unauthorized"}"#,
        r#"{"success":true,"error":"unauthorized","data":{"id":7}}"#,
        r#"{"success":true,"data":{"id":7,"error":"unauthorized"}}"#,
        r#"{"success":true,"data":{"success":false,"id":7}}"#,
        r#"{"success":true,"data":{"code":401,"id":7}}"#,
        r#"{"success":true,"data":{"ret":0,"id":7}}"#,
        r#"{"success":true,"data":{"id":7,"status":"denied"}}"#,
    ] {
        let (result, requests) = site.execute(&client, probe, SIGNED).await;
        assert_eq!(requests, ["GET"], "{probe}");
        assert_eq!(result.status, CheckinStatus::Failed);
    }
    let (result, requests) = site.execute(&client, READY, SIGNED).await;
    assert_eq!(requests, ["GET", "POST"]);
    assert_eq!(result.status, CheckinStatus::Success);
}

#[tokio::test]
async fn every_user_id_must_match_before_accepting_the_probe() {
    let site = Site::new().await;
    let client = site.client();
    for probe in [
        r#"{"success":true,"id":8,"check_in_today":true,"data":{"quota":0}}"#,
        r#"{"success":true,"id":"8","data":{"id":7,"check_in_today":false}}"#,
        r#"{"success":true,"id":7,"data":{"id":8,"check_in_today":true}}"#,
    ] {
        let (result, requests) = site.execute(&client, probe, SIGNED).await;
        assert_eq!(requests, ["GET"], "{probe}");
        assert_eq!(
            result.error_code.as_deref(),
            Some("cookie_expired"),
            "{probe}"
        );
    }
    assert_eq!(client.get_today_stats().unwrap().checked_in, 0);
}

#[tokio::test]
async fn contradictory_post_receipts_never_award_or_clear_the_attempt() {
    for body in [
        r#"{"success":true,"data":{"check_in_today":true,"is_checked_in":false,"reward":1}}"#,
        r#"{"success":true,"check_in_today":true,"data":{"checkin_status":"not_checked","reward":1}}"#,
        r#"{"success":true,"data":{"id":8,"check_in_today":true,"reward":1}}"#,
        r#"{"success":true,"data":{"check_in_today":false,"reward":1}}"#,
        r#"{"success":true,"data":{"error":"unauthorized","reward":1}}"#,
    ] {
        assert_unknown_after_restart(body).await;
    }
}

async fn assert_unknown_after_restart(body: &str) {
    let site = Site::new().await;
    let (result, requests) = site.execute(&site.client(), READY, body).await;
    assert_eq!(
        result.error_code.as_deref(),
        Some("result_unknown"),
        "{body}"
    );
    assert_eq!(requests, ["GET", "POST", "GET"]);
    assert_eq!(result.reward, None);
    let restarted = site.client();
    let (result, requests) = site.execute(&restarted, READY, SIGNED).await;
    assert_eq!(requests, ["GET"]);
    assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
    let records = restarted.get_all_records(None).unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].reward, None);
    assert_eq!(restarted.get_today_stats().unwrap().pending_confirmation, 1);
}

#[tokio::test]
async fn ambiguous_codes_cannot_release_the_submission_gate() {
    for body in [
        r#"{"code":null}"#,
        r#"{"code":504}"#,
        r#"{"code":"504","success":false}"#,
        r#"{"ret":null}"#,
        r#"{"ret":-1}"#,
        r#"{"success":true,"data":{"code":504,"reward":1}}"#,
        r#"{"error":"Gateway timeout"}"#,
        r#"{"code":200,"data":{"success":false,"reward":1}}"#,
    ] {
        assert_unknown_after_restart(body).await;
    }
}

#[tokio::test]
async fn explicit_duplicate_ignores_reward_and_never_overrides_contradictory_receipts() {
    for body in [
        r#"{"success":true,"message":"今日已签到过了","data":{"reward":5}}"#,
        r#"{"success":true,"message":"您今天已经签到过了！","data":{"reward":5}}"#,
        r#"{"success":true,"message":"今日已签到","data":{"reward":4}}"#,
        r#"{"ret":1,"message":"already checked in today","data":{"check_in_today":true,"reward":1}}"#,
        r#"{"success":false,"message":"请勿重复签到","data":null}"#,
    ] {
        let site = Site::new().await;
        let (result, requests) = site.execute(&site.client(), READY, body).await;
        assert_eq!(requests, ["GET", "POST"]);
        assert_eq!(result.status, CheckinStatus::AlreadyCheckedIn, "{body}");
        assert_eq!(result.reward, None);
    }
    assert_unknown_after_restart(
        r#"{"success":true,"message":"今日已签到","check_in_today":false}"#,
    )
    .await;
}

#[tokio::test]
async fn negative_text_never_means_already_signed() {
    let site = Site::new().await;
    let client = site.client();
    for message in [
        "今日尚未签到过了",
        "今日还没有签到过",
        "今日尚未签到过",
        "今日没有签到过",
        "尚未重复签到",
        "You have not already checked in",
    ] {
        let denial = format!("400 Bad Request\n{{\"success\":false,\"message\":\"{message}\"}}");
        let (result, requests) = site.execute(&client, READY, &denial).await;
        assert_eq!(requests, ["GET", "POST"]);
        assert_eq!(result.status, CheckinStatus::Failed, "{message}");
    }
    assert_eq!(client.get_today_stats().unwrap().checked_in, 0);
}

#[tokio::test]
async fn conflicting_status_and_denials_cannot_confirm_or_authorize_submission() {
    let site = Site::new().await;
    let client = site.client();
    for invalid in [
        r#"{"success":true,"data":{"check_in_today":true,"is_checked_in":false}}"#,
        r#"{"data":{"check_in_today":false,"checkin_status":"checked"}}"#,
        r#"{"ret":0,"message":"denied"}"#,
        r#"{"code":1,"success":true,"data":{"check_in_today":true}}"#,
    ] {
        let (result, requests) = site.execute(&client, invalid, SIGNED).await;
        assert_eq!(requests, ["GET"], "{invalid}");
        assert_eq!(result.status, CheckinStatus::Failed, "{invalid}");
        assert!(!result.retryable());
    }
    for invalid in [
        "401 Unauthorized\n{\"message\":\"token already expired\"}",
        "403 Forbidden\n{\"message\":\"already checked in today\"}",
    ] {
        let (result, requests) = site.execute(&client, READY, invalid).await;
        assert_eq!(requests, ["GET", "POST"]);
        assert_eq!(result.error_code.as_deref(), Some("cookie_expired"));
    }
    assert_eq!(client.get_today_stats().unwrap().checked_in, 0);
}

#[tokio::test]
async fn zero_and_numeric_rewards_survive_without_leaking_display_names() {
    for amount in ["0", "2.25"] {
        let site = Site::new().await;
        site.connection()
            .execute("UPDATE checkin_accounts SET name='session=hidden-name'", [])
            .unwrap();
        let response = format!(r#"{{"success":true,"data":{{"reward":{amount}}}}}"#);
        let client = site.client();
        let (result, requests) = site.execute(&client, READY, &response).await;
        assert_eq!(requests, ["GET", "POST"]);
        assert_eq!(result.reward.as_deref(), Some(amount));
        assert_eq!(
            client.get_all_records(None).unwrap().records[0]
                .reward
                .as_deref(),
            Some(amount)
        );
        assert!(
            !serde_json::to_string(&result)
                .unwrap()
                .contains("hidden-name")
        );
    }
}

#[tokio::test]
async fn reused_ids_preserve_old_history_without_inheriting_today_or_suppressing_checkin() {
    let site = Site::new().await;
    let now = chrono::Utc::now();
    let db = site.connection();
    let mut old = CheckinRecord::success(site.id.clone(), None, Some("7 USD".into()));
    old.checked_in_at = now - ChronoDuration::microseconds(2);
    checkin_repo::insert_record(&db, &old).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET created_at=?1",
        [(now - ChronoDuration::microseconds(1)).to_rfc3339()],
    )
    .unwrap();
    let client = site.client();
    assert_eq!(client.get_today_stats().unwrap().checked_in, 0);
    assert!(
        !crate::record_manager::account_day_statuses(&db, Local::now())
            .unwrap()
            .contains_key(&site.id)
    );
    let (result, requests) = site.execute(&client, READY, SIGNED).await;
    assert_eq!(requests, ["GET", "POST"]);
    assert_eq!(result.reward.as_deref(), Some("1 USD"));
    assert_eq!(client.get_all_records(None).unwrap().records.len(), 2);
    db.execute(
        "UPDATE checkin_providers SET created_at=?1",
        [chrono::Utc::now().to_rfc3339()],
    )
    .unwrap();
    assert_eq!(client.get_today_stats().unwrap().checked_in, 0);
}

#[tokio::test]
async fn unbound_legacy_attempts_cannot_be_reconciled_as_the_current_user() {
    for code in ["unknown", "unconfirmed"] {
        let site = Site::new().await;
        let db = site.connection();
        let old = CheckinRecord::failed(site.id.clone(), String::new(), Some(code.into()));
        checkin_repo::insert_record(&db, &old).unwrap();
        let client = site.client();
        assert_eq!(client.get_today_stats().unwrap().pending_confirmation, 1);
        let (_, requests) = site.execute(&client, READY, SIGNED).await;
        assert!(requests.is_empty());
        let (result, requests) = site
            .execute(
                &client,
                r#"{"success":true,"data":{"id":7,"check_in_today":true}}"#,
                SIGNED,
            )
            .await;
        assert!(requests.is_empty());
        assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
    }
}

#[tokio::test]
async fn unknown_legacy_status_blocks_resubmission() {
    let site = Site::new().await;
    let db = site.connection();
    db.execute("INSERT INTO checkin_records(id,account_id,status,checked_in_at) VALUES ('old',?1,'pending',?2)",
        (&site.id,chrono::Utc::now().to_rfc3339())).unwrap();
    let client = site.client();
    let (result, requests) = site.execute(&client, READY, SIGNED).await;
    assert!(requests.is_empty(), "{requests:?}");
    assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
    assert_eq!(client.get_today_stats().unwrap().pending_confirmation, 1);
    assert_eq!(
        crate::record_manager::history_page(&db, &Default::default())
            .unwrap()
            .today
            .unknown,
        1
    );
}

#[tokio::test]
async fn restart_cannot_resolve_another_users_attempt() {
    for mutate_cookie in [false, true] {
        let site = Site::new().await;
        let (pending, _) = site.execute(&site.client(), READY, "{}").await;
        assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
        let db = site.connection();
        if mutate_cookie {
            let encrypted = CryptoManager::load_existing(site.root.path())
                .unwrap()
                .encrypt(r#"{"session":"another-account"}"#)
                .unwrap();
            db.execute(
                "UPDATE checkin_accounts SET cookies_json_encrypted=?1",
                [encrypted],
            )
            .unwrap();
        } else {
            db.execute("UPDATE checkin_accounts SET api_user='8'", [])
                .unwrap();
        }
        let client = site.client();
        let (result, requests) = site
            .execute(
                &client,
                r#"{"success":true,"data":{"is_checked_in":true}}"#,
                SIGNED,
            )
            .await;
        assert!(requests.is_empty(), "{requests:?}");
        assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
        assert_eq!(client.get_today_stats().unwrap().checked_in, 0);
        assert_eq!(
            client.get_all_records(None).unwrap().records[0]
                .error_code
                .as_deref(),
            Some("result_unknown")
        );
    }
}

#[tokio::test]
async fn completion_expires_at_local_midnight_or_an_explicit_site_reset() {
    use chrono::{TimeZone, Utc};
    let local_midnight = Local
        .with_ymd_and_hms(2026, 4, 9, 0, 0, 0)
        .unwrap()
        .with_timezone(&Utc);
    let site_reset = Utc.with_ymd_and_hms(2026, 4, 9, 15, 35, 0).unwrap();
    for (boundary, reset) in [
        (local_midnight, None),
        (site_reset, Some(site_reset.time())),
    ] {
        let site = Site::new().await;
        let client = |at| site.client().with_fixture_day(move || at, reset);
        let before = client(boundary - ChronoDuration::seconds(3));
        let (_, requests) = site.execute(&before, READY, SIGNED).await;
        assert_eq!(requests, ["GET", "POST"]);
        let same = client(boundary - ChronoDuration::seconds(1));
        assert_eq!(same.get_today_stats().unwrap().checked_in, 1);
        let (_, requests) = site.execute(&same, READY, SIGNED).await;
        assert!(requests.is_empty());
        let next = client(boundary);
        assert_eq!(next.get_today_stats().unwrap().checked_in, 0);
        let (_, requests) = site.execute(&next, READY, SIGNED).await;
        assert_eq!(requests, ["GET", "POST"]);
        let records = next.get_all_records(None).unwrap().records;
        assert_eq!(records[0].checked_in_at, boundary);
        assert_eq!(records.len(), 2);
        assert_eq!(next.get_today_stats().unwrap().checked_in, 1);
    }
}

#[tokio::test]
async fn interrupted_post_can_only_be_reconciled_by_reading_the_same_account() {
    let site = Site::new().await;
    {
        let first = site.client();
        let mut checkin = Box::pin(first.checkin(&site.id));
        for expected in ["GET", "POST"] {
            let (method, stream) = tokio::select! {
                request = site.receive() => request,
                result = &mut checkin => panic!("expected {expected} before {result:?}"),
            };
            assert_eq!(method, expected);
            if method == "GET" {
                reply(stream, READY).await;
            }
        }
        // 站点收到写请求后立即丢弃整个客户端，模拟提交后进程退出。
    }
    let restarted = site.client();
    let records = restarted.get_all_records(None).unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].error_code.as_deref(), Some("result_unknown"));
    for probe in [
        r#"{"success":true,"data":{"id":7,"check_in_today":true,"is_checked_in":false}}"#,
        r#"{"success":true,"id":8,"check_in_today":true,"data":{"quota":0}}"#,
        r#"{"success":true,"id":7,"check_in_today":true,"data":{"error":"denied"}}"#,
        r#"{"success":true,"data":{"id":7,"quota":1}}"#,
        r#"{"success":true,"data":{"id":8,"check_in_today":true}}"#,
        r#"{"success":true,"data":{"id":7,"checkin_status":"unchecked"}}"#,
        READY,
    ] {
        let (pending, requests) = site.execute(&restarted, probe, SIGNED).await;
        assert_eq!(requests, ["GET"]);
        assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
        assert_eq!(restarted.get_today_stats().unwrap().failed, 0);
    }
    let confirmed = r#"{"success":true,"data":{"id":7,"check_in_today":true}}"#;
    let (complete, requests) = site.execute(&restarted, confirmed, SIGNED).await;
    assert_eq!(requests, ["GET"]);
    assert_eq!(complete.status, CheckinStatus::AlreadyCheckedIn);
    let after = restarted.get_all_records(None).unwrap().records;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, records[0].id);
    assert_eq!(after[0].status, complete.status);
    assert_eq!(after[0].reward, None);
    assert_eq!(restarted.get_today_stats().unwrap().checked_in, 1);
}

#[tokio::test]
async fn second_client_never_submits_or_records_another_reward() {
    let site = Site::new().await;
    let first = site.client();
    let mut checkin = Box::pin(first.checkin(&site.id));
    for (expected, response) in [("GET", READY), ("POST", SIGNED)] {
        let (method, stream) = tokio::select! {
            request = site.receive() => request,
            result = &mut checkin => panic!("expected {expected} before {result:?}"),
        };
        assert_eq!(method, expected);
        let (duplicate, requests) = site.execute(&site.client(), READY, SIGNED).await;
        assert!(requests.is_empty(), "{requests:?}");
        assert_eq!(duplicate.skip_reason.as_deref(), Some("in_progress"));
        reply(stream, response).await;
    }
    let finished = checkin.await.unwrap();
    assert_eq!(finished.status, CheckinStatus::Success);
    let restarted = site.client();
    let (duplicate, requests) = site.execute(&restarted, READY, SIGNED).await;
    assert!(requests.is_empty());
    assert_eq!(duplicate.status, CheckinStatus::AlreadyCheckedIn);
    assert_eq!(duplicate.reward, None);
    let records = restarted.get_all_records(None).unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].reward.as_deref(), Some("1 USD"));
    assert_eq!(restarted.get_today_stats().unwrap().checked_in, 1);
}

async fn reply(mut stream: TcpStream, body: &str) {
    let (status, body) = body.rsplit_once('\n').unwrap_or(("200 OK", body));
    stream
        .write_all(
            format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn preflight_denials_stop_writes_and_only_unsubmitted_outages_allow_retry() {
    let site = Site::new().await;
    let client = site.client();
    for (probe, expected) in [
        (
            "401 Unauthorized\n{\"message\":\"session=synthetic-credential\"}",
            "cookie_expired",
        ),
        ("403 Forbidden\nJust a moment", "cf_blocked"),
        (
            "503 Unavailable\n{\"message\":\"Turnstile令牌为空\"}",
            "cf_blocked",
        ),
        (
            "503 Unavailable\n{\"message\":\"Turnstile check failed\"}",
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Turnstile令牌为空","data":{"id":7}}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Turnstile check failed","data":{"id":7}}"#,
            "cf_blocked",
        ),
        (
            "503 Unavailable\n{\"message\":\"Turnstile challenge passed. Permission denied.\"}",
            "api_error",
        ),
        (
            r#"{"success":true,"message":"Turnstile challenge passed. Permission denied.","data":{"id":7}}"#,
            "api_error",
        ),
        (
            r#"{"success":true,"message":"Turnstile 验证通过。权限不足。"}"#,
            "api_error",
        ),
        (
            r#"{"success":true,"message":"No Turnstile challenge required. Turnstile verification failed."}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"不需要人机验证。Turnstile 令牌为空！"}"#,
            "cf_blocked",
        ),
        (
            "503 Unavailable\n{\"message\":\"Turnstile token is empty\"}",
            "cf_blocked",
        ),
        (
            "503 Unavailable\n{\"message\":\"Turnstile 令牌为空\"}",
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Turnstile token is empty","data":{"id":7}}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Turnstile 令牌为空","data":{"id":7}}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Turnstile challenge passed; Turnstile token is empty"}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"不需要人机验证，但仍需要验证"}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"No verification required, Turnstile verification required"}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Turnstile challenge passed; permission denied"}"#,
            "api_error",
        ),
        (
            r#"{"success":true,"message":"Turnstile challenge passed but access denied"}"#,
            "api_error",
        ),
        (
            r#"{"success":true,"message":"Turnstile, please complete before submitting"}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Please complete the Turnstile verification."}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Turnstile verification has failed."}"#,
            "cf_blocked",
        ),
        (
            r#"{"success":true,"message":"Verification passed. TURNSTILE_VERIFICATION_REQUIRED."}"#,
            "cf_blocked",
        ),
        (
            r#"{"code":200,"message":"Turnstile verification required","data":{"id":7}}"#,
            "cf_blocked",
        ),
        (
            r#"{"code":200,"message":"权限不足","data":{"id":7,"check_in_today":true}}"#,
            "api_error",
        ),
        (
            r#"{"success":true,"data":{"id":7,"stats":{"msg":"ACCESS_TOKEN_SCOPE_DENIED"}}}"#,
            "api_error",
        ),
        (
            r#"{"status":"success","data":{"id":7,"msg":"请先完成人机验证"}}"#,
            "cf_blocked",
        ),
        (
            "503 Unavailable\n{\"data\":{\"error\":{\"code\":\"ACCESS_TOKEN_SCOPE_DENIED\"}}}",
            "api_error",
        ),
        (
            "201 Created\n{\"success\":true,\"data\":{\"id\":7,\"message\":\"permission denied\"}}",
            "api_error",
        ),
        (
            "400 Bad Request\n{\"code\":200,\"message\":\"Turnstile verification required\"}",
            "cf_blocked",
        ),
        (r#"{"success":false,"message":"denied"}"#, "api_error"),
        (r#"{"error":"unauthorized"}"#, "cookie_expired"),
        (
            r#"{"success":true,"data":{"id":8,"check_in_today":true}}"#,
            "cookie_expired",
        ),
        ("503 Unavailable\n{}", "temporary"),
        ("503 Unavailable\n{\"code\":403}", "cookie_expired"),
        (
            "503 Unavailable\n{\"success\":false,\"message\":\"Turnstile verification required\"}",
            "cf_blocked",
        ),
        (
            "429 Too Many Requests\n{\"code\":\"ACCESS_TOKEN_SCOPE_DENIED\"}",
            "api_error",
        ),
        (
            "503 Unavailable\n{\"code\":405,\"message\":\"权限不足\"}",
            "api_error",
        ),
        (
            "429 Too Many Requests\n{\"data\":{\"stats\":{\"code\":\"ACCESS_TOKEN_EXPIRED\"}}}",
            "cookie_expired",
        ),
        (
            "429 Too Many Requests\n{\"data\":{\"message\":\"permission denied\"}}",
            "api_error",
        ),
        ("429 Too Many Requests\n{}", "temporary"),
    ] {
        let (failed, requests) = site.execute(&client, probe, SIGNED).await;
        assert_eq!(requests, ["GET"], "{probe}");
        assert_eq!(failed.error_code.as_deref(), Some(expected), "{probe}");
        assert_eq!(failed.retryable(), expected == "temporary", "{probe}");
        assert!(!format!("{failed:?}").contains("synthetic-credential"));
        assert!(
            !format!("{:?}", client.get_all_records(None).unwrap())
                .contains("synthetic-credential")
        );
    }
    let ordinary = serde_json::json!({"success":true,"message":"Turnstile verification passed",
        "data":{"id":7,"msg":"No verification required","message":"已完成人机验证",
        "nickname":"权限不足","display_name":"Turnstile verification required"}})
    .to_string();
    let (retried, requests) = site.execute(&client, &ordinary, SIGNED).await;
    assert_eq!(requests, ["GET", "POST"]);
    assert_eq!(retried.status, CheckinStatus::Success);
}

#[tokio::test]
async fn timed_out_post_can_be_confirmed_read_only_but_late_receipts_cannot_replace_new_state() {
    for timeout in [false, true] {
        let site = Site::new().await;
        let client = CheckinService::with_db_and_client(
            site.root.path().to_path_buf(),
            DbAccess::Pool(database::create_pool(&site.root.path().join("site.db"), None).unwrap()),
            provider_client_builder()
                .no_proxy()
                .timeout(Duration::from_millis(600))
                .build()
                .unwrap(),
        );
        let mut checkin = Box::pin(client.checkin(&site.id));
        let mut unanswered = None;
        let mut requests = Vec::new();
        let result = loop {
            tokio::select! {
                (method, stream) = site.receive() => {
                    requests.push(method.clone());
                    match method.as_str() {
                        "GET" if unanswered.is_none() => reply(stream, READY).await,
                        "GET" => reply(stream, r#"{"success":true,"data":{"id":7,"check_in_today":true}}"#).await,
                        "POST" if timeout => unanswered = Some(stream),
                        "POST" => {
                            let db = site.connection();
                            db.execute("UPDATE checkin_accounts SET api_user='8'", []).unwrap();
                            checkin_repo::insert_record(&db, &CheckinRecord::success(site.id.clone(), None, Some("2 USD".into()))).unwrap();
                            reply(stream, SIGNED).await;
                        }
                        _ => unreachable!()
                    }
                }
                result = &mut checkin => break result.unwrap(),
            }
        };
        let rows = client.get_all_records(None).unwrap().records;
        if timeout {
            assert_eq!(requests, ["GET", "POST", "GET"]);
            assert_eq!(result.status, CheckinStatus::AlreadyCheckedIn);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].reward, None);
        } else {
            assert_eq!(requests, ["GET", "POST"]);
            assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
            assert_eq!(
                rows.iter()
                    .filter_map(|r| r.reward.as_deref())
                    .collect::<Vec<_>>(),
                ["2 USD"]
            );
        }
        assert_eq!(client.get_today_stats().unwrap().checked_in, 1);
    }
}

#[tokio::test]
async fn verifying_a_stale_selection_never_turns_into_a_submission() {
    let site = Site::new().await;
    let client = site.client();
    tokio::select! {
        _ = site.receive() => panic!("verification with no pending attempt must not contact the provider"),
        result = client.verify_pending(&site.id) => assert_eq!(result.unwrap().skip_reason.as_deref(), Some("not_pending")),
    }
}

#[tokio::test]
async fn unreadable_submission_stays_unknown_even_if_next_probe_says_not_checked() {
    for body in [
        "corrupt response",
        "{}",
        "503 Unavailable\n{\"success\":false}",
    ] {
        let site = Site::new().await;
        let (pending, requests) = site.execute(&site.client(), READY, body).await;
        assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
        assert_eq!(requests, ["GET", "POST", "GET"]);
        let (pending, requests) = site.execute(&site.client(), READY, SIGNED).await;
        assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
        assert_eq!(requests, ["GET"]);
    }
}

#[tokio::test]
async fn preflight_changes_prevent_post() {
    for change in [
        "UPDATE checkin_accounts SET enabled=0",
        "UPDATE checkin_accounts SET api_user='8'",
        "UPDATE checkin_providers SET enabled=0",
        "UPDATE checkin_providers SET checkin_path='/other'",
        "CREATE TRIGGER denied BEFORE INSERT ON checkin_records BEGIN SELECT RAISE(ABORT, 'denied'); END",
        "CREATE TRIGGER ignored BEFORE INSERT ON checkin_records BEGIN SELECT RAISE(IGNORE); END",
        "CREATE TRIGGER removed AFTER INSERT ON checkin_records BEGIN DELETE FROM checkin_records; END",
        "CREATE TRIGGER changed AFTER INSERT ON checkin_records BEGIN UPDATE checkin_records SET error_code=NULL; END",
        "remove-key",
    ] {
        let site = Site::new().await;
        let client = site.client();
        let mut checkin = Box::pin(client.checkin(&site.id));
        let (method, stream) = tokio::select! {
            request = site.receive() => request,
            result = &mut checkin => panic!("expected preflight before {result:?}"),
        };
        assert_eq!(method, "GET");
        if change == "remove-key" {
            std::fs::rename(
                site.root.path().join("crypto.key"),
                site.root.path().join("unavailable"),
            )
            .unwrap();
        } else {
            site.connection().execute(change, []).unwrap();
        }
        reply(
            stream,
            r#"{"success":true,"data":{"id":7,"check_in_today":false}}"#,
        )
        .await;
        let mut posts = 0;
        let result = loop {
            tokio::select! {
                (method, stream) = site.receive() => {
                    posts += usize::from(method == "POST");
                    reply(stream, r#"{"success":true,"data":{"reward":"1 USD"}}"#).await;
                }
                result = &mut checkin => break result,
            }
        };
        assert_eq!(posts, 0, "{change}");
        assert!(result.is_err() || result.unwrap().status == CheckinStatus::Skipped);
    }
}

#[tokio::test]
async fn missing_key_after_post_blocks_automatic_probe() {
    let site = Site::new().await;
    let client = site.client();
    let mut task = Box::pin(client.checkin(&site.id));
    let mut seen = Vec::new();
    let result = loop {
        tokio::select! {
            (method, stream) = site.receive() => {
                if method == "POST" {
                    std::fs::rename(site.root.path().join("crypto.key"),site.root.path().join("unavailable")).unwrap();
                    reply(stream,"{}").await;
                } else {
                    reply(stream,READY).await;
                }
                seen.push(method);
            }
            result = &mut task => break result.unwrap(),
        }
    };
    assert_eq!(seen, ["GET", "POST"]);
    assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
}

#[tokio::test]
async fn a_later_skip_cannot_hide_an_unresolved_post_or_be_overwritten_by_its_receipt() {
    let site = Site::new().await;
    let client = site.client();
    let db = site.connection();
    let mut task = Box::pin(client.checkin(&site.id));
    let result = loop {
        tokio::select! {
            (method, stream) = site.receive() => {
                if method == "POST" {
                    let skip = CheckinRecord::skipped(site.id.clone(), None, "provider_disabled".into());
                    checkin_repo::insert_record(&db, &skip).unwrap();
                    reply(stream,SIGNED).await;
                } else {
                    reply(stream,READY).await;
                }
            }
            result = &mut task => break result.unwrap(),
        }
    };
    assert_eq!(result.error_code.as_deref(), Some("result_unknown"));
    let today = crate::record_manager::history_page(&db, &Default::default())
        .unwrap()
        .today;
    assert_eq!((today.unknown, today.skipped, today.checked), (1, 0, 0));
    assert_eq!(client.get_today_stats().unwrap().pending_confirmation, 1);
    let (_, requests) = site.execute(&client, READY, SIGNED).await;
    assert!(!requests.iter().any(|m| m == "POST"));
    let (pending, requests) = site
        .execute(
            &site.client(),
            r#"{"success":true,"data":{"id":7,"check_in_today":true}}"#,
            SIGNED,
        )
        .await;
    assert_eq!(requests, ["GET"]);
    assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
    assert_eq!(client.get_today_stats().unwrap().pending_confirmation, 1);
}

#[tokio::test]
async fn failure_followed_by_skip_counts_only_the_latest_outcome() {
    let site = Site::new().await;
    let db = site.connection();
    let mut failure = CheckinRecord::failed(site.id.clone(), "failed".into(), None);
    let skipped = CheckinRecord::skipped(site.id.clone(), None, "account_disabled".into());
    failure.checked_in_at = skipped.checked_in_at - ChronoDuration::microseconds(1);
    checkin_repo::insert_record(&db, &failure).unwrap();
    checkin_repo::insert_record(&db, &skipped).unwrap();
    let today = crate::record_manager::history_page(&db, &Default::default())
        .unwrap()
        .today;
    assert_eq!((today.skipped, today.failed), (1, 0));
    assert_eq!(site.client().get_today_stats().unwrap().failed, 0);
    assert_eq!(
        checkin_repo::get_today_status_counts(&db, std::slice::from_ref(&site.id)).unwrap(),
        (0, 0)
    );
    db.execute("UPDATE checkin_providers SET enabled=0", [])
        .unwrap();
    assert_eq!(
        crate::record_manager::history_page(&db, &Default::default())
            .unwrap()
            .today
            .enabled,
        0
    );
}

#[tokio::test]
async fn writer_wait_rechecks_the_day_and_the_device_key_before_post() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    // 用单连接池的 busy 回调精确捕获 BEGIN IMMEDIATE 的等待点，避免用休眠猜测。
    thread_local! {
        static RELEASE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    }
    for revoke_key in [true, false] {
        let site = Site::new().await;
        let pool = database::create_pool(
            &site.root.path().join("site.db"),
            Some(database::PoolConfig {
                max_size: 1,
                min_idle: Some(1),
                ..Default::default()
            }),
        )
        .unwrap();
        pool.get()
            .unwrap()
            .busy_handler(Some(|_| {
                RELEASE.with(|slot| {
                    let Some(release) = slot.take() else {
                        return false;
                    };
                    release();
                    true
                })
            }))
            .unwrap();
        let changed = Arc::new(AtomicBool::new(false));
        let clock = changed.clone();
        let now = chrono::Utc::now();
        let client = CheckinService::with_loopback_fixture(
            site.root.path().to_path_buf(),
            DbAccess::Pool(pool),
            site.provider.clone(),
        )
        .unwrap()
        .with_fixture_day(
            move || {
                if !revoke_key && clock.load(Ordering::SeqCst) {
                    now + ChronoDuration::days(1)
                } else {
                    now
                }
            },
            None,
        );
        let mut task = Box::pin(client.checkin(&site.id));
        let (method, stream) = tokio::select! {
            request = site.receive() => request,
            result = &mut task => panic!("expected preflight before {result:?}"),
        };
        assert_eq!(method, "GET");
        let writer = site.connection();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let root = site.root.path().to_path_buf();
        let signal = changed.clone();
        RELEASE.with(|slot| {
            slot.set(Some(Box::new(move || {
                if revoke_key {
                    std::fs::rename(root.join("crypto.key"), root.join("unavailable")).unwrap();
                }
                signal.store(true, Ordering::SeqCst);
                writer.execute_batch("COMMIT").unwrap();
            })))
        });
        reply(stream, READY).await;
        tokio::select! {
            _ = site.receive() => panic!("unexpected POST with revoke_key={revoke_key}"),
            result = &mut task => assert!(result.is_err() || result.unwrap().status==CheckinStatus::Skipped),
        }
        assert!(changed.load(Ordering::SeqCst));
        assert!(client.get_all_records(None).unwrap().records.is_empty());
    }
}

#[tokio::test]
async fn validate_cached_waf_access_rejects_personal_token_accounts() {
    let site = Site::new().await;
    let (client, account_id) = token_client(&site);
    let now = chrono::Utc::now();
    checkin_repo::upsert_waf_cookies(
        &site.connection(),
        &CheckinService::cf_cache_key(&site.provider.id),
        r#"{"cf_clearance":"cached"}"#,
        now,
        now + ChronoDuration::hours(1),
    )
    .unwrap();

    let result = tokio::select! {
        _ = site.listener.accept() => panic!("token account must not contact provider"),
        result = client.validate_cached_waf_access(&account_id) => result,
    };
    assert!(
        matches!(result, Err(CheckinServiceError::Provider(_))),
        "expected Provider error for personal token account, got {result:?}"
    );
    assert!(
        !matches!(result, Err(CheckinServiceError::Crypto(_))),
        "must not surface misleading Crypto error"
    );
}

async fn reply_with_headers(
    mut stream: TcpStream,
    status: &str,
    headers: &[(&str, &str)],
    body: &str,
) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    head.push_str(body);
    stream.write_all(head.as_bytes()).await.unwrap();
}

#[tokio::test]
async fn refresh_session_rotates_caches_jwt_omits_user_header_and_retries_read_on_401() {
    let site = Site::new().await;
    let encrypted = CryptoManager::load_existing(site.root.path())
        .unwrap()
        .encrypt(r#"{"new_api_refresh":"refresh-v1"}"#)
        .unwrap();
    site.connection()
        .execute(
            "UPDATE checkin_accounts SET cookies_json_encrypted=?1 WHERE id=?2",
            [&encrypted, &site.id],
        )
        .unwrap();
    let account = AccountManager::with_db(site.root.path(), site.client().db)
        .get(&site.id)
        .unwrap();
    assert!(!CheckinService::is_session_renewed(
        site.root.path(),
        &account
    ));
    let client = site
        .client()
        .with_account_identity(AccountIdentity::capture(&account, Some(&site.provider)))
        .with_fixture_day(
            || "2099-12-17T10:00:00Z".parse().unwrap(),
            Some(chrono::NaiveTime::MIN),
        );
    let jwt_1 = "aGVhZA.Ym9keTE.c2lnMQ";
    let jwt_2 = "aGVhZA.Ym9keTI.c2lnMg";
    let refresh_body = |jwt: &str| {
        let expires = (chrono::Utc::now() + ChronoDuration::minutes(15)).timestamp();
        format!(
            r#"{{"success":true,"data":{{"access_token":"{jwt}","access_expires_at":{expires},"user":{{"id":7}}}}}}"#
        )
    };
    let refresh_resp = refresh_body(jwt_1);
    let server = async {
        // 1. 刷新换 JWT：先消费请求体避免 Windows 关闭 socket 时发 RST，再核验请求头并回包。
        let (h, mut s) = site.headers().await;
        let lower = h.to_ascii_lowercase();
        assert!(h.starts_with("POST /api/user/auth/refresh "));
        assert!(lower.contains("new_api_refresh=refresh-v1"));
        assert!(lower.contains(&format!("\r\norigin: {}\r\n", site.provider.base_url)));
        if let Some(len) = lower.lines().find_map(|line| {
            line.strip_prefix("content-length: ")
                .and_then(|v| v.trim().parse::<usize>().ok())
        }) {
            let mut body = vec![0u8; len];
            s.read_exact(&mut body).await.unwrap();
        }
        reply_with_headers(
            s,
            "200 OK",
            &[(
                "Set-Cookie",
                "new_api_refresh=refresh-v2; Path=/api/user/auth; HttpOnly; SameSite=Strict",
            )],
            &refresh_resp,
        )
        .await;
        // 2-4. 后续 Bearer 请求省略 New-Api-User，走 GET self -> GET checkin -> POST checkin。
        for (expected, body) in [
            (
                "GET /api/user/self ",
                r#"{"success":true,"data":{"id":7,"quota":100,"used_quota":20}}"#,
            ),
            (
                "GET /api/user/checkin ",
                r#"{"success":true,"data":{"enabled":true,"stats":{"checked_in_today":false}}}"#,
            ),
            (
                "POST /api/user/checkin ",
                r#"{"success":true,"data":{"checkin_date":"2099-12-17","quota_awarded":50}}"#,
            ),
        ] {
            let (h, s) = site.headers().await;
            let lower = h.to_ascii_lowercase();
            assert!(h.starts_with(expected), "expected {expected}, got {h}");
            assert!(lower.contains(&format!(
                "\r\nauthorization: bearer {}\r\n",
                jwt_1.to_ascii_lowercase()
            )));
            assert!(!lower.contains("\r\nnew-api-user:"));
            reply(s, body).await;
        }
    };
    let checkin_result = {
        let mut call = Box::pin(client.checkin(&site.id));
        let mut server = Box::pin(server);
        let mut server_done = false;
        loop {
            tokio::select! {
                res = &mut call => break res,
                () = &mut server, if !server_done => server_done = true,
            }
        }
    };
    let checkin_result = checkin_result.expect("checkin failed");
    assert_eq!(
        checkin_result.status,
        CheckinStatus::Success,
        "{checkin_result:?}"
    );
    assert!(CheckinService::is_session_renewed(
        site.root.path(),
        &account
    ));

    // 紧接余额查询应直接命中内存 JWT 缓存，不再调 /api/user/auth/refresh。
    let bal_result = {
        let mut call = Box::pin(client.query_balance(&site.id));
        let mut server = Box::pin(async {
            let (h, s) = site.headers().await;
            assert!(h.starts_with("GET /api/user/self "));
            assert!(
                h.to_ascii_lowercase()
                    .contains(&format!("bearer {}", jwt_1.to_ascii_lowercase()))
            );
            reply(
                s,
                r#"{"success":true,"data":{"id":7,"quota":150,"used_quota":20}}"#,
            )
            .await;
        });
        let mut server_done = false;
        loop {
            tokio::select! {
                res = &mut call => break res,
                () = &mut server, if !server_done => server_done = true,
            }
        }
    };
    bal_result.expect("balance failed");

    // 缓存 JWT 遇 401 时驱逐并自动用轮换后的 refresh-v2 刷新重试一次。
    let refresh_resp_2 = refresh_body(jwt_2);
    let retry_result = {
        let mut call = Box::pin(client.test_connection(&site.id));
        let mut server = Box::pin(async {
            let (h, s) = site.headers().await;
            assert!(h.starts_with("GET /api/user/self "));
            assert!(
                h.to_ascii_lowercase()
                    .contains(&format!("bearer {}", jwt_1.to_ascii_lowercase()))
            );
            reply(
                s,
                "401 Unauthorized\n{\"success\":false,\"code\":\"AUTH_UNAUTHORIZED\",\"message\":\"expired\"}",
            )
            .await;
            let (h, mut s) = site.headers().await;
            assert!(h.starts_with("POST /api/user/auth/refresh "));
            let lower = h.to_ascii_lowercase();
            assert!(lower.contains("new_api_refresh=refresh-v2"));
            if let Some(len) = lower.lines().find_map(|line| {
                line.strip_prefix("content-length: ")
                    .and_then(|v| v.trim().parse::<usize>().ok())
            }) {
                let mut body = vec![0u8; len];
                s.read_exact(&mut body).await.unwrap();
            }
            reply_with_headers(s, "200 OK", &[], &refresh_resp_2).await;
            let (h, s) = site.headers().await;
            assert!(h.starts_with("GET /api/user/self "));
            assert!(
                h.to_ascii_lowercase()
                    .contains(&format!("bearer {}", jwt_2.to_ascii_lowercase()))
            );
            reply(
                s,
                r#"{"success":true,"data":{"id":7,"quota":150,"used_quota":20}}"#,
            )
            .await;
        });
        let mut server_done = false;
        loop {
            tokio::select! {
                res = &mut call => break res,
                () = &mut server, if !server_done => server_done = true,
            }
        }
    };
    assert!(retry_result.expect("retry failed"));
}

#[tokio::test]
async fn esa_waf_headers_and_new_api_v1_error_codes_are_classified() {
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    // 200 text/html + Server: ESA + X-Tengine-Error 应识别为 WAF（映射到 waf_blocked）。
    let (waf_res, ()) = tokio::join!(client.query_balance(&id), async {
        let (_, s) = site.headers().await;
        reply_with_headers(
            s,
            "200 OK",
            &[
                ("Content-Type", "text/html; charset=utf-8"),
                ("Server", "ESA"),
                ("X-Tengine-Error", "denied by http_custom"),
            ],
            "<html><body>blocked</body></html>",
        )
        .await;
    });
    assert_eq!(waf_res.unwrap_err().error_code(), "waf_blocked");

    // AUTH_ORIGIN_FORBIDDEN 与签到功能未启用应归类为 api_error，而非凭据过期或待确认。
    for body in [
        "403 Forbidden\n{\"success\":false,\"code\":\"AUTH_ORIGIN_FORBIDDEN\",\"message\":\"origin forbidden\"}",
        r#"{"success":false,"message":"Check-in feature is not enabled"}"#,
        r#"{"success":false,"message":"签到功能未启用"}"#,
    ] {
        let result = site
            .exchange(client.checkin(&id), &[ME, WALLET, (SUBMIT, body)])
            .await
            .unwrap();
        assert_eq!(result.status, CheckinStatus::Failed);
        assert_eq!(result.error_code.as_deref(), Some("api_error"), "{body}");
    }

    // Cookie 路径遇到 ESA 响应头同样归类为 waf_blocked。
    let cookie_client = site.client();
    let (cookie_waf, ()) = tokio::join!(cookie_client.query_balance(&site.id), async {
        let (_, s) = site.headers().await;
        reply_with_headers(
            s,
            "200 OK",
            &[("Content-Type", "text/html"), ("Server", "ESA")],
            "<html>challenge</html>",
        )
        .await;
    });
    assert_eq!(cookie_waf.unwrap_err().error_code(), "waf_blocked");

    // points_awarded 在缺少 quota_awarded 时也可作为奖励确认。
    let points_receipt =
        r#"{"success":true,"data":{"checkin_date":"2099-12-17","points_awarded":30}}"#;
    let points_res = site
        .exchange(client.checkin(&id), &[ME, WALLET, (SUBMIT, points_receipt)])
        .await
        .unwrap();
    assert_eq!(points_res.status, CheckinStatus::Success);
    assert_eq!(points_res.reward.as_deref(), Some("+30 积分"));
}

#[tokio::test]
async fn pat_session_attaches_cached_waf_cookies_only() {
    let site = Site::new().await;
    let (client, id) = token_client(&site);
    let now = chrono::Utc::now();
    checkin_repo::upsert_waf_cookies(
        &site.connection(),
        &site.provider.id,
        r#"{"acw_tc":"waf-1","session":"must-not-leak"}"#,
        now,
        now + ChronoDuration::hours(1),
    )
    .unwrap();
    checkin_repo::upsert_waf_cookies(
        &site.connection(),
        &CheckinService::cf_cache_key(&site.provider.id),
        r#"{"cf_clearance":"cf-ok"}"#,
        now,
        now + ChronoDuration::hours(1),
    )
    .unwrap();
    let (res, ()) = tokio::join!(client.query_balance(&id), async {
        let (h, s) = site.headers().await;
        let lower = h.to_ascii_lowercase();
        assert!(lower.contains("authorization: bearer nap_"));
        assert!(lower.contains("cf_clearance=cf-ok"));
        assert!(!lower.contains("must-not-leak"));
        reply(
            s,
            r#"{"success":true,"data":{"id":7,"quota":100,"used_quota":10}}"#,
        )
        .await;
    });
    assert!(res.is_ok());
}

#[tokio::test]
async fn probe_site_status_and_dialect_cache_hints_per_origin() {
    let site = Site::new().await;
    let client = site.client();
    let (rate, ()) = tokio::join!(client.probe_site_status(&site.provider), async {
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/status "));
        reply(s, r#"{"success":true,"data":{"quota_per_unit":1000000}}"#).await;
    });
    assert_eq!(rate.unwrap(), Some(1_000_000.0));
    assert_eq!(
        cached_quota_per_unit(&site.provider.base_url),
        Some(1_000_000.0)
    );
    let (bal, ()) = tokio::join!(client.query_balance(&site.id), async {
        let (_, s) = site.headers().await;
        reply(
            s,
            r#"{"success":true,"data":{"id":7,"quota":2000000,"used_quota":500000}}"#,
        )
        .await;
    });
    let bal = bal.unwrap();
    assert!((bal.remaining_quota - 2.0).abs() < 1e-6);
    assert!((bal.used_quota - 0.5).abs() < 1e-6);

    let creds = credentials_for(
        site.root.path(),
        &AccountManager::with_db(site.root.path(), client.db.clone())
            .get(&site.id)
            .unwrap(),
    )
    .unwrap();
    let (dialect, ()) = tokio::join!(client.probe_site_dialect(&site.provider, &creds), async {
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/user/checkin "));
        reply(
            s,
            r#"{"success":true,"data":{"enabled":true,"stats":{"checked_in_today":false}}}"#,
        )
        .await;
    });
    assert_eq!(dialect.unwrap(), SiteDialect::NewApiV1);

    let legacy_site = Site::new().await;
    let legacy_client = legacy_site.client();
    let legacy_creds = credentials_for(
        legacy_site.root.path(),
        &AccountManager::with_db(legacy_site.root.path(), legacy_client.db.clone())
            .get(&legacy_site.id)
            .unwrap(),
    )
    .unwrap();
    let (legacy_dialect, ()) = tokio::join!(
        legacy_client.probe_site_dialect(&legacy_site.provider, &legacy_creds),
        async {
            let (_, s) = legacy_site.headers().await;
            reply(s, "404 Not Found\n{\"message\":\"Invalid URL\"}").await;
        }
    );
    assert_eq!(legacy_dialect.unwrap(), SiteDialect::NewApiLegacy);
}

#[tokio::test]
async fn batch_checkin_serializes_accounts_on_the_same_site() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let site = Site::new().await;
    let second_encrypted = CryptoManager::load_existing(site.root.path())
        .unwrap()
        .encrypt(r#"{"session":"second-credential"}"#)
        .unwrap();
    let mut second = crate::CheckinAccount::new(
        site.provider.id.clone(),
        "B".into(),
        second_encrypted,
        "8".into(),
    );
    second.id = "account-b".into();
    second.created_at = chrono::DateTime::UNIX_EPOCH;
    checkin_repo::insert_account(&site.connection(), &second).unwrap();

    let in_flight = std::sync::Arc::new(AtomicUsize::new(0));
    let peak = std::sync::Arc::new(AtomicUsize::new(0));
    let client = site.client();
    let ids = vec![site.id.clone(), second.id.clone()];
    let in_flight_srv = in_flight.clone();
    let peak_srv = peak.clone();
    let (results, ()) = tokio::join!(client.batch_checkin(&ids), async {
        // 每个账户依次发 GET /api/user/self -> POST /api/user/checkin。
        for _ in 0..2 {
            let (h, s) = site.headers().await;
            assert!(h.starts_with("GET /api/user/self "));
            let now = in_flight_srv.fetch_add(1, Ordering::SeqCst) + 1;
            peak_srv.fetch_max(now, Ordering::SeqCst);
            let uid = if h.contains("new-api-user: 8") { 8 } else { 7 };
            tokio::time::sleep(Duration::from_millis(30)).await;
            reply(
                s,
                &format!(r#"{{"success":true,"data":{{"id":{uid},"checked_in_today":false}}}}"#),
            )
            .await;
            let (h, s) = site.headers().await;
            assert!(h.starts_with("POST /api/user/checkin "));
            reply(s, r#"{"success":true,"data":{"reward":"1 USD"}}"#).await;
            in_flight_srv.fetch_sub(1, Ordering::SeqCst);
        }
    });
    assert_eq!(results.len(), 2);
    assert_eq!(peak.load(Ordering::SeqCst), 1);
}

async fn veloera_site() -> Site {
    let mut site = Site::new().await;
    site.provider.checkin_path = "/api/user/check_in".into();
    site.provider.auth_header = "Veloera-User".into();
    let conn = site.connection();
    checkin_repo::update_provider(&conn, &site.provider).unwrap();
    site.provider = checkin_repo::get_provider_by_id(&conn, &site.provider.id)
        .unwrap()
        .unwrap();
    site
}

#[tokio::test]
async fn veloera_uses_veloera_user_header_checks_status_and_extracts_quota_reward() {
    let site = veloera_site().await;
    let client = site.client();
    let (res, ()) = tokio::join!(client.checkin(&site.id), async {
        // 1. /api/status -> check_in_enabled=true & quota_per_unit=500000
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/status "), "{h}");
        assert!(!h.to_ascii_lowercase().contains("cookie:"), "{h}");
        reply(
            s,
            r#"{"success":true,"data":{"check_in_enabled":true,"quota_per_unit":500000}}"#,
        )
        .await;
        // 2. /api/user/self -> Veloera-User: 7
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/user/self "), "{h}");
        let lower = h.to_ascii_lowercase();
        assert!(lower.contains("\r\nveloera-user: 7\r\n"), "{h}");
        reply(s, r#"{"success":true,"data":{"id":7,"quota":1000000}}"#).await;
        // 3. /api/user/check_in_status -> can_check_in=true
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/user/check_in_status "), "{h}");
        let lower = h.to_ascii_lowercase();
        assert!(lower.contains("\r\nveloera-user: 7\r\n"), "{h}");
        reply(s, r#"{"success":true,"data":{"can_check_in":true}}"#).await;
        // 4. POST /api/user/check_in -> data.quota=250000 -> +$0.50
        let (h, s) = site.headers().await;
        assert!(h.starts_with("POST /api/user/check_in "), "{h}");
        let lower = h.to_ascii_lowercase();
        assert!(lower.contains("\r\nveloera-user: 7\r\n"), "{h}");
        reply(
            s,
            r#"{"success":true,"message":"签到成功","data":{"quota":250000}}"#,
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Success);
    assert_eq!(res.reward.as_deref(), Some("+$0.50"));
}

#[tokio::test]
async fn veloera_skips_when_status_disables_checkin_and_detects_already_checked_in() {
    let disabled_site = veloera_site().await;
    let client = disabled_site.client();
    let (res, ()) = tokio::join!(client.checkin(&disabled_site.id), async {
        let (h, s) = disabled_site.headers().await;
        assert!(h.starts_with("GET /api/status "), "{h}");
        reply(s, r#"{"success":true,"data":{"check_in_enabled":false}}"#).await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Skipped);
    assert_eq!(res.skip_reason.as_deref(), Some("provider_unsupported"));

    let signed_site = veloera_site().await;
    let client = signed_site.client();
    let (res, ()) = tokio::join!(client.checkin(&signed_site.id), async {
        let (h, s) = signed_site.headers().await;
        assert!(h.starts_with("GET /api/status "), "{h}");
        reply(s, r#"{"success":true,"data":{"check_in_enabled":true}}"#).await;
        let (h, s) = signed_site.headers().await;
        assert!(h.starts_with("GET /api/user/self "), "{h}");
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (h, s) = signed_site.headers().await;
        assert!(h.starts_with("GET /api/user/check_in_status "), "{h}");
        reply(s, r#"{"success":true,"data":{"can_check_in":false}}"#).await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::AlreadyCheckedIn);
}

#[tokio::test]
async fn veloera_reconciles_ambiguous_or_failed_post_via_check_in_status() {
    let site = veloera_site().await;
    let client = site.client();
    let (res, ()) = tokio::join!(client.checkin(&site.id), async {
        let (_, s) = site.headers().await;
        reply(s, r#"{"success":true,"data":{"check_in_enabled":true}}"#).await;
        let (_, s) = site.headers().await;
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (_, s) = site.headers().await;
        reply(s, r#"{"success":true,"data":{"can_check_in":true}}"#).await;
        let (h, s) = site.headers().await;
        assert!(h.starts_with("POST /api/user/check_in "), "{h}");
        reply(s, r#"{"success":false,"message":"error"}"#).await;
        // 回读对账
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/user/self "), "{h}");
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/user/check_in_status "), "{h}");
        reply(s, r#"{"success":true,"data":{"can_check_in":false}}"#).await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::AlreadyCheckedIn);
}

#[tokio::test]
async fn veloera_rejects_inconsistent_or_non_boolean_check_in_status() {
    let site = veloera_site().await;
    let client = site.client();
    let (res, ()) = tokio::join!(client.checkin(&site.id), async {
        let (_, s) = site.headers().await;
        reply(s, r#"{"success":true,"data":{"check_in_enabled":true}}"#).await;
        let (_, s) = site.headers().await;
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (_, s) = site.headers().await;
        reply(
            s,
            r#"{"success":true,"data":{"can_check_in":true,"check_in_today":true}}"#,
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Failed);
}

#[tokio::test]
async fn veloera_maps_non_2xx_and_success_false_status_errors() {
    for (http_status, body, expected_code) in [
        (
            "503 Service Unavailable",
            r#"{"message":"busy"}"#,
            "temporary",
        ),
        (
            "429 Too Many Requests",
            r#"{"message":"rate limited"}"#,
            "temporary",
        ),
        ("404 Not Found", r#"{"message":"missing"}"#, "api_error"),
        (
            "200 OK",
            r#"{"success":false,"message":"denied"}"#,
            "api_error",
        ),
    ] {
        let site = veloera_site().await;
        let client = site.client();
        let (res, ()) = tokio::join!(client.checkin(&site.id), async {
            let (_, s) = site.headers().await;
            reply(s, r#"{"success":true,"data":{"check_in_enabled":true}}"#).await;
            let (_, s) = site.headers().await;
            reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
            let (h, mut s) = site.headers().await;
            assert!(h.starts_with("GET /api/user/check_in_status "), "{h}");
            let raw = format!(
                "HTTP/1.1 {http_status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            s.write_all(raw.as_bytes()).await.unwrap();
        });
        let res = res.unwrap();
        assert_eq!(res.status, CheckinStatus::Failed, "{http_status} {body}");
        assert_eq!(
            res.error_code.as_deref(),
            Some(expected_code),
            "{http_status} {body}"
        );
    }
}

async fn probe_wong_dialect(site: &Site, client: &CheckinService) {
    let creds = credentials_for(
        site.root.path(),
        &AccountManager::with_db(site.root.path(), client.db.clone())
            .get(&site.id)
            .unwrap(),
    )
    .unwrap();
    let (dialect, ()) = tokio::join!(client.probe_site_dialect(&site.provider, &creds), async {
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/user/checkin "), "{h}");
        reply(
            s,
            r#"{"success":true,"data":{"checked_in":false,"enabled":true,"quota":0,"min_quota":100000,"max_quota":500000}}"#,
        )
        .await;
    });
    assert_eq!(dialect.unwrap(), SiteDialect::Wong);
}

async fn read_request_with_body(site: &Site) -> (String, String, TcpStream) {
    let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), site.listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut raw = Vec::new();
    while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
        raw.push(stream.read_u8().await.unwrap());
    }
    let headers = String::from_utf8(raw).unwrap();
    let content_len = headers
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        stream.read_exact(&mut body).await.unwrap();
    }
    (headers, String::from_utf8(body).unwrap(), stream)
}

#[tokio::test]
async fn wong_sends_empty_json_body_and_extracts_quota_reward() {
    let site = Site::new().await;
    let client = site.client();
    probe_wong_dialect(&site, &client).await;

    let (res, ()) = tokio::join!(client.checkin(&site.id), async {
        // 1. /api/user/self
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/user/self "), "{h}");
        reply(s, r#"{"success":true,"data":{"id":7,"quota":500000}}"#).await;
        // 2. GET /api/user/checkin -> checked_in=false, enabled=true
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/user/checkin "), "{h}");
        reply(
            s,
            r#"{"success":true,"data":{"checked_in":false,"enabled":true,"quota":0,"min_quota":100000,"max_quota":1000000,"checked_at":null}}"#,
        )
        .await;
        // 3. POST /api/user/checkin with body "{}"
        let (headers, body, stream) = read_request_with_body(&site).await;
        assert!(headers.starts_with("POST /api/user/checkin "), "{headers}");
        assert_eq!(body, "{}");
        reply(
            stream,
            r#"{"success":true,"message":"签到成功","data":{"checked_in":true,"enabled":true,"quota":750000,"min_quota":100000,"max_quota":1000000,"checked_at":"2026-12-19T03:00:00Z"}}"#,
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Success);
    assert_eq!(res.reward.as_deref(), Some("+$1.50"));
}

#[tokio::test]
async fn wong_skips_when_disabled_and_prevents_duplicate_checkin() {
    let disabled = Site::new().await;
    let client = disabled.client();
    probe_wong_dialect(&disabled, &client).await;
    let (res, ()) = tokio::join!(client.checkin(&disabled.id), async {
        let (_, s) = disabled.headers().await;
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (h, s) = disabled.headers().await;
        assert!(h.starts_with("GET /api/user/checkin "), "{h}");
        reply(
            s,
            r#"{"success":true,"data":{"checked_in":false,"enabled":false,"quota":0,"min_quota":0,"max_quota":0,"checked_at":null}}"#,
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Skipped);
    assert_eq!(res.skip_reason.as_deref(), Some("provider_unsupported"));

    let already = Site::new().await;
    let client = already.client();
    probe_wong_dialect(&already, &client).await;
    let (res, ()) = tokio::join!(client.checkin(&already.id), async {
        let (_, s) = already.headers().await;
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (h, s) = already.headers().await;
        assert!(h.starts_with("GET /api/user/checkin "), "{h}");
        reply(
            s,
            r#"{"success":true,"data":{"checked_in":true,"enabled":true,"quota":250000,"min_quota":100000,"max_quota":500000,"checked_at":"2026-12-19T01:00:00Z"}}"#,
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::AlreadyCheckedIn, "{res:?}");
    assert_eq!(res.reward, None);

    // POST 返回 success=false + checked_in=true 也必须识别为已签到且不误报奖励
    let dup_post = Site::new().await;
    let client = dup_post.client();
    probe_wong_dialect(&dup_post, &client).await;
    let (res, ()) = tokio::join!(client.checkin(&dup_post.id), async {
        let (_, s) = dup_post.headers().await;
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (_, s) = dup_post.headers().await;
        reply(
            s,
            r#"{"success":true,"data":{"checked_in":false,"enabled":true,"quota":0}}"#,
        )
        .await;
        let (h, body, s) = read_request_with_body(&dup_post).await;
        assert!(h.starts_with("POST /api/user/checkin "), "{h}");
        assert_eq!(body, "{}");
        reply(
            s,
            r#"{"success":false,"message":"今日已签到","data":{"checked_in":true,"quota":500000}}"#,
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::AlreadyCheckedIn, "{res:?}");
    assert_eq!(res.reward, None);
}

#[tokio::test]
async fn wong_handles_non_json_and_reconciles_ambiguous_post() {
    let bad_status = Site::new().await;
    let client = bad_status.client();
    probe_wong_dialect(&bad_status, &client).await;
    let (res, ()) = tokio::join!(client.checkin(&bad_status.id), async {
        let (_, s) = bad_status.headers().await;
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (_, s) = bad_status.headers().await;
        reply(s, "<html>bad gateway</html>").await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Failed);
    assert_eq!(res.error_code.as_deref(), Some("api_error"));

    let reconcile = Site::new().await;
    let client = reconcile.client();
    probe_wong_dialect(&reconcile, &client).await;
    let (res, ()) = tokio::join!(client.checkin(&reconcile.id), async {
        let (_, s) = reconcile.headers().await;
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (_, s) = reconcile.headers().await;
        reply(
            s,
            r#"{"success":true,"data":{"checked_in":false,"enabled":true}}"#,
        )
        .await;
        let (h, body, s) = read_request_with_body(&reconcile).await;
        assert!(h.starts_with("POST /api/user/checkin "), "{h}");
        assert_eq!(body, "{}");
        reply(s, "502 Bad Gateway\n<html>upstream error</html>").await;
        // 回读 /api/user/self + GET /api/user/checkin 确认已签
        let (_, s) = reconcile.headers().await;
        reply(s, r#"{"success":true,"data":{"id":7}}"#).await;
        let (h, s) = reconcile.headers().await;
        assert!(h.starts_with("GET /api/user/checkin "), "{h}");
        reply(
            s,
            r#"{"success":true,"data":{"checked_in":true,"enabled":true,"quota":500000}}"#,
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::AlreadyCheckedIn);
}

const SUB2API_TEST_JWT: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiI3In0.sub2api_test_sig";

async fn sub2api_site(checkin_path: &str) -> Site {
    sub2api_site_with_cookies(
        checkin_path,
        &format!(r#"{{"access_token":"{SUB2API_TEST_JWT}"}}"#),
        "",
    )
    .await
}

async fn sub2api_site_with_cookies(checkin_path: &str, cookies_json: &str, api_user: &str) -> Site {
    let mut site = Site::new().await;
    site.provider.checkin_path = checkin_path.into();
    site.provider.balance_path = "/api/v1/auth/me".into();
    site.provider.user_info_path = "/api/v1/auth/me".into();
    site.provider.auth_header = "Authorization".into();
    site.provider.auth_prefix = "Bearer".into();
    let conn = site.connection();
    checkin_repo::update_provider(&conn, &site.provider).unwrap();
    site.provider = checkin_repo::get_provider_by_id(&conn, &site.provider.id)
        .unwrap()
        .unwrap();
    let encrypted = CryptoManager::load_existing(site.root.path())
        .unwrap()
        .encrypt(cookies_json)
        .unwrap();
    conn.execute(
        "UPDATE checkin_accounts SET cookies_json_encrypted=?1, api_user=?2 WHERE id=?3",
        (&encrypted, api_user, &site.id),
    )
    .unwrap();
    site
}

fn assert_sub2api_auth_headers(headers: &str) {
    let lower = headers.to_ascii_lowercase();
    let expected_auth = format!(
        "\r\nauthorization: bearer {}\r\n",
        SUB2API_TEST_JWT.to_ascii_lowercase()
    );
    assert!(
        headers.contains(&format!(": Bearer {SUB2API_TEST_JWT}\r\n"))
            && lower.contains(&expected_auth),
        "missing Bearer JWT header:\n{headers}"
    );
    assert!(
        !lower.contains("\r\ncookie:"),
        "login cookie must never be sent to Sub2API:\n{headers}"
    );
    assert!(
        !lower.contains("\r\nnew-api-user:"),
        "New-Api-User must never be sent to Sub2API:\n{headers}"
    );
    assert!(
        !lower.contains("\r\nveloera-user:"),
        "Veloera-User must never be sent to Sub2API:\n{headers}"
    );
}

#[tokio::test]
async fn sub2api_pro_full_cycle_keeps_usd_balance_and_sends_only_bearer_jwt() {
    let site = sub2api_site("/api/v1/redeem/checkin").await;
    let client = site.client();

    let dialect = client
        .probe_site_dialect(
            &site.provider,
            &CookieCredentials::from_json(
                &format!(r#"{{"access_token":"{SUB2API_TEST_JWT}"}}"#),
                String::new(),
            )
            .unwrap(),
        )
        .await;
    assert_eq!(dialect.unwrap(), SiteDialect::Sub2Api);

    // 余额读取：12.345 USD 直接保留，严禁除以 500,000
    let (bal, ()) = tokio::join!(client.query_balance(&site.id), async {
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/v1/auth/me "), "{h}");
        assert_sub2api_auth_headers(&h);
        reply(
            s,
            r#"{"code":0,"data":{"id":7,"balance":12.345,"used_balance":2.5,"status":"active"}}"#,
        )
        .await;
    });
    let bal = bal.unwrap();
    assert!((bal.remaining_quota - 12.345).abs() < 1e-9);
    assert!((bal.used_quota - 2.5).abs() < 1e-9);
    assert!((bal.total_quota - 14.845).abs() < 1e-9);
    assert_eq!(bal.currency, "USD");

    // 每日签到闭环：auth/me -> redeem/checkin/status -> POST redeem/checkin
    let (res, ()) = tokio::join!(client.checkin(&site.id), async {
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/v1/auth/me "), "{h}");
        assert_sub2api_auth_headers(&h);
        reply(
            s,
            r#"{"code":0,"data":{"id":7,"balance":12.345,"status":"active"}}"#,
        )
        .await;
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/v1/redeem/checkin/status "), "{h}");
        assert_sub2api_auth_headers(&h);
        reply(
            s,
            r#"{"code":0,"data":{"enabled":true,"checked_in_today":false}}"#,
        )
        .await;
        let (h, body, s) = read_request_with_body(&site).await;
        assert!(h.starts_with("POST /api/v1/redeem/checkin "), "{h}");
        assert_sub2api_auth_headers(&h);
        assert_eq!(body, "{}");
        reply(
            s,
            r#"{"code":0,"message":"签到成功","data":{"checked_in":true,"reward_amount":0.5}}"#,
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Success);
    assert_eq!(res.reward.as_deref(), Some("+$0.50"));
    let saved = checkin_repo::get_records_by_account(&site.connection(), &site.id, 10).unwrap();
    assert_eq!(saved[0].balance_before, Some(12.345));

    // 连接测试与开户测试（支持 Authorization: Bearer <jwt> 封装）
    let (connected, ()) = tokio::join!(client.test_connection(&site.id), async {
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/v1/auth/me "), "{h}");
        assert_sub2api_auth_headers(&h);
        reply(
            s,
            r#"{"code":0,"data":{"id":7,"balance":12.845,"status":"active"}}"#,
        )
        .await;
    });
    assert!(connected.unwrap());

    let enrollment_secret = ccr_core::Secret::new(format!(
        r#"{{"Authorization":"Bearer {SUB2API_TEST_JWT}"}}"#
    ));
    let (enrolled, ()) = tokio::join!(client.test_enrollment(&enrollment_secret, "7"), async {
        let (h, s) = site.headers().await;
        assert!(h.starts_with("GET /api/v1/auth/me "), "{h}");
        assert_sub2api_auth_headers(&h);
        reply(
            s,
            r#"{"code":0,"data":{"id":7,"balance":12.845,"status":"active"}}"#,
        )
        .await;
    });
    assert_eq!(enrolled.unwrap(), Some(7));
}

#[tokio::test]
async fn sub2api_handles_409_already_done_403_disabled_and_role_forbidden() {
    // POST 409 DAILY_CHECKIN_ALREADY_DONE -> AlreadyCheckedIn
    let already_site = sub2api_site("/api/v1/redeem/checkin").await;
    let client = already_site.client();
    let (res, ()) = tokio::join!(client.checkin(&already_site.id), async {
        let (_, s) = already_site.headers().await;
        reply(s, r#"{"code":0,"data":{"id":7,"balance":1.0}}"#).await;
        let (_, s) = already_site.headers().await;
        reply(
            s,
            r#"{"code":0,"data":{"enabled":true,"checked_in_today":false}}"#,
        )
        .await;
        let (h, body, s) = read_request_with_body(&already_site).await;
        assert!(h.starts_with("POST /api/v1/redeem/checkin "), "{h}");
        assert_eq!(body, "{}");
        reply(
            s,
            "409 Conflict\n{\"code\":\"DAILY_CHECKIN_ALREADY_DONE\",\"message\":\"Already checked in today\"}",
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::AlreadyCheckedIn, "{res:?}");
    assert_eq!(res.reward, None);

    // GET status 403 DAILY_CHECKIN_DISABLED -> Skipped(provider_unsupported)
    let disabled_site = sub2api_site("/api/v1/redeem/checkin").await;
    let client = disabled_site.client();
    let (res, ()) = tokio::join!(client.checkin(&disabled_site.id), async {
        let (_, s) = disabled_site.headers().await;
        reply(s, r#"{"code":0,"data":{"id":7,"balance":1.0}}"#).await;
        let (_, s) = disabled_site.headers().await;
        reply(
            s,
            "403 Forbidden\n{\"code\":\"DAILY_CHECKIN_DISABLED\",\"message\":\"Check-in disabled\"}",
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Skipped);
    assert_eq!(res.skip_reason.as_deref(), Some("provider_unsupported"));

    // POST 403 DAILY_CHECKIN_ROLE_FORBIDDEN -> Failed(permission_denied)
    let role_site = sub2api_site("/api/v1/redeem/checkin").await;
    let client = role_site.client();
    let (res, ()) = tokio::join!(client.checkin(&role_site.id), async {
        let (_, s) = role_site.headers().await;
        reply(s, r#"{"code":0,"data":{"id":7,"balance":1.0}}"#).await;
        let (_, s) = role_site.headers().await;
        reply(
            s,
            r#"{"code":0,"data":{"enabled":true,"checked_in_today":false}}"#,
        )
        .await;
        let (_, body, s) = read_request_with_body(&role_site).await;
        assert_eq!(body, "{}");
        reply(
            s,
            "403 Forbidden\n{\"code\":\"DAILY_CHECKIN_ROLE_FORBIDDEN\",\"message\":\"Role forbidden\"}",
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Failed, "{res:?}");
    assert_eq!(res.error_code.as_deref(), Some("permission_denied"));
}

#[tokio::test]
async fn sub2api_maps_all_jwt_codes_without_echoing_token_and_handles_challenges_and_bad_json() {
    let cases = [
        ("UNAUTHORIZED", "token_invalid"),
        ("INVALID_AUTH_HEADER", "token_invalid"),
        ("EMPTY_TOKEN", "token_invalid"),
        ("TOKEN_EXPIRED", "token_expired"),
        ("INVALID_TOKEN", "token_invalid"),
        ("USER_NOT_FOUND", "token_invalid"),
        ("USER_INACTIVE", "account_inactive"),
        ("TOKEN_REVOKED", "token_expired"),
    ];
    for (raw_code, expected_code) in cases {
        let site = sub2api_site("/api/v1/redeem/checkin").await;
        let client = site.client();
        let body = format!(
            "401 Unauthorized\n{{\"code\":\"{raw_code}\",\"message\":\"rejected {SUB2API_TEST_JWT}\"}}"
        );
        let (res, ()) = tokio::join!(client.checkin(&site.id), async {
            let (_, s) = site.headers().await;
            reply(s, &body).await;
        });
        let res = res.unwrap();
        assert_eq!(res.status, CheckinStatus::Failed, "{raw_code}");
        assert_eq!(res.error_code.as_deref(), Some(expected_code), "{raw_code}");
        assert!(
            !res.message
                .as_deref()
                .unwrap_or_default()
                .contains(SUB2API_TEST_JWT),
            "JWT leaked for {raw_code}: {:?}",
            res.message
        );
    }

    // Cloudflare HTML 挑战页（403）
    let cf_site = sub2api_site("/api/v1/redeem/checkin").await;
    let client = cf_site.client();
    let (res, ()) = tokio::join!(client.checkin(&cf_site.id), async {
        let (_, s) = cf_site.headers().await;
        reply(
            s,
            "403 Forbidden\n<!DOCTYPE html><html><title>Just a moment...</title>cloudflare</html>",
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Failed);
    assert_eq!(res.error_code.as_deref(), Some("cf_blocked"));

    // Cloudflare 503 挑战页
    let cf503_site = sub2api_site("/api/v1/redeem/checkin").await;
    let client = cf503_site.client();
    let (res, ()) = tokio::join!(client.checkin(&cf503_site.id), async {
        let (_, s) = cf503_site.headers().await;
        reply(
            s,
            "503 Service Unavailable\n<!DOCTYPE html><html>cloudflare checking your browser</html>",
        )
        .await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Failed);
    assert_eq!(res.error_code.as_deref(), Some("cf_blocked"));

    // 异常 JSON / 非 JSON 响应 -> api_error
    let bad_site = sub2api_site("/api/v1/redeem/checkin").await;
    let client = bad_site.client();
    let (res, ()) = tokio::join!(client.checkin(&bad_site.id), async {
        let (_, s) = bad_site.headers().await;
        reply(s, "{broken-json").await;
    });
    let res = res.unwrap();
    assert_eq!(res.status, CheckinStatus::Failed);
    assert_eq!(res.error_code.as_deref(), Some("api_error"));
}

#[tokio::test]
async fn sub2api_supports_all_path_variants_and_blocks_cross_origin_redirect_with_zero_leaks() {
    for (checkin_path, status_path, fallback_same_path) in [
        ("/api/v1/user/checkin", "/api/v1/user/checkin/status", false),
        ("/api/v1/user/checkin", "/api/v1/user/checkin", true),
        ("/api/checkin", "/api/checkin/status", false),
        ("/api/v1/check-in", "/api/v1/check-in/status", false),
        ("/api/v1/checkin", "/api/v1/checkin/status", false),
        (
            "/api/v1/user/check-in",
            "/api/v1/user/check-in/status",
            false,
        ),
    ] {
        let site = sub2api_site(checkin_path).await;
        let client = site.client();
        let (res, ()) = tokio::join!(client.checkin(&site.id), async {
            let (h, s) = site.headers().await;
            assert!(h.starts_with("GET /api/v1/auth/me "), "{checkin_path}: {h}");
            reply(s, r#"{"code":0,"data":{"id":7,"balance":5.0}}"#).await;
            if fallback_same_path {
                let (h, s) = site.headers().await;
                assert!(h.starts_with(&format!("GET {checkin_path}/status ")), "{h}");
                reply(s, "404 Not Found\n{\"message\":\"not found\"}").await;
            }
            let (h, s) = site.headers().await;
            assert!(h.starts_with(&format!("GET {status_path} ")), "{h}");
            reply(s, r#"{"code":0,"data":{"can_check_in":true}}"#).await;
            let (h, body, s) = read_request_with_body(&site).await;
            assert!(h.starts_with(&format!("POST {checkin_path} ")), "{h}");
            assert_eq!(body, "{}");
            reply(s, r#"{"code":0,"data":{"checked_in":true,"reward":1.25}}"#).await;
        });
        let res = res.unwrap();
        assert_eq!(
            res.status,
            CheckinStatus::Success,
            "{checkin_path}: {res:?}"
        );
        assert_eq!(res.reward.as_deref(), Some("+$1.25"), "{checkin_path}");
    }

    // 跨域重定向拦截（GET + POST）：目标服务器均须收到 0 请求，绝不转发凭据
    let sink = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_url = format!("http://{}", sink.local_addr().unwrap());
    let sink_hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let sink_hits_bg = sink_hits.clone();
    let sink_task = tokio::spawn(async move {
        loop {
            if sink.accept().await.is_ok() {
                sink_hits_bg.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            } else {
                break;
            }
        }
    });

    let redir_get = sub2api_site("/api/v1/redeem/checkin").await;
    let client = redir_get.client();
    let (res, ()) = tokio::join!(client.checkin(&redir_get.id), async {
        let (_, mut s) = redir_get.headers().await;
        let resp = format!(
            "HTTP/1.1 302 Found\r\nLocation: {sink_url}/api/v1/auth/me\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = s.write_all(resp.as_bytes()).await;
    });
    assert_eq!(res.unwrap().error_code.as_deref(), Some("api_error"));

    let redir_post = sub2api_site("/api/v1/redeem/checkin").await;
    let client = redir_post.client();
    let (res, ()) = tokio::join!(client.checkin(&redir_post.id), async {
        let (_, s) = redir_post.headers().await;
        reply(s, r#"{"code":0,"data":{"id":7,"balance":5.0}}"#).await;
        let (_, s) = redir_post.headers().await;
        reply(
            s,
            r#"{"code":0,"data":{"enabled":true,"checked_in_today":false}}"#,
        )
        .await;
        let (_, _, mut s) = read_request_with_body(&redir_post).await;
        let resp = format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: {sink_url}/api/v1/redeem/checkin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = s.write_all(resp.as_bytes()).await;
        // 占位待确认后的自动回读对账
        let (_, s) = redir_post.headers().await;
        reply(s, r#"{"code":0,"data":{"id":7,"balance":5.0}}"#).await;
        let (_, s) = redir_post.headers().await;
        reply(
            s,
            r#"{"code":0,"data":{"enabled":true,"checked_in_today":false}}"#,
        )
        .await;
    });
    assert_eq!(res.unwrap().error_code.as_deref(), Some("result_unknown"));

    tokio::time::sleep(Duration::from_millis(50)).await;
    sink_task.abort();
    assert_eq!(
        sink_hits.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "credentials must never follow cross-origin redirect"
    );

    // 验证 timezone 查询参数拼接发出正确 URL
    let tz_site = sub2api_site("/api/v1/user/checkin").await;
    let session = super::super::sub2api::Sub2ApiSession::from_credentials(
        &tz_site.provider,
        &CookieCredentials::from_json(
            &format!(r#"{{"access_token":"{SUB2API_TEST_JWT}"}}"#),
            String::new(),
        )
        .unwrap(),
        None,
        None,
    )
    .unwrap();
    let (checked, ()) = tokio::join!(session.checked_status(true, Some("Asia/Shanghai")), async {
        let (h, s) = tz_site.headers().await;
        assert!(h.starts_with("GET /api/v1/user/checkin/status "), "{h}");
        reply(s, "404 Not Found\n{\"message\":\"not found\"}").await;
        let (h, s) = tz_site.headers().await;
        assert!(
            h.starts_with("GET /api/v1/user/checkin?timezone=Asia%2FShanghai "),
            "{h}"
        );
        assert_sub2api_auth_headers(&h);
        reply(s, r#"{"code":0,"data":{"checked_in_today":true}}"#).await;
    });
    assert_eq!(checked.unwrap(), Some(true));
}
