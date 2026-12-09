//! Workspace architectural boundary guards.
//!
//! 将原先仅靠文档约束的架构边界转为可执行集成测试：
//! 1. `ccr-cli` 不得依赖 `ccr-tui`（避免 `ccr-cli` <-> `ccr-tui` 循环依赖）；
//! 2. `crates/ccr/src/` 仅保留二进制入口与公共 API 重导出门面，不新增领域服务模块；
//! 3. 根 workspace 与 `ccr-desktop` 均不得直接依赖上游 `llmusage` Rust crate。

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/ccr should sit two levels below repo root")
        .to_path_buf()
}

fn collect_relative_rs_files(dir: &Path, base: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("source directory should be readable") {
        let entry = entry.expect("directory entry should be readable");
        let path = entry.path();
        if path.is_dir() {
            collect_relative_rs_files(&path, base, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            let rel = path
                .strip_prefix(base)
                .expect("path should live inside base")
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
        }
    }
}

fn has_dependency_key(manifest: &toml::Value, dep_name: &str) -> bool {
    let Some(table) = manifest.as_table() else {
        return false;
    };
    for (key, value) in table {
        if matches!(
            key.as_str(),
            "dependencies" | "dev-dependencies" | "build-dependencies"
        ) && value
            .as_table()
            .is_some_and(|deps| deps.contains_key(dep_name))
        {
            return true;
        }
        if has_dependency_key(value, dep_name) {
            return true;
        }
    }
    false
}

#[test]
fn ccr_cli_does_not_depend_on_ccr_tui() {
    let manifest_path = repo_root().join("crates/ccr-cli/Cargo.toml");
    let raw = fs::read_to_string(&manifest_path).expect("crates/ccr-cli/Cargo.toml should read");
    let parsed: toml::Value =
        toml::from_str(&raw).expect("crates/ccr-cli/Cargo.toml should parse as TOML");

    assert!(
        !has_dependency_key(&parsed, "ccr-tui"),
        "crates/ccr-cli must not depend on ccr-tui; inject the TUI launcher from crates/ccr/src/main.rs"
    );
}

#[test]
fn ccr_umbrella_src_stays_entry_and_reexport_only() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_relative_rs_files(&src_dir, &src_dir, &mut files);
    files.sort();

    assert_eq!(
        files,
        vec!["cli/mod.rs", "lib.rs", "main.rs"],
        "crates/ccr/src/ must remain binary entry + public API re-export facade only; place domain services in owning crates"
    );
}

#[test]
fn workspace_and_desktop_do_not_depend_on_llmusage_crate() {
    let root = repo_root();
    let mut manifests = vec![root.join("Cargo.toml"), root.join("ccr-desktop/Cargo.toml")];

    for entry in fs::read_dir(root.join("crates")).expect("crates/ should be readable") {
        let entry = entry.expect("crates entry should be readable");
        let candidate = entry.path().join("Cargo.toml");
        if candidate.is_file() {
            manifests.push(candidate);
        }
    }
    manifests.sort();

    for manifest_path in manifests {
        let raw = fs::read_to_string(&manifest_path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", manifest_path.display()));
        let parsed: toml::Value = toml::from_str(&raw)
            .unwrap_or_else(|err| panic!("failed to parse {}: {err}", manifest_path.display()));
        assert!(
            !has_dependency_key(&parsed, "llmusage"),
            "{} must not depend on the upstream llmusage Rust crate; use ccr-usage read-only projections + installed CLI",
            manifest_path.display()
        );
    }
}
