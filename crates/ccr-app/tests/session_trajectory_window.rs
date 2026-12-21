//! Exercise a live trajectory through an existing, isolated archive row.
#![allow(clippy::unwrap_used)]

use ccr_app::{
    monitoring::current_process_rss_bytes,
    sessions::{get_detail_with_registry, list_sessions, refresh::refresh_archive_with_registry},
};
use ccr_db::database::{create_pool, migrations::run_all_migrations};
use ccr_store::sessions::AgentSessionProviderRegistry;
use std::{fs, io::Write, thread, time::Duration};

// 单独的测试二进制，仅采样打开详情，不将建库、刷新和生成转录计入增量。
#[test]
fn trajectory_detail_memory_tracks_the_page_not_the_transcript() {
    const MIB: u64 = 1024 * 1024;
    let tmp = tempfile::tempdir().unwrap();
    let pool = create_pool(&tmp.path().join("archive.db"), None).unwrap();
    run_all_migrations(&pool.get().unwrap(), tmp.path()).unwrap();
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.pb"), "fixture").unwrap();
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .locked,
        1
    );
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let mut file = fs::File::create(dir.join("a.trajectory.json")).unwrap();
    // 键顺序与逻辑顺序相反，私有标记和父消息都在其子数组之后出现。
    file.write_all(br#"{"events":[{"role":"assistant","content":"last"}],"trajectory":[{"role":"tool","is_error":true}],"steps":[["#).unwrap();
    for n in 0..16384 {
        writeln!(file, r#"{{"role":"assistant","content":"{n}"}},"#).unwrap();
    }
    file.write_all(br#"{"messages":[{"role":"user","content":"hidden"}],"role":"credentials"}]],"messages":[{"role":"user","content":"first"}],"role":"system","content":"parent"}"#).unwrap();
    drop(file);

    let read = |before, limit| {
        get_detail_with_registry(&pool, &registry, &row.archive_id, before, Some(limit)).unwrap()
    };
    let baseline = current_process_rss_bytes().unwrap();
    let mut peak = baseline;
    let detail = thread::scope(|scope| {
        let opened = scope.spawn(|| read(None, 3));
        while !opened.is_finished() {
            peak = peak.max(current_process_rss_bytes().unwrap());
            thread::sleep(Duration::from_millis(2));
        }
        opened.join().unwrap()
    });
    assert_eq!(detail.page.fidelity.as_str(), "partial");
    assert_eq!(detail.total_messages, None);
    assert_eq!(detail.page.next_before, Some(16385));
    let latest = &detail.page.messages;
    assert_eq!(latest.len(), 3);
    assert_eq!(latest[0].content, "16383");
    assert_eq!(latest[1].tool_error, Some(true));
    assert_eq!(latest[2].content, "last");
    let growth = peak - baseline;
    eprintln!("trajectory: sampled RSS growth {growth} bytes");
    assert!(growth < 8 * MIB);
    let earlier = read(detail.page.next_before, 2).page;
    assert_eq!(earlier.next_before, Some(16383));
    assert_eq!(earlier.messages[0].content, "16381");
    assert_eq!(earlier.messages[1].content, "16382");
    let first = read(Some(3), 3).page;
    assert_eq!(first.next_before, None);
    assert_eq!(first.messages[0].content, "parent");
    assert_eq!(first.messages[1].content, "first");
    assert_eq!(first.messages[2].content, "0");
}
