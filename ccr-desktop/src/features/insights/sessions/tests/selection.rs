//! Selection must be painted on the same row that reports it to assistive technology.
use super::open_shell_and_select_session;
use crate::{
    material::BackdropPreference, runtime::preferences::DesktopPreferences, shell::nav_indicator,
    theme::Preference,
};
use gpui_kit::component::ActiveTheme;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Background, SharedString, TestAppContext};

#[gpui_kit::test]
async fn selection_marker_follows_click_keyboard_and_drill_in_return(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, _) = super::super::heavy_fixture::build_in_tempdir(1);
    for theme in [Preference::Light, Preference::Dark, Preference::Black] {
        for (width, height) in [(1280., 800.), (960., 640.)] {
            let prefs = DesktopPreferences {
                theme,
                backdrop: Some(BackdropPreference::Solid),
                ..Default::default()
            };
            let (handle, view) =
                open_shell_and_select_session(cx, services.clone(), prefs, width, height, None)
                    .await;
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let ids = [0, 1].map(|i| view.read(cx).row_key(i).unwrap().to_owned());
                let rows = ids
                    .each_ref()
                    .map(|id| SharedString::from(format!("insights-row:{id}")));
                let titles = ids.map(|id| SharedString::from(format!("session-row-title:{id}")));
                let original = titles.each_ref().map(|id| window.find(id.clone()).bounds());
                window.click(rows[1].clone(), cx);
                window.render_frame(cx);
                if width == 960. {
                    assert!(window.try_find("session-list").is_none());
                    window.click("insights-back", cx);
                    window.simulate_next_frame(cx);
                    window.render_frame(cx);
                    assert_eq!(window.find("session-listbox").focused(), Some(true));
                }
                let scale = window.scale_factor();
                let accent = Background::from(cx.theme().primary);
                let selection = Background::from(cx.theme().selection);
                let pill_width = nav_indicator::NAV_INDICATOR_WIDTH * scale;
                let assert_selected = |window: &gpui_kit::Window, selected: usize| {
                    let quads = window.painted_quads();
                    for (i, key) in rows.iter().enumerate() {
                        let row = window.find(key.clone());
                        assert_eq!(row.selected(), Some(i == selected));
                        assert_eq!(window.find(titles[i].clone()).bounds(), original[i]);
                        let bounds = row.bounds().scale(scale);
                        let fill = quads.iter().any(|quad| {
                            quad.background == selection
                                && quad.bounds.left() == bounds.left()
                                && quad.bounds.right() == bounds.right()
                                && quad.bounds.contains(&bounds.center())
                        });
                        assert_eq!(fill, i == selected, "fill: {theme:?}, {width}, row {i}");
                        let marked = quads.iter().any(|quad| {
                            quad.background == accent
                                && quad.bounds.left() == bounds.left()
                                && quad.bounds.top() > bounds.top()
                                && quad.bounds.bottom() < bounds.bottom()
                                && quad.bounds.size.height.as_f32()
                                    > bounds.size.height.as_f32() / 2.
                                && (quad.bounds.size.width.as_f32() - pill_width).abs() <= 0.5
                        });
                        assert_eq!(marked, i == selected, "{theme:?}, {width}, row {i}");
                    }
                };
                assert_selected(window, 1);
                if width == 960. {
                    window.press("up", cx);
                } else {
                    window.click(rows[0].clone(), cx);
                }
                window.render_frame(cx);
                assert_selected(window, 0);
                window.remove_window();
            })
            .unwrap();
        }
    }
    owner.shutdown();
}
