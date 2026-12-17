//! Local notification channel. Only fixed, translated copy crosses the OS boundary.
use super::*;
use ccr_checkin::notifications::Message;
use tokio::sync::{broadcast, mpsc};
#[cfg(windows)]
mod windows;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum Delivery {
    Requested,
    Denied,
    Restricted,
    Unavailable,
    Failed,
}

impl Delivery {
    pub(crate) fn label(self, cx: &gpui_kit::App) -> &'static str {
        match self {
            Self::Requested => text(
                cx,
                "Requested · delivery unverified",
                "已请求 · 送达情况未验证",
            ),
            Self::Denied => text(
                cx,
                "Permission denied · read messages here",
                "系统拒绝权限 · 可在此查看消息",
            ),
            Self::Restricted => text(
                cx,
                "Suppressed by system · read messages here",
                "受系统限制 · 可在此查看消息",
            ),
            Self::Unavailable => text(
                cx,
                "Unavailable · read messages here",
                "系统通知不可用 · 可在此查看消息",
            ),
            Self::Failed => text(
                cx,
                "Request failed · read messages here",
                "请求失败 · 可在此查看消息",
            ),
        }
    }
}

fn body(message: Message, cx: &gpui_kit::App) -> &'static str {
    match message {
        Message::Daily => text(
            cx,
            "Daily summary available. Open CCR for details.",
            "每日汇总已生成，请在 CCR 查看。",
        ),
        Message::Completed => text(
            cx,
            "Task complete. Open CCR for details.",
            "任务已完成，请在 CCR 查看。",
        ),
        Message::Failed => text(
            cx,
            "A task has failures. Open CCR for details.",
            "任务中有失败项，请在 CCR 查看。",
        ),
        Message::Low => text(
            cx,
            "Low balance. Open CCR for details.",
            "余额偏低，请在 CCR 查看。",
        ),
        Message::Unconfirmed => text(
            cx,
            "Confirmation needed. Open CCR for details.",
            "有结果待确认，请在 CCR 查看。",
        ),
    }
}

#[cfg_attr(not(any(test, windows)), allow(dead_code))]
pub(crate) struct Open {
    event: String,
    sender: mpsc::UnboundedSender<String>,
}

impl Open {
    #[cfg_attr(not(any(test, windows)), allow(dead_code))]
    pub(crate) fn activate(self) {
        let _ = self.sender.send(self.event);
    }
}

pub(crate) trait Channel {
    fn request(&mut self, title: &str, body: &str, open: Open) -> Delivery;
}

pub(super) struct Notifications {
    channel: Option<Box<dyn Channel>>,
    pub(super) pending: Option<(u64, String)>,
    _requests: gpui_kit::Task<()>,
}

impl Notifications {
    pub(super) fn new(services: &Services, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let mut requests = services.subscribe_notifications();
        let (sender, mut opens) = mpsc::unbounded_channel();
        let task = cx.spawn_in(window, async move |weak, cx| {
            loop {
                let result = tokio::select! {
                    request = requests.recv() => weak.update_in(cx, |shell, _, cx| {
                        let status = match request {
                            Ok(request) => {
                                let open = Open { event: request.id, sender: sender.clone() };
                                shell.notifications.channel.as_mut().map_or(Delivery::Unavailable, |channel| {
                                    let title = text(cx, "CCR · Check-ins", "CCR · 签到管理");
                                    channel.request(title, body(request.message, cx), open)
                                })
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => Delivery::Failed,
                            Err(broadcast::error::RecvError::Closed) => return false,
                        };
                        shell.checkin.update(cx, |view, cx| view.delivery_status(status, cx));
                        true
                    }),
                    id = opens.recv() => weak.update_in(cx, |shell, window, cx| {
                        let Some(id) = id else {return false};
                        if !shell.preferences_closing {
                            shell.activate_notification(window, cx);
                            shell.go(Destination::Checkin, Lens::Primary, window, cx);
                            if let Some(decision) = &shell.navigation_decision {
                                shell.notifications.pending = Some((decision.generation, id));
                            } else {
                                shell.show_message(id, window, cx);
                            }
                        }
                        true
                    }),
                };
                if !matches!(result, Ok(true)) { break; }
            }
        });
        #[cfg(windows)]
        let channel = if cfg!(test) || services.is_fixture() {
            None
        } else {
            windows::Native::for_window(window)
        };
        #[cfg(not(windows))]
        let channel = None;
        Self {
            channel,
            pending: None,
            _requests: task,
        }
    }
}

impl Shell {
    pub(super) fn show_message(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.checkin
            .update(cx, |view, cx| view.activate_notice(id, window, cx));
    }

    #[cfg(test)]
    pub(crate) fn set_notice_channel(&mut self, channel: Box<dyn Channel>) {
        self.notifications.channel = Some(channel);
    }
}
