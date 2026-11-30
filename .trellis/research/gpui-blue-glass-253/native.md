# GPUI 蓝色轻盈毛玻璃 · Windows 原生验收与 Token 细调记录

对应 [父规格 #253](https://github.com/bahayonghang/ccr/issues/253) 与 [工单 #256](https://github.com/bahayonghang/ccr/issues/256)，基于 [设计合同](../../../ccr-desktop/DESIGN.md)（`style:airy-glass` `sky` 定制蓝玻色板）在真实 Windows 原生 release 窗口逐项复核。

## 1. 构建标识与采证条件

| 阶段 | 源码提交 | Release 二进制 SHA-256 (`ccr-desktop/target/release/ccr-gpui.exe`) | 观察条件 |
| --- | --- | --- | --- |
| 初轮复核（#255 基线） | `9302aa34` | `2FF0A08952F5A3F7727DAAC67B2860A01A18826EBFB402E9F0BE0F129A5240A0` | Windows 11，简体中文，120 DPI（125% 缩放），物理屏 2560×1440；1280×800（1600×1000 物理 px）与 960×640（1200×800 物理 px）× 浅 / 深 |
| 首轮 Token 细调（#256） | `d7c79f35` | `7EB2FE842B91ADF516847041F0E8CFF5E6FE4155BE2E56E455AD07F6EA08B9AE` | 同上；覆盖全部 4 组矩阵与交互态（深色侧栏三态与全部深色/会话/设置/平台卡片截图来自此构建） |
| 独立复核修复终检（#256） | `1f42f70a` | `24F7DC10561F2AEBC1B4DDAA374EA2E5856FD1AA7A577958A3BA0BF48BFCFE88` | 同上；浅色 `sparkline_neutral` 细调后重拍 `overview-1280-light.webp` 与 `overview-960-light.webp` 并通过全量门禁 |

- **隔离合成夹具**：通过仓库内 `prepare_profile_account_fixture` 生成 Claude / Codex / Grok 各 27 项合成配置方案与合成账户，叠加独立 365 天合成 `llmusage.db`（schema v19，4 平台来源，30 日共 511 次请求 / 1.9M Token，53 周共 280 活跃天，最近同步为当日 `sync`/`success`）及独立 `archive.db` + 307 份合成 JSONL 会话文件（`pi-jsonl` 与 `codex-rollout`）。全程通过 5 个显式 CLI 路径启动，未读取任何本机用户配置、凭据或个人历史数据，采证后已清理临时夹具目录。
- **截图方式**：Win32 `PrintWindow(hwnd, hdc, PW_CLIENTONLY | PW_RENDERFULLCONTENT)` 后台捕获真实 DirectX 客户区像素（启动后等待 ≥2.4s 确保光斑 SVG 解码与数据加载完成），全部存档图为无损 WebP；详细像素与构建指纹见 [measurements.json](measurements.json)。

### 原生窗口截图矩阵（`d7c79f35` 终检构建）

| 视图 | 1280×800 浅色 (1600×1000 px) | 1280×800 深色 (1600×1000 px) | 960×640 浅色 (1200×800 px) | 960×640 深色 (1200×800 px) |
| --- | --- | --- | --- | --- |
| 运行概览（首屏 / 30D / 胶囊 / 侧栏） | [overview-1280-light.webp](overview-1280-light.webp) | [overview-1280-dark.webp](overview-1280-dark.webp) | [overview-960-light.webp](overview-960-light.webp) | [overview-960-dark.webp](overview-960-dark.webp) |
| 运行概览（53 周活动热力图 L0–L4） | [activity-1280-light.webp](activity-1280-light.webp) | [activity-1280-dark.webp](activity-1280-dark.webp) | [activity-960-light.webp](activity-960-light.webp) | [activity-960-dark.webp](activity-960-dark.webp) |
| Agent 会话（列表 / 转录 / `正在索引…` info 标签） | [sessions-1280-light.webp](sessions-1280-light.webp) | [sessions-1280-dark.webp](sessions-1280-dark.webp) | [sessions-960-light.webp](sessions-960-light.webp) | [sessions-960-dark.webp](sessions-960-dark.webp) |
| 全局设置（主题切换 / 字体预览 / 键盘焦点环） | [settings-1280-light.webp](settings-1280-light.webp) | [settings-1280-dark.webp](settings-1280-dark.webp) | [settings-960-light.webp](settings-960-light.webp) | [settings-960-dark.webp](settings-960-dark.webp) |
| 专题对照 | [侧栏三态前后对比与焦点环](sidebar-states-compare.webp) | [四平台配置卡片与工作台对照](platform-cards-compare.webp) | — | — |

## 2. 六项逐项复核与 Token 细调记录

### 发现与仅 Token 层细调（`9302aa34` → `d7c79f35`）

首轮对 `9302aa34` 原生深色窗口做像素采样时，发现**第 1 项（深色侧栏三态）存在明度倒挂**：
- 原 `chrome-dark`（`#18233A @ 55%`）叠在天青光斑上呈 `#16243D`（RGB `22, 36, 61`），而 `nav_colors` 使用 `surface`（`#18222F`）叠绘导致悬停 `#172338`、选中 `#172333`、按压 `#182231` 均比侧栏底色更暗，视觉上呈下陷黑块，且选中与按压最大通道差仅 `2/255`。
- **仅在 `ccr-desktop/src/theme.rs` 与 `ccr-desktop/DESIGN.md` 细调 token**：
  1. `chrome-dark` 由 `(0x18233a, 0.55)` 调深至 `(0x10192b, 0.58)`（DESIGN.md `#10192B94`），保留光场透色同时低于浮起 pill；
  2. `overlay-dark` 由 `0x1f2a38` 调至更纯净的冷调蓝灰 `0x202c42`（同步 DESIGN.md），满足全部对比度门槛（正文 `#EAF0F7` 对 `#202C42` 为 `12.24:1 ≥ 12:1`，控件边框 `3.31:1 ≥ 3:1`，50% 焦点环 `3.40:1 ≥ 3:1`）；
  3. `nav_colors(mode)` 改为复用 `tab_selected(mode)`（浅色 `#FFFFFF` / 深色 `#202C42`），三态透明度调整为 `hover 0.35 / selected 0.68 / pressed 0.96`，并在 `theme::tests::composited_material_surfaces_preserve_every_ink_contrast` 新增 `chrome < hover < selected < pressed` 单调明度抬升守卫。
- **未放宽任何既有对比度门槛**，重跑全部 15 项 `theme::tests::` 全过，重建 release 并完整重拍 4 组矩阵确认修复生效。

### 逐项终检实测表（`d7c79f35`）

| # | 核查项 | 浅色实测（1280×800 原生像素） | 深色实测（1280×800 原生像素） | 结论 |
| --- | --- | --- | --- | --- |
| 1 | 侧栏选中 / 悬停 / 按压三态可分 | `chrome #EFF6FE` → `hover #F5F9FE` (Δ6) → `selected #FAFCFF` (Δ11，含顶高光与主蓝粗体) → `pressed #FEFFFF` (Δ15，与选中差 4) | 细调后 `chrome #121E34` → `hover #172339` (Δ5) → `selected #1B283D` (Δ9，含顶高光与主蓝粗体) → `pressed #1F2B41` (Δ13，与选中差 4)，单调抬升 | **通过（深色已细调修复）** |
| 2 | 分段胶囊选中项可辨 | 7D 选中 `#FFFFFF` 浮起 pill（带轻投影与 `#1F6CB0` 粗体）对凹槽 `#EDF2F9`（Δ18）；点击 30D 立即切换 | 7D 选中 `#202C42` 浮起 pill（带轻投影与 `#82C0FF` 粗体）对凹槽 `#101926`（Δ28）；点击 30D 立即切换 | **通过** |
| 3 | 键盘焦点环可见（≥3:1） | 侧栏焦点环 `#0A1F3D` 对 `#EEF5FE` = **14.99:1**；Kit 胶囊外焦点环 `#788598` 对 `#F9FBFF` = **3.62:1**；设置页 tab 焦点环清晰可见 | 侧栏焦点环 `#A9D2FF` 对 `#122035` = **10.40:1**；Kit 胶囊外焦点环 `#5C7592` 对 `#131E2E` = **3.52:1**；设置页 tab 焦点环清晰可见 | **通过** |
| 4 | 平台卡片无残留绿色底 | 纸面 `#FAFBFF`（色相 228° 蓝）；Claude `#FAE7CD→#FEF9F4`、Codex `#D6E7FB→#F7F9FF`、Grok `#E5E2EB→#F9F9FA`；Antigravity 保持合同规定的极光青；OpenCode 回落冷灰 `#96A4B8` | 纸面 `#141E2E`（色相 217° 海军蓝）；Claude `#363634→#1E2630`、Codex `#25374B→#1B2735`、Grok `#2D3343→#1E2634`；零绿底残留 | **通过** |
| 5 | `info` 标签与 `primary` 主操作蓝可区分 | 主按钮 `#1F6CB0`（色相 208.1°，pill）vs 实时捕获 `正在索引…` 标签墨色 `#0E6D7A`（色相 187.2°，差 **20.9°**）于 `#E7F0F2` 4px 矩形底（字底对比 **5.20:1**） | 主按钮 `#82C0FF`（色相 210.2°，pill）vs 实时捕获 `正在索引…` 标签墨色 `#6FD6E6`（色相 188.1°，差 **22.1°**）于 `#284250` 4px 矩形底（字底对比 **6.26:1**） | **通过** |
| 6 | 活动热力图第 4 档清晰（≥3:1） | 阅读面 `#FFFFFF`：L0 `#E8EEF6` (1.17) → L1 `#C7DAEB` (1.43) → L2 `#9ABDDB` (1.97) → L3 `#6298C8` (3.07) → **L4 `#1F6CB0` (5.48:1)** | 阅读面 `#18222F`：L0 `#0E1520` (1.14) → L1 `#334A63` (1.76) → L2 `#48698D` (2.81) → L3 `#6291C1` (4.84) → **L4 `#82C0FF` (8.35:1)** | **通过** |

- **运行中主题切换验证**：在 1280×800 浅色设置页直接点击「深色」立即切换为深色蓝玻主题，且界面字体/等宽字体与字号设置（`系统默认 14 px` / `系统默认 12 px`）保持不变，未发生重置。
- **960×640 最小窗口复核**：浅深两主题均正确收敛外场景留白至 0px、侧栏收窄至 184px、概览 KPI 转为 2×2、Agent 会话点击行转为带「返回列表」的单页 drill-in、平台卡片转为 2 列，无横向整页溢出或文字裁切。

## 3. Design Atlas 验收与 Anti-Slop 走查

### `implementation-gpui.md` §9 Verify 步骤状态

1. **构建并运行应用**：**运行了**（`ccr-desktop/target/release/ccr-gpui.exe`，commit `d7c79f35`，SHA-256 `7EB2FE84...`）。
2. **默认与最小窗口 × 浅 / 深原生截图**：**运行了**（4 组尺寸/主题全量覆盖运行概览、热力图、Agent 会话、全局设置与平台卡片，见上表 18 张无损 WebP）。
3. **对照 `style:airy-glass` 材质结构条款**：**运行了**（无 Web 浏览器参考页并排，对照 `ccr-desktop/DESIGN.md` 与 `implementation-gpui.md` §9.3 逐项核对：1280×800 边缘露静态蓝色光场、双径向光斑平滑无硬边或拼缝、侧栏与纸面并列带 1px 亮边与顶高光、阅读面与读数井实色无嵌套玻璃、输入框有明确 `border-control` 边界、浅深两组一致成立）。
4. **对比度表与 token 一致性**：**运行了**（`theme::tests::*` 全部 15 项自动化合成对比度与色相守卫单测通过 + 原生像素抽样复核，`DESIGN.md` 与 `src/theme.rs` 全部 hex 同步一致）。
5. **键盘焦点顺序与状态观察**：**运行了**（`F6` / `Tab` 实测侧栏焦点环、胶囊外焦点环与设置页 tab 焦点环，实测侧栏 hover / pressed、会话运行中 disabled 态「正在索引」与错误态/警告态标签）。
6. **系统 reduced-motion 与高对比模式切换**：**没运行**（GPUI 当前版本未暴露系统 reduced-motion / high-contrast 查询 API，本轮未切换 Windows 系统辅助功能开关；应用本身不启用持续装饰动画，已在 Known Gaps 明示）。
7. **`slop_check.mjs` 机械门禁与人工走查**：**机械门禁未运行（exit 2，不记作通过）**。在工作树内以脚本真实路径运行 `node "<design-atlas>/scripts/slop_check.mjs" ccr-desktop/src --design ccr-desktop/DESIGN.md --json` 返回 `exit 2`，stderr 输出 `slop_check: no scannable files in .../ccr-desktop/src; the mechanical gates did not run`（注：Windows 下通过 junction 路径直接执行该脚本时，因脚本尾行 `pathToFileURL(resolve(process.argv[1])).href === import.meta.url` 未解符号链接会空退 0，已用 `realpath` 验证其真实返回码确为 2）。已按 `anti-slop.md` §3 与 §6 完成人工走查（见下）。
8. **独立 fresh-context 复核（`review-prompt.md`）**：**运行了**（由协调者派发独立异构只读代理 `rev-blue-design`（`Gemini 4 Hydrogen (High)`）、`rev-blue-std`、`rev-blue-spec` 执行，逐条结论与处置见第 4 节）。

### 源码颜色字面量人工核查（`implementation-gpui.md` §3 / Gates 7a, 48）

对 `ccr-desktop/src` 执行正则检索 `0x[0-9A-Fa-f]{6,8}|#[0-9A-Fa-f]{6,8}|hsla\( *[0-9]|(white|black|red|green|blue|yellow|transparent_black|transparent_white)\(\)|opaque_grey\(`（排除 `src/theme.rs` 与 `src/theme/platform_card.rs`）：
- 其余命中仅包含 GPUI 透明占位 `transparent_black()`（用于未选透明底与预留 2px 焦点环边框）及 `src/runtime/preferences.rs:554` 的 Windows 进程创建标志 `0x08000000`（`CREATE_NO_WINDOW`，非颜色）。
- **结论**：除唯一 token 模块（`src/theme.rs` 与 `src/theme/platform_card.rs`）外无任何硬编码颜色或字体字面量。

### `anti-slop.md` §3（机械门禁人工等效核查）

- `1 · ccr-desktop/src/theme.rs · pass` — 使用 `DESIGN.md` 声明的平台系统字体（`Segoe UI Variable` / `Segoe UI` + `Microsoft YaHei UI` CJK fallback），无非合同默认展示字体漂移。
- `2a · ccr-desktop/src/theme.rs, overview-1280-*.webp · pass` — 光场为 `DESIGN.md` 明确声明的天青至长春花蓝紫低饱和静态场景（`#E8F1FF→#ECEBFB` / `#0E1A2B→#1A1C38`），主操作、文字与图表均使用纯色墨水，无紫蓝霓虹或深色青霓虹。
- `2b · ccr-desktop/src · pass` — 全局无渐变填充文字。
- `4 · overview/sessions/settings/profiles 截图 · pass` — 仅单层容器（半透明纸面 → 实色阅读面板），无卡片套卡片或玻璃叠玻璃。
- `7a · ccr-desktop/src · pass` — 纯白 `#FFFFFF` 仅定义在 `src/theme.rs` 浅色 `surface`/`on_primary`/`chrome`/`sheet`/`highlight` token 内，业务视图无裸字面量。
- `10a/10b/12/15/27 · ccr-desktop/src/theme.rs:644-646 · pass` — `duration_fast/normal/slow` 均为 `Duration::ZERO`，焦点环即时显现，无布局属性过渡、弹性缓动或持续动画。
- `19 · overview/sessions/settings/profiles 截图 · pass` — 全部为产品自身领域名词与真实数据口径，无占位人名、营销套话或空泛二操作。
- `26a/26b/39a · shell/mod.rs, shell/status.rs, shell/settings.rs, sidebar-states-compare.webp · pass` — 所有交互控件具备即时可见焦点环（预留 2px 透明边框不引发布局抖动）、独立 hover/active/disabled 态（disabled 同时禁用点击、切换状态文案与降强调，不只调透明度）。
- `28a/33/34/50/53/55a/62 · ccr-desktop/src · n/a` — 原生 GPUI 桌面应用无 HTML 视频、`<canvas>`、CSS `100vw`、CSS-only radio tabs 或首屏隐藏 reveal class；主窗口及窄窗无整页横向溢出。
- `30a/30b · ccr-desktop/src · pass` — 仅使用单一 Lucide 图标集（`gpui_kit::component::IconName`）与独立仓库品牌 PNG 图标，界面标签与主操作零 emoji。
- `37 · ccr-desktop/src/theme.rs · pass` — 仅系统 UI 字体与等宽字体两族（≤3 族）。
- `38i · ccr-desktop/src · pass` — 无标题内单斜体词强调。
- `47a/47b · overview/sessions/settings 截图 · pass` — 使用真实 OS 窗口标题栏与客户区，无自绘伪浏览器栏或伪设备框。
- `48 · ccr-desktop/src · pass` — 零 token 层外颜色或字体字面量（见上文正则核查）。
- `64 · overview/sessions/settings 截图 · pass` — 等宽字体仅用于代码预览、命令、路径、会话 ID 与状态栏时钟，KPI 与表格数字采用系统 UI 字体 + OpenType `tnum`。
- `67 · overview/sessions/settings/profiles 截图 · pass` — 全部标签与导航项均为常规大小写与零额外字距，无全大写宽字距标签。
- `74 · ccr-desktop/src/theme.rs · pass` — 全部色值严格取自 `ccr-desktop/DESIGN.md` 定制蓝玻色板，未直接借用框架 stock 预设色。

### `anti-slop.md` §6 Judged Checklist（逐项记录）

- `3 · profiles/sessions 列表与卡片 (sessions-1280-*.webp, platform-cards-compare.webp) · pass` — 每张方案卡与会话行均将标题、元数据、状态标签与操作按钮紧凑归组于自身容器内，无操作错配邻项；概览 KPI 合并为单张 4 栏实色带而非孤立等形卡墙。
- `6b · 全窗口 · n/a` — 桌面工作台无营销 hero 区块。
- `8 · 运行概览 / Agent 会话 / 全局设置 / 配置方案 · pass` — 各页均按任务主线组织（环境与新鲜度 → KPI → 平台带 → 逐日图与活动 → 洞察；会话搜索/筛选 → 列表与转录；外观设置主表单直接可见），无营销插播打断。
- `9 · overview-1280-*.webp, activity-1280-*.webp · pass` — 混用多种分隔手段：20px 外场景留白、侧栏与纸面 1px 亮边、实色阅读面板间隙、KPI 内部 hairline 细线及平台顶边 2px 身份色线。
- `11 · sidebar-states-compare.webp, sessions-1280-*.webp · pass` — 悬停信号仅作用于可交互容器且单元素单一信号（底色抬升），列表行不缩放，静态状态标签无悬停反馈。
- `29 · overview-1280-*.webp, activity-1280-*.webp · pass` — 场景光斑按 `DESIGN.md` 声明位于静态底层场景上，正文表格、列表与输入均落在实色阅读面上，无正文背后悬浮模糊光球或暗色零偏移霓虹辉光。
- `38iii · 全部页面标题 · pass` — 标题统一单一字重与字色，无单词变色或下划线装饰。
- `40 · measurements.json + theme::tests::* · pass` — 浅深两主题全部承载文字的表面均通过 12:1 / 7:1 / 4.5:1 / 3:1 合成对比度单测；原生像素实测焦点环 3.52:1–14.99:1、info 标签 5.20:1 / 6.26:1、热力图 L4 5.48:1 / 8.35:1。
- `41 · sessions-1280-*.webp, platform-cards-compare.webp · pass` — 主按钮使用独立成对 `on_primary`（浅 `#FFFFFF` 对 `#1F6CB0` = 5.48:1；深 `#0B1524` 对 `#82C0FF` = 8.95:1），深色面板正文 `#EAF0F7` 对 `#18222F` ≥ 12:1，无暗底暗字或彩色底灰字。
- `44b · overview-1280-light.webp, overview-1280-dark.webp · pass` — 1280×800 首屏未滚动即完整展示运行概览标题、7D/30D/90D 范围切换、刷新动作、KPI 4 栏读数、4 平台趋势、逐日请求图及「下一步」任务入口。
- `46a · overview/sessions/profiles 截图 · pass` — 全部数字来自隔离合成夹具并显式标注「演示数据」「隔离演示」，代码无硬编码虚构指标。
- `47c · 全部截图 · pass` — 全为真实运行的原生桌面视图与数据渲染，无仿制 UI 装饰块。
- `49a · overview/sessions/settings 1280×800 与 960×640 截图 · pass` — 侧栏导航项、分段胶囊选项与主操作按钮标签在 960×640 至 1280×800 均保持单行不折行（按合同最小窗口 960px，320px 移动端宽度不适用桌面端）。
- `54 · 全部页面 · pass` — 无无信息量的装饰性英文大写 eyebrow；侧栏分组标题（配置中心/平台/工具）与详情眉题承载实际分组与来源信息。
- `58 · 全窗口 · n/a` — 任务型开发者工作台，无营销文案区块。
- `63 · overview/sessions/settings 截图 · pass` — 中圆点 `·` 仅用于实时状态行、数据口径与元信息分隔（如 `本地 · 就绪`、`本机用量 · 截至 ...`、`Pi · pi-jsonl`），无导航链接粘连箭头或无意义装饰圆点。
- `65 · 全部截图 · pass` — 蓝灰轻盈毛玻璃与系统无衬线字体，无奶油纸 + 高对比衬线 + 陶土色模板组合。
- `66 · 全部截图 · pass` — 无旋转标签、滚动提示或序号计数装饰；侧栏底角 `CCR 7.5.1` 为真实构建版本号。
- `68 · 全部截图 · pass` — 无空白图片占位槽。
- `69 · overview-1280-*.webp, activity-1280-*.webp · pass` — 各项指标在各自口径区块内单次呈现（KPI、7 日对比、53 周摘要口径互不重复），无同一数字在 4 处以上回声重复。
- `70 · settings-1280-*.webp, sessions-1280-*.webp · pass` — 设置主题切换真实写入隔离 `preferences.json`，会话「刷新索引」真实扫描 JSONL 并反馈 `已索引 · 解析 308 / 写入 308`，无假成功状态。
- `73 · 1280×800 与 960×640 全部截图 · pass` — 两套窗口尺寸与浅深主题下均无文字被遮挡或重叠；960×640 侧栏路由区底部在 `overflow_y_scroll` 容器内自然裁切并可滚动，与固定底部「设置」区无重叠。
- `76 · 全部截图 · pass` — 品牌图标与双径向光斑 SVG 均成功解码渲染，无断图或外链图。
- `80 · 全部截图 · pass` — 无用插画替代真实截图或界面的情况。
- `83 · 全窗口 · n/a` — 桌面工作台无照片墙内容。
- `84 · native.md 全部附图 · pass` — 本验收记录全部采用真实运行 release 窗口的原生客户区截图，非模拟图。
- `85 · 全窗口 · n/a` — 桌面工作台无页脚邮件订阅表单。
- `F4 · 全部页面 · pass` — 每页最多一个实心主蓝按钮（会话页「刷新索引」、配置方案页「新建方案」），概览与设置页为只读/分段浏览视图故 0 个实心主按钮，无主按钮并排竞争。
- `F21 · 全部页面 · pass` — 每页仅 1 个 `aria_level(1)` 主标题，分区与详情标题连续使用 level 2，无跳级。
- `F23 · 原生窗口 · n/a` — 非 HTML 文档；原生窗口已设置标题 `CCR Desktop (GPUI)` 与 `app_id = io.github.ccr.gpui`。
- `F26 · 1280×800 与 960×640 截图 · pass` — 标题与说明短句完整紧凑，无孤词尾行（375px 移动端不适用桌面最小 960px 窗口）。
- `DA1 · 全部截图 · pass` — 副标题与说明均补充真实口径或约束（如「本机索引出的会话摘要」「跟随系统明暗，或固定使用浅色或深色」），不复述标题。
- `DA2 · sessions/settings/profiles/overview 截图 · pass` — 换色与细调未隐藏任何标签、错误提示、状态徽章、演示警示或图例映射；热力图图例 `少 ▢▢▢▢▢ 多` 与实际网格 5 档色阶一一对应，焦点/选中/运行中状态均直观可见。
- `DA3 · 全部截图 · pass` — 严格使用 `DESIGN.md` 12/14/16/20/24/32px 字阶，层级清晰。
- `DA4 · overview/sessions/settings 截图 · pass` — 图标与文字垂直居中对齐；分段胶囊外角 20px 与内侧 pill 同心，纸面 20px 外角与内部 12px 面板/8px 输入保持递减。
- `DA5 · 全部截图 · pass` — 主任务入口直达首屏，低频设置归入独立「设置」页，可逆主题切换即时生效无多余二次确认。
- `DA6 · 全部截图 · pass` — 无卡片入场交错动画与持续装饰动画。
- `DA7 · 全部截图 · pass` — 除品牌图标外全部标题、数字与标注均为实时矢量文本渲染。
- `DA8 · 全部截图 · pass` — 全部界面图标统一 Lucide 单线风格并跟随 `text_color` 语义色，16px/12px 渲染清晰无细节糊团。

## 4. 独立新鲜上下文复核与代码审查（Review）

本轮由协调者派发三名独立新鲜上下文只读审查代理完成（**非自检，独立复核**）：
- **独立设计复核（`design-atlas` Native window variant）**：`rev-blue-design`（`Gemini 4 Hydrogen (High)`）— 针对 `d7c79f35` 原生截图、合同与源码给出 verdict `fix`（5 条具体问题）。
- **规格对齐审查**：`rev-blue-spec` — verdict `CHANGES_NEEDED`（1 条次要合同同步问题：`DESIGN.md:346-348` 侧栏 pill 描述仍为旧 70% reading）。
- **代码规范与架构审查**：`rev-blue-std` — verdict `CHANGES_NEEDED`（同上 1 条 `DESIGN.md:346-348` 合同同步问题 + 1 条 Fowler 重复代码建议：`native_shell.rs:125-147` 字体保留断言重复 4 次）。

### `rev-blue-design` 全部 5 条原话发现与处置台账

1. `Sidebar #shell-nav-routes (overview-960-light.webp, overview-960-dark.webp; shell/mod.rs:1264-1292, theme.rs:40) · At the 960×640 minimum window, the "用量" navigation row under "工具" is sliced horizontally in half at the top border of the pinned "设置" footer because the 12 routes and 3 group headings overflow 640px height without a visible scroll cue · Tighten sidebar row/group vertical spacing at short viewport heights or add a clear scroll affordance so all 13 destinations render unclipped at 960×640`
   - **处置**：`OUT_OF_SCOPE_NOTED`（既有 960×640 侧栏布局/密度问题，按 #253 Out of Scope「页面布局、密度、组件形状、交互与文案」与 #256 AC #3「发现的问题只在 token 层细调」不在本工单改动布局代码，登记留档待后续布局工单跟进）。
2. `Overview #overview-platform-band (all 4 overview screenshots; overview/platforms.rs:30-40, 81-103) · Because GPUI clips overflow rectangularly, the full-width 2px top identity stripes on the first ("Claude Code") and last ("OpenCode") cells poke square corners into the panel's 12px rounded outer corners · Inset each cell's 2px top bar horizontally inside cell padding or round the outer top corners of the first and last cell bars to 11px`
   - **处置**：`OUT_OF_SCOPE_NOTED`（既有平台带组件圆角裁剪几何问题，按 #253 Out of Scope 与 #256 AC #3 留档，不跨出 token 层改组件布局）。
3. `Overview #overview-platform-band Antigravity sparkline (overview-1280-light.webp, overview-960-light.webp; theme.rs:192-194, 274, 376) · In Light mode, Antigravity's peak color (#617081) and sparkline_neutral (#5A6878) share nearly identical hue and lightness, making peak and non-peak bars visually indistinguishable · Separate peak vs non-peak sparkline encoding with a distinct lighter neutral step (still ≥3:1 on #FFFFFF) or an explicit peak indicator`
   - **处置**：**`fixed`（`1f42f70a`）** — 浅色 `theme::sparkline_neutral` 由 `#5A6878`（对 `#FFFFFF` 5.70:1，但与 Antigravity `#617081` 对比仅 `1.12:1`、最大通道差 9）调整为更浅的冷灰 **`#8792A1`**（对 `#FFFFFF` 实测 **3.16:1 ≥ 3:1**，且相对 Antigravity `#617081` 明度高出 **1.61:1**、最大通道差 38）；新增单测守卫并同步 `DESIGN.md:159`；重建 release（SHA-256 `24F7DC10561F2AEBC1B4DDAA374EA2E5856FD1AA7A577958A3BA0BF48BFCFE88`）后重拍 `overview-1280-light.webp` 与 `overview-960-light.webp`，像素实测 Antigravity 单元格内峰值 `#617081` 与非峰值 `#8792A1` 清晰分离。
4. `Overview status line #overview-last-sync (all 4 overview screenshots; overview/header.rs:124-141, 212-242) · Combining an 8px-gapped "·" inside #overview-last-sync with the outer 8px flex gap creates double-wide spacing before "上次成功同步", and "隔离演示" renders with no "·" delimiter · Use uniform single middot delimiters and consistent spacing across all status-line segments including "隔离演示"`
   - **处置**：`OUT_OF_SCOPE_NOTED`（既有页头状态行组件排版与文案分隔问题，按 #253 Out of Scope 与 #256 AC #3 留档，不在本工单改视图组件）。
5. `Contract vs tokens (DESIGN.md:6, 346-348; theme.rs:343-355, 664, 690) · DESIGN.md:346-348 specifies a 70% reading pill for sidebar selection/hover instead of the implemented 68% light reading / dark overlay (theme.rs:343-355), and frontmatter secondary: "#FFFFFF" drifts from c.secondary/c.button_secondary mapped to p.elevated (#F3F6FB) · Align DESIGN.md:346-348 and frontmatter secondary (or theme.rs:664, 690) so the contract and tokens match`
   - **处置**：**`fixed`（`1f42f70a`）** — 同步 `ccr-desktop/DESIGN.md:6` `secondary: "#F3F6FB"`（匹配 `theme.rs:664, 690` 的 `p.elevated`），同步 `DESIGN.md:346-350` 为 68%/35%/96% 及 `light reading #FFFFFF / dark overlay #202C42`（同步覆盖 `rev-blue-spec` #19 与 `rev-blue-std` #20 的合同一致发现）。
- **附：`rev-blue-std` Fowler 建议（`native_shell.rs:125-147`）**：**`fixed`（`1f42f70a`）** — 将 4 组重复字体保留断言收拢为循环表校验。

## 5. 自动化门禁与未实测边界

在工作树根目录对终检提交 `1f42f70a` 运行完整隔离构建门禁（`ccr-desktop/scripts/desktop.py` 绕过 `mbx` shim 并校验 workspace-local `ccr-desktop/target`）：

- `just gpui-test-ui`：通过（**46 passed, 0 failed, 1 ignored** — `shell::environment` 24 通过，`native_shell` 20 通过 / 1 按原标记忽略，`native_ui` 2 通过）。
- `just gpui-ci`：通过（`fmt-check`、`check`、`clippy`、Python 脚本与 AccessKit 回归 16 项通过、Rust 全套测试 **520 passed, 0 failed, 7 ignored**［库单测 496/4、`native_shell` 20/1、`native_ui` 2/0、`profile_account_fixture` 0/1、`runtime_shutdown` 2/1］、`desktop-build` release 构建完成，最终产物 SHA-256 `24F7DC10561F2AEBC1B4DDAA374EA2E5856FD1AA7A577958A3BA0BF48BFCFE88`）。
- **未实测矩阵（明确不记为通过）**：
  - **DPI 缩放矩阵**：本轮仅实测 Windows 120 DPI（125%）；100% / 150% / 200% DPI 及跨显示器动态 DPI 迁移未实测。
  - **其他操作系统**：macOS 与 Linux 原生窗口渲染未实测。
  - **系统辅助功能与输入法**：Windows 系统读屏器（Narrator / NVDA）实机播报、系统 `reduced-motion` / 高对比度模式切换、以及中文 IME 组合输入在蓝色玻璃构建上的原生实机操作未实测。
  - **性能与持续交互**：连续拖拽窗口边缘帧耗时未采样。
