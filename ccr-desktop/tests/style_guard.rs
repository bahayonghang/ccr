//! Source style guard (DESIGN.md Elevation & Depth, ticket #330).
//!
//! 扫描 `src/**/*.rs` 的生产代码（跳过测试文件与 `#[cfg(test)]` 项、行注释），
//! 阻止绕开扁平 tooltip 辅助、使用带写死阴影的 Kit 弹层，以及在材质模块外设置窗口背景。
use std::path::{Path, PathBuf};

/// The one file allowed to build a Kit `Tooltip`.
const FLAT_TOOLTIP: &str = "src/shell/flat_tooltip.rs";
/// What every `.tooltip(` argument must start with.
const FLAT_TOOLTIP_CALL: &str = "flat_tooltip::";
/// Kit overlays that hard-code a shadow the app cannot clear.
const BANNED: [&str; 6] = [
    ".dropdown_menu(",
    ".context_menu(",
    "PopupMenu::",
    "Select::new(",
    "Combobox::new(",
    "push_notification(",
];
/// Hex color literal constructors only permitted inside the single theme module.
const HEX_COLOR_LITERALS: [&str; 5] = [
    "rgb(0x",
    "rgba(0x",
    "hsla(0x",
    "Tint::new(0x",
    "Tint::solid(0x",
];

#[derive(Debug, PartialEq, Eq)]
struct Violation {
    file: String,
    line: usize,
    rule: &'static str,
}

fn in_material_module(file: &str) -> bool {
    file == "src/material.rs" || file.starts_with("src/material/")
}

fn in_theme_module(file: &str) -> bool {
    file == "src/theme.rs" || file.starts_with("src/theme/")
}

fn in_settings_or_sidebar(file: &str) -> bool {
    file == "src/shell/sidebar.rs"
        || file == "src/shell/close.rs"
        || file == "src/shell/nav_indicator.rs"
        || file == "src/shell/font_picker.rs"
        || file == "src/shell/settings.rs"
        || file.starts_with("src/shell/settings/")
}

fn is_test_file(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    name == "tests.rs" || name.ends_with("_tests.rs") || file.split('/').any(|part| part == "tests")
}

