use gpui_kit::{
    AnyWindowHandle, App, Entity, Pixels, Render, Size, TestAppContext, Window, base::Root,
};

pub(crate) fn open<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (AnyWindowHandle, Entity<V>) {
    let size = cx.update(|cx| {
        cx.primary_display()
            .unwrap_or_else(|| panic!("missing test display"))
            .default_bounds()
            .size
    });
    open_sized(cx, size, build)
}

pub(crate) fn open_sized<V: Render>(
    cx: &mut TestAppContext,
    size: Size<Pixels>,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (AnyWindowHandle, Entity<V>) {
    // 使用同步测试窗口借用夹具；与应用一样把内容挂在 Kit Root 下。
    let mut content = None;
    let handle = cx.open_window(size, |window, cx| {
        let view = build(window, cx);
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    (
        handle.into(),
        content.unwrap_or_else(|| panic!("missing test view")),
    )
}
