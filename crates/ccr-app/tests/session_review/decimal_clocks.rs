use super::*;

#[test]
fn decimal_clocks_tie_across_json_real_and_iso_at_inclusive_page_edges() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    // 两种解码器都直接读取原始数字。末两项比 .1 多 1ns，在这个纪元已无法
    // 通过双精度数字区分；RFC 3339 仍能区分相邻纳秒。
    for (name, clock) in [
        ("tenth", "1735689600.1"),
        ("subsec", "1735689600.123456"),
        ("subms", "1735689600123.456"),
        ("near", "1735689600.100000001"),
        ("near_ms", "1735689600100.000001"),
    ] {
        write(
            tmp.path(),
            &format!(".pi/agent/sessions/demo/{name}.jsonl"),
            &format!(
                r#"{{"type":"message","message":{{"role":"user","content":"task","timestamp":{clock}}}}}"#
            ),
        );
        rusqlite::Connection::open(dir.join(format!("{name}.db")))
            .unwrap()
            .execute_batch(&format!(
                "CREATE TABLE messages(role,content,timestamp REAL);
                 INSERT INTO messages VALUES ('user','task',{clock});"
            ))
            .unwrap();
    }
    for (name, instant) in [
        ("tenth", "2025-01-01T00:00:00.100Z"),
        ("later", "2025-01-01T00:00:00.100000001Z"),
        ("subms", "2025-01-01T00:00:00.123456Z"),
    ] {
        write(
            tmp.path(),
            &format!(".codex/sessions/iso-{name}.jsonl"),
            &format!(r#"{{"role":"user","content":"task","timestamp":"{instant}"}}"#),
        );
    }
    write(
        tmp.path(),
        ".codex/sessions/integer.jsonl",
        r#"{"role":"user","content":"task","timestamp":-1735689600.1}
{"role":"user","content":"task","timestamp":-1735689600123.456}
{"role":"user","content":"task","timestamp":-0.9999999995}
{"role":"user","content":"task","timestamp":9.999999996e-1}
{"role":"user","content":"task","timestamp":1e100}
{"role":"user","content":"task","timestamp":1735689600100}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 14);
    for (instant, expected) in [
        ("2025-01-01T00:00:00.100Z", 8),
        ("2025-01-01T00:00:00.123456Z", 5),
    ] {
        let mut request = SessionListRequest {
            started_at: Some(instant.into()),
            ended_at: Some(instant.into()),
            limit: Some(3),
            ..Default::default()
        };
        let mut ids = Vec::new();
        loop {
            let page = list_sessions(&pool, request.clone()).unwrap();
            assert!(!page.items.is_empty());
            ids.extend(page.items.into_iter().map(|row| row.archive_id));
            assert!(ids.len() <= expected);
            request.cursor = page.next_cursor;
            if request.cursor.is_none() {
                break;
            }
        }
        assert_eq!(ids.len(), expected);
        assert!(ids.windows(2).all(|pair| pair[0] > pair[1]));
    }
    for row in &rows {
        let messages = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
            .unwrap()
            .page
            .messages;
        assert_eq!(messages.last().unwrap().timestamp, Some(row.updated_at));
        let expected = match row.session_id.as_str() {
            "iso-later" => 100_000_001,
            "subsec" | "subms" | "iso-subms" => 123_456_000,
            _ => 100_000_000,
        };
        assert_eq!(row.updated_at.timestamp_subsec_nanos(), expected);
        if row.session_id == "integer" {
            let nanos = messages
                .iter()
                .map(|m| m.timestamp.and_then(|t| t.timestamp_nanos_opt()))
                .collect::<Vec<_>>();
            assert_eq!(
                nanos,
                [
                    Some(-1_735_689_600_100_000_000),
                    Some(-1_735_689_600_123_456_000),
                    Some(-1_000_000_000),
                    Some(1_000_000_000),
                    None,
                    Some(1_735_689_600_100_000_000)
                ]
            );
        }
    }
}
