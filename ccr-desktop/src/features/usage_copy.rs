//! 记录费用覆盖范围与上一周期对比的共用文案。用量页和运行概览读同一份，
//! 同一范围在两处给出同一结论。
use crate::locales::Language;
use ccr_app::usage::read::{PeriodChange, PreviousPeriod, PreviousSummary};
use ccr_usage::{RecordedCost, UsagePeriodSummary};

/// 记录费用读数的估算覆盖说明。
pub(super) fn cost_coverage(cost: RecordedCost, language: Language) -> &'static str {
    match cost {
        RecordedCost::Unavailable => language.pick("Estimate unavailable", "估算不可用"),
        RecordedCost::Partial(_) => language.pick("Partial estimate", "部分记录可估算"),
        RecordedCost::Mixed(_) => language.pick("Mixed pricing coverage", "估算覆盖范围待确认"),
        RecordedCost::Known(_) => language.pick("llmusage estimate", "llmusage 估算"),
    }
}

/// 上一周期的读数；没有可比的周期时返回原因。
pub(super) fn previous_summary(
    previous: &PreviousPeriod,
    language: Language,
) -> Result<&UsagePeriodSummary, &'static str> {
    Err(match previous {
        PreviousPeriod::AllHistory => {
            language.pick("Comparison requires a date range", "全历史无上一周期")
        }
        PreviousPeriod::IncompleteBounds => {
            language.pick("Incomplete comparison dates", "对比日期边界不完整")
        }
        PreviousPeriod::Bounded { summary, .. } => match summary {
            PreviousSummary::Recorded(summary) => return Ok(summary),
            PreviousSummary::NoRecords => no_previous_records(language),
            PreviousSummary::Unreadable => previous_unreadable(language),
        },
    })
}

/// 上一周期的会话数；读不到或没有会话时返回与用量指标相同的原因。
pub(super) fn previous_sessions(
    previous: Option<i64>,
    language: Language,
) -> Result<i64, &'static str> {
    match previous {
        None => Err(previous_unreadable(language)),
        Some(0) => Err(no_previous_records(language)),
        Some(count) => Ok(count),
    }
}

fn no_previous_records(language: Language) -> &'static str {
    language.pick("No records in previous period", "上一周期无记录")
}

fn previous_unreadable(language: Language) -> &'static str {
    language.pick("Previous period could not be read", "上一周期读取失败")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ChangeOutcome {
    Up(String),
    Down(String),
    Unchanged,
    /// 有上一周期读数，但算不出百分比的原因。
    Incomparable(&'static str),
}

/// 一个指标相对上一周期的变化，以及用作基数的上期读数。
pub(super) struct ChangeCopy {
    pub(super) outcome: ChangeOutcome,
    baseline: Option<String>,
    language: Language,
}

impl ChangeCopy {
    pub(super) fn count(current: i64, previous: i64, language: Language) -> Self {
        Self::new(
            PeriodChange::count(current, previous),
            Some(previous.to_string()),
            language,
        )
    }

    pub(super) fn cost(current: RecordedCost, previous: RecordedCost, language: Language) -> Self {
        let baseline = match previous {
            RecordedCost::Known(amount) => Some(format!("${amount}")),
            _ => None,
        };
        Self::new(PeriodChange::cost(current, previous), baseline, language)
    }

    fn new(change: PeriodChange, baseline: Option<String>, language: Language) -> Self {
        let outcome = match change {
            PeriodChange::ZeroBaseline => ChangeOutcome::Incomparable(
                language.pick("Previous value was zero", "上期基数为零"),
            ),
            PeriodChange::UnreliableCost => ChangeOutcome::Incomparable(
                language.pick("Cost coverage incomplete", "估算覆盖不完整"),
            ),
            PeriodChange::Percent(0.0) => ChangeOutcome::Unchanged,
            PeriodChange::Percent(percent) if percent > 0.0 => {
                ChangeOutcome::Up(magnitude(percent))
            }
            PeriodChange::Percent(percent) => ChangeOutcome::Down(magnitude(percent)),
        };
        Self {
            outcome,
            baseline,
            language,
        }
    }

    pub(super) fn text(&self) -> String {
        match &self.outcome {
            ChangeOutcome::Up(amount) => {
                format!("{} +{amount}", self.language.pick("Up", "增加"))
            }
            ChangeOutcome::Down(amount) => {
                format!("{} −{amount}", self.language.pick("Down", "下降"))
            }
            ChangeOutcome::Unchanged => self.language.pick("Unchanged 0%", "持平 0%").into(),
            ChangeOutcome::Incomparable(reason) => (*reason).into(),
        }
    }

    /// 文字结论加上期读数，供 tooltip 与无障碍标签使用。
    pub(super) fn description(&self) -> String {
        match &self.baseline {
            Some(baseline) => format!(
                "{} · {} {baseline}",
                self.text(),
                self.language.pick("Previous value", "上期读数")
            ),
            None => self.text(),
        }
    }
}

// 舍入到 0 的非零变化写“<0.1%”，不能和持平混淆。
fn magnitude(percent: f64) -> String {
    let rounded = format!("{:.1}", percent.abs());
    match rounded.strip_suffix(".0").unwrap_or(&rounded) {
        "0" => "<0.1%".into(),
        rounded => format!("{rounded}%"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_copy_never_divides_by_zero_or_hides_a_small_change() {
        for (current, previous, zh, en) in [
            (0, 0, "上期基数为零", "Previous value was zero"),
            (5, 0, "上期基数为零", "Previous value was zero"),
            (5, 5, "持平 0%", "Unchanged 0%"),
            (120, 100, "增加 +20%", "Up +20%"),
            (50, 100, "下降 −50%", "Down −50%"),
            (0, 10, "下降 −100%", "Down −100%"),
            (1005, 1000, "增加 +0.5%", "Up +0.5%"),
            (100_001, 100_000, "增加 +<0.1%", "Up +<0.1%"),
            (99_999, 100_000, "下降 −<0.1%", "Down −<0.1%"),
        ] {
            assert_eq!(
                ChangeCopy::count(current, previous, Language::Chinese).text(),
                zh
            );
            assert_eq!(
                ChangeCopy::count(current, previous, Language::English).text(),
                en
            );
        }
    }
}
