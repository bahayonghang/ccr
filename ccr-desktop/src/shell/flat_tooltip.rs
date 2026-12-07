//! Flat tooltips (DESIGN.md Elevation & Depth, ticket #330).
//!
//! 这是唯一构造 Kit `Tooltip` 的地方（样式守卫 `tests/style_guard.rs` 强制）：Kit 的
//! Tooltip 写死 `shadow_md()`，深色 Mica 上会显出亮晕；实例样式在其后 refine，所以这里
//! 用不透明 `tip`、1px `sheet-edge`、4px 圆角与 `shadow_none()` 覆盖。组件的
//! `.tooltip("…")` 字符串捷径在组件内部另建带阴影的 Tooltip，应用层改不到，因此按钮的
//! 说明改挂在外层包装上，见 [`button`]。
use gpui_kit::component::{button::Button, tooltip::Tooltip};
use gpui_kit::{
    AnyView, App, Div, ElementId, InteractiveElement, Interactivity, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};

/// Corner radius of a tooltip (DESIGN.md Shapes).
pub const TIP_RADIUS: f32 = 4.;

/// The flat tooltip surface: opaque `tip` fill, 1 px `sheet-edge`, 4 px radius and
/// no shadow, in the installed token chain.
pub fn tooltip(text: impl Into<SharedString>, cx: &App) -> Tooltip {
    let layers = crate::theme::layers(cx);
    Tooltip::new(text.into())
        .bg(layers.tip.color())
        .border_1()
        .border_color(layers.sheet_edge.color())
        .rounded(px(TIP_RADIUS))
        .shadow_none()
}

/// Build the flat tooltip view, for callers that manage their own hover state.
pub fn view(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> AnyView {
    tooltip(text, cx).build(window, cx)
}

/// A tooltip builder for GPUI's `.tooltip(...)` on any stateful element.
pub fn flat(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| view(text.clone(), window, cx)
}

// 把按钮节点暴露为 StatefulInteractiveElement，只为写入无障碍描述；不会单独渲染。
struct Described(Button);
impl InteractiveElement for Described {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.0.interactivity()
    }
}
impl StatefulInteractiveElement for Described {}

/// Mount a flat tooltip on an outer wrapper around `button`.
///
/// The button keeps the same text as its accessible description (what Kit's
/// string tooltip used to set), so screen readers announce it unchanged. The
/// wrapper owns the hover, so the explanation also shows while the button is
/// disabled. The wrapper has no role and stays out of the accessibility tree.
pub fn button(
    id: impl Into<ElementId>,
    button: Button,
    text: impl Into<SharedString>,
) -> Stateful<Div> {
    let text = text.into();
    let button = Described(button).aria_description(text.clone()).0;
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .max_w_full()
        .child(button)
        .tooltip(flat(text))
}

#[cfg(test)]
mod tests {
    use super::{TIP_RADIUS, tooltip};
    use gpui_kit::component::ThemeMode;
    use gpui_kit::{AbsoluteLength, BoxShadow, Fill, Styled, TestAppContext, px};

    #[gpui_kit::test]
    fn flat_tooltip_is_opaque_tip_with_sheet_edge_four_px_and_no_shadow(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                gpui_kit::component::Theme::global_mut(cx).mode = mode;
                let layers = crate::theme::layers(cx);
                let mut tip = tooltip("Copy path", cx);
                let style = tip.style();
                assert_eq!(
                    style.background,
                    Some(Fill::from(layers.tip.color())),
                    "{mode:?}"
                );
                assert_eq!(layers.tip.color().a, 1., "{mode:?}: tip is opaque");
                assert_eq!(
                    style.border_color,
                    Some(layers.sheet_edge.color()),
                    "{mode:?}"
                );
                assert_eq!(style.border_widths.top, Some(AbsoluteLength::from(px(1.))));
                assert_eq!(
                    style.corner_radii.top_left,
                    Some(AbsoluteLength::from(px(TIP_RADIUS)))
                );
                assert_eq!(style.box_shadow, Some(Vec::<BoxShadow>::new()), "{mode:?}");
            }
        });
    }

    struct DisabledAction;
    impl gpui_kit::Render for DisabledAction {
        fn render(
            &mut self,
            _: &mut gpui_kit::Window,
            _: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            use gpui_kit::component::Disableable;
            use gpui_kit::{ParentElement, Styled};
            gpui_kit::div().size_full().p(px(40.)).child(super::button(
                "sync-tip",
                gpui_kit::component::button::Button::new("sync-action")
                    .label("Sync")
                    .disabled(true),
                "Sign in to a sync account first",
            ))
        }
    }

    #[gpui_kit::test]
    fn disabled_button_keeps_its_description_and_shows_the_flat_tooltip_on_hover(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::AppContext as _;
        use gpui_kit::test::TestWindowExt;
        let (handle, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            gpui_kit::open_window(gpui_kit::WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| DisabledAction)
            })
            .unwrap_or_else(|error| panic!("window: {error}"))
        });
        let tip_quads = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
            window.render_frame(cx);
            let layers = crate::theme::layers(cx);
            let tip = gpui_kit::Background::from(layers.tip.color());
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| quad.background == tip)
                .count()
        };
        let before = cx
            .update_window(handle, |_, window, cx| {
                let action = window.find("sync-action");
                assert_eq!(action.disabled(), Some(true));
                assert_eq!(
                    action.description(),
                    Some("Sign in to a sync account first"),
                    "the button node keeps the tooltip text as its accessible description"
                );
                let before = tip_quads(window, cx);
                window.hover("sync-action", cx);
                before
            })
            .unwrap_or_else(|error| panic!("hover: {error}"));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(800));
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            let after = tip_quads(window, cx);
            assert!(
                after > before,
                "hovering a disabled button shows its flat tooltip: {before} -> {after}"
            );
            window.remove_window();
        })
        .unwrap_or_else(|error| panic!("tooltip: {error}"));
    }
}
