//! Self-drawn shadow-free flyouts (DESIGN.md Elevation & Depth, ticket #330).
//!
//! Kit 的 `popover_style` 写死前景色描边环与两层墨色阴影，Select / Combobox / PopupMenu
//! 都用它，深色 Mica 上显出亮晕且应用层清不掉；菜单与下拉因此改为自绘：不透明 `flyout`、
//! 1px `stroke-strong`、8px 圆角、无阴影。
use gpui_kit::{App, Hsla, Styled, px};

/// Corner radius of a menu or drop-down (DESIGN.md Shapes).
pub const FLYOUT_RADIUS: f32 = 8.;

/// A flat overlay surface: `fill`, a 1 px `edge`, `radius` corners and no
/// shadow. Menus, drop-downs and tooltips differ only in these three values.
pub fn flat<E: Styled>(element: E, fill: Hsla, edge: Hsla, radius: f32) -> E {
    element
        .bg(fill)
        .border_1()
        .border_color(edge)
        .rounded(px(radius))
        .shadow_none()
}

/// The flyout surface: opaque `flyout` fill, 1 px `stroke-strong`, 8 px radius and
/// no shadow, in the installed token chain.
pub fn surface<E: Styled>(element: E, cx: &App) -> E {
    let layers = crate::theme::layers(cx);
    flat(
        element,
        layers.flyout.color(),
        layers.stroke_strong.color(),
        FLYOUT_RADIUS,
    )
}

/// What a key does in a menu of `count` items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    /// Highlight this item.
    Move(usize),
    /// Choose this item.
    Activate(usize),
    /// Close the menu and return focus to its trigger.
    Close,
    /// Not a menu key.
    Ignore,
}

/// Menu keyboard: ↑ ↓ wrap, Home / End jump, Enter chooses, Space chooses when
/// `space_activates` (a menu that is collecting filter text types the space
/// instead), Escape closes.
pub fn menu_key(
    key: &str,
    highlight: Option<usize>,
    count: usize,
    space_activates: bool,
) -> MenuKey {
    if key == "escape" {
        return MenuKey::Close;
    }
    if count == 0 {
        return MenuKey::Ignore;
    }
    let last = count - 1;
    match key {
        "down" => MenuKey::Move(highlight.map_or(0, |at| if at >= last { 0 } else { at + 1 })),
        "up" => MenuKey::Move(highlight.map_or(last, |at| if at == 0 { last } else { at - 1 })),
        "home" => MenuKey::Move(0),
        "end" => MenuKey::Move(last),
        "enter" => highlight.map_or(MenuKey::Ignore, |at| MenuKey::Activate(at.min(last))),
        "space" if space_activates => {
            highlight.map_or(MenuKey::Ignore, |at| MenuKey::Activate(at.min(last)))
        }
        _ => MenuKey::Ignore,
    }
}

#[cfg(test)]
mod tests {
    use super::{MenuKey, menu_key};

    #[test]
    fn arrows_wrap_home_end_jump_enter_and_space_choose_escape_closes() {
        assert_eq!(menu_key("down", None, 3, true), MenuKey::Move(0));
        assert_eq!(menu_key("down", Some(1), 3, true), MenuKey::Move(2));
        assert_eq!(menu_key("down", Some(2), 3, true), MenuKey::Move(0));
        assert_eq!(menu_key("up", None, 3, true), MenuKey::Move(2));
        assert_eq!(menu_key("up", Some(0), 3, true), MenuKey::Move(2));
        assert_eq!(menu_key("home", Some(2), 3, true), MenuKey::Move(0));
        assert_eq!(menu_key("end", Some(0), 3, true), MenuKey::Move(2));
        assert_eq!(menu_key("enter", Some(1), 3, true), MenuKey::Activate(1));
        assert_eq!(menu_key("space", Some(1), 3, true), MenuKey::Activate(1));
        assert_eq!(menu_key("space", Some(1), 3, false), MenuKey::Ignore);
        assert_eq!(menu_key("enter", None, 3, true), MenuKey::Ignore);
        assert_eq!(menu_key("escape", Some(1), 3, true), MenuKey::Close);
        assert_eq!(menu_key("escape", None, 0, true), MenuKey::Close);
        assert_eq!(menu_key("down", None, 0, true), MenuKey::Ignore);
        assert_eq!(menu_key("a", Some(0), 3, true), MenuKey::Ignore);
    }
}
