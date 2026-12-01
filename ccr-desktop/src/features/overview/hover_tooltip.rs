//! Single-container dynamic hover tooltip controller for canvas-rendered charts and grids.
//!
//! 替代成百上千个子元素各自注册 `.tooltip(...)`（每个会插入 hitbox 并挂载 4 个每帧鼠标/滚轮监听器），
//! 改为在整块画布上仅注册 1 个 hitbox 与 4 个监听器，按指针坐标 O(1) 反算命中项并复用
//! `gpui_kit::component::tooltip::Tooltip` 外观与 500ms 延迟行为。
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    AnyTooltip, App, Bounds, DispatchPhase, Hitbox, HitboxBehavior, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, Pixels, Point, ScrollWheelEvent, SharedString, Task, Window,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Matches `gpui-pre`'s `DEFAULT_TOOLTIP_SHOW_DELAY`.
const TOOLTIP_SHOW_DELAY: Duration = Duration::from_millis(500);

/// Coordinate hit-tester returning a stable item key and localized tooltip text.
pub(super) type HitTestFn = dyn Fn(Bounds<Pixels>, Point<Pixels>) -> Option<(u64, SharedString)>;

/// Per-canvas hover tooltip state owned by `OverviewView`.
#[derive(Clone, Default)]
pub(super) struct HoverTooltipController {
    state: Rc<RefCell<HoverTooltipState>>,
}

#[derive(Default)]
enum HoverTooltipState {
    #[default]
    Idle,
    Waiting {
        key: u64,
        _task: Task<()>,
    },
    Visible {
        key: u64,
        tooltip: AnyTooltip,
    },
}

enum MoveAction {
    None,
    Clear,
    SwitchNow(u64, SharedString),
    Schedule(u64, SharedString),
}

impl HoverTooltipController {
    /// Clears any pending or visible tooltip. Returns `true` if a visible tooltip was dismissed.
    pub(super) fn clear(&self) -> bool {
        let prev = std::mem::take(&mut *self.state.borrow_mut());
        matches!(prev, HoverTooltipState::Visible { .. })
    }

    /// Inserts one hitbox for the canvas bounds and re-submits any active tooltip during prepaint.
    pub(super) fn prepaint(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) -> (Hitbox, Bounds<Pixels>) {
        let visible_bounds = bounds.intersect(&window.content_mask().bounds);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let active = {
            let mut state = self.state.borrow_mut();
            match &*state {
                HoverTooltipState::Visible { tooltip, .. } => {
                    if !window.last_input_was_keyboard()
                        && visible_bounds.contains(&window.mouse_position())
                    {
                        Some(tooltip.clone())
                    } else {
                        *state = HoverTooltipState::Idle;
                        None
                    }
                }
                _ => None,
            }
        };
        if let Some(tooltip) = active {
            let _ = window.set_tooltip(tooltip);
        }
        (hitbox, visible_bounds)
    }