/// 去掉 `#[cfg(test)]` 项（单行 `mod x;` 或花括号平衡的块）与 `//` 行注释，保留行号。
fn production_lines(source: &str) -> Vec<(usize, String)> {
    let mut lines = Vec::new();
    let mut skipping = false;
    let mut depth = 0i64;
    let mut opened = false;
    for (index, raw) in source.lines().enumerate() {
        let code = raw.find("//").map_or(raw, |at| &raw[..at]);
        if !skipping && code.trim_start().starts_with("#[cfg(test)]") {
            skipping = true;
            depth = 0;
            opened = false;
            continue;
        }
        if skipping {
            for ch in code.chars() {
                match ch {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            let item_ended = if opened {
                depth <= 0
            } else {
                code.trim_end().ends_with(';')
            };
            if item_ended {
                skipping = false;
            }
            continue;
        }
        lines.push((index + 1, code.to_string()));
    }
    lines
}

fn scan(file: &str, source: &str) -> Vec<Violation> {
    if is_test_file(file) {
        return Vec::new();
    }
    let lines = production_lines(source);
    let mut found = Vec::new();
    let mut push = |line, rule| {
        found.push(Violation {
            file: file.to_string(),
            line,
            rule,
        })
    };
    for (line, code) in &lines {
        if code.contains("Tooltip::new(") && file != FLAT_TOOLTIP {
            push(*line, "Tooltip::new( outside the flat tooltip helper");
        }
        if code.contains("WindowBackgroundAppearance::") && !in_material_module(file) {
            push(
                *line,
                "WindowBackgroundAppearance:: outside the material module",
            );
        }
        for banned in BANNED {
            if code.contains(banned) {
                push(*line, banned);
            }
        }
        if in_settings_or_sidebar(file) && code.contains("FontWeight::MEDIUM") {
            push(
                *line,
                "FontWeight::MEDIUM in settings or sidebar (use 400/600 only)",
            );
        }
        if !in_theme_module(file)
            && HEX_COLOR_LITERALS
                .iter()
                .any(|pattern| code.contains(pattern))
        {
            push(*line, "hardcoded hex color literal outside theme module");
        }
    }
    if file != FLAT_TOOLTIP {
        // `.tooltip(` 的实参可能换行，按去掉空白的整段代码检查。
        for (index, (line, code)) in lines.iter().enumerate() {
            let mut rest = code.as_str();
            while let Some(at) = rest.find(".tooltip(") {
                let after = &rest[at + ".tooltip(".len()..];
                let mut tail = after.trim_start().to_string();
                for (_, next) in lines.iter().skip(index + 1).take(3) {
                    if tail.len() >= FLAT_TOOLTIP_CALL.len() + "crate::shell::".len() {
                        break;
                    }
                    tail.push_str(next.trim());
                }
                let tail = tail
                    .trim_start_matches("crate::")
                    .trim_start_matches("shell::")
                    .trim_start_matches("super::");
                if !tail.starts_with(FLAT_TOOLTIP_CALL) {
                    push(*line, ".tooltip( not built by the flat tooltip helper");
                }
                rest = after;
            }
        }
    }
    found
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        panic!("style guard cannot read {}", dir.display());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn production_sources_keep_overlays_flat_and_material_in_one_module() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    files.sort();
    assert!(files.len() > 50, "style guard found too few sources");
    let mut violations = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {relative}: {error}"));
        violations.extend(scan(&relative, &source));
    }
    let report: Vec<String> = violations
        .iter()
        .map(|v| format!("{}:{}: {}", v.file, v.line, v.rule))
        .collect();
    assert!(
        report.is_empty(),
        "style guard violations:\n{}",
        report.join("\n")
    );
}

#[test]
fn guard_rules_fire_on_planted_violations_and_skip_test_code() {
    let planted = r#"
use gpui_kit::component::tooltip::Tooltip;
fn bad(window: &mut Window, cx: &mut App) {
    div().tooltip(move |window, cx| Tooltip::new("x").build(window, cx));
    Button::new("b").tooltip("shadowed");
    Button::new("m").dropdown_menu(|menu, _, _| menu);
    let _ = WindowBackgroundAppearance::Opaque;
    let _ = Select::new(&state);
}
fn good() {
    div().tooltip(flat_tooltip::flat("ok"));
    div().tooltip(
        crate::shell::flat_tooltip::flat("ok"),
    );
    // Tooltip::new( in a comment is fine
}
#[cfg(test)]
mod close_tests;
fn after_test_mod() {
    let _ = WindowBackgroundAppearance::MicaBackdrop;
}
#[cfg(test)]
mod tests {
    fn t() { Tooltip::new("test only"); Button::new("t").tooltip("t"); }
}
"#;
    let found = scan("src/features/planted.rs", planted);
    let rules: Vec<(usize, &str)> = found.iter().map(|v| (v.line, v.rule)).collect();
    assert_eq!(
        rules,
        vec![
            (4, "Tooltip::new( outside the flat tooltip helper"),
            (6, ".dropdown_menu("),
            (
                7,
                "WindowBackgroundAppearance:: outside the material module"
            ),
            (8, "Select::new("),
            (
                20,
                "WindowBackgroundAppearance:: outside the material module"
            ),
            (4, ".tooltip( not built by the flat tooltip helper"),
            (5, ".tooltip( not built by the flat tooltip helper"),
        ]
    );
    assert!(scan(FLAT_TOOLTIP, "Tooltip::new(text)").is_empty());
    assert!(scan("src/material/root.rs", "WindowBackgroundAppearance::Opaque").is_empty());
    assert!(scan("src/shell/close_tests.rs", "Tooltip::new(x)").is_empty());
}

#[test]
fn settings_weight_and_theme_color_literal_guards_fire_and_allow_owned_modules() {
    let weight_planted = r#"
fn bad() {
    let _ = FontWeight::MEDIUM;
}
#[cfg(test)]
mod tests {
    fn ok_in_test() { let _ = FontWeight::MEDIUM; }
}
"#;
    for path in [
        "src/shell/sidebar.rs",
        "src/shell/close.rs",
        "src/shell/nav_indicator.rs",
        "src/shell/font_picker.rs",
        "src/shell/settings/appearance.rs",
    ] {
        let found = scan(path, weight_planted);
        assert_eq!(
            found.iter().map(|v| (v.line, v.rule)).collect::<Vec<_>>(),
            vec![(
                3,
                "FontWeight::MEDIUM in settings or sidebar (use 400/600 only)"
            )],
            "expected weight guard to fire on {path}"
        );
    }
    assert!(scan("src/features/other.rs", weight_planted).is_empty());

    let color_planted = r#"
fn bad() {
    let _ = rgb(0x1f6cb0);
    let _ = rgba(0x1f6cb0ff);
    let _ = hsla(0x123456);
    let _ = Tint::new(0x000000, 0.5);
    let _ = Tint::solid(0x000000);
}
#[cfg(test)]
mod tests {
    fn ok_in_test() { let _ = rgb(0xffffff); }
}
"#;
    let found = scan("src/shell/settings/appearance.rs", color_planted);
    assert_eq!(
        found.iter().map(|v| (v.line, v.rule)).collect::<Vec<_>>(),
        vec![
            (3, "hardcoded hex color literal outside theme module"),
            (4, "hardcoded hex color literal outside theme module"),
            (5, "hardcoded hex color literal outside theme module"),
            (6, "hardcoded hex color literal outside theme module"),
            (7, "hardcoded hex color literal outside theme module"),
        ]
    );
    assert!(scan("src/theme.rs", color_planted).is_empty());
    assert!(scan("src/theme/accent.rs", color_planted).is_empty());
    assert!(
        scan(
            "src/shell/sidebar.rs",
            "let _ = rgb(theme::palette(mode).muted);"
        )
        .is_empty()
    );
}
