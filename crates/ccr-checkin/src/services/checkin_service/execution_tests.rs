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
        let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), self.listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            headers.push(stream.read_u8().await.unwrap());
        }
        (
            String::from_utf8(headers)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .into(),
            stream,
        )
    }

    async fn execute(
        &self,
        client: &CheckinService,
        probe: &str,
        submission: &str,
    ) -> (CheckinExecutionResult, Vec<String>) {
        let mut requests = Vec::new();
        let mut checkin = Box::pin(client.checkin(&self.id));
        loop {
            tokio::select! {
                (method, stream) = self.receive() => {
                    reply(stream, if method == "POST" { submission } else { probe }).await;
                    requests.push(method);
                }
                result = &mut checkin => return (result.unwrap(), requests),
            }
        }
    }
}

const READY: &str = r#"{"success":true,"data":{"id":7,"check_in_today":false}}"#;
const SIGNED: &str = r#"{"success":true,"data":{"reward":"1 USD"}}"#;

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
async fn old_unconfirmed_codes_only_allow_verification() {
    for code in ["unknown", "unconfirmed"] {
        let site = Site::new().await;
        let db = site.connection();
        let old = CheckinRecord::failed(site.id.clone(), String::new(), Some(code.into()));
        checkin_repo::insert_record(&db, &old).unwrap();
        let client = site.client();
        assert_eq!(client.get_today_stats().unwrap().pending_confirmation, 1);
        let (_, requests) = site.execute(&client, READY, SIGNED).await;
        assert_eq!(requests, ["GET"]);
        let (result, requests) = site
            .execute(
                &client,
                r#"{"success":true,"data":{"id":7,"check_in_today":true}}"#,
                SIGNED,
            )
            .await;
        assert_eq!(requests, ["GET"]);
        assert_eq!(result.status, CheckinStatus::AlreadyCheckedIn);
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
    let (status, body) = body.split_once('\n').unwrap_or(("200 OK", body));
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
        (r#"{"success":false,"message":"denied"}"#, "api_error"),
        (
            r#"{"success":true,"data":{"id":8,"check_in_today":true}}"#,
            "cookie_expired",
        ),
        ("503 Unavailable\n{}", "temporary"),
    ] {
        let (failed, requests) = site.execute(&client, probe, SIGNED).await;
        assert_eq!(requests, ["GET"]);
        assert_eq!(failed.error_code.as_deref(), Some(expected));
        assert_eq!(failed.retryable(), expected == "temporary");
        assert!(!format!("{failed:?}").contains("synthetic-credential"));
        assert!(
            !format!("{:?}", client.get_all_records(None).unwrap())
                .contains("synthetic-credential")
        );
    }
    let (retried, requests) = site.execute(&client, READY, SIGNED).await;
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
