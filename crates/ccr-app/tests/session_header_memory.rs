//! Measure the name lookup alone; a full refresh also reads the transcript body.
#![allow(clippy::unwrap_used)]

use ccr_app::{
    monitoring::current_process_rss_bytes,
    sessions::{list_sessions, refresh::refresh_archive_with_registry},
};
use ccr_db::database::{create_pool, migrations::run_all_migrations};
use ccr_store::sessions::{AgentSessionAgentId, AgentSessionProviderRegistry};
use std::{fs, io::Write, thread, time::Duration};

// 单独的测试二进制，避免把并行用例的堆分配记入本次采样。
#[test]
fn rollout_name_lookup_skips_large_non_object_marker_fields() {
    const MIB: u64 = 1024 * 1024;
    let root = tempfile::tempdir().unwrap();
    let codex = root.path().join(".codex");
    fs::create_dir_all(codex.join("sessions")).unwrap();
    fs::write(
        codex.join("session_index.jsonl"),
        r#"{"id":"thread","thread_name":"confirmed"}"#,
    )
    .unwrap();
    let mut file = fs::File::create(codex.join("sessions/rollout.jsonl")).unwrap();
    file.write_all(br#"{"type":"session_meta","message": ""#)
        .unwrap();
    let chunk = [b'x'; 8192];
    for suffix in [
        br#"","session":""#.as_slice(),
        br#"","payload":{"id":"thread"}}"#,
    ] {
        for _ in 0..16 * MIB / chunk.len() as u64 {
            file.write_all(&chunk).unwrap();
        }
        file.write_all(suffix).unwrap();
    }
    drop(file);
    let registry =
        AgentSessionProviderRegistry::new(root.path().to_owned()).without_environment_overrides();
    let source = registry
        .discover(AgentSessionAgentId::Codex)
        .unwrap()
        .remove(0);
    let plain = registry.quick_fingerprint(&source).unwrap();
    let names = registry.with_local_codex_names(&source).unwrap();
    let baseline = current_process_rss_bytes().unwrap();
    let mut peak = baseline;
    thread::scope(|scope| {
        let lookup = scope.spawn(|| names.quick_fingerprint(&source).unwrap());
        while !lookup.is_finished() {
            peak = peak.max(current_process_rss_bytes().unwrap());
            thread::sleep(Duration::from_millis(2));
        }
        assert!(lookup.join().unwrap() != plain);
    });
    let growth = peak - baseline;
    eprintln!("rollout name lookup: sampled RSS growth {growth} bytes");
    assert!(growth < 8 * MIB);

    let pool = create_pool(&root.path().join("archive.db"), None).unwrap();
    run_all_migrations(&pool.get().unwrap(), root.path()).unwrap();
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        1
    );
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert!(rows[0].title.as_deref() == Some("confirmed"));
}
