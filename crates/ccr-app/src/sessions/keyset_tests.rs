use super::*;

#[test]
fn legacy_removal_clocks_are_retained_after_known_activity_across_cursor_pages() {
    let temp = tempfile::tempdir().unwrap();
    let archive = pool(temp.path());
    let known = seed(&archive, &temp.path().join("known"), "pi", "full", 0);
    let mut unknown = Vec::new();
    for (index, state) in ["missing", "deleted_by_user"].into_iter().enumerate() {
        let id = seed(&archive, &temp.path().join(state), "pi", "full", index + 1);
        let removal = if index == 0 {
            "2099-01-01T01:00:00+01:00"
        } else {
            "2098-11-05T00:00:00Z"
        };
        archive.get().unwrap().execute("UPDATE usage_session_archive SET source_state=?1,raw_deleted_at=?2,updated_at='2099-01-01T00:00:00Z' WHERE archive_id=?3",[state,removal,&id]).unwrap();
        unknown.push(id);
    }
    unknown.sort_unstable_by(|a, b| b.cmp(a));
    let mut request = SessionListRequest {
        limit: Some(1),
        ..Default::default()
    };
    for id in [known.clone(), unknown[0].clone(), unknown[1].clone()] {
        let page = list_sessions(&archive, request.clone()).unwrap();
        assert_eq!(page.items[0].archive_id, id);
        assert_eq!(page.items[0].activity_known, id == known);
        request.cursor = page.next_cursor;
    }
    assert!(request.cursor.is_none());
    request.started_at = Some("2000-01-01T00:00:00Z".into());
    let page = list_sessions(&archive, request).unwrap();
    assert_eq!(page.items[0].archive_id, known);
    assert!(page.next_cursor.is_none());
}

#[test]
fn windows_paths_and_like_metacharacters_are_literal_before_paging() {
    let temp = tempfile::tempdir().unwrap();
    let archive = pool(temp.path());
    let expected = seed(&archive, &temp.path().join("match"), "claude", "full", 1);
    seed(&archive, &temp.path().join("other"), "claude", "full", 2);
    let prefix = r"C:\fixture\a_b%";
    archive
        .get()
        .unwrap()
        .execute(
            "UPDATE usage_session_archive SET cwd = CASE WHEN archive_id=?1 THEN ?2 ELSE ?3 END",
            [&expected, &format!(r"{prefix}\src"), r"C:\fixture\axbc\src"],
        )
        .unwrap();
    for (query, cwd_prefix) in [(Some(prefix.into()), None), (None, Some(prefix.into()))] {
        let page = list_sessions(
            &archive,
            SessionListRequest {
                query,
                cwd_prefix,
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].archive_id, expected);
        assert!(page.next_cursor.is_none());
    }
}

#[test]
fn legacy_offsets_and_subseconds_use_the_same_instant_for_range_order_and_cursor() {
    let temp = tempfile::tempdir().unwrap();
    let archive = pool(temp.path());
    let mut ids = Vec::new();
    for (i, stamp) in [
        "2027-01-02T00:00:00.000000001Z",
        "2027-01-02T01:00:00+01:00",
        "2027-01-01T19:00:00-05:00",
        "2027-01-02T00:00:00.000Z",
        "2027-01-02T00:00:00+00:00",
        "2027-01-01T23:59:59.999999999Z",
    ]
    .into_iter()
    .enumerate()
    {
        let id = seed(
            &archive,
            &temp.path().join(i.to_string()),
            "codex",
            "full",
            i,
        );
        // 模拟旧库中的非规范时区和精度，读取不能改写旧库。
        archive
            .get()
            .unwrap()
            .execute(
                "UPDATE usage_session_archive SET updated_at=?1 WHERE archive_id=?2",
                [stamp, &id],
            )
            .unwrap();
        ids.push(id);
    }
    ids[1..5].sort_unstable_by(|a, b| b.cmp(a));
    let mut request = SessionListRequest {
        limit: Some(2),
        started_at: Some("2027-01-02T08:00:00+08:00".into()),
        ended_at: Some("2027-01-02T00:00:00.000000001Z".into()),
        ..Default::default()
    };
    for expected in ids[..5].chunks(2) {
        let page = list_sessions(&archive, request.clone()).unwrap();
        let actual = page
            .items
            .into_iter()
            .map(|row| row.archive_id)
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        request.cursor = page.next_cursor;
    }
    assert!(request.cursor.is_none());
}

#[test]
fn tied_and_filtered_pages_stop_on_both_exact_and_short_last_pages() {
    let temp = tempfile::tempdir().unwrap();
    let archive = pool(temp.path());
    let mut expected = Vec::new();
    for i in 0..12 {
        let path = temp.path().join(format!("{i}.jsonl"));
        expected.push(seed(&archive, &path, "pi", "partial", i));
        seed(&archive, &path, "omp", "partial", i);
    }
    seed(&archive, &temp.path().join("full"), "pi", "full", 12);
    let outside = seed(&archive, &temp.path().join("other"), "pi", "partial", 13);
    archive.get().unwrap().execute(
        "UPDATE usage_session_archive SET session_id='outside', updated_at='2027-01-01T00:00:00+00:00' WHERE archive_id=?1",
        [outside],
    ).unwrap();
    expected.sort_unstable_by(|a, b| b.cmp(a));
    for limit in [5, 4] {
        let mut request = SessionListRequest {
            agents: Some(vec![AgentSessionAgentId::Pi]),
            query: Some("session-".into()),
            fidelity: Some("partial".into()),
            source_state: Some("live".into()),
            limit: Some(limit),
            ..Default::default()
        };
        for (index, ids) in expected.chunks(limit).enumerate() {
            let page = list_sessions(&archive, request.clone()).unwrap();
            let actual = page
                .items
                .into_iter()
                .map(|row| row.archive_id)
                .collect::<Vec<_>>();
            assert_eq!(actual, ids);
            assert_eq!(page.next_cursor.is_some(), index < 2);
            request.cursor = page.next_cursor;
        }
    }
}
