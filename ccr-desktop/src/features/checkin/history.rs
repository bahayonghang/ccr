//! Read results belong to the query that requested them. Returning from an
//! account editor or detail restores the record page and its invoking button.
use super::*;
use crate::runtime::checkin::{
    AccountHistory, HistoryQuery, HistoryResult, RecordPage, RecordQuery, RecordTarget,
};
use chrono::{Datelike, Local, NaiveDate};
use gpui_kit::component::input::Input;

mod calendar;
mod records;
mod target;

pub(super) struct HistoryUi {
    filter: RecordQuery,
    picker: Option<records::Pick>,
    keyword: Entity<InputState>,
    dates: [Entity<InputState>; 2],
    invalid_dates: bool,
    _changed: [Subscription; 3],
    pub(super) month: NaiveDate,
    trend_days: u32,
    range_editor: bool,
    range_invalid: bool,
    month_field: Entity<InputState>,
    days_field: Entity<InputState>,
    selected_day: Option<NaiveDate>,
    show_values: bool,
    daily_focus: Vec<FocusHandle>,
    pub(super) show_samples: bool,
    generation: u64,
    active: Option<HistoryQuery>,
    records: Option<(RecordQuery, Result<Option<RecordPage>, CheckinError>)>,
    detail: Option<(HistoryQuery, Result<Option<AccountHistory>, CheckinError>)>,
    task: Option<Task<()>>,
    navigation: Option<Task<()>>,
    navigation_failed: bool,
    reasons: std::collections::HashMap<String, FocusHandle>,
    export_request: u64,
    export_task: Option<Task<()>>,
    export_status: Option<Result<usize, crate::runtime::checkin::OperationError>>,
}

fn record_search_hint(cx: &App) -> &'static str {
    text(
        cx,
        "Search account, provider or message",
        "搜索账户、提供商或消息",
    )
}

impl HistoryUi {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CheckinView>) -> Self {
        let hint = record_search_hint(cx);
        let keyword = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let changed = cx.subscribe(&keyword, |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().trim().to_owned();
                if this.history.filter.keyword != value {
                    this.history.filter.keyword = value;
                    this.history.filter.page = 1;
                    cx.notify();
                }
            }
        });
        let today = Local::now().date_naive();
        let dates = std::array::from_fn(|_| {
            cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"))
        });
        let [from, through] = dates.each_ref().map(|field| {
            cx.subscribe(field, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.history.update_dates(cx);
                    cx.notify();
                }
            })
        });
        Self {
            picker: None,
            filter: RecordQuery::default(),
            keyword,
            dates,
            invalid_dates: false,
            _changed: [changed, from, through],
            month: today.with_day(1).unwrap_or(today),
            trend_days: 0,
            range_editor: false,
            range_invalid: false,
            month_field: cx.new(|cx| InputState::new(window, cx)),
            days_field: cx.new(|cx| InputState::new(window, cx)),
            selected_day: None,
            show_values: false,
            daily_focus: Vec::new(),
            show_samples: false,
            generation: 0,
            active: None,
            records: None,
            detail: None,
            task: None,
            navigation: None,
            navigation_failed: false,
            reasons: Default::default(),
            export_request: 0,
            export_task: None,
            export_status: None,
        }
    }

    fn update_dates(&mut self, cx: &App) {
        let [from, through] = self.dates.each_ref().map(|field| {
            let input = field.read(cx).value();
            let input = input.trim();
            if input.is_empty() {
                return Ok(None);
            }
            input
                .parse::<NaiveDate>()
                .ok()
                .filter(|date| date.to_string() == input && input.len() == 10)
                .map(Some)
                .ok_or(())
        });
        self.invalid_dates = true;
        if let (Ok(from), Ok(through)) = (from, through)
            && !matches!((from, through), (Some(a), Some(b)) if a > b)
        {
            self.invalid_dates = false;
            self.filter.from = from;
            self.filter.through = through;
            self.filter.page = 1;
        }
    }

    pub(super) fn update_language(&mut self, window: &mut Window, cx: &mut Context<CheckinView>) {
        let hint = record_search_hint(cx);
        self.keyword
            .update(cx, |input, cx| input.set_placeholder(hint, window, cx));
    }

    pub(super) fn invalidate(&mut self) {
        self.reasons.clear();
        self.navigation = None;
        self.navigation_failed = false;
        self.records = None;
        self.detail = None;
        self.active = None;
        self.task = None;
        self.export_request += 1;
        self.export_task = None;
        self.export_status = None;
    }

    pub(super) fn waiting_for_records(&self) -> bool {
        !self.invalid_dates && self.records.as_ref().is_none_or(|(q, _)| q != &self.filter)
    }

    pub(super) fn reset_detail(&mut self) {
        self.detail = None;
        self.selected_day = None;
        self.daily_focus.clear();
        self.range_editor = false;
    }
}

