//! Shared admission rules for manual, post-check-in and periodic balance sampling.
use chrono::{DateTime, Duration, Utc};

/// Only a successful refresh in the preceding half-open window suppresses a request.
pub fn recent(saved: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    saved.is_some_and(|at| (Duration::zero()..Duration::seconds(30)).contains(&(now - at)))
}
