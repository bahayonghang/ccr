# #328 窗口明暗与应用主题同步：源码事实与 headless 证据

[工单 #328](https://github.com/bahayonghang/ccr/issues/328) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324) · 日期 2026-12-07

本页只记录源码复核与 headless 测试。原生 DWM 回读与截图由串行原生验证在合并后的集成分支上完成，本页不声称已验证。

## 1. 源码事实（补充 [升级探针 §3.3](../upgrade-probe.md#33-immersivecolorset-与-dwm-深色模式)）

- `gpui-pre-windows@0.3.15/src/events.rs:1242-1266` `handle_system_theme_changed`：系统外观确实变化时，先调用 `appearance_changed` 回调，再同步调用 `configure_dwm_dark_mode(handle, 系统外观)`。
- 这个回调就是 `gpui-pre@0.3.15/src/window.rs:2198` 注册的闭包：它**不直接**运行应用观察者，而是 `foreground_executor.spawn(...)` 把 `window.appearance_changed(cx)` 排进前台任务（注释说明是为了避免 AppKit 同步回调时 App 已被借用）。
- 结论：在 Windows 上，应用的 `observe_window_appearance` 观察者在 GPUI 写回系统值**之后**才运行。观察者里的写入因此已经能恢复应用值；随后再由一个前台任务写一次兜底（用任务而不是 `on_next_frame`，避免给窗口增加帧需求，也不改变既有测试里待运行下一帧回调的计数）。原生顺序没有观测，仍记为未验证。
- GPUI 只在 `wparam == 0` 且 `lparam` 为 `"ImmersiveColorSet"` 时处理明暗；其它 `WM_SETTINGCHANGE` 不暴露给应用。应用侧的“系统设置变化”时机改用文档化 WinRT 事件 `UISettings.ColorValuesChanged` 与 `AdvancedEffectsEnabledChanged`（后台线程触发，经 `tokio::sync::mpsc` 无界通道回到窗口前台任务，同一批事件合并为一次写入）。
- `Window` 有一个同名固有方法 `window_handle() -> AnyWindowHandle`，会遮蔽 `raw_window_handle::HasWindowHandle::window_handle`，所以适配器显式写 `HasWindowHandle::window_handle(window)`。测试平台返回 `HandleError::NotSupported`，适配器视为“没有原生窗口”跳过写入，也不订阅系统事件（否则真实系统事件会在测试调度器之外的线程唤醒任务，触发 “test is not deterministic” 断言）。
- 测试平台没有公开的外观模拟入口，但 `TestAppContext::simulate_window_decorations_change` 调用的正是同一个 `appearance_change_callback`（`gpui-pre@0.3.15/src/platform/test/window.rs:333-341`），headless 测试借它触发外观观察者。

## 2. 实现位置

- `ccr-desktop/src/theme/dark_mode.rs`：唯一写入点 `sync(Moment, window, cx)`；`attach` 注册外观、激活与系统设置三个钩子；Windows 适配器只有一次 `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)` FFI 调用；非 Windows 为空操作。
- `ccr-desktop/src/theme.rs` `apply`：套用主题后无条件写入（`Moment::ThemeApplied`），覆盖首帧前与设置切换。
- `ccr-desktop/src/shell/mod.rs`：外壳在自身外观观察者**之后**调用 `attach`，跟随系统时先重套主题再写 DWM。

## 3. headless 证据

| 测试 | 断言 |
| --- | --- |
| `theme::dark_mode::tests::theme_apply_writes_the_effective_mode_every_time_even_when_unchanged` | 浅、浅、深、深、跟随系统（测试平台为浅）依次写 0,0,1,1,0，重复值也写 |
| `…::system_appearance_writes_the_app_value_now_and_again_on_a_later_turn` | 应用深、系统浅：外观回调写 1，随后前台轮次再写 1，不留下一帧回调，之后不再写 |
| `…::activation_writes_only_when_the_window_becomes_active` | 失活不写，每次激活写一次 |
| `…::settings_changes_write_on_the_foreground_once_per_burst` | 连发三次通知只写一次；切到浅色后再通知写 0 |
| `…::closing_the_window_ends_the_settings_writer` | 关窗后通知不再写 |
| `…::platform_writer_skips_a_window_without_a_native_handle` | 真实适配器在测试窗口上返回 `Ok(())` |
| `shell::dark_mode_tests::shell_writes_the_app_mode_before_the_first_frame_and_at_every_moment` | 外壳以“深色”偏好开窗：构建闭包内（首帧前）最后一次写入为 1；外观回调（含兜底）、激活、系统设置变化都写 1；设置页点 浅 / 深 / 跟随系统 立即写 0 / 1 / 0；跟随系统时外观回调的写入顺序为 `ThemeApplied` → `SystemAppearance` → `AfterSystemAppearance` |

最后一项顺序断言做过变异检查：把 `attach` 挪到外壳外观观察者之前，测试变红（顺序颠倒）。

## 4. 未验证

- 应用浅色 / 系统深色（及反向）时 DWM 回读 0 / 1，Mica 与标题栏明暗随应用。
- 跟随系统时系统实时切换后，材质、标题栏与 token 一致。
- 系统实时切换后首帧由哪一次写入恢复应用值，以及恢复前是否有一帧以系统明暗绘制。
- `ColorValuesChanged` / `AdvancedEffectsEnabledChanged` 在本机是否触发、相对 GPUI `WM_SETTINGCHANGE` 处理的先后。
- macOS / Linux：适配器为空操作，未原生运行。
