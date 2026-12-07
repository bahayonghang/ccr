# GPUI 栈升级探针 · gpui-kit 0.12.0 / gpui-pre 0.3.15

这份记录对应[父规格 #324](https://github.com/bahayonghang/ccr/issues/324) 和[工单 #325](https://github.com/bahayonghang/ccr/issues/325)，日期为 2026-12-07。#327–#330 会直接引用这里的源码事实。

引用格式统一写作 `crate@version/path:line`，指的是 crates.io 发布包里的源码，与本机路径无关。本页所有结论只针对这里锁定的版本。

## 1. 解析结果（`--locked`）

| 包 | 版本 | 来源 |
| --- | --- | --- |
| gpui-kit | 0.12.0 | crates.io；`=0.12.0`，`default-features = false`，features `gpui-pre, component, assets, x11`（dev 额外 `test-support`） |
| gpui-pre / gpui-pre-windows / gpui-pre-platform | 0.3.15 | gpui-kit 0.12.0 精确锁定 `=0.3.15`（`gpui-kit@0.12.0/Cargo.toml` `[dependencies.gpui]`） |
| gpui-pre-linux（Linux 目标） | 0.3.15 | 经 `gpui-pre-platform`；Linux 树包含 `x11rb 0.13.2`，X11 保留 |
| gpui-base / gpui-component / gpui-kit-assets | 0.12.0 | 同族 |
| accesskit / accesskit_consumer | 0.25.2 / 0.39.3 | 经 gpui-pre-windows |
| accesskit_windows | 0.35.3 | `[patch.crates-io]` → `ccr-desktop/vendor/accesskit_windows`（path，无 checksum） |
| windows / windows-core | 0.62.2 | 正常构建图只有这一族 |

- `cargo metadata --locked` 的解析结果与上表一致（工具：notes `tools/metadata_versions.py`）。
- `cargo tree -i gpui-fast` 输出为空，说明 GPUI Fast 后端没有被启用。
- `accesskit_windows 0.34.0` 仍以 registry 条目留在 lock 里。它只是可选、未启用的 `gpui-fast-windows` 的依赖，不参与构建。
- `gpui-kit@0.12.0/Cargo.toml` 的 features 中，`default = [gpui-pre, component, assets, x11, web-threads]`，`x11 = ["gpui_platform?/x11", "gpui-fast-platform?/x11"]`。应用关闭了 default，因此需要显式列出 `gpui-pre, component, assets, x11`，并且不启用 `web-threads`。
- Lock 规模从 1012 个包增加到 1025 个（新增 35 个包名，移除 13 个）。刷新只用了 `cargo update -p gpui-kit`，没有降级，其它直接依赖保持不变。

### 工具链（需要确认的决定）

`str::trim_prefix` 从 Rust 1.100 起才稳定。gpui-pre 0.3.15 有两处调用它，1.98 和 1.99 上都会报 `E0658 trim_prefix_suffix`：

- `gpui-pre-macros@0.3.15/src/derive_inspector_reflection.rs:169`
- `gpui-pre-linux@0.3.15/src/linux/platform.rs:1692`

因此做了以下改动：

- 独立的 `ccr-desktop/rust-toolchain.toml` 固定为 **1.100.1**（`clippy`、`rustfmt`、`minimal`）。
- `rust-version` 改为 `"1.100"`。
- 仓库根的 CLI / Tauri 仍使用 1.98.0。根 CI 不构建 desktop。

`cargo +1.100 check` 在 Linux 和 macOS 上未验证。

## 2. 迁移清单（kit 0.8 → 0.12 / gpui-pre 0.3.9 → 0.3.15）

| 变化 | 处理 |
| --- | --- |
| `ScrollWheelEvent` → `ScrollEvent`（新增 `source: ScrollSource`），`PlatformInput::ScrollWheel` → `Scroll`，`on_scroll_wheel` 已弃用 | 五处生产代码改用 `on_scroll`；测试事件补上 `source: ScrollSource::Pointer` |
| `WindowBounds::centered(Option<DisplayId>, size, cx)`（`gpui-pre@0.3.15/src/platform.rs:2884`） | 传入 `None` |
| 静态 `KeyBinding::new` 不再解析 `secondary-` 并直接 panic（`gpui-pre@0.3.15/src/keymap/binding.rs:35-48`；需要 `cx` 的 `load` 在 :51） | **原本会在启动时 panic**。`shell/close.rs` 按平台写成 `cmd-q` / `ctrl-q` |
| Base 在 `init` 时按系统首选语言推导布局方向（见 §3.9） | 在 `ccr_gpui::init_ui` 中锁回 LTR |
| Kit 测试观察：输入框的可观测节点统一为内部的 `input-state`，按 ID 查找会有歧义 | 测试改成以所属 View（`path[len-2]`）作用域，即 `window.within(view)` |
| `insert_quad` 拆分圆角 / 边框 quad（`gpui-pre@0.3.15/src/window.rs:5159-5245`）：背景内部去掉圆角并遮罩到内接矩形；四条边带保留原 quad 的 bounds 和圆角。纯色直角实线边框的边带改为“以边框色填充、按边带遮罩的整框 quad”，`border_widths` 归零 | 热力格按原点去重计数；取纸面 / 侧栏时选圆角最大的片段；Settings dock hairline 也接受拆分形态 |
| Kit 0.12 对话框重新打开时，第一帧就把焦点放在 cancel 上 | `close_tests` 断言先 cancel 再 Tab 到 ok |
| 多行转移报告让 Sync 条目详情（960×640 测试窗口中 y=644）落到视口外。`scroll_to_active_item` 从 Div prepaint（`gpui-pre@0.3.9/src/elements/div.rs:2016`）移到 `clamp_scroll_position`（`gpui-pre@0.3.15/src/elements/div.rs:2552`） | 测试像用户一样先滚动到可见位置再点击。根因没有完全分离，见 §5 |

新增代码没有使用 `unwrap` / `expect`。帧诊断和现有测试全部通过（§6）。

## 3. 源码复探（Mica / 主题 / 层级）

### 3.1 MicaBackdrop 的构建号门槛

- `gpui-pre-windows@0.3.15/src/window.rs:916-941` `set_background_appearance` 的分派如下：
  - `MicaBackdrop` 调用 `dwm_set_window_composition_attribute(hwnd, 2)`（DWMSBT_MAINWINDOW）。
  - `MicaAltBackdrop` 调用同一函数，参数为 `4`。
  - `Transparent` / `Blurred` 走 `set_window_composition_attribute`。
- `…/window.rs:1604-1626` `dwm_set_window_composition_attribute` 用 `RtlGetVersion` 判断，在 `!status.is_ok() || dwBuildNumber < 22621` 时**静默返回**。`DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)` 失败时同样静默返回，不记日志，也不返回错误。
- `…/window.rs:1628` 起的 `set_window_composition_attribute` 在 build < 17763 时返回。
- 窗口创建时会调用 `gpui-pre@0.3.15/src/window.rs:1752` `platform_window.set_background_appearance(window_background)`。`WindowOptions.window_background`（`gpui-pre@0.3.15/src/platform.rs:2763`）默认为 `Opaque`（:2909）。枚举定义在 `platform.rs:2996-3016`。
- 运行时切换用 `Window::set_background_appearance`（`gpui-pre@0.3.15/src/window.rs:3475`）。平台状态的初始值为 `Opaque`（`gpui-pre-windows@0.3.15/src/window.rs:168`）。

### 3.2 Opaque 分支不会重置 backdrop type

`…/window.rs:923-925` 的 `Opaque` 分支只调用 `set_window_composition_attribute(hwnd, None, 0)`，**不会**写回 `DWMWA_SYSTEMBACKDROP_TYPE`。因此从 Mica 切回 Opaque 时，系统 backdrop 类型保持原值。如果需要还原，#327 必须自己调用 DWM 写 `DWMSBT_AUTO` / `DWMSBT_NONE`。（实施结果：#327 只在开窗前设定背景，运行中不切换，因此不写回，也从不写 `DWMSBT_NONE`；运行中切换由 #329 处理，不透明时根节点铺实色 `window-bg` 覆盖残留背板。）

渲染清屏颜色：`gpui-pre-windows@0.3.15/src/directx_renderer.rs:374-379` 中，`Opaque` 清为 `[1.0; 4]`，其它模式清为 `[0.0; 4]`。

### 3.3 ImmersiveColorSet 与 DWM 深色模式

- 窗口创建时，`…/window.rs:574` 用**系统**外观调用 `configure_dwm_dark_mode(hwnd, appearance)`，它写入 `DWMWA_USE_IMMERSIVE_DARK_MODE`（`gpui-pre-windows@0.3.15/src/util.rs:130-145`）。
- `gpui-pre-windows@0.3.15/src/events.rs:1242-1266` `handle_system_theme_changed` 由 `WM_SETTINGCHANGE` 触发，`lparam` 为 `"ImmersiveColorSet"`，并且只在系统外观确实变化时执行。它先调用应用的 `appearance_changed` 回调，**再**用系统外观调用 `configure_dwm_dark_mode`。
- 结论：应用若选择与系统不同的主题，只要系统主题一变，DWM 深色标志就会被改回系统值，而且发生在应用回调**之后**。#327 如果要求 Mica 色调跟随应用主题，必须在下一帧，或在 `observe_window_appearance` 之后再次写入。相关 API：`Window::appearance`（`gpui-pre@0.3.15/src/window.rs:3328`）、`observe_window_appearance`（:2687）、`Context::observe_window_appearance`（`gpui-pre@0.3.15/src/app/context.rs:441`）。

### 3.4 DirectComposition

- `gpui-pre-windows@0.3.15/src/platform.rs:254-255` 中，环境变量 `GPUI_DISABLE_DIRECT_COMPOSITION` 取值为 `"true"` 或 `"1"` 时禁用 DComp。常量定义在 `directx_renderer.rs:27`。
- 启用 DComp 时，窗口会带 `WS_EX_NOREDIRECTIONBITMAP`（`…/window.rs:513-515`），交换链走 `CreateSwapChainForComposition`（`directx_renderer.rs:1369`）；禁用时走 `CreateSwapChainForHwnd`（:1398）。

### 3.5 Kit Root 背景与 RootPlugin

- `gpui_kit::open_window`（`gpui-kit@0.12.0/src/lib.rs:181-196`）会把应用视图包进 `base::Root`。
- `gpui-component@0.12.0/src/root.rs:21-23` 的 `init` 注册了 `WindowState` 插件。它的 `impl RootPlugin`（:767-810）做了以下几件事：
  - `prepare` 把 rem 设为 `theme.font_size`。
  - `style` 在 :774-793 依次设置 `.bg(cx.theme().tokens.background)`、`font_family`、`text_color` 和窗口圆角；RTL 时还会设置 `text_align = Right`（:790-792）。
  - `decorate` 用 `window_border()` 包裹（:795-803）。
  - `has_open_layers` 返回 sheet / dialog / notification 的状态。
- **因此 Kit Root 会用不透明的 `tokens.background` 铺满窗口。** 启用 Mica 时，#327 必须让这个底色透明，可选两种做法：
  - 修改 `tokens.background`；
  - 用实例样式覆盖。按 Base 的约定，`Root` 实例样式在插件默认值**之后**应用（见下）。
- `gpui-base@0.12.0/src/root.rs:74-113` 是 `RootPlugin` trait，方法为 `prepare`（:80）、`style`（:86）、`decorate`（:94）和 `has_open_layers`（:112）。文档（:53-73、:82-86）的约定是：插件按注册顺序处理，后注册的显示在上层；Root 的实例样式在插件默认值之后 refine。
- 注册用 `register_plugin`（:148-196）。同一类型重复注册会替换工厂；工厂在 Root 创建时捕获，所以只对之后新开的窗口生效。
- Render 位于 :296-334，顺序是：
  1. plugin `prepare`
  2. 插件 `style` 循环（:325-327）
  3. `refine_style(&self.style)`
  4. `decorate`

### 3.6 浮层阴影来源（tooltip / popover / notification / dialog）

| 浮层 | 源 | 阴影 / 背景 |
| --- | --- | --- |
| Tooltip | `gpui-component@0.12.0/src/tooltip.rs:116-131` | `.shadow_md()`（:125），背景 `tokens.popover`，1px `border` |
| `popover_style` | `gpui-component@0.12.0/src/styled.rs:150-155`、:186-194 | `tokens.popover` 背景 + `popover_shadow(popover_ring, 1.)` + 圆角，无边框；`popover_shadow` 为 ring 加两层 ink（:59-75） |
| `popover_style` 的使用方 | combobox.rs:1103、select.rs:663、menu/popup_menu.rs:1736、popover.rs:319/368、time/date_picker.rs:795、input/list_popup.rs:408、input/popovers/mod.rs:75、hover_popover.rs:165、completion_menu.rs:456/477、plot/tooltip.rs:590、touch_selection/edit_menu.rs:140 | 另外 input/popovers 中 :76/:166 也用 `shadow_md` |
| Dropdown popup 动画 | `popover.rs:84-104` | 同时动画 opacity 与 shadow |
| Notification | `notification.rs:434` | `.shadow(toast_shadow(1.))`（`styled.rs:85-96`），`tokens.popover` 背景加 1px 边框；:495-540 的出入场动画随 opacity³ 同步缩放阴影 |
| Dialog | `dialog/dialog.rs:383-399` `dialog_shadow`；:961 `.opacity(visibility).shadow(dialog_shadow(visibility))` | 遮罩色来自 `overlay_color` = `theme.overlay`（:375-381） |
| 其它 | sheet.rs:197 `shadow_xl`；table/column.rs:309 `shadow_md`；attachment.rs:620/640 `shadow_sm`；tab_bar.rs:299 `raised_shadow` | — |

应用侧的使用点：

- `Tooltip::new(` 有 25 处非测试调用，分布在 19 个文件中；`.tooltip(` 有 32 处。
- `Select::new` 有 1 处（`shell/settings.rs:425`，字体选择）。
- `AlertDialog` 出现 18 次；`open_alert_dialog` 1 处。
- 没有使用 `.dropdown_menu(`、`Popover::new` 或 Combobox。

### 3.7 `theme.shadow` 的作用范围

- 字段定义在 `gpui-component@0.12.0/src/theme/mod.rs:205`。**唯一读取方**是 `button.rs:709`：`theme.shadow` 为真时，普通按钮绘制 `shadow_xs`。
- `shadow_tokens()`（:630-636）根据 `shadow` 生成 token。`apply_semantic_tokens`（:641-678）会在 :675 按 token 阴影列表**重新计算** `self.shadow`，所以想关掉阴影，就要在安装 token **之后**再设 `theme.shadow = false`。应用目前在 `ccr-desktop/src/theme.rs:709`（`apply_palette`）这样做。
- gpui-base 不读取阴影 token。
- Tooltip、popover、notification、dialog 的阴影都**写死在组件里**，不受 `theme.shadow` 控制（见 §3.6）。

### 3.8 语义 token 安装 API

- `Theme::semantic_tokens()` 位于 `gpui-component@0.12.0/src/theme/mod.rs:534`，`apply_semantic_tokens(&SemanticThemeTokens)` 位于 :641。
- 其它入口：`Theme::update` 在 :308，`sync_base` 在 :502（把 Theme 同步给 Base），`global_mut` 在 :271，`change(mode, window, cx)` 在 :419。
- 类型 `SemanticThemeTokens` 在 `gpui-base@0.12.0/src/theme_tokens.rs:12`（`shadow: ShadowTokens` 在 :17），`ShadowTokens` 在 :205。

### 3.9 LayoutDirection

- `gpui-base@0.12.0/src/layout_direction.rs` 定义了枚举（:24），以及 `set_global`（:51）、`from_locale`（:60）、`system()`（:73）。
- `init` 位于 :88-103：如果已经存在 global 就直接返回；否则在测试调度器下用 Ltr，在真实环境下用 `system()`。它由 `gpui-base@0.12.0/src/lib.rs:261` 调用，`gpui_kit::init` 经 `gpui_component::init` 间接触发（`gpui-kit@0.12.0/src/lib.rs:207-212`）。
- 应用在 `ccr_gpui::init_ui` 中先调用 `gpui_kit::init`，再执行 `LayoutDirection::Ltr.set_global(cx)`，之后才初始化主题。

回归测试 `tests/native_shell.rs::rtl_system_locale_does_not_mirror_the_shell` 依次检查：

- `from_locale("ar-EG") == Rtl`；
- 预置 `Rtl` 全局后调用 `init_ui`，结果为 Ltr；
- 打开 Shell 后仍为 Ltr；
- 侧栏位于概览左侧。

这个测试在没有加锁时为红色。实验发现，即使不加锁，侧栏位置断言单独也能通过，因为应用使用物理方向的 helper。真正的证明是全局方向断言。

### 3.10 窗口激活与句柄（供 #328/#329）

- `observe_window_activation`：`gpui-pre@0.3.15/src/app/context.rs:410`
- `Window::is_window_active`：`window.rs:3378`
- `HasWindowHandle for Window`：`window.rs:8223`
- `Bounds::centered`：`geometry.rs:741`

## 4. AccessKit 适配器

- vendor 已替换为原样的 **accesskit_windows 0.35.3**，信息如下：
  - 上游提交 `6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8`，路径 `adapters/windows`，MSRV 1.87；
  - 归档 SHA-256 为 `2cf48dbd…a12c`；
  - 0.35.3 的归档不含 `examples/`，所以 vendor 里也没有。
- 0.35.3 与上游 `main` 在该提交上**仍然 `unwrap()` `ClientToScreen`**，因此按相同语义重新打了补丁：
  - `client_top_left` 改为返回 `Result<Point>`；
  - 失败时返回 `UIA_E_ELEMENTNOTAVAILABLE`；
  - 四个 provider 方法向上传播这个错误。
- 测试改动：
  - 上游 dev-dependencies 变为 `parking_lot`、`raw-window-handle`、`scopeguard`、`winit`；
  - 回归测试改用 `TreeInfo::new(NodeId(0))`。
- `python scripts/test_accesskit_patch.py` 通过：3 个测试，“Verified 22 harness packages match the desktop lock”。
- 完整说明见 `ccr-desktop/vendor/accesskit_windows/CCR-PATCH.md` 和 `UPSTREAM.json`。

## 5. Windows release 原生对照（track A）

- **构建**：基线是升级前的 release 构建（v7.5.1，gpui-kit 0.7.3，由协调会话提供）。升级版是本分支的 release 构建。两者的 SHA-256 都记录在 [ticket-325/measurements.json](ticket-325/measurements.json)。
- **夹具**：用仓库内的 `prepare_native_dense_overview_fixture` 在仓库外生成同一份合成夹具，参数为 zh、1280×800、`confirm_quit=false`，as_of 2026-12-07，包含 36 条会话和 344 个活跃热力日。两个二进制每次都从同一份 pristine 副本复制到同一路径后启动，不读取任何真实用户配置。
- **采集方式**：
  - 窗口先置底，用 `PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)` 捕获，保存为无损 WebP；
  - 用 UIA RawViewWalker 导出树；
  - 用 UIA Toggle 切换页面：`设置`、`Agent 会话`。
  - 环境：120 DPI，1600×1000 物理像素，即 1280×800 逻辑像素。
  - 注意：UIA Toggle 导航之后窗口会被激活（`foreground_is_app: true`），两个二进制的条件相同。

| 页面 | 浅色 基线 / 升级 | 深色 基线 / 升级 |
| --- | --- | --- |
| 运行概览 | [基线](ticket-325/baseline-overview-light.webp) / [升级](ticket-325/upgraded-overview-light.webp) | [基线](ticket-325/baseline-overview-dark.webp) / [升级](ticket-325/upgraded-overview-dark.webp) |
| 全局设置 | [基线](ticket-325/baseline-settings-light.webp) / [升级](ticket-325/upgraded-settings-light.webp) | [基线](ticket-325/baseline-settings-dark.webp) / [升级](ticket-325/upgraded-settings-dark.webp) |
| Agent 会话（列表 / 详情） | [基线](ticket-325/baseline-sessions-light.webp) / [升级](ticket-325/upgraded-sessions-light.webp) | [基线](ticket-325/baseline-sessions-dark.webp) / [升级](ticket-325/upgraded-sessions-dark.webp) |

### 像素对比

有差异的像素占 23–33%，但几乎全部是 1–4 级的抖动或抗锯齿差：

- 差值在 1–4 级之间。概览浅色页中，差值为 1 的像素有 337k 个，差值为 4 的有 51 个，没有像素的差值落在 5–8 级。
- 差值大于 8 的像素，每张图只有 80 个（浅色）或 92 个（深色），全部位于状态栏，分为两类：
  1. **时钟分钟数**不同，属于采集时刻差。
  2. **状态栏两条 1px 竖向分隔线**，位于物理像素 x=1201 和 x=1501，高 17px。它们只出现在升级版中。

关于这两条分隔线：

- 来源是 `ccr-desktop/src/shell/status.rs:244/246` 的 `div().h(px(14.)).border_l_1().border_color(colors.border)`，即代码本来就声明了分隔线。
- gpui-pre 0.3.9 让这种无背景、1px 宽的边框 quad 走边框着色器，在基线截图中看不到。0.3.15 把纯色直角边框画成实色边带（`window.rs:5170-5245`），于是分隔线显现出来。浅色下像素从 249,249,254 变为 238,241,248。
- 对照图：[status-divider-crop.webp](ticket-325/status-divider-crop.webp)，从上到下依次是浅色基线、浅色升级、深色基线、深色升级。
- **这是唯一可见的外观差异。** 本工单不修改它，等待确认（见 §7）。

### UIA 对比

- 概览和设置页：两个版本的节点集合与所有 rect 完全一致，分别为 98 和 46 个节点。
- 会话页：节点数在 35 和 56 之间**交叉**出现。基线深色 35 / 升级深色 56，浅色则反过来。这是采集时机造成的部分树，与版本无关。
- 会话页唯一一处 rect 变化是搜索框 `Edit`：从 `[425,292,375,35]` 变为 `[465,298,322,22]`。kit 0.12 把输入框的无障碍节点放在内部的 `input-state` 文本区上，像素上没有变化。

### Alt+F4

升级版跑了 3 轮，每轮步骤相同：

1. 启动；
2. 通过 UIA 切换到会话页；
3. 导出 UIA 树，保持 UIA 客户端连接；
4. 短暂把窗口切到前台，用 `SendInput` 发送 Alt+F4。

3 轮都以退出码 0 结束，用时 0.08–0.11 s，stdout/stderr 中没有 panic 行。原始数据在 measurements.json 的 `alt_f4` 字段。

## 6. 门禁

| 命令 | 结果 |
| --- | --- |
| `just desktop-ci`（fmt-check → check → clippy `-D warnings` → test → release build） | 通过：lib 535 passed / 7 ignored；native_shell 24 / 1 ignored；native_ui 2；runtime_shutdown 2 / 1 ignored；Python 17；accesskit 补丁 3 |
| `just desktop-test-ui` | 通过：environment 25；native_shell 24 / 1 ignored；native_ui 2 |
| `just desktop-audit` | 退出码 0；1025 个包；0 个漏洞；22 条 allowed warnings（unmaintained / unsound），升级前的 lock 为 23 条（`rustybuzz` 退出依赖图）；没有新增 ignore |

## 7. 未验证 / 已知缺口

- 状态栏分隔线显现（§5）是升级后唯一可见的外观差异。是保留（代码本意）还是删除，由 #327 或产品决定；本工单没有修改。
- Sync 多行报告下条目详情落到视口外：只在 960×640 的 Kit headless 测试中观察到，根因没有完全分离（§2）。原生窗口没有复测。
- Rust 1.100 上的 Linux / macOS 编译和 X11 运行未验证；只确认了 Linux 依赖解析中保留 `x11rb`。
- 没有在真实 RTL 系统语言下做原生验证，只有 headless 测试。
- Track B（前台交互、IME、屏幕阅读器）不在本工单范围。
- Mica 相关结论都来自源码阅读，没有原生 DWM 观测，由 #327 测量。#327 的原生回读与截图见 [ticket-327/native.md](ticket-327/native.md)。
