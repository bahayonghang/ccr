//! Non-credential account fields stored alongside existing provider extensions.
use super::account_manager::{AccountError, Result};
use crate::services::checkin_service::redact_provider_feedback;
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
    pub previous: super::account_manager::AccountVersion,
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

    fn stored(extra: &str) -> Option<Self> {
        let mut obj = serde_json::from_str::<Value>(extra).ok()?;
        match obj.as_object_mut()?.remove(KEY) {
            Some(value @ Value::Object(_)) => serde_json::from_value(value).ok(),
            Some(_) => None,
            None => Some(Self::default()),
        }
    }

    pub(crate) fn version(extra: &str) -> Option<String> {
        serde_json::to_vec(&Self::stored(extra)?)
            .ok()
            .map(|v| ccr_core::core::guarded_write::content_version_token(&v))
    }

    /// Project only the display fields. Never return the surrounding extension object.
    pub fn read(extra: &str) -> Self {
        let mut profile = Self::stored(extra).unwrap_or_default();
        for field in [&mut profile.note, &mut profile.group]
            .into_iter()
            .chain(&mut profile.tags)
        {
            *field = redact_provider_feedback(field);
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
        if crate::access::json_contains_token(&self.next.initial_config()) {
            return Err(AccountError::InvalidConfig);
        }
        let mut value: Value =
            serde_json::from_str(extra).map_err(|_| AccountError::InvalidConfig)?;
        let object = value.as_object_mut().ok_or(AccountError::InvalidConfig)?;
        let profile = object
            .entry(KEY)
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .ok_or(AccountError::InvalidConfig)?;
        if !self.previous.matches_profile(extra) {
            return Err(AccountError::Changed);
        }
        // 用原值版本核验并发修改。展示值可能已脱敏，不能写回未编辑的字段。
        let shown = AccountProfile::read(extra);
        if self.next.note != shown.note {
            profile.insert("note".into(), Value::String(self.next.note));
        }
        if self.next.group != shown.group {
            profile.insert("group".into(), Value::String(self.next.group));
        }
        if self.next.tags != shown.tags {
            profile.insert("tags".into(), Value::from(self.next.tags));
        }
        Ok(value.to_string())
    }
}
