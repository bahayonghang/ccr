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
        let provider = CheckinProvider::new(
            "Fixture".into(),
            format!("http://{}", listener.local_addr().unwrap()),
        );
        let encrypted = CryptoManager::new(&root.path().to_path_buf())
            .unwrap()
            .encrypt(r#"{"session":"synthetic-credential"}"#)
            .unwrap();
        let account =
            crate::CheckinAccount::new(provider.id.clone(), "A".into(), encrypted, "7".into());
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
    stream
        .write_all(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn preflight_changes_prevent_post() {
    for change in [
        "UPDATE checkin_accounts SET enabled=0",
        "UPDATE checkin_accounts SET api_user='8'",
        "UPDATE checkin_providers SET enabled=0",
    ] {
        let site = Site::new().await;
        let client = site.client();
        let mut checkin = Box::pin(client.checkin(&site.id));
        let (method, stream) = tokio::select! {
            request = site.receive() => request,
            result = &mut checkin => panic!("expected preflight before {result:?}"),
        };
        assert_eq!(method, "GET");
        site.connection().execute(change, []).unwrap();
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
