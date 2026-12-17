//! Non-credential account fields stored alongside existing provider extensions.
use super::account_manager::{AccountError, Result};
use ccr_core::core::log_redact::redact_log_text;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const KEY: &str = "ccr_account_profile";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct AccountProfile {
    pub note: String,
    pub group: String,
    pub tags: Vec<String>,
}

pub struct ProfileEdit {
    pub previous: AccountProfile,
    pub next: AccountProfile,
}

impl AccountProfile {
    pub fn from_fields(note: &str, group: &str, tags: &str) -> Self {
        let mut seen = std::collections::BTreeSet::new();
        let tags = tags
            .split([',', '，'])
            .map(str::trim)
            .filter(|t| !t.is_empty() && seen.insert(*t))
            .map(str::to_owned)
            .collect();
        Self {
            note: note.trim().into(),
            group: group.trim().into(),
            tags,
        }
    }

    /// Project only the display fields. Never return the surrounding extension object.
    pub fn read(extra: &str) -> Self {
        let mut profile: Self = serde_json::from_str::<Value>(extra)
            .ok()
            .and_then(|mut obj| obj.get_mut(KEY).map(Value::take))
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        for field in [&mut profile.note, &mut profile.group]
            .into_iter()
            .chain(&mut profile.tags)
        {
            *field = redact_log_text(field);
        }
        profile
    }

    pub fn initial_config(&self) -> String {
        if self == &Self::default() {
            "{}".to_owned()
        } else {
            serde_json::json!({(KEY): self}).to_string()
        }
    }
}

impl ProfileEdit {
    pub(super) fn apply(self, extra: &str) -> Result<String> {
        let mut value: Value =
            serde_json::from_str(extra).map_err(|_| AccountError::InvalidConfig)?;
        let object = value.as_object_mut().ok_or(AccountError::InvalidConfig)?;
        let profile = object.entry(KEY).or_insert_with(|| serde_json::json!({}));
        let current: AccountProfile =
            serde_json::from_value(profile.clone()).map_err(|_| AccountError::InvalidConfig)?;
        if current != self.previous {
            return Err(AccountError::Changed);
        }
        // 保留未知字段，绝不从界面回传整份凭据配置。
        profile["note"] = Value::String(self.next.note);
        profile["group"] = Value::String(self.next.group);
        profile["tags"] = Value::from(self.next.tags);
        Ok(value.to_string())
    }
}
