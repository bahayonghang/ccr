//! 用量数据与会话归档状态的共用文案。各表面读同一份状态，也用同一份文字。
use crate::{
    locales::Language,
    runtime::insights::data_status::{
        LastSuccess, SessionArchiveStatus, UsageDataStatus, UsageSyncReading,
    },
};
use ccr_app::{
    sessions::archive_index::{ArchiveCoverage, ArchiveIndex},
    usage::report_clock::ReportClock,
};
use ccr_usage::SyncRunState;
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use gpui_kit::SharedString;

/// 一个页面刚重新读取了用量；侧栏提示随之重读数据状态。
pub(crate) struct UsageReloaded;

/// 用量数据过期或同步异常时的短提示。文字取自页头状态行，不带日期。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UsageNotice {
    Interrupted,
    Failed,
    Aborted,
    NotRecorded,
    UnknownTime,
    Incomplete,
}

impl UsageNotice {
    /// 没有需要处理的事时为空：数据正常、正在同步、没有用量库或同步记录读不出。
    pub(crate) fn new(status: &UsageDataStatus) -> Option<Self> {
        let UsageDataStatus::Known(reading) = status else {
            return None;
        };
        if !reading.needs_sync() {
            return None;
        }
        let abnormal = reading.latest.and_then(Self::abnormal);
        Some(abnormal.unwrap_or(match &reading.last_success {
            LastSuccess::NotRecorded => Self::NotRecorded,
            LastSuccess::UnknownTime => Self::UnknownTime,
            LastSuccess::At(_) => Self::Incomplete,
        }))
    }

    /// 最近一次同步没有正常完成时的提示；正在同步和成功都不需要。
    fn abnormal(run: SyncRunState) -> Option<Self> {
        match run {
            SyncRunState::Interrupted => Some(Self::Interrupted),
            SyncRunState::Failed => Some(Self::Failed),
            SyncRunState::Aborted => Some(Self::Aborted),
            SyncRunState::Running | SyncRunState::Succeeded => None,
        }
    }

    pub(crate) fn text(self, language: Language) -> &'static str {
        match self {
            Self::Interrupted => {
                language.pick("Last sync did not finish normally", "上次同步未正常结束")
            }
            Self::Failed => language.pick("Last sync failed", "上次同步失败"),
            Self::Aborted => language.pick("Last sync was aborted", "上次同步已中止"),
            Self::NotRecorded => language.pick("No successful sync recorded", "未记录成功同步"),
            Self::UnknownTime => language.pick("Sync time unreadable", "同步时间不可读"),
            Self::Incomplete => {
                language.pick("Newer usage may be incomplete", "较新的用量可能不完整")
            }
        }
    }
}

/// 状态旁唯一的处理入口；没有需要处理的事时为空。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UsageStatusAction {
    Sync,
    Install,
}

/// 一种语言下可直接渲染的用量数据状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UsageStatusCopy {
    /// 用量库不存在时为空：原因由读取结果写明。
    pub(super) line: Option<SharedString>,
    /// 过期或同步异常，需要警示圆点。
    pub(super) warning: bool,
    pub(super) action: Option<UsageStatusAction>,
}

impl UsageStatusCopy {
    /// `zone` 是报告时区后缀，与报告截止日用同一个。
    pub(super) fn new(status: &UsageDataStatus, language: Language, zone: &str) -> Self {
        match status {
            UsageDataStatus::Missing => Self {
                line: None,
                warning: false,
                action: Some(UsageStatusAction::Install),
            },
            UsageDataStatus::Unreadable => Self {
                line: Some(SharedString::new_static(
                    language.pick("Cannot read sync records", "无法读取同步记录"),
                )),
                warning: false,
                action: None,
            },
            UsageDataStatus::Known(reading) => Self {
                line: Some(reading_line(reading, language, zone).into()),
                warning: reading.needs_sync(),
                action: reading.needs_sync().then_some(UsageStatusAction::Sync),
            },
        }
    }
}

/// 正在同步或同步异常时的一句短状态；正常结束时没有额外状态。
fn latest_run(reading: &UsageSyncReading, language: Language) -> Option<&'static str> {
    if reading.syncing() {
        return Some(language.pick("Syncing usage", "正在同步"));
    }
    UsageNotice::abnormal(reading.latest?).map(|notice| notice.text(language))
}

fn reading_line(reading: &UsageSyncReading, language: Language, zone: &str) -> String {
    let any_source = language.pick(" (any source)", "（任意来源）");
    let success = match &reading.last_success {
        LastSuccess::At(local) => format!(
            "{}{local}{zone}",
            language.pick(
                "Last successful sync (any source) ",
                "上次成功同步（任意来源）"
            )
        ),
        LastSuccess::UnknownTime => {
            format!("{}{any_source}", UsageNotice::UnknownTime.text(language))
        }
        LastSuccess::NotRecorded => {
            format!("{}{any_source}", UsageNotice::NotRecorded.text(language))
        }
    };
    // 没有成功时间时“未记录”本身已说明问题；同步异常则总要写明读数可能不完整。
    let incomplete = reading.abnormal()
        || (reading.needs_sync() && matches!(reading.last_success, LastSuccess::At(_)));
    latest_run(reading, language)
        .map(String::from)
        .into_iter()
        .chain([success])
        .chain(incomplete.then(|| UsageNotice::Incomplete.text(language).into()))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// 一种语言下可直接渲染的会话归档状态，按报告范围的首尾日期判断。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SessionArchiveCopy {
    pub(super) line: SharedString,
    /// 过期或时间未知，需要警示圆点。
    pub(super) warning: bool,
}

impl SessionArchiveCopy {
    pub(super) fn new(
        status: SessionArchiveStatus,
        clock: ReportClock,
        (since, until): (NaiveDate, NaiveDate),
        language: Language,
        zone: &str,
    ) -> Self {
        let index = match status {
            SessionArchiveStatus::Known(index) => index,
            SessionArchiveStatus::Unreadable => {
                return Self {
                    line: SharedString::new_static(language.pick(
                        "Session archive unavailable: cannot be read",
                        "会话归档不可用：无法读取",
                    )),
                    warning: false,
                };
            }
        };
        let warning = matches!(
            index.coverage(clock, since, until),
            ArchiveCoverage::Stale(_)
        );
        let line = match index {
            ArchiveIndex::Unindexed => language
                .pick("Session archive not indexed", "会话归档未索引")
                .into(),
            ArchiveIndex::TimeUnknown => language
                .pick(
                    "Session archive out of date · Last complete index time unknown",
                    "会话归档未更新 · 上次完整索引时间未知",
                )
                .into(),
            ArchiveIndex::CompletedAt(at) => format!(
                "{}{}{zone}",
                if warning {
                    language.pick(
                        "Session archive out of date · Last complete index ",
                        "会话归档未更新 · 上次完整索引 ",
                    )
                } else {
                    language.pick(
                        "Session archive last complete index ",
                        "会话归档上次完整索引 ",
                    )
                },
                archive_minute(at, clock, until)
            ),
        };
        Self {
            line: line.into(),
            warning,
        }
    }
}

// 归档可能很旧：跨年时写出年份，避免把去年的日期看成今年的。
fn archive_minute(at: DateTime<Utc>, clock: ReportClock, until: NaiveDate) -> String {
    let local = clock.local_time(at);
    let format = if local.year() == until.year() {
        "%m-%d %H:%M"
    } else {
        "%Y-%m-%d %H:%M"
    };
    local.format(format).to_string()
}
