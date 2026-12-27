//! Streaming projection of ordered usage buckets and their two rankings.
use std::collections::{BTreeMap, btree_map};

use chrono::{DateTime, Utc};
use rusqlite::{Row, Rows};

use super::{
    InsightsTally, SourceKind, TimeRow, UsageError, canonical_source_key, non_empty,
    parse_stored_timestamp,
};

#[derive(Default)]
struct Tally {
    requests: i64,
    tokens: i64,
    label: String,
}

fn sum(left: i64, right: i64) -> Result<i64, UsageError> {
    left.checked_add(right)
        .ok_or_else(|| UsageError::Query("integer overflow".into()))
}

#[derive(Default)]
struct Ranking(BTreeMap<String, Tally>);

impl Ranking {
    fn add(
        &mut self,
        key: &str,
        label: &str,
        requests: i64,
        tokens: i64,
    ) -> Result<(), UsageError> {
        // 只在首次遇到键或更大的项目标签时分配；标签先取 MAX，再去空白。
        let tally = match self.0.get_mut(key) {
            Some(tally) => tally,
            None => self.0.entry(key.to_owned()).or_default(),
        };
        tally.requests = sum(tally.requests, requests)?;
        tally.tokens = sum(tally.tokens, tokens)?;
        if label > tally.label.as_str() {
            label.clone_into(&mut tally.label);
        }
        Ok(())
    }

    fn finish(self) -> Vec<InsightsTally> {
        let mut items: Vec<_> = self
            .0
            .into_iter()
            .map(|(key, tally)| InsightsTally {
                label: non_empty(tally.label).unwrap_or_else(|| key.clone()),
                key,
                requests: tally.requests,
                tokens: tally.tokens,
            })
            .collect();
        items.sort_unstable_by(|a, b| b.requests.cmp(&a.requests).then_with(|| a.key.cmp(&b.key)));
        items
    }
}

#[derive(Default)]
pub(super) struct Buckets {
    timestamp: String,
    pending: BTreeMap<String, (i64, i64)>,
    ready: btree_map::IntoIter<String, (i64, i64)>,
    instant: Option<DateTime<Utc>>,
    models: Ranking,
    projects: Ranking,
    missing_project: bool,
}

fn text<'a>(row: &'a Row<'_>, column: usize) -> Result<&'a str, UsageError> {
    row.get_ref(column)?
        .as_str()
        .map_err(|error| UsageError::Query(error.to_string()))
}

impl Buckets {
    // 先按原始时间戳和存储来源求和，输出时再合并别名；同一时间的行可能交错。
    fn finish_timestamp(&mut self) {
        self.instant = parse_stored_timestamp(&self.timestamp);
        self.ready = std::mem::take(&mut self.pending).into_iter();
    }

    pub(super) fn next_group(
        &mut self,
        rows: &mut Rows<'_>,
    ) -> Result<Option<TimeRow>, UsageError> {
        loop {
            if let Some((source, (requests, tokens))) = self.ready.next() {
                let source = if SourceKind::ALL.iter().any(|kind| kind.as_str() == source) {
                    source
                } else {
                    canonical_source_key(&source)
                };
                return Ok(Some(TimeRow {
                    instant: self.instant,
                    source,
                    requests,
                    tokens,
                }));
            }
            let Some(row) = rows.next()? else {
                if self.pending.is_empty() {
                    return Ok(None);
                }
                self.finish_timestamp();
                continue;
            };
            let timestamp = text(row, 0)?;
            let source = text(row, 1)?;
            let requests: i64 = row.get(2)?;
            let tokens: i64 = row.get(3)?;
            let model = text(row, 4)?;
            if !model.is_empty() {
                self.models.add(model, "", requests, tokens)?;
            }
            let project = text(row, 5)?;
            if project.is_empty() {
                self.missing_project = true;
            } else {
                self.projects
                    .add(project, text(row, 6)?, requests, tokens)?;
            }

            if self.timestamp != timestamp {
                if !self.pending.is_empty() {
                    self.finish_timestamp();
                }
                timestamp.clone_into(&mut self.timestamp);
            }
            if let Some((count, total)) = self.pending.get_mut(source) {
                *count = sum(*count, requests)?;
                *total = sum(*total, tokens)?;
            } else {
                self.pending.insert(source.to_owned(), (requests, tokens));
            }
        }
    }

    pub(super) fn rankings(self) -> (Vec<InsightsTally>, Vec<InsightsTally>, bool) {
        (
            self.projects.finish(),
            self.models.finish(),
            !self.missing_project,
        )
    }
}
