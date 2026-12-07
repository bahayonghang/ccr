# #331 Mica 原生验收与证据收口

[工单 #331](https://github.com/bahayonghang/ccr/issues/331) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324) · 日期 2026-12-07 · 前序记录：[#325 升级研究](../upgrade-probe.md) · [#327](../ticket-327/native.md) · [#328](../ticket-328/native.md) · [#329](../ticket-329/native.md) · [#330](../ticket-330/native.md)

## 环境

- Windows 11 Pro build 26300，主显示器 120 DPI（125%）。宿主条件只读查询，全程未修改：系统深色，透明效果开启，高对比度关闭（`native-summary.json` 的 `host` / `host_end`）。
- 被测程序：
  - 最终：`slice/gpui-mica-331` 上时钟修正后的 release `ccr-gpui.exe`，SHA-256 `66fcac3e3b7e371566491374b858fcd3f02a093f5a719983af6c511ea9157656`。之后的提交只改测试与文档，二进制与 HEAD 一致（`just desktop-build` 无改动重建）。
  - 修正前：集成分支 `feat/gpui-mica-324` @ `639d72b8`，SHA-256 `1a492eb4b26636fb09541d4824b53997a62fab44253a4d3edc2ca957329bca59`，只用于空闲帧对照（[idle-prefix-639d72b8.json](idle-prefix-639d72b8.json)）。
  - 升级前基线：gpui-kit 0.7.3 构建，SHA-256 `2d947e4eb12c3b6b42bfea8fe477fa7945099a342cbf5aeb42e537c6f19769df`，用于轨 A UIA 对照与两项“是否早于本波次”的核对。
- 输入：合成 fixture（dense-overview，外加仓库 `prepare_profile_account_fixture` 生成的合成配置方案目录）；不读取真实用户配置。偏好文件按格设置 `transparency`（`system` = Mica，`off` = 实色）与窗口尺寸。
- 采集脚本在编排笔记 `tools\`（仓库外）：`t331.py`（矩阵、空闲帧、壁纸前后），`t331_focus.py` / `t331_focus2.py`（键盘焦点与状态），`t331_clip.py`，`t331_contrast.py`，`t331_uia.py`，`capture_pages.py`（轨 A）。
- 轨 B 规则：PER_MONITOR_AWARE_V2；每次截图与每次按键前确认 `GetForegroundWindow()==hwnd`，并用 `WindowFromPoint` 网格确认可见框无遮挡，否则拒绝。每张截图的同名 `.json` 记录轨道、DPI、客户区、窗口框、前台标志、`DWMWA_USE_IMMERSIVE_DARK_MODE`（attr 20）与 `DWMWA_SYSTEMBACKDROP_TYPE`（attr 38）回读、采样线与近黑比例。
- 人员活动门：本机有人同时在用（另一应用曾抢走前台）。脚本比较 `GetLastInputInfo` 与自身最后一次输入的时刻，开始前等待 30 s 无外部输入；运行中出现外部输入就整格作废重跑。

## 结果

| 验收项 | 判定 | 要点 | 证据 |
| --- | --- | --- | --- |
| 矩阵：1280×800 / 960×640 × 浅 / 深 × Mica / 实色，运行概览、Agent 会话、Claude Code 配置方案卡片、全局设置、透明效果分区 | **通过** | 40 张轨 B 截图。客户区 1600×1000 / 1200×800；attr 38 = 2；attr 20 与应用一致（浅 0、深 1）；近黑 0；导航都落到目标页；状态行“当前：Mica 材质。”/“当前：实色背景。”与三态 Toggle 一致；每格 Alt+F4 退出码 0、无 panic | `native-{1280,960}-{light,dark}-{mica,opaque}-{overview,sessions,platform,settings,settings-transparency}.webp/.json` · [native-summary.json](native-summary.json) `matrix` |
| 轨 B：Mica 与实色可区分 | **通过** | 侧栏区域：以实色截图中恰为 `window-bg` 的像素为掩码，Mica 截图在掩码内有 11–26 种颜色，35–94% 像素不同于 `window-bg`；实色恒为 1 种。960 深色 Mica 的单行采样落在导航文字上而不可判（`matrix` 中该格 `sidebar_line` 为 false），由区域指标判定 | [sidebar-area-compare.json](sidebar-area-compare.json) |
| 轨 B：同一壁纸前后 | **通过** | 矩阵前后各启动一次（深色、1280、Mica）：壁纸文件 SHA-256 相同（路径不记录）；侧栏 270 000 像素差异 0；整帧差异 244 像素，均为状态栏时钟 | [前](native-wall-before.webp) · [后](native-wall-after.webp) · [wall-compare.json](wall-compare.json) |
| 轨 B：标题栏采样线 | **发现（记录，不改）** | 标题栏中线在 Mica 与实色下颜色数相同（浅 6 / 深 3，960 为 5 / 2），像素上不能区分两种材质。Win11 由 DWM 绘制系统标题栏，`opaque()` 只改客户区；#327 已见同样现象。工单写的“实色时标题栏单色”在本机不成立，以侧栏区域指标代替 | `matrix` 各格 `title_line` |
| 轨 A：UIA 快照对照升级前基线 | **通过**（非预期差异 0） | 6 组（概览 / 设置 / 会话 × 浅 / 深）。名称、角色、状态差异 34 条全部有出处：#329 透明效果分区 5 个节点（设置页）；#327 会话列表视口增高后虚拟化列表多渲染一行（`Synthetic session #008`）；会话浅色基线快照含侧栏与状态栏子树而基线深色与最终两套都没有，这是早于本波次的 UIA 子树缺失（#330 已用基线复现），连带 Window 节点 focusable 不同。矩形位移按位移模式归类：#327 去掉 20 逻辑 px（25 物理 px）场景边距后整体上移 25 px、内容宽 50 px 并按列分配、热力格随宽度放大；#325 搜索框节点移到内部文本区；外观 Pane 增高 195 px（#327 + #329）。位移归类是按模式而不是逐节点核对 | [uia-compare.json](uia-compare.json) · `native-trackA-{overview,settings,sessions}-{light,dark}.uia.json/.webp` · 基线 `../ticket-325/baseline-*.uia.json` |
| 空闲帧预算：release，5 s 预热，60 s 无输入，≤ 1 次呈现 | **通过**（修正后） | PresentMon 本机没有，未下载，**未使用 PresentMon 计数口径**。改用系统自带 ETW：`logman` 订阅 Microsoft-Windows-DXGI，`tracerpt` 转 CSV，按 PID 统计 Present_Start（事件 42）。修正前 4 次运行各 2 次呈现；时钟改为分钟文本变化才重绘后（见下“缺陷”），4 次运行各 1 次（16.1 / 46.1 / 46.5 / 46.2 s，即分钟翻转）。每次 240 个前台样本全部为 CCR、光标未移动；对照窗口（6 s 内两次导航）计到 7 次，证明计数有效 | [native-summary.json](native-summary.json) `idle` · [idle-prefix-639d72b8.json](idle-prefix-639d72b8.json) · `idle-*-pre` 截图在笔记目录 |
| 键盘焦点遍历 | **通过**（含一条早于本波次的发现） | 浅 / 深各遍历概览与设置。概览 35 步、设置 38 步后回到起点，所有可聚焦控件都被到达；未到达的只有容器（“导航”“工作区”Group、外观 Pane、状态栏 StatusBar 容器，状态栏按钮本身可达）。视口内的每一步都有可见焦点环：大多数控件是 `#0A1F3D` / `#C2E0FF` 2px 环；胶囊按钮（7D / 30D / 90D、刷新用量、运行概览 / 全局监控、恢复默认字体与字号）是 4px 灰蓝光环加 1px token 内环，光环对相邻底色 3.1–4.1:1；圆形加减按钮是 1px token 环。自动指标对胶囊按钮报“无环”，是因为只匹配 token 色，裁剪图已逐一核对 | [focus-summary.json](focus-summary.json) · [focus2-summary.json](focus2-summary.json) · `native-focus-*.webp` |
| 焦点进入视口外控件 | **发现（早于本波次）** | 概览第 11–15 步（按小时 / 按日 / 模型 / 项目 / Agent）与设置第 17–19 步（透明效果三态）获得焦点时，滚动容器不跟随，焦点控件在视口外不可见。升级前基线二进制同样如此（概览第 11 步在视口外）。不属于 #324 范围，未修 | [最终：概览](native-focus-final-light-overview-11-frame.webp) · [最终：设置](native-focus-final-light-settings-17-frame.webp) · [基线：概览](native-focus-baseline-light-overview-11-frame.webp) |
| 悬停 | **通过** | 侧栏“Agent 会话”行：浅 `#F3F3F4` → `#EFF0F2`，深 `#202020` → `#26292D`，只变底色，文字与图标不动 | [浅静止](native-state-light-hover-0-rest.webp) / [悬停](native-state-light-hover-1-hover.webp) · [深静止](native-state-dark-hover-0-rest.webp) / [悬停](native-state-dark-hover-1-hover.webp) |
| 禁用 | **通过**（附观察） | 未迁移配置目录下的“解除当前方案”：UIA IsEnabled = false；文字由次要墨色降为 `#A0A0A0`（浅，对白 2.61）/ `#7D7D7D`（深，对 `#2B2B2B` 3.44），WCAG 不要求禁用文字对比度。观察：禁用只靠墨色区分（ghost 按钮本身无边框），anti-slop 39a 的“三种信号”不满足；早于本波次，未修 | [浅](native-state-light-disabled.webp) · [深](native-state-dark-disabled.webp) |
| 错误 | **通过** | 同页“配置尚未迁移，迁移完成前不会列出配置”（UIA StatusBar）：浅 `#B91C1C` 对白 6.47，深 `#FCA5A5` 对 `#2B2B2B` 7.46 | [浅](native-state-light-error.webp) · [深](native-state-dark-error.webp) · [整页](native-state-light-profiles-unmigrated.webp) |
| 对比度：单元套件 | **通过** | `just desktop-ci` 中 `contrast_across_*` 与 token 测试通过（见“门禁”） | — |
| 对比度：Mica 截图实测 | **通过** | 次要文字：浅 `#5F5F5F` 对 `#F9F8FA`–`#FFFFFF` 6.02–6.39；深 `#B0B0B0` 对 `#282829`–`#342429` 6.53–6.79。输入框边线：浅 `#8D8D8D` 对外侧 3.13–3.32、对内填充 3.32；深 `#AEAEAE` 对外侧 6.38–6.64、对内填充 3.75–3.87。ink 取字形像素的 10% 分位（排除抗锯齿边缘），是绘制 token 的下界 | [contrast.json](contrast.json) |
| `slop_check.mjs` | **机械门禁未运行** | 对 `ccr-desktop/src` 退出码 2：`no scannable files … the mechanical gates did not run`（只读 .css / .html / .jsx / .tsx 等）。退出码 2 不是通过；人工走查见下 | — |
| 文档清理 | **完成** | DESIGN.md 中旧应用自绘材质段落标为历史记录；#327–#330 Known Gaps 中“留给串行原生验证 / 不声称已验证”的句子按原生记录更新；新增 #331 收口段；时钟重绘规则写入状态栏合同。README、dependencies.md、CONTEXT.md 已无“应用自绘光场 / 不开启 Mica / airy-glass”现行表述 | `ccr-desktop/DESIGN.md` |
| 新鲜上下文复核 | **待协调者** | 见文末 | — |

## 缺陷与发现

- **缺陷（已修，#331）：空闲窗口每分钟呈现两帧。** `src/shell/status.rs` 的时钟每 30 s 无条件 `cx.notify()`，即使分钟文本没变，空闲 60 s 呈现 2 次，超出 ≤ 1 的预算。修正：只有 `%H:%M` 文本变化时才更新并通知。测试 `clock_tick_repaints_only_when_the_minute_text_changes`（推进两次 30 s 虚拟时钟，重绘少于 2 次）先红（2）后绿。修正后原生实测 4 次运行各 1 次呈现。
- **发现（早于本波次）：960×640 运行概览“其他来源”列文字被裁切。** “Grok · 1 次请求 · 无逐日明细”在卡片右缘被截断，“逐”字不可见，下一行从“日明细”开始；Kimi、Pi 行相同。升级前基线二进制在同一 fixture 下相同。[最终](native-clip-960-dark-overview-final.webp) · [基线](native-clip-960-dark-overview-baseline.webp)
- **发现（早于本波次）：焦点进入视口外控件时不滚动。** 见结果表。
- **观察（早于本波次）：960×640 下侧栏“用量”行在导航折叠线以下**，需要滚动侧栏才能看到（侧栏为纵向滚动容器，#253 截图相同）。
- **观察：标题栏采样线不能区分 Mica 与实色。** 见结果表。

## anti-slop 人工走查

`slop_check` 机械门禁未运行（见上），以下按 anti-slop §3 门禁表与 §6 判定清单人工检查 40 张矩阵截图与源码。网页专属门禁（10a/10b/27/28a/34/50/53/62/F23）没有对应对象，记 n/a。

| 门禁 | 结果 |
| --- | --- |
| 1 / 37 字体 | pass：界面用系统 UI 字体与 CJK 回退，DESIGN.md Typography 声明如此；代码与数字用等宽；共 2 个族 |
| 2a / 2b / 29 渐变、光晕 | pass：Mica 来自系统；平台卡片的平台色渐变是 DESIGN.md 声明的预合成不透明面；无渐变文字、无光斑 |
| 3 记录分组 | pass：会话行把标题、提供方 · 消息数 · 工具数 · 路径、时间放在同一行块；配置方案卡片名称、状态、字段、标签与“应用”同卡，卡尾分隔 |
| 4 嵌套卡片 | pass：KPI 与平台条是同一面板内的分格，不是卡中卡 |
| 6b / 8 / 58 / 85 hero 与营销序列 | n/a：工作台没有 hero 或营销区，首屏即任务 |
| 7a / 48 / 74 颜色字面量 | pass：`tests/style_guard.rs` 扫描通过（门禁内） |
| 9 分隔方式 | pass：面板换面、细线、留白混用 |
| 11 悬停 | pass：一个底色信号，仅交互元素 |
| 12 / 15 / DA6 动效 | pass：焦点环即时出现（截图前后无过渡帧）；无装饰动画；空闲 60 s 仅 1 次呈现 |
| 19 文案 | pass：无清单中的流行词或占位人名；fixture 名（Synthetic session、A-Primary、demo-model）是合成数据，窗口标有“演示数据” |
| 26a / 26b / 39a 状态 | 26a pass（焦点环可见，见上）；26b pass（按下底色、禁用墨色）；39a **fail（早于本波次）**：禁用只靠墨色 |
| 30a / 30b / DA8 图标 | pass：单一 Lucide 系图标，无 emoji；描边一致 |
| 33 装饰画布 | pass：热力图与柱图画布有容器摘要句（UIA Group 名称） |
| 38i / 38iii 标题 | pass |
| 40 / 41 对比度 | pass：见对比度两项与错误态；禁用文字豁免 |
| 44b 首屏任务入口 | pass：1280×800 首屏可见概览时间范围、刷新、KPI、下一步动作；会话页搜索框；配置方案页搜索与“新建方案” |
| 46a / 7 编造事实 | pass：所有数字来自合成 fixture，窗口品牌行写“演示数据” |
| 47a–c / 84 / 80 / 68 / 76 / 83 图片与模拟 | n/a：没有画出的窗框、产品模拟或图片位；品牌图标是项目自带 PNG / ICO |
| 49a 按钮标签换行 | pass：1280 与 960 下按钮与导航标签都单行 |
| 54 眉题 | pass：侧栏“配置中心 / 平台 / 工具”是导航分组名，携带分组信息 |
| 63 中点 | pass（声明）：中点只出现在实时状态与元数据行（“本地 · 就绪 · 演示数据”、会话元数据），DESIGN.md 状态栏合同声明此格式 |
| 64 / 67 等宽与大写 | pass：等宽只用于代码预览、路径与时钟；无大写跟踪标签 |
| 65 奶油纸 + 衬线 + 陶土 | pass：不是 |
| 66 装饰文字 | pass：状态栏“01 概览 … 04 命令”是带编号的路由快捷键，是真实操作 |
| 69 重复事实 | pass：同一数字没有在四处以上出现 |
| 70 假成功 | pass：反馈写实际结果（如“已保存，运行配置未更新”） |
| 73 文字被遮 / 裁切 | **fail（早于本波次）**：960 概览“其他来源”列，见发现 |
| F4 主按钮 | pass：每屏至多一个实色主按钮（会话“刷新索引”、配置方案“新建方案”） |
| F21 / F26 / DA3 层级与字号 | pass：页标题、分区标题、正文、12px 次要文字四级；无一字孤行 |
| DA1 复述 | pass |
| DA2 隐藏必要信息 | pass：错误、透明效果不可用原因、未迁移说明都是可见文字 |
| DA4 光学对齐 / 圆角 | pass |
| DA5 低频设置前置 | pass |
| DA7 文字烤进图片 | pass：无 |

## implementation-gpui §9 步骤

1. 构建并运行：**运行了**。`just desktop-build` release；见“环境”。
2. 默认尺寸与最小宽度 × 浅 / 深原生截图（轨 A + 轨 B）：**运行了**。矩阵 40 张轨 B；轨 A `native-trackA-*`。
3. 系统背景轨道无参考页，按清单对照 DESIGN.md：**运行了**。Mica 时侧栏透出壁纸色调、实色时单一 `window-bg`（区域指标）；标题栏由 DWM 绘制，采样线不能区分（发现）；卡片、菜单、tooltip 无阴影与 1px 细线见 #330 原生记录；输入框边线 ≥ 3:1（对比度实测）。
4. 对比度：**运行了**。单元套件 + Mica 截图实测。
5. 键盘焦点、悬停、禁用、错误：**运行了**。见结果表。
6. 系统减少动态与高对比度各看一次：**没运行**。需要更改 Windows 系统设置，本轮未获授权。
7. `slop_check.mjs`：**运行了，退出码 2，机械门禁未运行**；人工走查见上。
8. 项目 Rust 门禁（样式守卫、双链对比度、空闲帧预算）：**运行了**。`just desktop-ci`、`just desktop-test-ui` 见“门禁”；空闲帧见结果表。
9. 本节即逐步记录。

## 门禁

在包含时钟修正与测试的 HEAD 上运行：

| 命令 | 结果 |
| --- | --- |
| `just desktop-ci` | 退出码 0：fmt 检查、clippy `-D warnings` 无警告；Python 17 个测试 OK；lib 558 通过 / 7 忽略（含 `contrast_across_light_dark_mica_reference_and_opaque_chains` 与新增时钟测试）；icon_assets 3；native_shell 27 / 1 忽略；native_ui 2；runtime_shutdown 2 / 1 忽略；style_guard 2；release 构建无改动（1.93 s），二进制 SHA-256 仍为 `66fcac3e…` |
| `just desktop-test-ui` | 退出码 0：lib UI 子集 25；native_shell 27 / 1 忽略；native_ui 2 |

## 未验证

- 系统透明效果关闭、高对比度开启、系统浅色、运行中切换系统明暗后的首帧、系统减少动态：都需要更改 Windows 系统设置，未获授权。
- Windows 10 / 21H2 release：本机为 build 26300；只有 #329 用 debug 覆盖（`CCR_GPUI_DEBUG_OS_BUILD=19045`）验证了原因文字。
- 100% / 150% / 200% DPI 与跨显示器 DPI 切换：本机只有 120 DPI，未改显示缩放。
- Snap Layouts 弹出层（悬停最大化按钮）：未采集。
- macOS / Linux 原生渲染。
- 系统读屏器实机播报、中文输入法组合输入。
- PresentMon 计数口径：本机没有 PresentMon，未下载；空闲帧用 ETW DXGI Present_Start 计数。
- `Lock`、`CircleQuestionMark` 图标（任务页）：#329 / #330 改为 `AppAssets` 嵌入，本轮矩阵没有覆盖任务页，未原生复看。

## 新鲜上下文复核

（待协调者转交独立复核结果。复核包按 design-atlas review-prompt 原生窗口变体准备；复核者看不到实现笔记。）