impl CheckinView {
    pub(super) fn record_target_for(&self, id: &str) -> Option<RecordTarget> {
        self.rows().iter().find(|row| row.id == id)?.record_target()
    }

    pub(super) fn open_records(
        &mut self,
        account: Option<RecordTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_tab(CheckinTab::Records, window, cx);
        self.clear_record_filters(window, cx);
        self.history.filter.account = account;
    }

    fn clear_record_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.picker = None;
        self.history.filter = RecordQuery::default();
        self.history.invalid_dates = false;
        self.history.export_status = None;
        for field in [
            &self.history.keyword,
            &self.history.dates[0],
            &self.history.dates[1],
        ] {
            field.update(cx, |s, cx| s.set_value("", window, cx));
        }
        cx.notify();
    }

    fn current_detail_query(&self) -> Option<HistoryQuery> {
        Some(HistoryQuery::Account {
            through: self.data()?.overview.through(),
            target: self.record_target_for(self.selected.as_ref()?)?,
            month: self.history.month,
            trend_days: self.history.trend_days,
        })
    }

    pub(super) fn detail_replaced(&self) -> bool {
        matches!(&self.history.detail, Some((q, Ok(None))) if Some(q) == self.current_detail_query().as_ref())
    }

    pub(super) fn read_visible_history(&mut self, cx: &mut Context<Self>) {
        let detail = self.current_detail_query();
        let state = &mut self.history;
        // 双栏共用后台读取通道。详情已有对应结果后，继续处理左侧流水的翻页和筛选。
        let desired = if self.editor.is_some()
            || !matches!(self.snapshot, Some(CheckinSnapshot::Accounts(_)))
        {
            None
        } else if detail.is_some() && state.detail.as_ref().map(|(q, _)| q) != detail.as_ref() {
            detail
        } else if self.tab == CheckinTab::Records && !state.invalid_dates {
            Some(HistoryQuery::Records(state.filter.clone()))
        } else {
            None
        };
        if state.active == desired {
            return;
        }
        state.navigation = None;
        state.navigation_failed = false;
        state.task = None;
        state.active = desired.clone();
        let Some(query) = desired else { return };
        if match &query {
            HistoryQuery::Records(q) => state.records.as_ref().is_some_and(|(k, _)| k == q),
            HistoryQuery::Account { .. } => state.detail.as_ref().is_some_and(|(k, _)| k == &query),
        } {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        state.generation = generation;
        let key = RequestKey {
            environment: EnvironmentId::Local("checkin-history".into()),
            platform: Platform::Claude,
            generation: self.generation,
            request_id: self.generation,
        };
        match self.services.checkin_history_request(key, query.clone()) {
            Ok(mut sub) => {
                state.task = Some(cx.spawn(async move |weak, cx| {
                    while let Some(event) = sub.next().await {
                        if let TaskEvent::Terminal(result) = event {
                            let _ = weak.update(cx, |this, cx| {
                                if this.history.generation == generation
                                    && this.history.active.as_ref() == Some(&query)
                                {
                                    this.finish_history(
                                        query,
                                        match result.as_ref() {
                                            Completion::Success(v) => Ok(v.clone()),
                                            Completion::Failed(e)
                                            | Completion::CleanupFailed(e) => Err(*e),
                                            _ => Err(CheckinError::Storage),
                                        },
                                        cx,
                                    );
                                    cx.notify();
                                }
                            });
                            break;
                        }
                    }
                }));
            }
            Err(_) => self.finish_history(query, Err(CheckinError::Storage), cx),
        }
    }

    fn finish_history(
        &mut self,
        query: HistoryQuery,
        result: Result<HistoryResult, CheckinError>,
        cx: &App,
    ) {
        match query {
            HistoryQuery::Records(q) => {
                self.history.reasons.clear();
                if let Ok(HistoryResult::Records(Some(page))) = &result {
                    for row in &page.rows {
                        self.history
                            .reasons
                            .insert(row.id.clone(), cx.focus_handle().tab_stop(true));
                    }
                }
                self.history.records = Some((
                    q,
                    result.and_then(|v| match v {
                        HistoryResult::Records(page) => Ok(page),
                        _ => Err(CheckinError::Storage),
                    }),
                ));
            }
            HistoryQuery::Account { .. } => {
                self.history.daily_focus.clear();
                if let Ok(HistoryResult::Account(Some(history))) = &result {
                    self.history
                        .daily_focus
                        .resize_with(history.days.len(), || cx.focus_handle().tab_stop(true));
                }
                self.history.detail = Some((
                    query,
                    result.and_then(|v| match v {
                        HistoryResult::Account(data) => Ok(data),
                        _ => Err(CheckinError::Storage),
                    }),
                ));
            }
        }
    }
}

fn note(id: impl Into<SharedString>, value: impl Into<SharedString>) -> impl IntoElement {
    let value = value.into();
    div()
        .id(id.into())
        .test_support()
        .aria_label(value.clone())
        .child(value)
}
