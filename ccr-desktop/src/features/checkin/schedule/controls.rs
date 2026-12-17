use super::*;
use crate::runtime::checkin::{AccountJob, MAX_JOB_TARGETS, Operation, OperationError};
use ccr_checkin::schedule::{Edit, ScheduledAttempt, Trigger};
use chrono::Timelike;
use std::time::Duration;

impl CheckinView {
    // 只在计划页可见时跟随本机日期。停用或暂停没有调度唤醒，跨日只重读页面。
    pub(in crate::features::checkin) fn watch_schedule_day(
        services: &Services,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let services = services.clone();
        let start = services.checkin_now();
        cx.spawn(async move |weak, cx| {
            let mut now = start;
            while now.date_naive() == start.date_naive() && now.offset() == start.offset() {
                let seconds = 60 - u64::from(now.second());
                cx.background_executor()
                    .timer(Duration::from_secs(seconds))
                    .await;
                now = services.checkin_now();
            }
            let _ = weak.update(cx, |this, cx| {
                if this.tab == CheckinTab::Schedule && this.observation.is_some() {
                    // 旧日已经发出的读请求不能再覆盖刚切换的日期。
                    this.busy = false;
                    this.refresh(cx);
                }
            });
        })
    }

    pub(in crate::features::checkin) fn start_schedule(
        services: &Services,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        if !services.checkin_timer_available() {
            return None;
        }
        let services = services.clone();
        let mut changed = services.observe_schedule();
        Some(cx.spawn(async move |weak, cx| {
            let mut n = 0;
            loop {
                changed.borrow_and_update();
                n += 1;
                let key = RequestKey {
                    environment: EnvironmentId::Local("application".into()),
                    platform: Platform::Claude,
                    generation: n,
                    request_id: n,
                };
                let started = services.checkin_now();
                let result = services.checkin_tick(key).await;
                if matches!(result, Err(OperationError::Busy)) {
                    let mut idle = services.observe_checkin();
                    if idle.wait_for(|s| !s.busy).await.is_err() {
                        break;
                    }
                    continue;
                }
                if weak
                    .update(cx, |this, cx| {
                        if this.schedule_error != result.err() {
                            this.schedule_error = result.err();
                            if this.tab == CheckinTab::Schedule {
                                cx.notify();
                            }
                        }
                        // 空唤醒没有任务回执。跨日、恢复或跨过截止分钟同样要更新正在查看的预览。
                        let now = services.checkin_now();
                        if this.tab == CheckinTab::Schedule
                            && this.observation.is_some()
                            && !this.busy
                            && !this.operation.busy
                            && this.current_preview().is_some_and(|p| {
                                p.now.date_naive() != now.date_naive()
                                    || p.recheck_at.is_some_and(|at| at <= now.to_utc())
                                    || p.now.hour() != now.hour()
                                    || p.now.minute() != now.minute()
                                    || p.now.offset() != now.offset()
                            })
                        {
                            this.refresh(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
                let wait = match result {
                    Ok(Some(delay)) => delay,
                    Ok(None) => {
                        if changed.changed().await.is_err() {
                            break;
                        }
                        continue;
                    }
                    Err(_) => Duration::from_secs(300),
                };
                let until = started.to_utc() + wait;
                let offset = *started.offset();
                // 长等待只核对系统时钟，不读库或重绘。系统休眠后单调计时器可能未推进。
                while let Ok(left) = (until - services.checkin_now().to_utc()).to_std() {
                    if left.is_zero() {
                        break;
                    }
                    let timer = cx
                        .background_executor()
                        .timer(left.min(Duration::from_secs(60)));
                    tokio::select! {
                        _=timer=>{
                            if *services.checkin_now().offset()!=offset {break;}
                        }
                        _=changed.changed()=>break,
                    }
                }
            }
        }))
    }

    pub(super) fn attempt(&self, run: &ScheduledAttempt, cx: &App) -> String {
        let result = if run.already {
            text(cx, "Already checked in", "已签到")
        } else {
            status::label(run.result, cx)
        };
        let who = self
            .rows()
            .iter()
            .find(|a| a.id == run.account)
            .map(|a| identity(a, cx))
            .unwrap_or_else(|| text(cx, "Unavailable account", "账户不可用").into());
        let mut line = format!(
            "{} · {who} · {result}",
            run.at.with_timezone(&Local).format("%Y-%m-%d %H:%M %:z")
        );
        if let Some(code) = run.reason {
            if let Some(advice) = status::advice(Some(code), cx) {
                line.push_str(&format!(" · {advice}"));
            }
            line.push_str(&format!(" ({code})"));
        }
        line
    }

    pub(super) fn run_controls(&self, plan: &Preview, cx: &mut Context<Self>) -> Div {
        let enabled = plan.book.global().enabled;
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(
                self.origin_control(
                    "schedule-toggle",
                    semantics::ghost_button(
                        Button::new("schedule-toggle")
                            .label(if enabled {
                                text(cx, "Turn off auto check-in", "关闭自动签到")
                            } else {
                                text(cx, "Enable auto check-in", "开启自动签到")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(current) = this.current_preview() {
                                    let mut global = current.book.global().clone();
                                    global.enabled = !global.enabled;
                                    this.focus_control("schedule-toggle");
                                    this.start(
                                        Operation::Schedule(current, Edit::Global(global)),
                                        cx,
                                    );
                                }
                            })),
                        self.operation.busy || self.busy,
                        false,
                        cx,
                    ),
                ),
            );
        if let Some(err) = self.schedule_error {
            controls = controls.child(operations::warning(
                "schedule-execution-error",
                operations::error(cx, err),
            ));
        }
        if !enabled || !self.services.checkin_timer_available() {
            return controls;
        }
        let paused = self.operation.schedule_paused;
        controls = controls.child(
            self.origin_control(
                "schedule-pause",
                semantics::ghost_button(
                    Button::new("schedule-pause")
                        .label(if paused {
                            text(cx, "Resume", "恢复")
                        } else {
                            text(cx, "Pause until restart", "暂停至重启")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.services
                                .pause_checkins(!this.operation.schedule_paused);
                            this.focus_control("schedule-pause");
                            cx.notify();
                        })),
                    false,
                    false,
                    cx,
                ),
            ),
        );
        if paused {
            return controls;
        }
        let ready = self
            .rows()
            .iter()
            .filter(|row| plan.permit(&row.id, Trigger::RunNow).is_some())
            .take(MAX_JOB_TARGETS + 1)
            .count();
        if ready > MAX_JOB_TARGETS {
            controls = controls.child(operations::warning(
                "schedule-run-limit",
                operations::error(cx, OperationError::TooManyTargets),
            ));
        }
        controls.child(
            self.origin_control(
                "schedule-run-now",
                semantics::ghost_button(
                    Button::new("schedule-run-now")
                        .label(text(cx, "Run now", "立即执行"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(data) = this.data() else { return };
                            match AccountJob::scheduled(data, Trigger::RunNow) {
                                Ok(Some(job)) => {
                                    let notice = format!(
                                        "{} · {}",
                                        text(
                                            cx,
                                            "Run participating accounts now",
                                            "立即签到参与账户"
                                        ),
                                        job.targets.len()
                                    );
                                    this.confirm_entry(
                                        Operation::Job(job),
                                        notice,
                                        "schedule-run-now",
                                        cx,
                                    );
                                }
                                other => {
                                    this.schedule_error =
                                        Some(other.err().unwrap_or(OperationError::TargetsChanged));
                                    cx.notify();
                                }
                            }
                        })),
                    self.operation.busy || self.busy || !(1..=MAX_JOB_TARGETS).contains(&ready),
                    false,
                    cx,
                ),
            ),
        )
    }
}
