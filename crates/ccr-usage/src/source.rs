use serde::{Deserialize, Serialize};

#[derive(
    Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    #[serde(alias = "claude-code", alias = "claude code")]
    Claude,
    #[default]
    #[serde(alias = "openai-codex", alias = "openai codex")]
    Codex,
    #[serde(
        alias = "gemini",
        alias = "gemini-cli",
        alias = "gemini cli",
        alias = "google-gemini",
        alias = "google gemini",
        alias = "antigravity_ide",
        alias = "antigravity_app"
    )]
    Antigravity,
    #[serde(alias = "open-code", alias = "open code")]
    Opencode,
    #[serde(alias = "kimi-code", alias = "kimi code", alias = "kimi")]
    KimiCode,
    #[serde(alias = "oh-my-pi", alias = "oh my pi", alias = "omp")]
    Pi,
    #[serde(alias = "grok-build", alias = "grok build")]
    Grok,
    #[serde(alias = "z-code", alias = "z code")]
    Zcode,
    #[serde(alias = "deepseek-harness", alias = "deepseek harness")]
    DeepseekHarness,
}

/// llmusage 为 Antigravity IDE 与桌面应用单独存储的来源值。
const ANTIGRAVITY_VARIANTS: [&str; 2] = ["antigravity_ide", "antigravity_app"];
/// schema 13 之前 Antigravity 的存储值。
const LEGACY_ANTIGRAVITY: &str = "gemini";

/// SQL 表达式：把 Antigravity 的各存储值归并为规范 id，其余来源原样返回。
pub(crate) fn merged_antigravity_sql(column: &str) -> String {
    let [ide, app] = ANTIGRAVITY_VARIANTS;
    let canonical = SourceKind::Antigravity.as_str();
    format!(
        "CASE WHEN {column} IN ('{LEGACY_ANTIGRAVITY}', '{ide}', '{app}') \
         THEN '{canonical}' ELSE {column} END"
    )
}

