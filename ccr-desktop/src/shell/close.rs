//! Main-window close guard. Cleanup remains owned by the app's quit/final join.
use crate::locales::text;
use gpui_kit::component::{
    ActiveTheme, WindowExt,
    button::{Button, ButtonVariants},
    dialog::{Cancel, Confirm, DialogClose, DialogEntrance, DialogFooter},
};
use gpui_kit::{
    App, AppContext, InteractiveElement, KeyBinding, ParentElement, Styled, Window, div,
};
use std::{cell::Cell, rc::Rc};

gpui_kit::actions!(ccr, [Quit]);

type FinishClose = dyn Fn(&mut Window, &mut App);

#[derive(Clone)]
pub(super) struct CloseGuard {
    pending: Rc<Cell<bool>>,
    pub confirm: Rc<Cell<bool>>,
    finish: Rc<FinishClose>,
}

// gpui-pre 0.3.15 的静态 `KeyBinding::new` 不再解析 `secondary-` 别名（会 panic），按平台写出等价修饰键。
#[cfg(target_os = "macos")]
const QUIT_KEYSTROKE: &str = "cmd-q";
#[cfg(not(target_os = "macos"))]
const QUIT_KEYSTROKE: &str = "ctrl-q";

pub(super) fn install(
    window: &Window,
    cx: &mut App,
    finish: impl Fn(&mut Window, &mut App) + 'static,
) -> CloseGuard {
    // Kit's Dialog Enter binding otherwise confirms even while Cancel is focused.
    cx.bind_keys([KeyBinding::new("enter", Cancel, Some("CcrQuitCancel"))]);
    cx.bind_keys([KeyBinding::new(QUIT_KEYSTROKE, Quit, None)]);
    cx.set_menus(vec![gpui_kit::Menu::new("CCR").items([
        gpui_kit::MenuItem::action(text(cx, "Quit CCR", "退出 CCR"), Quit),
    ])]);
    let guard = CloseGuard {
        pending: Rc::new(Cell::new(false)),
        confirm: Rc::new(Cell::new(true)),
        finish: Rc::new(finish),
    };
    let action_guard = guard.clone();
    let handle = window.window_handle();
    cx.on_action(move |_: &Quit, cx| {
        let guard = action_guard.clone();
        cx.defer(move |cx| {
            let _ = cx.update_window(handle, |_, window, cx| guard.request(window, cx));
        });
    });
    guard
}

impl CloseGuard {
    pub fn is_pending(&self) -> bool {
        self.pending.get()
    }

    pub fn request(&self, window: &mut Window, cx: &mut App) {
        if self.should_close(window, cx) {
            window.remove_window();
        }
    }

    fn should_close(&self, window: &mut Window, cx: &mut App) -> bool {
        if self.pending.replace(true) {
            return false;
        }
        if !self.confirm.get() {
            (self.finish)(window, cx);
            return false;
        }
        let pending = self.pending.clone();
        let finish = self.finish.clone();
        let finishing = Rc::new(Cell::new(false));
        let opening = Rc::new(Cell::new(true));
        let initial_focus = Cell::new(true);
        let quit_focus = cx.focus_handle();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                let active = opening.clone();
                let focus = window.focused(cx);
                // Enter Cancel only after this opening's buttons have mounted.
                // An old callback must not steal focus after dismissal or input.
                window.on_next_frame(move |window, cx| {
                    if active.get() && focus.is_some_and(|focus| focus.is_focused(window)) {
                        window.focus_next(cx);
                    }
                });
            }
            let confirmed = pending.clone();
            let dismissed = pending.clone();
            let opening = opening.clone();
            let permitted = quit_focus.clone();
            let clicked = quit_focus.clone();
            let finish = finish.clone();
            let accepted = finishing.clone();
            let finishing = finishing.clone();
            dialog
                .title(text(cx, "Quit CCR?", "退出 CCR？"))
                .description(text(
                    cx,
                    "Unsaved changes will be lost. The app will request cancellation of running tasks and wait for them to finish.",
                    "未保存的更改将丢失。退出时会请求取消运行中的任务，并等待它们结束。",
                ))
                .footer(
                    DialogFooter::new()
                        .child(div().key_context("CcrQuitCancel").child(
                            DialogClose::new().child(
                                Button::new("cancel")
                                    .label(text(cx, "Keep working", "继续使用")),
                            ),
                        ))
                        // Kit 的按钮自行消费 Enter；不能只靠父元素接收冒泡的鼠标点击。
                        .child(
                            Button::new("ok")
                                .label(text(cx, "Quit", "退出"))
                                .primary()
                                .track_focus(&quit_focus)
                                .on_click(move |_, window, cx| {
                                    window.focus(&clicked, cx);
                                    clicked.dispatch_action(&Confirm { secondary: false }, window, cx);
                                }),
                        ),
                )
                .bg(cx.theme().popover)
                // 保留 Kit 对话框阴影与 scrim；不做整面透明度淡入淡出（默认 SlideDown 固定 250ms）。
                .entrance(DialogEntrance::None)
                .on_ok(move |_, window, cx| {
                    // A generic Enter can arrive while the modal root still has
                    // focus, before Cancel's first frame. That is a safe cancel.
                    if confirmed.get() && permitted.is_focused(window) {
                        accepted.set(true);
                        finish(window, cx);
                    }
                    true
                })
                .on_close(move |_, _, _| {
                    opening.set(false);
                    // Dialog completion may precede the final preference write.
                    // Only dismissal reopens the close guard for another request.
                    if !finishing.get() {
                        dismissed.set(false);
                    }
                })
        });
        false
    }
}
