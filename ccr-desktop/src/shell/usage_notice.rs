//! Sidebar reminder that the local usage data is out of date or its last import failed.
//!
//! 读取在后台进行，只有提示本身变化时才让侧栏重绘；日期变化而提示不变时不重绘。
use super::Shell;
use crate::{
    features::{
        data_status::{UsageNotice, UsageReloaded},
        insights::InsightsView,
        overview::OverviewView,
    },
    runtime::{
        Services,
        insights::{InsightsError, InsightsRequests, data_status::UsageDataStatus},
    },
};
use ccr_app::runtime::{Completion, EnvironmentId, Platform, RequestKey, TaskEvent};
use gpui_kit::{AppContext, Context, Entity, FocusHandle, Subscription, Task};

pub(super) struct UsageNoticeWatch {
    requests: InsightsRequests,
    pub(super) current: Option<UsageNotice>,
    /// 提示链接的焦点；提示消失时焦点要交还给执行环境按钮。
    pub(super) focus: FocusHandle,
    pub(super) generation: u64,
    /// 最近一次有结果的读取；测试据此判断读取是否结束。
    #[cfg(test)]
    settled: u64,
    read: Option<Task<()>>,
    _imports: Task<()>,
    _reloads: [Subscription; 2],
}

impl UsageNoticeWatch {
    pub(super) fn new(
        services: &Services,
        overview: &Entity<OverviewView>,
        insights: &Entity<InsightsView>,
        cx: &mut Context<Shell>,
    ) -> Self {
        let requests = InsightsRequests::new(services);
        Self {
            _imports: watch_imports(&requests, cx),
            _reloads: [
                cx.subscribe(overview, |this, _, _: &UsageReloaded, cx| {
                    this.refresh_usage_notice(cx)
                }),
                cx.subscribe(insights, |this, _, _: &UsageReloaded, cx| {
                    this.refresh_usage_notice(cx)
                }),
            ],
            requests,
            current: None,
            focus: cx.focus_handle(),
            generation: 0,
            #[cfg(test)]
            settled: 0,
            read: None,
        }
    }

    #[cfg(test)]
    pub(super) fn settled(&self) -> bool {
        self.settled == self.generation
    }
}

/// 本应用启动的导入开始、结束时各重读一次；进度更新不触发读取。
fn watch_imports(requests: &InsightsRequests, cx: &mut Context<Shell>) -> Task<()> {
    let mut updates = requests.observe_import();
    cx.spawn(async move |weak, cx| {
        let mut importing = false;
        while updates.changed().await.is_ok() {
            cx.background_executor()
                .timer(ccr_app::runtime::PROGRESS_INTERVAL)
                .await;
            let active = updates.borrow_and_update().status.active();
            if active && importing {
                continue;
            }
            importing = active;
            if weak
                .update(cx, |this, cx| this.refresh_usage_notice(cx))
                .is_err()
            {
                break;
            }
        }
    })
}

impl Shell {
    /// Read the usage data status again. Remote environments show no local reminder.
    pub(super) fn refresh_usage_notice(&mut self, cx: &mut Context<Self>) {
        let watch = &mut self.usage_notice;
        watch.generation += 1;
        watch.read = None;
        let generation = watch.generation;
        let environment = self.active_environment.id.clone();
        if !matches!(environment, EnvironmentId::Local(_)) {
            self.show_usage_notice(None, cx);
            return;
        }
        // 启动时先等偏好确定执行环境，再读本机状态。
        if !self.preferences_loaded {
            return;
        }
        let key = RequestKey {
            environment,
            platform: Platform::Claude,
            generation,
            request_id: generation,
        };
        // 队列已满时保留现有提示，等下一次更新。
        let Ok(mut subscription) = self.usage_notice.requests.load_usage_status(key) else {
            return;
        };
        self.usage_notice.read = Some(cx.spawn(async move |weak, cx| {
            while let Some(event) = subscription.next().await {
                if let TaskEvent::Terminal(result) = event {
                    let _ = weak.update(cx, |this, cx| {
                        this.receive_usage_notice(generation, result.as_ref(), cx);
                    });
                    break;
                }
            }
        }));
    }

    /// 只认最后一次读取；读取没有结果时保留现有提示，与概览页头保留上一次状态一致。
    pub(super) fn receive_usage_notice(
        &mut self,
        generation: u64,
        result: &Completion<UsageDataStatus, InsightsError>,
        cx: &mut Context<Self>,
    ) {
        if self.usage_notice.generation != generation {
            return;
        }
        #[cfg(test)]
        {
            self.usage_notice.settled = generation;
        }
        if let Completion::Success(status) = result {
            self.show_usage_notice(UsageNotice::new(status), cx);
        }
    }

    fn show_usage_notice(&mut self, notice: Option<UsageNotice>, cx: &mut Context<Self>) {
        if self.usage_notice.current == notice {
            return;
        }
        self.usage_notice.current = notice;
        let sidebar = self.sidebar.entity_id();
        let app: &mut gpui_kit::App = cx;
        app.notify(sidebar);
        if notice.is_none() {
            // 链接即将移除；焦点若还在上面，键盘操作会失去落点。
            let window = self.active_environment.window;
            let link = self.usage_notice.focus.clone();
            let trigger = self.active_environment.trigger_focus.clone();
            cx.defer(move |cx| {
                let _ = cx.update_window(window, |_, window, cx| {
                    if link.is_focused(window) {
                        window.focus(&trigger, cx);
                    }
                });
            });
        }
    }
}