impl SourceKind {
    pub const ALL: [Self; 9] = [
        Self::Claude,
        Self::Codex,
        Self::Opencode,
        Self::Antigravity,
        Self::KimiCode,
        Self::Pi,
        Self::Grok,
        Self::Zcode,
        Self::DeepseekHarness,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Opencode => "opencode",
            Self::KimiCode => "kimi_code",
            Self::Pi => "pi",
            Self::Grok => "grok",
            Self::Zcode => "zcode",
            Self::DeepseekHarness => "deepseek_harness",
        }
    }

    /// Ids under which llmusage stores rows for this source.
    ///
    /// Antigravity usage is split across the CLI, IDE and App ids. Schema 13
    /// renamed persisted `gemini` rows to `antigravity`, so `gemini` is only
    /// matched in older databases.
    pub fn storage_keys(self, schema_version: i64) -> Vec<&'static str> {
        let mut keys = vec![self.as_str()];
        if self == Self::Antigravity {
            keys.extend(ANTIGRAVITY_VARIANTS);
            if schema_version < 13 {
                keys.push(LEGACY_ANTIGRAVITY);
            }
        }
        keys
    }

    pub fn parse_id(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "claude" | "claude-code" | "claude code" => Some(Self::Claude),
            "codex" | "openai-codex" | "openai codex" => Some(Self::Codex),
            // `antigravity_ide`、`antigravity_app` 是 llmusage 库中存储的来源值，
            // 与 `antigravity` 指同一个 agent。
            "antigravity" | "gemini" | "gemini-cli" | "gemini cli" | "google-gemini"
            | "google gemini" | "antigravity_ide" | "antigravity_app" => Some(Self::Antigravity),
            "opencode" | "open-code" | "open code" => Some(Self::Opencode),
            // `kimi` 是会话归档的平台名，与 llmusage 的 `kimi_code` 指同一个 agent。
            "kimi_code" | "kimi-code" | "kimi code" | "kimi" => Some(Self::KimiCode),
            "pi" | "oh-my-pi" | "oh my pi" | "omp" => Some(Self::Pi),
            "grok" | "grok-build" | "grok build" => Some(Self::Grok),
            "zcode" | "z-code" | "z code" => Some(Self::Zcode),
            "deepseek_harness" | "deepseek-harness" | "deepseek harness" => {
                Some(Self::DeepseekHarness)
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for SourceKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub fn parse_source_filter(raw: &str) -> Option<SourceKind> {
    match raw.trim().to_lowercase().as_str() {
        "" | "all" | "*" => None,
        value => SourceKind::parse_id(value),
    }
}

pub fn canonical_source_id(raw: Option<&str>) -> Option<String> {
    raw.and_then(parse_source_filter)
        .map(|source| source.as_str().to_string())
}

pub fn platform_scope_label(raw: Option<&str>) -> String {
    canonical_source_id(raw).unwrap_or_else(|| "all".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_filter_accepts_ccr_aliases() {
        assert_eq!(
            canonical_source_id(Some("Claude Code")).as_deref(),
            Some("claude")
        );
        assert_eq!(
            canonical_source_id(Some("openai-codex")).as_deref(),
            Some("codex")
        );
        assert_eq!(
            canonical_source_id(Some("gemini-cli")).as_deref(),
            Some("antigravity")
        );
        assert_eq!(
            canonical_source_id(Some("antigravity_ide")).as_deref(),
            Some("antigravity")
        );
        assert_eq!(
            serde_json::from_str::<SourceKind>("\"antigravity_ide\"").ok(),
            Some(SourceKind::Antigravity)
        );
        assert_eq!(
            canonical_source_id(Some("Open Code")).as_deref(),
            Some("opencode")
        );
        assert_eq!(canonical_source_id(Some("all")), None);
        assert_eq!(
            canonical_source_id(Some("Kimi Code")).as_deref(),
            Some("kimi_code")
        );
        assert_eq!(
            canonical_source_id(Some("kimi")).as_deref(),
            Some("kimi_code")
        );
        assert_eq!(canonical_source_id(Some("oh-my-pi")).as_deref(), Some("pi"));
        assert_eq!(canonical_source_id(Some("omp")).as_deref(), Some("pi"));
        assert_eq!(
            canonical_source_id(Some("Grok Build")).as_deref(),
            Some("grok")
        );
        assert_eq!(canonical_source_id(Some("zcode")).as_deref(), Some("zcode"));
        assert_eq!(
            canonical_source_id(Some("deepseek-harness")).as_deref(),
            Some("deepseek_harness")
        );
    }

    #[test]
    fn antigravity_app_and_ide_ids_follow_the_existing_alias_rules() {
        for raw in [
            "antigravity_app",
            "antigravity_ide",
            " Antigravity_App ",
            "ANTIGRAVITY_IDE\t",
        ] {
            assert_eq!(
                SourceKind::parse_id(raw),
                Some(SourceKind::Antigravity),
                "{raw:?}"
            );
        }
        for encoded in ["\"antigravity_app\"", "\"antigravity_ide\""] {
            assert_eq!(
                serde_json::from_str::<SourceKind>(encoded).ok(),
                Some(SourceKind::Antigravity),
                "{encoded}"
            );
        }
        assert_eq!(SourceKind::parse_id("antigravity_beta"), None);
    }

    #[test]
    fn antigravity_storage_keys_track_schema_13_cutover() {
        for (schema_version, reads_gemini) in [(10, true), (12, true), (13, false), (19, false)] {
            let keys = SourceKind::Antigravity.storage_keys(schema_version);
            for key in ["antigravity", "antigravity_ide", "antigravity_app"] {
                assert!(keys.contains(&key), "schema {schema_version}: {key}");
            }
            assert_eq!(
                keys.contains(&"gemini"),
                reads_gemini,
                "schema {schema_version}"
            );
        }
        assert_eq!(SourceKind::Codex.storage_keys(19), ["codex"]);
    }

    #[test]
    fn serde_accepts_all_canonical_source_ids() {
        for source in SourceKind::ALL {
            let encoded = format!("\"{}\"", source.as_str());
            let decoded: SourceKind =
                serde_json::from_str(&encoded).expect("canonical source id should deserialize");
            assert_eq!(decoded, source);
            assert_eq!(
                serde_json::to_string(&source).expect("source should serialize"),
                encoded
            );
        }
    }
}