    /// Binds one set of mouse/wheel listeners on the window for O(1) coordinate tooltip hit-testing.
    pub(super) fn register_listeners(
        &self,
        bounds: Bounds<Pixels>,
        visible_bounds: Bounds<Pixels>,
        hitbox: Hitbox,
        hit_test: Rc<HitTestFn>,
        window: &mut Window,
    ) {
        let controller = self.clone();
        let move_hit_test = Rc::clone(&hit_test);
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            if !hitbox.is_hovered(window) || !visible_bounds.contains(&event.position) {
                if controller.clear() {
                    window.refresh();
                }
                return;
            }
            let hit = move_hit_test(bounds, event.position);
            let action = {
                let state = controller.state.borrow();
                match (&*state, hit) {
                    (HoverTooltipState::Idle, None) => MoveAction::None,
                    (_, None) => MoveAction::Clear,
                    (HoverTooltipState::Waiting { key, .. }, Some((new_key, _)))
                        if *key == new_key =>
                    {
                        MoveAction::None
                    }
                    (HoverTooltipState::Visible { key, .. }, Some((new_key, _)))
                        if *key == new_key =>
                    {
                        MoveAction::None
                    }
                    (HoverTooltipState::Visible { .. }, Some((new_key, detail))) => {
                        MoveAction::SwitchNow(new_key, detail)
                    }
                    (
                        HoverTooltipState::Idle | HoverTooltipState::Waiting { .. },
                        Some((new_key, detail)),
                    ) => MoveAction::Schedule(new_key, detail),
                }
            };
            match action {
                MoveAction::None => {}
                MoveAction::Clear => {
                    if controller.clear() {
                        window.refresh();
                    }
                }
                MoveAction::SwitchNow(new_key, detail) => {
                    let tooltip = build_any_tooltip(
                        &controller.state,
                        new_key,
                        detail,
                        bounds,
                        visible_bounds,
                        Rc::clone(&move_hit_test),
                        event.position,
                        window,
                        cx,
                    );
                    *controller.state.borrow_mut() = HoverTooltipState::Visible {
                        key: new_key,
                        tooltip,
                    };
                    window.refresh();
                }
                MoveAction::Schedule(new_key, detail) => {
                    let weak_state = Rc::downgrade(&controller.state);
                    let timer_hit_test = Rc::clone(&move_hit_test);
                    let task = window.spawn(cx, async move |cx| {
                        cx.background_executor().timer(TOOLTIP_SHOW_DELAY).await;
                        let Some(state_rc) = weak_state.upgrade() else {
                            return;
                        };
                        let _ = cx.update(|window, cx| {
                            let still_waiting = matches!(
                                &*state_rc.borrow(),
                                HoverTooltipState::Waiting { key, .. } if *key == new_key
                            );
                            if !still_waiting {
                                return;
                            }
                            let mouse = window.mouse_position();
                            if window.last_input_was_keyboard() || !visible_bounds.contains(&mouse)
                            {
                                *state_rc.borrow_mut() = HoverTooltipState::Idle;
                                return;
                            }
                            let Some((hit_key, latest_detail)) = timer_hit_test(bounds, mouse)
                            else {
                                *state_rc.borrow_mut() = HoverTooltipState::Idle;
                                return;
                            };
                            if hit_key != new_key {
                                *state_rc.borrow_mut() = HoverTooltipState::Idle;
                                return;
                            }
                            let text = if latest_detail.is_empty() {
                                detail
                            } else {
                                latest_detail
                            };
                            let tooltip = build_any_tooltip(
                                &state_rc,
                                new_key,
                                text,
                                bounds,
                                visible_bounds,
                                timer_hit_test,
                                mouse,
                                window,
                                cx,
                            );
                            *state_rc.borrow_mut() = HoverTooltipState::Visible {
                                key: new_key,
                                tooltip,
                            };
                            window.refresh();
                        });
                    });
                    *controller.state.borrow_mut() = HoverTooltipState::Waiting {
                        key: new_key,
                        _task: task,
                    };
                }
            }
        });

        let wheel_controller = self.clone();
        window.on_mouse_event(move |_: &ScrollWheelEvent, _phase, window, _cx| {
            if wheel_controller.clear() {
                window.refresh();
            }
        });

        let down_controller = self.clone();
        window.on_mouse_event(move |_: &MouseDownEvent, _phase, window, _cx| {
            if down_controller.clear() {
                window.refresh();
            }
        });

        let exit_controller = self.clone();
        window.on_mouse_event(move |_: &MouseExitEvent, phase, window, _cx| {
            if phase == DispatchPhase::Bubble && exit_controller.clear() {
                window.refresh();
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn build_any_tooltip(
    state_rc: &Rc<RefCell<HoverTooltipState>>,
    key: u64,
    detail: SharedString,
    bounds: Bounds<Pixels>,
    visible_bounds: Bounds<Pixels>,
    hit_test: Rc<HitTestFn>,
    mouse_position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> AnyTooltip {
    let view = Tooltip::new(detail).build(window, cx);
    let weak_state = Rc::downgrade(state_rc);
    AnyTooltip {
        view,
        mouse_position,
        check_visible_and_update: Rc::new(move |_tooltip_bounds, window, _cx| {
            let mouse = window.mouse_position();
            let still_hovered = !window.last_input_was_keyboard()
                && visible_bounds.contains(&mouse)
                && hit_test(bounds, mouse).is_some_and(|(hit_key, _)| hit_key == key);
            if !still_hovered
                && let Some(state_rc) = weak_state.upgrade()
                && matches!(
                    &*state_rc.borrow(),
                    HoverTooltipState::Visible { key: current, .. } if *current == key
                )
            {
                *state_rc.borrow_mut() = HoverTooltipState::Idle;
            }
            still_hovered
        }),
    }
}
