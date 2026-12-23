//! 用量数据状态的共用文案。各表面读同一份状态，也用同一份文字。
use crate::{
    locales::Language,
    runtime::insights::data_status::{LastSuccess, UsageDataStatus, UsageSyncReading},
};
use ccr_usage::SyncRunState;
use gpui_kit::SharedString;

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
    Some(match reading.latest? {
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
    let success = match &reading.last_success {
        LastSuccess::At(local) => format!(
            "{}{local}{zone}",
            language.pick(
                "Last successful sync (any source) ",
                "上次成功同步（任意来源）"
            )
        ),
        LastSuccess::UnknownTime => language
            .pick(
                "Sync time unreadable (any source)",
                "同步时间不可读（任意来源）",
            )
            .into(),
        LastSuccess::NotRecorded => language
            .pick(
                "No successful sync recorded (any source)",
                "未记录成功同步（任意来源）",
            )
            .into(),
    };
    // 没有成功时间时“未记录”本身已说明问题；同步异常则总要写明读数可能不完整。
    let incomplete = reading.abnormal()
        || (reading.needs_sync() && matches!(reading.last_success, LastSuccess::At(_)));
    latest_run(reading, language)
        .map(String::from)
        .into_iter()
        .chain([success])
        .chain(incomplete.then(|| {
            language
                .pick("Newer usage may be incomplete", "较新的用量可能不完整")
                .into()
        }))
        .collect::<Vec<_>>()
        .join(" · ")
}
