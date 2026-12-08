//! Declarative Settings search index and jump targets (#354).
//!
//! Each Settings tab module exposes its own `search_entries(cx)` so Appearance,
//! Workbench, Environment and Diagnostics stay modular and conflict-free.

use crate::locales::text;
use crate::runtime::preferences::SettingsTab as Section;
use gpui_kit::{App, SharedString};

/// One searchable Settings entry (including collapsed expander sub-rows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchEntry {
    /// Stable entry id (used for search result element IDs).
    pub id: &'static str,
    /// Target element id on the destination tab to highlight & reveal.
    pub target_id: &'static str,
    /// Tab that owns this setting.
    pub tab: Section,
    /// Optional parent expander key that must auto-expand on jump.
    pub parent_expander: Option<&'static str>,
    /// Localized primary title.
    pub title: &'static str,
    /// Localized concise description.
    pub summary: &'static str,
    /// Bilingual terms and config keys matched alongside title & summary.
    pub keywords: &'static str,
}

/// Action payload for jumping from a search result to its target row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchJump {
    pub tab: Section,
    pub target_id: &'static str,
    pub parent_expander: Option<&'static str>,
    pub label: SharedString,
}

impl SearchEntry {
    pub fn to_jump(&self) -> SearchJump {
        SearchJump {
            tab: self.tab,
            target_id: self.target_id,
            parent_expander: self.parent_expander,
            label: SharedString::from(self.title),
        }
    }
}

/// Localized breadcrumb label for a Settings tab.
pub fn tab_breadcrumb(tab: Section, cx: &App) -> &'static str {
    match tab {
        Section::Appearance => text(cx, "Appearance", "外观"),
        Section::Workbench => text(cx, "Workbench preferences", "工作台偏好"),
        Section::Environment => text(cx, "Execution environment", "执行环境"),
        Section::Diagnostics => text(cx, "Diagnostics", "诊断"),
    }
}

/// Collect all searchable entries across all 4 Settings tabs.
pub fn all_entries(cx: &App) -> Vec<SearchEntry> {
    let mut entries = Vec::new();
    entries.extend(super::appearance::search_entries(cx));
    entries.extend(super::workbench::search_entries(cx));
    entries.extend(super::environment::search_entries(cx));
    entries.extend(super::diagnostics::search_entries(cx));
    entries
}

/// Filter and rank `entries` by whitespace-separated tokens (case-insensitive).
pub fn filter_entries(entries: &[SearchEntry], query: &str, cx: &App) -> Vec<SearchEntry> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|tok| tok.to_lowercase())
        .filter(|tok| !tok.is_empty())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(u8, usize, SearchEntry)> = entries
        .iter()
        .enumerate()
        .filter_map(|(order, entry)| {
            let title_l = entry.title.to_lowercase();
            let summary_l = entry.summary.to_lowercase();
            let tab_l = tab_breadcrumb(entry.tab, cx).to_lowercase();
            let kw_l = entry.keywords.to_lowercase();
            let matches_all = tokens.iter().all(|tok| {
                title_l.contains(tok)
                    || summary_l.contains(tok)
                    || tab_l.contains(tok)
                    || kw_l.contains(tok)
            });
            if !matches_all {
                return None;
            }
            let rank = if tokens.iter().any(|tok| title_l.starts_with(tok)) {
                0
            } else if tokens.iter().all(|tok| title_l.contains(tok)) {
                1
            } else if tokens.iter().all(|tok| summary_l.contains(tok)) {
                2
            } else {
                3
            };
            Some((rank, order, entry.clone()))
        })
        .collect();
    scored.sort_by_key(|(rank, order, _)| (*rank, *order));
    scored.into_iter().map(|(_, _, entry)| entry).collect()
}
