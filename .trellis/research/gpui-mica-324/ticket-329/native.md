# #329 窗口透明效果偏好与运行时切换：串行原生验收

[工单 #329](https://github.com/bahayonghang/ccr/issues/329) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324) · 日期 2026-12-07

## 环境

- Windows 11 Pro build 26300（≥ 22621），主显示器 120 DPI（125%），客户区 1600×1000 物理 px。
- 宿主条件只读查询（未修改）：系统深色，透明效果开启，高对比度关闭；未设置 `GPUI_DISABLE_DIRECT_COMPOSITION`（N5 只对子进程设置）。见 [native-summary.json](native-summary.json) 的 `host`。
- 被测程序：集成分支 `feat/gpui-mica-324` @ `b8cb95e3` 的 release `ccr-gpui.exe`，SHA-256 `3d0840f9bc2f567c94265ac50994a7b5f2a6efa4af40c1caebd3ce9468c7c062`。N6 用同一提交的 debug 构建（`just desktop-build-debug`），SHA-256 `9e68c7a68620f38cf860e6ca8bf259dbbae8c4696e1a3350b4ede97329a806e0`。
- 输入：合成 fixture，`preferences.json` 按项设置 `transparency` 与 `settings_tab: appearance`，`CCR_FIXTURE_SETTINGS=1` 直达全局设置；不读取真实用户配置。
- 采集：编排笔记 `tools\w4.py` + `t329.py`（仓库外）。轨 B：PER_MONITOR_AWARE_V2，前台确认与无遮挡检查后才截图；attr 38 / 20 由 `DwmGetWindowAttribute` 读回；状态文字与 Toggle 状态由 UIA 读回。透明效果分区在 1280×800 首屏之下，截图前把设置面板向下滚动，使分区和状态行可见。
- 判定：侧栏行“多色调”= ≥ 2 种颜色；“单色”= 恰好 1 种且等于 `window-bg`（深 `#202020`、浅 `#F3F3F3`）。

每张截图的同名 `.json` 记录轨道、DPI、客户区、前台标志、attr 20 / 38、采样线与近黑比例。

## 结果

| 项 | 判定 | 要点 | 证据 |
| --- | --- | --- | --- |
| N1 同进程 Mica → 实色 → Mica（深色，与系统一致） | **通过** | 同一 pid；attr 38 一直是 2（预期，不算失败）；侧栏 6 色调 → 单色 `#202020` → 6 色调；近黑 0；状态“当前：Mica 材质。”→“当前：实色背景。”→“当前：Mica 材质。”；“关闭”/“开启”的 Toggle 依次为 On | [1](native-n1-dark-1-system.webp) · [2](native-n1-dark-2-off.webp) · [3](native-n1-dark-3-on.webp) |
| N1 同上（浅色，#328 已合入） | **通过** | 侧栏 11 色调 → 单色 `#F3F3F3` → 11 色调；其余同上 | [1](native-n1-light-1-system.webp) · [2](native-n1-light-2-off.webp) · [3](native-n1-light-3-on.webp) |
| N1 持久化与重启 | **通过** | Alt+F4 退出码 0，`preferences.json` 为 `"transparency": "on"`；同一运行目录重启后“开启”为 On，attr 38 = 2，侧栏多色调，状态“当前：Mica 材质。” | [深](native-n1-dark-4-restart.webp) · [浅](native-n1-light-4-restart.webp) |
| N2 以已保存的“关闭”启动 | **通过** | 从窗口可见起每 5 ms 采样，attr 38 始终为 0（没有 Mica 帧）；侧栏单色 `#202020`；状态“当前：实色背景。” | [截图](native-n2-off-startup-dark.webp) · [json](native-n2-off-startup-dark.json) |
| N3 系统透明效果关闭后激活重新查询 | **未验证** | 需要切换 Windows 透明效果，本轮未获授权 | — |
| N4 高对比度开启后激活重新查询 | **未验证** | 需要开启对比度主题，本轮未获授权 | — |
| N5 DirectComposition 禁用 | **通过** | 偏好“开启”；attr 38 = 0；侧栏单色；近黑 0；状态“当前：实色背景。 透明效果不可用：DirectComposition 已禁用（GPUI_DISABLE_DIRECT_COMPOSITION）。条件满足后按你的选择生效。”；切“关闭”再切“开启”画面不变、无黑区，“开启”时原因仍在 | [1](native-n5-1-nodcomp-on-dark.webp) · [2](native-n5-2-off-dark.webp) · [3](native-n5-3-on-dark.webp) |
| N6 构建号低于 22621（debug，`CCR_GPUI_DEBUG_OS_BUILD=19045`） | **通过** | 状态“…透明效果不可用：Mica 需要 Windows 11 22H2（版本 22621）或更高版本。…”；侧栏单色；“开启”保持选中 | [截图](native-n6-build19045-dark.webp) |
| N7 无障碍与键盘 | **通过** | UIA：Group“窗口透明效果”下依次为“跟随系统”“开启”“关闭”三个按钮，恰好一个 Toggle On；状态元素角色为 StatusBar，Name 与可见文字一致。键盘（SendInput，仅在 CCR 为前台时发送）：从“中文”按 Tab 依次到“跟随系统”“开启”“关闭”（UIA HasKeyboardFocus 逐个确认）；在“关闭”上按 Space 变为单色实色背景，Shift+Tab 到“开启”按 Enter 恢复多色调 Mica | [Space 前](native-n7-1-before-space-dark.webp) · [Space 后](native-n7-2-after-space-dark.webp) · [Enter 后](native-n7-3-after-enter-dark.webp) |
| N8 主题与窗口状态保存不重置偏好 | **通过**（系统明暗子步骤未验证） | 偏好“关闭”；切“深色”“浅色”、外部移动并缩放窗口后，文件中始终 `"transparency": "off"`，“关闭”保持 On；关闭后仍为 `off`。切换系统明暗的子步骤需要更改系统设置，未验证 | [native-summary.json](native-summary.json) `N8` |

## 缺陷与观察

- **缺陷（#329）：“开启”选项图标不显示。** 三个选项中“跟随系统”（齿轮）与“关闭”（方框）有图标，“开启”在勾选标记与文字之间是空白。证据：[浅色裁剪](native-defect-layers-icon-light.webp)、[深色裁剪](native-defect-layers-icon-dark.webp)，以及 N1 全部截图。
  - 疑似原因：`ccr-desktop/src/shell/settings.rs:600` 使用 `IconName::Layers`，而 `lib.rs:111` 注册的 `gpui_kit::assets::Assets` 只嵌入 `gpui-kit-assets-0.12.0/default-icons.txt` 列出的 106 个图标，其中没有 `icons/layers.svg`。完整目录只在 `AllAssets` 中嵌入（`gpui-kit-assets-0.12.0/src/native_assets.rs:7-11`）。
  - 同一核对还发现 `Server`（设置“执行环境”分页图标，`settings.rs:44`）、`Lock`、`CircleQuestionMark`（`features/jobs/render.rs`）也不在默认集合中。它们早于本波次，不属于本票，仅供协调者参考。
- **观察（键盘焦点的 UIA 报告，早于本波次）**：窗口启动并首次激活后，UIA `FocusedElement` 一直是顶层窗口，没有任何元素报告 HasKeyboardFocus；窗口失活再激活一次后，焦点报告恢复正常。基线（`dev` 上升级前的二进制）在同一流程下首次激活后同样只报告顶层窗口。N7 在键盘步骤前先做一次失活/激活循环。

## 未验证

- N3、N4，以及 N8 的系统明暗子步骤：需要更改系统设置，本轮未获授权，未改动任何系统设置。
- 高对比度或透明效果在 CCR 保持前台时变化（GPUI 不转发对应的 `WM_SETTINGCHANGE`，DESIGN Known Gaps 已记录）。
- 其他 DPI；macOS / Linux。

## 复检（w4fix，2026-12-07）

修正分支 `slice/gpui-mica-w4fix` @ `6b778d51` 的 release `ccr-gpui.exe`，SHA-256 `1233dae6df8f59f754020613a85c95ed496ea3ca2a78c05ca5982587a7e3592f`（`just desktop-ci` 构建）。宿主与 fixture 同上（build 26300、120 DPI、系统深色、透明效果开启、高对比度关闭；合成 fixture，`CCR_FIXTURE_SETTINGS=1`）。采集：编排笔记 `tools\w4fix.py`（仓库外，复用 `w4.py`）。轨 B：每次截图前确认前台且无遮挡，悬停点先确认属于 CCR 窗口；本项不发送键盘输入。

修正内容：应用注册 `src/assets.rs` 的 `AppAssets`（Kit 默认图标包 + `icon_assets!` 选入的 `CircleQuestionMark`、`Layers`、`Lock`、`Server`）；`tests/icon_assets.rs` 扫描 `src/**/*.rs` 的全部 `IconName::`，要求注册的资源源能读出 SVG（修正前该测试正好报这四个缺失）。

判定方法：在 UIA 矩形内按布局取 16 逻辑 px 图标框（选项：边框 2 + 内边距 12 + 勾号槽 16 + 间距 8；设置分页：边框 2 + 内边距 16；“命令帮助”按钮取 6–34 逻辑 px），统计与框边中位亮度相差 > 40 的“墨迹”像素；图标为空白时该值接近 0。

| 项 | 判定 | 要点 | 证据 |
| --- | --- | --- | --- |
| 透明效果“开启”（`Layers`），浅 / 深 | **通过** | 墨迹像素 106 / 113；对照“跟随系统”164、“关闭”96。三枚选项都有图标，“跟随系统”为唯一 Toggle On | [浅裁剪](native-recheck-d1-transparency-options-light.webp) · [深裁剪](native-recheck-d1-transparency-options-dark.webp) · [浅整窗](native-recheck-d1-settings-light.webp) · [深整窗](native-recheck-d1-settings-dark.webp) |
| 设置分页“执行环境”（`Server`），浅 / 深 | **通过** | 墨迹像素 184 / 184；对照“外观”96 / 96 | [浅裁剪](native-recheck-d1-settings-tabs-light.webp) · [深裁剪](native-recheck-d1-settings-tabs-dark.webp) |
| 命令页“命令帮助”（`CircleQuestionMark`），浅 / 深 | **通过** | 按钮在 fixture 中渲染（UIA `[1319,312,110,35]`）；墨迹像素 149 / 149 | [浅裁剪](native-recheck-d1-command-help-light.webp) · [深裁剪](native-recheck-d1-command-help-dark.webp) · [浅整窗](native-recheck-d1-commands-light.webp) · [深整窗](native-recheck-d1-commands-dark.webp) |
| 退出 | **通过** | 四次运行 Alt+F4 退出码均为 0，日志无 panic | [native-recheck-summary.json](native-recheck-summary.json) |

每张整窗截图的同名 `.json` 记录轨道、DPI、客户区、前台与无遮挡标志、attr 20 / 38（浅 0 / 2，深 1 / 2）。

未验证：任务页 `Lock` 图标只在命令运行被阻止时出现，本 fixture 不渲染，原生未看到；它与另外三个图标走同一 `AppAssets` 路径，由 `tests/icon_assets.rs` 覆盖资源可读。
