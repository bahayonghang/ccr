//! 用量数据状态的共用文案。各表面读同一份状态，也用同一份文字。
use crate::{
    locales::Language,
    runtime::insights::data_status::{LastSuccess, UsageDataStatus, UsageSyncReading},
};
use ccr_usage::SyncRunState;
use gpui_kit::SharedString;

/// 一个页面刚重新读取了用量；侧栏提示随之重读数据状态。
pub(crate) struct UsageReloaded;

/// 用量数据过期或同步异常时的短提示。文字取自页头状态行，不带日期。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UsageNotice {
    /// 最近一次同步没有正常完成。
    Abnormal(SyncRunState),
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
        Some(match (reading.latest, &reading.last_success) {
            (Some(run), _) if reading.abnormal() => Self::Abnormal(run),
            (_, LastSuccess::NotRecorded) => Self::NotRecorded,
            (_, LastSuccess::UnknownTime) => Self::UnknownTime,
            (_, LastSuccess::At(_)) => Self::Incomplete,
        })
    }

    pub(crate) fn text(self, language: Language) -> &'static str {
        match self {
            Self::Abnormal(run) => run_text(run, language).unwrap_or_default(),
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
pub(super) fn latest_run(reading: &UsageSyncReading, language: Language) -> Option<&'static str> {
    run_text(reading.latest?, language)
}

fn run_text(run: SyncRunState, language: Language) -> Option<&'static str> {
    Some(match run {
        SyncRunState::Succeeded => return None,
        SyncRunState::Running => language.pick("Syncing usage", "正在同步"),
        SyncRunState::Interrupted => {
            language.pick("Last sync did not finish normally", "上次同步未正常结束")
        }
        SyncRunState::Failed => language.pick("Last sync failed", "上次同步失败"),
        SyncRunState::Aborted => language.pick("Last sync was aborted", "上次同步已中止"),
    })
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
