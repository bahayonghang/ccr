# #330 扁平弹层与样式守卫：串行原生验收

[工单 #330](https://github.com/bahayonghang/ccr/issues/330) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324) · 日期 2026-12-07 · 源码核查见 [audit.md](audit.md)

## 环境

- Windows 11 Pro build 26300，主显示器 120 DPI（125%），客户区 1600×1000 物理 px。
- 宿主条件只读查询（未修改）：系统深色，透明效果开启，高对比度关闭，未设置 `GPUI_DISABLE_DIRECT_COMPOSITION`；每张轨 B 截图的 json 中 `DWMWA_SYSTEMBACKDROP_TYPE` = 2。
- 被测程序：集成分支 `feat/gpui-mica-324` @ `b8cb95e3` 的 release `ccr-gpui.exe`，SHA-256 `3d0840f9bc2f567c94265ac50994a7b5f2a6efa4af40c1caebd3ce9468c7c062`。
- 输入：合成 fixture，浅色与深色各跑一遍（#328 已合入，DWM 明暗跟随应用）；不读取真实用户配置。
- 采集：编排笔记 `tools\w4.py` + `t330.py`（仓库外）。轨 B：PER_MONITOR_AWARE_V2，前台确认与无遮挡检查后才截图或发送键鼠；悬停与点击前确认该点属于 CCR 窗口。
- 弹层判定方法：同一窗口在弹层出现前后各截一张，逐像素比较。弹层外框取 1px 边线位置（tooltip）或 UIA 菜单矩形（flyout）。外框外 6 px 一圈在前后两张中必须逐像素相同，也就是没有光晕或软阴影；同时记录边线颜色、边线内外的剖面、填充色与占比，以及左上角未被绘制的像素数（圆角）。每项的 `*-crop.webp` 是外扩 14 px 的无损裁剪。

## 结果

| 项 | 判定 | 要点 | 证据 |
| --- | --- | --- | --- |
| V1 tooltip：概览 KPI“成本” | **通过** | 浅 / 深：138×31 物理 px（110×25 逻辑）；1px 边线 `#E8E8E8` / `#3D3D3D`（`sheet-edge`），外侧紧接底色、无渐变；填充 `#FCFCFC` / `#2C2C2C`（`tip`）占内部 86%（其余为文字）；外 6 px 圈变化像素 0；有圆角 | [浅裁剪](native-v1-kpi-light-crop.webp) · [深裁剪](native-v1-kpi-dark-crop.webp) · [浅前](native-v1-kpi-light-0-base.webp)/[后](native-v1-kpi-light-1-hover.webp) · [深前](native-v1-kpi-dark-0-base.webp)/[后](native-v1-kpi-dark-1-hover.webp) |
| V1 tooltip：MCP“重新读取”（外层包装 `mcp-read-tip`） | **通过** | 184×31 物理 px；边线、填充与 KPI 相同；外 6 px 圈变化 0（按钮自身悬停底色已排除）；填充不透出 Mica | [浅裁剪](native-v1-mcp-read-light-crop.webp) · [深裁剪](native-v1-mcp-read-dark-crop.webp) |
| V2 字体 flyout：外观 | **通过** | 300×371 物理 px；1px `#D8D8D8` / `#4A4A4A`（`stroke-strong`）；填充 `#FCFCFC` / `#2C2C2C`（`flyout`）占 91%；外 6 px 圈变化 0；左上角 6 px 未绘制（8px 圆角）。UIA 菜单矩形底边比实际边线短 1 px（296 逻辑 → 370 物理），已按实际边线重算，原值保留在 `metrics_uia_rect` | [浅裁剪](native-v2-font-light-crop.webp) · [深裁剪](native-v2-font-dark-crop.webp) · [浅展开](native-v2-font-light-1-open.webp) · [深展开](native-v2-font-dark-1-open.webp) |
| V2 字体 flyout：键盘与焦点 | **通过** | ↓ ↓ ↑：高亮依次为 Agency FB、Algerian、Agency FB。Escape 关闭，触发 ComboBox“界面字体”HasKeyboardFocus，状态 Collapsed。Space 重新打开；End 高亮最后一项，Space 选中后触发控件的值变为该字体，菜单关闭。重新打开并键入 `cons`，菜单从 9 行筛到 4 行（Consolas、Constantia、Lucida Console、Segoe Fluent Icons），Enter 选中 Consolas。点击外部关闭菜单。最后用“恢复默认字体与字号”复位 | [筛选截图](native-v2-font-light-3-filtered.webp) · [native-summary.json](native-summary.json) `V2` |
| V2 字体 flyout：位置 | **发现（见下）** | 菜单盖住了自己的触发控件 | [浅](native-defect-font-flyout-covers-trigger-light.webp) · [深](native-defect-font-flyout-covers-trigger-dark.webp) |
| V3 执行环境菜单 | **通过** | 450×150 物理 px，向上展开；边线、填充、圆角与 V2 相同；外 6 px 圈变化 0。↓ 高亮“管理 SSH 主机”，↑ 回到“本地 · 就绪”。Escape 关闭，焦点回到状态栏触发按钮。Space 重新打开，Home + Enter 选中当前环境（无副作用），菜单关闭，焦点回到触发按钮 | [浅裁剪](native-v3-env-light-crop.webp) · [深裁剪](native-v3-env-dark-crop.webp) |
| V4 退出确认对话框 | **通过** | 按 Ctrl+Q 后，以约 36–40 ms 的间隔连续截取对话框区域。第一张出现对话框的帧（浅 74 ms、深 81 ms）与稳定后的画面逐像素相同，对话框与遮罩都没有半透明的中间帧。卡片下方有渐变（浅 `#9C9C9C`→`#AAAAAA`、深 `#1A1A1A`→`#1D1D1D`，约 24 px），说明遮罩上的阴影可见。Escape 取消后进程仍在运行，画面与打开对话框前逐像素相同 | 浅：[首帧](native-v4-quit-light-frame-074ms.webp) · [+100](native-v4-quit-light-frame-179ms.webp) · [+300](native-v4-quit-light-frame-359ms.webp) · [卡片](native-v4-quit-light-dialog-crop.webp)；深：[首帧](native-v4-quit-dark-frame-081ms.webp) · [+100](native-v4-quit-dark-frame-196ms.webp) · [+300](native-v4-quit-dark-frame-391ms.webp) · [卡片](native-v4-quit-dark-dialog-crop.webp) |
| V5 通知 | **N/A** | 应用不使用 Kit toast，样式守卫禁止 `push_notification(`；系统通知由 OS 绘制。不计为通过 | — |
| V6 UIA 快照（菜单关闭，轨 A） | **通过** | 与 #327 `mica-settings-{light,dark}.uia.json` 比较：节点 46 → 51，缺失 0。新增 5 个均为 #329 的透明效果分区（Group“窗口透明效果”、三个按钮、状态行）。矩形变化 1 处：Pane“外观”高度 785 → 980，原因也是 #329 分区。字体 ComboBox 的名称、值与折叠状态不变。非预期差异 = 0 | [浅 UIA](native-v6-settings-light.uia.json) · [深 UIA](native-v6-settings-dark.uia.json) · [浅图](native-v6-settings-light.webp) · [深图](native-v6-settings-dark.webp) |
| V6 UIA 快照（菜单展开） | **部分** | 有 Menu“界面字体”（窗口的顶层子节点），9 个 MenuItem（当前渲染的可见行），第一项“系统默认”；高亮项 HasKeyboardFocus；触发 ComboBox 为 Expanded。但当前选中项在 UIA 中没有标记：MenuItem 不暴露 SelectionItem / IsSelected，只有视觉上的加粗与底色 | [浅](native-v6-settings-menu-open-light.uia.json) · [深](native-v6-settings-menu-open-dark.uia.json) |
| V7 外层包装的按钮 | **部分通过** | MCP“重新读取”与用量“本地”（报告时区）保留 Name；包装文字以 UIA **FullDescription**（属性 30159）暴露：“重新读取本地 MCP 文件”和“本地报告时区，切换到 UTC”。HelpText 为空，因为 accesskit 把 description 映射到 FullDescription，不映射到 HelpText；清单写的“HelpText”应理解为 FullDescription。两个按钮的父节点都是“工作区”Group，包装层没有生成节点。configuration-refresh、session-open-trash、session-provider-tip-*、checkin-account-tip-* 在本 fixture 中不渲染（配置未迁移、无废纸篓入口、提供方均为“未安装”而不是错误、无签到账号），未验证。禁用提供方芯片的悬停 tooltip 同样未验证 | [MCP](native-v7-mcp-light.uia.json) · [用量](native-v7-usage-light.uia.json) · 其余页面 `native-v7-*.uia.json` |

## 缺陷与观察

- **缺陷（#330，视觉）：字体 flyout 盖住自己的触发控件。** 展开后，菜单顶边只比触发控件顶边低 5 物理 px（4 逻辑 px），盖住了触发控件和当前值。触发控件的上边线露在菜单上方，看起来像一条双线。Kit `Select` 原来在触发控件下方展开。证据：[浅](native-defect-font-flyout-covers-trigger-light.webp)、[深](native-defect-font-flyout-covers-trigger-dark.webp)（上半为关闭、下半为展开），UIA：ComboBox `[1187,428,300,35]`，Menu `[1187,433,300,370]`。
  - 疑似原因：`ccr-desktop/src/shell/font_picker.rs:202-216`。`deferred(anchored()…)` 是 `flex_col` 包装里位于触发控件之后的子元素，但 anchored 元素按绝对定位布局，静态位置是容器顶端而不是触发控件下方；`.mt(px(4.))`（`:290`）只加了 4px。环境菜单向上展开，没有这个问题。
- **观察（V6 交接预测不成立，不是回归）**：#330 交接预计字体触发控件高度由 35 变为 40 物理 px。实测仍为 35（Kit Button 默认高度 28 逻辑 px，与原 Select 相同），名称、值、状态不变。
- **观察（早于本波次）：侧栏 UIA 子树会消失。** 在“悬停 → 截图 → 悬停”序列之后，UIA 树里的“导航”Group 消失，按名称调用侧栏按钮失败。升级前的基线二进制在同一流程下同样复现，所以不归入本波次。V1 / V7 改为先记录侧栏按钮矩形，再用指针点击导航。
- **观察（早于本波次）**：窗口首次激活后，UIA 不报告键盘焦点，失活再激活一次后恢复。基线相同，详见 [#329 native.md](../ticket-329/native.md)。键盘项均在一次失活/激活循环之后执行。

## 未验证

- V4 的采样间隔约 36–40 ms，比清单要求的 16 ms 粗。短于一个采样间隔的淡入无法排除，但第一张可见帧已经是完整不透明。
- V7 中 fixture 不渲染的包装按钮，以及禁用芯片的悬停 tooltip；V7 各页的 Tab 顺序没有与 #330 之前的基线逐页比对，只确认了包装层不产生节点。
- 字体筛选的输入法组合输入（已知限制）；其他 DPI；macOS / Linux。

## 复检（w4fix，2026-12-07）

修正分支 `slice/gpui-mica-w4fix` @ `6b778d51` 的 release `ccr-gpui.exe`，SHA-256 `1233dae6df8f59f754020613a85c95ed496ea3ca2a78c05ca5982587a7e3592f`。宿主与 fixture 同上，浅色与深色各一遍。采集：编排笔记 `tools\w4fix.py`（仓库外，复用 `w4.py` 与 `t330.py` 的 `overlay_metrics`）。轨 B：截图与键鼠前确认前台且无遮挡；窗口先做一次失活 / 激活循环。

修正内容：字体弹层的 `deferred(anchored())` 放进触发控件之后的零高度槽，锚点由容器顶边改为触发控件底边（`src/shell/font_picker.rs`）；字体菜单项的当前状态由 `aria_selected` 改为 `aria_toggled`。headless：`tests/native_shell.rs` 断言弹层顶边不高于触发控件底边、间距 ≤ 8 逻辑 px、左对齐同宽，且仅当前项 `checked`；`src/shell/environment/tests.rs` 断言执行环境菜单底边不低于其触发控件顶边（该菜单未改动）。

| 项 | 判定 | 要点 | 证据 |
| --- | --- | --- | --- |
| D2 字体弹层位置，浅 / 深 | **通过** | UIA：ComboBox `[1187,428,300,35]`，Menu `[1187,468,300,370]`；菜单顶边在触发控件底边下 5 物理 px（4 逻辑 px），左边与宽度一致。像素：触发控件矩形在展开前后变化 0 像素（当前值与边框未被遮挡）；菜单中线上第一条变化行在触发控件底边下 5 px，没有双线 | [浅前后对照](native-recheck-d2-font-flyout-light.webp) · [深前后对照](native-recheck-d2-font-flyout-dark.webp)（上半关闭、下半展开） · [浅展开](native-recheck-d2-font-light-1-open.webp) · [深展开](native-recheck-d2-font-dark-1-open.webp) |
| D2 弹层外观（移动后复核），浅 / 深 | **通过** | 300×371 物理 px（按实际边线：UIA 底边短 1 px，同首轮记录）；1px `#D8D8D8` / `#4A4A4A`；填充 `#FCFCFC` / `#2C2C2C` 占 91%；外 6 px 圈变化 0；左上角 6 px 未绘制 | [浅裁剪](native-recheck-d2-font-light-crop.webp) · [深裁剪](native-recheck-d2-font-dark-crop.webp) |
| G1 当前项的 UIA 状态，浅 / 深 | **通过** | 菜单打开时 9 个 MenuItem 均有 Toggle 模式：当前项“系统默认”为 On，其余 8 个 Off；控件类型仍是 MenuItem，没有 SelectionItem（accesskit_windows 0.35.3 不给 MenuItem 该模式，DESIGN Known Gaps 已记录）；触发控件 ComboBox 值“系统默认”、Expanded。Escape 关闭菜单 | [浅 UIA](native-recheck-g1-settings-menu-open-light.uia.json) · [深 UIA](native-recheck-g1-settings-menu-open-dark.uia.json) |
| 退出 | **通过** | Alt+F4 退出码 0，日志无 panic | [native-recheck-summary.json](native-recheck-summary.json) |

未验证：系统读屏器对 Toggle 状态的实际播报；窗口底部空间不足时弹层贴边（不翻转）的原生表现；执行环境菜单本轮未改动，未重拍（首轮 V3 已通过，headless 新增其位置断言）。
