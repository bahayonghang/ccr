//! Icon asset guard (DESIGN.md Platform workbench and navigation, ticket #329).
//!
//! 扫描 `src/**/*.rs` 里出现的每个 `IconName::<变体>`，要求应用注册的资源源 `AppAssets`
//! 能读出对应 SVG：Kit 默认图标包之外的图标若未额外嵌入，原生窗口只会画空白。
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ccr_gpui::assets::AppAssets;
use gpui_kit::AssetSource;
use gpui_kit::assets::IconName;

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// 源码中 `IconName::` 后紧跟的变体名（跳过 `IconName::ALL` 这类关联常量）。
fn icon_variants(source: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (at, _) in source.match_indices("IconName::") {
        let rest = &source[at + "IconName::".len()..];
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let is_variant = name.starts_with(|c: char| c.is_ascii_uppercase())
            && name.chars().any(|c| c.is_ascii_lowercase());
        if is_variant {
            found.insert(name);
        }
    }
    found
}

fn used_icons() -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    files
        .iter()
        .flat_map(|file| {
            let source =
                std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            icon_variants(&source)
        })
        .collect()
}

#[test]
fn scanner_reads_variants_and_skips_associated_items() {
    let found = icon_variants(
        "Icon::new(IconName::Layers); gpui_kit::assets::IconName::Lock; IconName::ALL; IconName::Settings2",
    );
    assert_eq!(
        found.into_iter().collect::<Vec<_>>(),
        ["Layers", "Lock", "Settings2"]
    );
}

#[test]
fn every_icon_used_in_src_is_embedded_in_the_registered_asset_source() {
    let used = used_icons();
    assert!(
        used.contains("Search"),
        "the scanner must see icons used in src: {used:?}"
    );
    let mut missing = Vec::new();
    for name in &used {
        let Some(icon) = IconName::ALL
            .iter()
            .find(|icon| format!("{icon:?}") == *name)
        else {
            missing.push(format!("{name} (not a Lucide catalog icon)"));
            continue;
        };
        let path = icon.path();
        match AppAssets.load(&path) {
            Ok(Some(bytes)) if !bytes.is_empty() => {}
            other => missing.push(format!("{name} -> {path}: {other:?}")),
        }
    }
    assert!(
        missing.is_empty(),
        "icons used in src but not embedded by AppAssets (add them in src/assets.rs): {missing:#?}"
    );
}

#[test]
fn the_application_registers_app_assets() {
    let lib = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs"))
        .unwrap_or_else(|e| panic!("src/lib.rs: {e}"));
    assert!(
        lib.contains(".with_assets(assets::AppAssets)"),
        "the asset source checked here must be the one the app registers"
    );
}
