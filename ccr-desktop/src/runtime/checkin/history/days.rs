//! Calendar queries run on a read-only connection, with the list snapshot's clock.
use super::*;
pub use ccr_checkin::overview::calendar::{AccountHistory, DayBalance, HistoryDay};
use chrono::{DateTime, Local, NaiveDate};

impl Services {
    #[cfg(test)]
    pub fn checkin_account_history(
        &self,
        target: &RecordTarget,
        month: NaiveDate,
        trend_days: u32,
    ) -> Result<Option<AccountHistory>, CheckinError> {
        self.checkin_account_history_at(target, month, trend_days, Local::now())
    }

    pub fn checkin_account_history_at(
        &self,
        target: &RecordTarget,
        month: NaiveDate,
        trend_days: u32,
        through: DateTime<Local>,
    ) -> Result<Option<AccountHistory>, CheckinError> {
        self.read_checkin_history(|conn| {
            ccr_checkin::overview::calendar::read(conn, target, month, trend_days, through)
        })
        .map(Option::flatten)
    }
}
