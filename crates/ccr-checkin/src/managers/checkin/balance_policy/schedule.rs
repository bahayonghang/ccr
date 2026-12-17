//! Independent sampling consent and timing. There is no check-in side effect.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    hours: u16,
    due: Option<DateTime<Utc>>,
    bindings: BTreeSet<String>,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            hours: 6,
            due: None,
            bindings: BTreeSet::new(),
        }
    }
}

impl std::fmt::Debug for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plan")
            .field("hours", &self.hours)
            .field("due", &self.due)
            .finish_non_exhaustive()
    }
}

pub struct ScheduleEdit {
    prior: Plan,
    hours: Option<u16>,
    reviewed: Vec<(String, AccountIdentity)>,
}

impl Plan {
    pub fn hours(&self) -> u16 {
        self.hours
    }
    pub fn due(&self) -> Option<DateTime<Utc>> {
        self.due
    }
    pub fn allows(&self, identity: &AccountIdentity) -> bool {
        self.due.is_some()
            && identity
                .balance_binding()
                .is_some_and(|b| self.bindings.contains(&b))
    }

    /// Missing consent defaults to off. An unreadable plan blocks edits and sampling.
    pub fn read(conn: &rusqlite::Connection) -> rusqlite::Result<Self> {
        let Some(raw) = store::schedule(conn)? else {
            return Ok(Self::default());
        };
        serde_json::from_str::<Self>(&raw)
            .ok()
            .filter(|plan| {
                (1..=168).contains(&plan.hours) && plan.due.is_none() == plan.bindings.is_empty()
            })
            .ok_or(rusqlite::Error::InvalidQuery)
    }

    /// A pause retains the interval but clears all authorized targets.
    pub fn change(
        &self,
        hours: Option<u16>,
        reviewed: Vec<(String, AccountIdentity)>,
    ) -> Option<ScheduleEdit> {
        if hours.is_some_and(|n| !(1..=168).contains(&n) || reviewed.is_empty()) {
            return None;
        }
        Some(ScheduleEdit {
            prior: self.clone(),
            hours,
            reviewed,
        })
    }

    fn write(
        &self,
        db: &DbAccess,
        next: &Self,
        reviewed: &[(String, AccountIdentity)],
    ) -> Result<(), Error> {
        with_writer(db, |tx| {
            if *self != Self::read(tx)? {
                return Err(Error::Conflict);
            }
            for (id, identity) in reviewed {
                if !identity.checked(tx, id)?.enabled {
                    return Err(Error::Conflict);
                }
            }
            let raw = serde_json::to_string(next).map_err(|_| Error::Conflict)?;
            store::set_schedule(tx, &raw)?;
            Ok(())
        })
    }

    /// One writer advances a due cycle before dispatch, including after a long sleep.
    pub fn claim(&self, db: &DbAccess, now: DateTime<Utc>) -> Result<Self, Error> {
        if self.due.is_none_or(|due| now < due) {
            return Err(Error::Conflict);
        }
        let mut next = self.clone();
        next.advance(now)?;
        self.write(db, &next, &[])?;
        Ok(next)
    }

    fn advance(&mut self, now: DateTime<Utc>) -> Result<(), Error> {
        self.due = Some(
            now.checked_add_signed(Duration::hours(i64::from(self.hours)))
                .ok_or(Error::Conflict)?,
        );
        Ok(())
    }
}

impl ScheduleEdit {
    /// Start a new interval at explicit confirmation, with no immediate requests.
    pub fn save(self, db: &DbAccess, now: DateTime<Utc>) -> Result<(), Error> {
        let mut next = Plan {
            hours: self.prior.hours,
            ..Default::default()
        };
        if let Some(hours) = self.hours {
            next.hours = hours;
            for (_, identity) in &self.reviewed {
                next.bindings
                    .insert(identity.balance_binding().ok_or(Error::Conflict)?);
            }
            next.advance(now)?;
        }
        self.prior.write(db, &next, &self.reviewed)
    }
}
