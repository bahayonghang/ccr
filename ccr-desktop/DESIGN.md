---
name: CCR GPUI Desktop
description: 跨平台原生材质工作台（Windows 11 Mica / Mica Alt / Acrylic / 实色含 ClearType，Windows 10 主窗可选 Acrylic，macOS Vibrancy，Linux 实色）：侧栏直接露出窗口材质（Acrylic 与 Vibrancy 下铺内容区面层）并采用 Fluent 3px 左侧强调竖条，内容区为 Fluent 中性面，设置与运行概览用半透明卡片，阅读面实色，支持 OLED 纯黑与 6 组 WCAG 守护强调色。
colors:
  primary: "#1F6CB0"
  secondary: "#FDFDFD"
  surface: "#FFFFFF"
  neutral: "#F5F5F5"
  text: "#1A1A1A"
  text-muted: "#5F5F5F"
  border-subtle: "#D1D1D1"
  border-control: "#8C8C8C"
  focus: "#0A1F3D"
  success: "#166534"
  warning: "#92400E"
  danger: "#B91C1C"
  primary-dark: "#82C0FF"
  secondary-dark: "#353535"
  surface-dark: "#2B2B2B"
  neutral-dark: "#353535"
  text-dark: "#FFFFFF"
  text-muted-dark: "#B0B0B0"
  border-subtle-dark: "#454545"
  border-control-dark: "#A3A3A3"
  focus-dark: "#C2E0FF"
  success-dark: "#86EFAC"
  warning-dark: "#FCD34D"
  danger-dark: "#FCA5A5"
  # Fluent 中性层（系统背景材质路线）：8 位十六进制末两位为 alpha，精确 alpha 以 `src/theme.rs` 为准。
  # Mica 参照链为 window-bg → sheet → layer-strong / card-bg / well / control-face / hover / press；侧栏行直接叠在 window-bg 上，Acrylic / Vibrancy 下叠在 sheet 上。
  # opaque() 把每个半透明层预合成到父层（window-bg ← sheet ← 其余），每个面 alpha == 1。
  # 模态遮罩（scrim）与分层毛玻璃弹窗面（dialog-surface）：半透明材质链保持通透磨砂层次并透出底层工作区与系统材质；
  # opaque() 与 OLED 链无条件预合成为 alpha == 1.0 实色（高对比度 / 减弱透明度 / OLED 纯黑 / 实色模式零透传）。
  window-bg: "#F3F3F3"
  sheet: "#FFFFFF80"
  layer-strong: "#FFFFFFC7"
  well: "#0000000A"
  control-face: "#FFFFFFB3"
  hover: "#0000000A"
  press: "#0000000F"
  flyout: "#FCFCFC"
  tip: "#FCFCFC"
  sheet-solid: "#FFFFFF"
  scrim: "#00000038"
  dialog-surface: "#FFFFFFF0"
  sheet-edge: "#00000014"
  stroke-strong: "#00000024"
  control-edge: "#00000072"
  window-bg-dark: "#202020"
  sheet-dark: "#FFFFFF09"
  layer-strong-dark: "#FFFFFF0F"
  well-dark: "#FFFFFF0B"
  control-face-dark: "#FFFFFF0F"
  hover-dark: "#FFFFFF0F"
  press-dark: "#FFFFFF17"
  flyout-dark: "#2C2C2C"
  tip-dark: "#2C2C2C"
  sheet-solid-dark: "#2B2B2B"
  scrim-dark: "#00000070"
  dialog-surface-dark: "#242424EB"
  sheet-edge-dark: "#FFFFFF14"
  stroke-strong-dark: "#FFFFFF24"
  control-edge-dark: "#FFFFFF8B"
  # 设置页卡片、分隔线与 Fluent 导航中性选区槽位（精确值与 6 组色彩链以 `src/theme.rs` 为准）。
  card-bg: "#FFFFFFB3"
  card-hover: "#FFFFFFD9"
  divider: "#00000014"
  nav-selection: "#0000000B"
  # 侧栏次要文字：侧栏直接落在窗口材质上，浅色比 text-muted 深一档；深色与 OLED 沿用 text-muted。
  sidebar-muted: "#525252"
  card-bg-dark: "#FFFFFF0D"
  card-hover-dark: "#FFFFFF15"
  divider-dark: "#FFFFFF15"
  nav-selection-dark: "#FFFFFF13"
  # OLED 纯黑主题（`theme = "black"`，全链路 `alpha == 1.0`，无条件关闭透明材质）。
  window-bg-oled: "#000000"
  sheet-oled: "#0B0B0B"
  layer-strong-oled: "#121212"
  card-bg-oled: "#161616"
  card-hover-oled: "#1E1E1E"
  well-oled: "#121212"
  control-face-oled: "#161616"
  hover-oled: "#1E1E1E"
  press-oled: "#262626"
  nav-selection-oled: "#1F1F1F"
  flyout-oled: "#1A1A1A"
  tip-oled: "#1A1A1A"
  sheet-solid-oled: "#0F0F0F"
  scrim-oled: "#000000"
  dialog-surface-oled: "#1A1A1A"
  sheet-edge-oled: "#262626"
  divider-oled: "#1F1F1F"
  stroke-strong-oled: "#333333"
  control-edge-oled: "#8A8A8A"
  text-oled: "#F5F5F5"
  text-muted-oled: "#ADADAD"
  # 6 组精选强调色预设（默认 CCR 蓝 + design-atlas `style:native-glass` 5 组色板）：
  # default: #1F6CB0 / #82C0FF; terracotta: #9E3E14 / #F2A072; emerald: #0E6B47 / #62D9A6;
  # violet: #6B3FA0 / #C6A1FF; rose: #A62C4B / #FF94AD; graphite: #3B4D61 / #A8BCD2。
  info: "#0E6D7A"
  info-dark: "#6FD6E6"
  # 平台身份：只用于 8px 圆点、2px 细线与图表系列；omp 等未列来源回落 text-muted。
  platform-claude: "#A15840"
  platform-codex: "#547458"
  platform-grok: "#785DC7"
  platform-antigravity: "#1B3B90"
  platform-opencode: "#735F52"
  platform-kimi: "#6E0D4E"
  platform-pi: "#504F03"
  platform-claude-dark: "#E3987B"
  platform-codex-dark: "#89BD91"
  platform-grok-dark: "#DCC6FF"
  platform-antigravity-dark: "#5691ED"
  platform-opencode-dark: "#C9B6A8"
  platform-kimi-dark: "#CB6AB4"
  platform-pi-dark: "#B4A206"
  # 图表的“其他”系列与没有平台色的来源：中性灰，不用 text-muted，因为它与 OpenCode 系列几乎同色。
  chart-other: "#888888"
  chart-other-dark: "#7D7D7D"
  # 状态标签、热力图与 tonal tab 填充由 ink/primary 按 alpha 预合成到 sheet-solid，结果不透明：
  # 标签 fill light 10% / dark 18%，装饰 edge light 24% / dark 32%；热力图 1-4 档 25/45/70/100%；
  # 分段胶囊 / 平台 tab / 筛选 chip tonal 填充（hover/pressed/selected）：light 11/12.5/14%（#E6EFF6 / #E3EDF5 / #E0EAF4），dark 8/12/16%（#32373C / #353D44 / #39434D）；
  # 主侧栏与设置页导航行统一采用 Fluent 6px 圆角中性选区（nav-selection）+ 3px 左侧强调色圆角竖条（1.5px 角、8px 上下内缩）。
typography:
  h1:
    fontFamily: "platform-system"
    fontSize: 20px
    fontWeight: 600
    lineHeight: 1.3
  body-md:
    fontFamily: "platform-system"
    fontSize: 14px
    fontWeight: 400
    lineHeight: 1.5
  label-caps:
    fontFamily: "platform-monospace"
    fontSize: 12px
    fontWeight: 400
    lineHeight: 1.5
  display-kpi:
    fontFamily: "platform-system"
    fontSize: 32px
    fontWeight: 600
    lineHeight: 1.2
    fontFeature: "tnum"
  numeric-md:
    fontFamily: "platform-system"
    fontSize: 24px
    fontWeight: 500
    lineHeight: 1.2
    fontFeature: "tnum"
  sourceScale: "12/14/16/20/24/32"
  weights: "400, 600 (settings & main sidebar); 400, 500, 600 (legacy workbench views)"
rounded:
  sm: 4px
  control: 6px
  md: 8px
  card: 8px
  overview-panel: 8px
  reading-area: 4px
  panel: 12px
  pill: 9999px
  capsule: 20px
  sheet: 8px
spacing:
  sm: 4px
  md: 8px
  sourceScale: "4/8/12/16/24/32"
---
<!-- design-md: entry=design-atlas style:native-glass + system-backdrop (Fluent / Mica / Mica Alt / Acrylic / Vibrancy), desktop-shell-settings.md + desktop-materials.md + implementation-gpui.md §4 + gpui-windows.md §1 R1; palette=default CCR blue (#1F6CB0 / #82C0FF) + 5 curated native-glass presets (terracotta, emerald, violet, rose, graphite) + guarded OS accent; adaptation=spec #324 / #350 -->
<!-- customized: CCR native app shell, system fonts and CJK fallback, six-group semantic contrast ({Light, Dark} x {Translucent, Opaque} + OLED Pure Black), two-pane 232px Settings with narrow icon-strip collapse and live search jump-and-highlight, unified 3px left-edge Fluent sidebar/settings indicator, cross-platform native backdrop stratification, compact data layouts, keyboard/IME states, event-driven performance budgets. -->

## Overview

视觉主张：窗口本身就是外框。Windows 11 22H2（构建 22621）及以上支持系统 Mica（默认）、Mica Alt、Acrylic 与实色（可选 ClearType 实色背板）；Windows 10（构建 17763–22620）默认实色并可选主窗 Acrylic（弹层与菜单始终不透明）；macOS 支持引擎原生 `NSVisualEffectView` 磨砂（Vibrancy，默认）与实色，遵循系统减弱透明度与增强对比度；Linux 及其他平台固定为预合成实色阶梯中性层。主侧栏与设置内侧栏统一采用 Fluent `6px` 圆角中性选区底与紧贴左缘的 `3px` 圆角强调色竖条；内容区是一层很浅的 Fluent 中性面，层次靠浅色层与 1px 细线区分而非阴影；表格、列表、输入、代码 / 日志与图表绘图区始终实色，由文字层级和对齐关系建立秩序。内容主张：先定位环境与平台，再显示真实状态，最后在当前上下文完成操作。交互主张：键盘与高频动作即时响应，指针按压给出短反馈，没有装饰性持续动画。

用户是同时管理多个 AI CLI 平台、配置和用量的桌面开发者。设计签名是清晰的主列表与详情区、等宽数据列和克制的强调主操作，不用市场终端琥珀条或同形指标卡墙。原有 Tauri DESIGN.md 不变，新目录是独立产品设计根。

材质路线采用 design-atlas `style:native-glass` 跨平台系统背景分层（不 fork 上游 GPUI 引擎，不引入 HyperGlass 实时折射管线）；与 Tauri 共享工作台语言，保留原生系统字体和密度。主题支持 `跟随系统 / 浅色 / 深色 / OLED 纯黑`（`theme = "black"` 强制 `#000000` 实色底与全链路 `alpha == 1.0`）；浅色、深色与 OLED 纯黑均须验收。生产栈为 GPUI（`gpui-kit 0.12.0`，精确解析 `gpui-pre` / `gpui-pre-windows` / `gpui-pre-macos 0.3.15`），样式策略是 Rust 语义 token -> GPUI Kit Theme，不使用 CSS/Tailwind 或第二主题系统。界面始终从左到右布局：Kit 0.10 起会按系统首选语言推导 RTL，本应用在 Kit 初始化后显式锁定 LTR，不支持 RTL 镜像。

## Colors

强调色默认使用 CCR 蓝色（light #1F6CB0 / dark & OLED #82C0FF，独立对比文字色 light #FFFFFF / dark & OLED #0B1524），同时提供 5 组对齐 `design-atlas` `style:native-glass` 的精选强调色板（`terracotta` 陶土暖橙、`emerald` 祖母绿、`violet` 紫罗兰、`rose` 玫瑰绯红、`graphite` 石墨灰蓝），以及可选的“跟随系统强调色”开关（仅用公开 OS API：Windows `UISettings::GetColorValue(AccentDark1 / AccentLight2)` 与 macOS `NSColor.controlAccentColor`，严禁未文档化注册表）。任何系统强调色均须通过全表面 WCAG AA 对比度守卫（`on-accent` 与 `accent-text` 全宿主 `≥ 4.5:1`，焦点环与 `3px` 指示条 `≥ 3.0:1`），任一表面不达标或不可读时自动回退至当前精选预设并在设置与诊断页内联说明原因。明确输出使用紫色（light #6D4BD6 / dark #B9A4F4）。info 状态语调向青蓝偏移（light #0E6D7A / dark #6FD6E6）。窗口、卡片、导航、细线和次要按钮一律是 Fluent 中性灰（OLED 纯黑为 `#000000` 起步的纯黑中性阶），不再使用冷调蓝灰；平台身份为小图标与文字，不给整个页面染色。success/warning/danger 仅表示真实状态，始终配文字或图标。上涨/下降不是成功/失败，不默认使用红绿。

平台色（[工单 #412](https://github.com/bahayonghang/ccr/issues/412)）固定跟随平台，不随排名或筛选变化；侧栏图标、身份圆点、图例和图表都取自 `theme::platform_color`。图表系列在它之上把饱和度乘 0.72（`theme::chart_series`），堆叠顺序固定为 Claude Code、Grok、Codex、Antigravity、OpenCode、Kimi、Pi（`theme::PLATFORM_ORDER`），“其他”排在最后。改动任何一个平台色都要通过 `src/theme/platform_palette_tests.rs`，它检查图表实际使用的颜色，深浅主题分别满足：

- 固定顺序中的相邻平台之间，以及 Grok 与 Antigravity 之间：正常视觉色差 ≥ 15，红色盲与绿色盲模拟下的色差 ≥ 8。色差是 OKLab 欧氏距离 × 100；模拟采用 Machado 2009 模型、强度 1.0，作用于线性 sRGB。
- 每个系列和“其他”对图表绘图区（浅色、深色、OLED 的 `sheet-solid`）≥ 3:1；平台对比的趋势柱在行悬停底上也 ≥ 3:1，含高对比度（由概览卡片测试检查）。
- 不相邻的平台不保证达到上述色差（例如 Claude Code 与 Codex 为浅色 9.8、深色 10.7），由图例、分段间隔、悬停提示和精确数值表辅助识别。

中性层按 Fluent 角色命名，唯一 owner 是 `src/theme.rs`，再映射进唯一的 Kit Theme：

| 角色 | light | dark | 用途 |
| --- | --- | --- | --- |
| `window-bg` | #F3F3F3 | #202020 | 不透明参照底；不透明窗口时由根插件实色绘制，Mica 下根透明 |
| `sheet` | 白 0.50 | 白 0.035 | 铺在内容区的中性雾面层；侧栏在 Mica 下不铺，直接露出窗口材质，在 Acrylic 与 Vibrancy 下铺同一层；二者以 1px `sheet-edge` 竖线分隔 |
| `layer-strong` | 白 0.78 | 白 0.06 | 内容区内需要更实的局部层 |
| `well` | 黑 0.04 | 白 0.045 | 凹槽：分段胶囊容器、读数井 |
| `control-face` | 白 0.70 | 白 0.06 | 次要按钮等控件面 |
| `hover` / `press` | 黑 0.04 / 0.06 | 白 0.06 / 0.09 | 中性悬停与按下 |
| `sheet-solid` | #FFFFFF | #2B2B2B | 不透明阅读面：表格、列表、输入、代码 / 日志、图表绘图区 |
| `flyout` / `tip` | #FCFCFC | #2C2C2C | 不透明菜单、下拉与 tooltip 面（始终实色、无阴影） |
| `scrim` | 黑 0.22（实色链预合成到 `window-bg`） | 黑 0.44（同上） | 模态遮罩：半透明材质链透出底层工作区与系统材质，不透明 / OLED 链退回 `alpha == 1.0` 实色 |
| `dialog-surface` | 白 0.94（实色链退回 `flyout`） | #242424 0.92（同上） | 模态对话框分层毛玻璃面：配 `1px stroke-strong` 与半透明态内部 `1px` 顶部高光线，最差底色下正文/次要文字仍 ≥ 4.5:1 且无阴影透底 |
| `sheet-edge` / `stroke-strong` | 黑 0.08 / 0.14 | 白 0.08 / 0.14 | 装饰细线（内容区与面板 / 菜单描边），不适用 3:1 |
| `control-edge` | 黑 0.4458 | 白 0.5442 | 控件边界（Fluent ControlStrongStroke），≥3:1（OLED `#8A8A8A`） |
| `card-bg` / `card-hover` | 白 0.70 / 白 0.85 | 白 0.0512 / 白 0.0837 | 64px 设置卡片、展开卡与运行概览面板的底面；`card-hover` 只用于可交互的设置卡（OLED `#161616` / `#1E1E1E`） |
| `divider` | 黑 0.08 | 白 0.0837 | 展开卡内部与列表 1px 装饰分隔线（OLED `#1F1F1F`），不适用 3:1 |
| `nav-selection` | 黑 0.042 | 白 0.075 | 主侧栏与设置侧栏 6px 圆角中性选区底（配 3px 左侧强调竖条；OLED `#1F1F1F`）。主侧栏的父层是 `window-bg`（Acrylic 与 Vibrancy 下是 `sheet`），设置侧栏的父层是 `sheet` |
| `sidebar-muted` | #525252 | 同 `text-muted` | 主侧栏的分组标题、版本号、工作台状态与设置摘要 |

六组 token 链：`{Light, Dark} × {半透明参照链, opaque()}` 加上 `OLED Pure Black`（参照链与 `opaque()` 均为全实色 `alpha == 1.0`，地面 `#000000`，阶梯中性层 `#0B0B0B / #121212 / #161616 / #1E1E1E / #1F1F1F / #262626`，阅读面 `#0F0F0F`，弹层 `#1A1A1A`，控件边 `#8A8A8A`，正文 `#F5F5F5`，辅助 `#ADADAD`）。半透明参照链按 `window-bg → sheet → layer-strong / card-bg / well / control-face / hover / press / nav-selection` 合成；`opaque()` 把每个半透明层预合成到父层，产出每个面 `alpha == 1.0` 的同一套颜色。主侧栏没有面层，悬停、按下与选区在不透明链上改为预合成到 `window-bg`（选中：浅 `#E9E9E9`、深 `#313131`）。`scrim` 与 `dialog-surface` 在半透明材质链保持通透磨砂暗化遮罩与高可读性分层毛玻璃面，在 `opaque()` 与 `OLED` 链严格预合成为 `alpha == 1.0` 实色（OLED 遮罩为 `#000000`，对话框退回 `#1A1A1A`），确保高对比度、减弱透明度与 OLED 模式下零透传。

对比度门禁（`src/theme.rs` 单测）覆盖全部 **6 组色彩链 × 6 组精选强调色预设**：正文、次要正文、占位与禁用标签（muted）、主色文字（`accent-text`）、主操作（`on-accent` 落在 `accent / hover / active` 上）、危险红主按钮（`on-danger` 落在 `danger_fill / hover / active` 上，Light `#B91C1C` / Dark & OLED `#C81E1E` 配 `#FFFFFF`）、模态毛玻璃面（`dialog-surface` 叠加最差纯黑/纯白与 6 组系统材质样本后的 `text` / `muted`）、输出与状态文字 `≥ 4.5:1`；`control-edge`、焦点环与 `3px` 左侧强调指示条 `≥ 3.0:1`；装饰细线豁免；断言不透明链与 OLED 链全部 `alpha == 1.0`、图表绘图区（`sheet-solid`）始终不透明；另覆盖系统强调色守卫对合格候选的放行与对低对比度候选（如 `#F38064`、`#0078D4`）的拒绝回退。

**系统材质样本（#409）**。固定的 `window-bg` 不能代表半透明窗口，所以侧栏、页头和概览面板还要在下面六个底色上检查。它们是系统材质合成后的结果，不是壁纸原色：

| 样本 | light | dark | 依据 |
| --- | --- | --- | --- |
| 亮 | #F5F2F6 | #241E20 | Mica 实测：浅色标题栏、深色侧栏空白区 |
| 暗 | #DADADA | #0A0A0A | Mica Alt 的亮度下的中性灰（无彩色壁纸），由下述规律推得 |
| 彩色 | #E1D6DB | #1D000B | Mica Alt 实测：偏红壁纸下的侧栏空白区 |

依据：[#350 原生记录](../.trellis/research/gpui-settings-350/native.md)采集时侧栏还没有面层，读数就是材质本身。同一材质的读数换算成亮度（0.299R + 0.587G + 0.114B）后不随色相变化：浅色 Mica 恒为 `#F3`，浅色 Mica Alt 为 `#DA`，深色 Mica 为 `#20`，深色 Mica Alt 为 `#0A`。据此推断壁纸主要改变色相，亮、暗两端由材质种类决定；纯白与纯黑壁纸没有单独采集。2026-12-23 在 Windows 11 上再次采集时，材质只给出中性灰：Mica 为浅 `#F3F3F3`、深 `#202020`，Mica Alt 为浅 `#E8E8E8`、深 `#202020`。Mica Alt 的亮度与上面的规律不同，说明它并非恒定；但四个读数都落在亮、暗样本之间，样本范围不变。

- **叠加顺序**：侧栏 = 材质 → 行底色（悬停、按下、选区），Acrylic 与 Vibrancy 下为材质 → `sheet` → 行底色；页头 = 材质 → `sheet`；概览面板 = 材质 → `sheet` → `card-bg`，Acrylic 与 Vibrancy 下为材质 → `sheet` → 不透明 `sheet-solid`；绘图区、表格和列表 = 以上各层之上的不透明 `sheet-solid`。`well`、`control-face`、悬停底和细线是控件自身的淡色，不算面层。
- **门槛**：文字 ≥ 4.5:1，图形、焦点环、控件边界与强调竖条 ≥ 3:1，深浅主题和 6 组强调色都要通过。`src/theme.rs` 逐层计算，`src/shell/platform_icon_tests.rs` 从真实窗口已绘制的侧栏读取底色后叠到样本上复查。
- **不达标时**：先调整墨水或填充的颜色；仍不达标，该区域退回内容区面层的底色，即铺 `sheet`，不再直接露出材质或加卡片。概览面板本来就在 `sheet` 上，退回的是不透明的 `sheet-solid`。Mica 家族只用到第一步：浅色 `text-muted` #5F5F5F 在 Mica Alt 侧栏的悬停、按下和选中底上只有 3.97–4.19:1，所以侧栏改用 `sidebar-muted` #525252。Acrylic 与 Vibrancy 用到第二步，见下条。
- **Acrylic 与 Vibrancy：侧栏退回面层**。`Blurred` 请求的亚克力只带 1/255 的黑色着色，系统不为它统一亮度，底色随窗口后面的内容变化，没有可以固定的样本。2026-12-23 在 Windows 11 上用桌面合成截图实测（侧栏当时没有面层）：

  | 主题 | 窗口后面 | 侧栏底色 | 内容区面层 | 结果 |
  | --- | --- | --- | --- | --- |
  | 浅色 | 深（#101010） | #161616 | #898989 | 侧栏文字几乎不可见 |
  | 浅色 | 亮 | #D4D4D4 | 未记录 | 正常 |
  | 深色 | 亮（白） | #D0D0D0 | #DBDBDB | 侧栏与内容区都不可读 |
  | 深色 | 深 | #151515 | 未记录 | 正常 |

  没有一种固定墨水能同时适配 `#161616` 和 `#D4D4D4`，所以侧栏铺回一层 `sheet`，与内容区同底；行底色仍是同一组淡色，叠在 `sheet` 上。macOS Vibrancy 同样处理：引擎在 `NSVisualEffectView` 更新图层时去掉系统的着色层、桌面染色和饱和度滤镜，只留下模糊，亮度同样随背后内容变化；这一判断来自 `gpui-pre-macos 0.3.15` 源码，没有实机读数。规则由 `MaterialPlan::has_fixed_luminance` 决定，Kit 的 `sidebar` 槽与侧栏使用同一个值；Mica、Mica Alt、不透明与 OLED 不变。
- **Acrylic 与 Vibrancy：概览面板退回实色**。2026-12-23 用桌面合成截图实测半透明面板：深色主题配白色背景时面板为 `#DFDFDF`，白色的指标数字和标题几乎不可见；浅色主题配深色背景时为 `#DBDBDB`。#409 之前概览面板是实色，没有这个问题，所以这两种材质下面板改用不透明的 `sheet-solid`，描边和圆角不变；里面的实色区与它同色。设置卡片仍是 `card-bg`。
- **Acrylic 的原有限制**：主题明暗与窗口背后内容相反时，页头、侧栏和其他页面直接写在 `sheet` 上的文字仍可能低于 4.5:1。铺回面层后按 `#161616` 计算，浅色侧栏名称约 5:1，次要文字约 2.3:1；深色主题配亮背景时，名称也只有约 1.5:1。按当前颜色，侧栏在材质灰度不低于 `#A9`（浅色）或不高于 `#29`（深色）时全部达标，页头在不低于 `#D3` 或不高于 `#3D` 时达标。本票不改 Acrylic 的着色。

窗口明暗跟随应用的实际主题（唯一写入点 `src/theme/dark_mode.rs`），`OLED 纯黑`（`theme = "black"`）视为深色并写入 `1`。Windows 上 Mica/Mica Alt/原生标题栏明暗由 DWM 属性 `DWMWA_USE_IMMERSIVE_DARK_MODE` 决定；应用在首帧前、每次系统外观回调（回调内与随后前台轮次）、每次窗口激活、每次系统设置变化（`UISettings` `ColorValuesChanged` / `AdvancedEffectsEnabledChanged` 经 `src/system_settings.rs` 合并，同时刷新材质与系统强调色）四个时机无条件写入，不因 token 未变而跳过。

## Typography

| 角色 | 字号 / 字重 | 用法 |
| --- | --- | --- |
| 页面标题 | 20 / 600 | 页面主标题，每屏一个 |
| 分区标题 | 16 / 600 | 列表或编辑分区 |
| 正文/控件 | 14 / 400 或 500 | 文案、按钮、输入 |
| 元信息/数据 | 12 / 400 | 时间、版本、辅助信息 |
| 主要数值 | 24 / 500 | 仅有明确分析价值时使用 |
| 主读数 | 32 / 600 | 用量页的记录费用与平台工作台的本月费用，每屏最多一个 |
| 概览指标 | 28 / 600 | 运行概览的四个读数，大小一致，不分主次 |

Windows 用 Segoe UI Variable / Segoe UI，中文由 Microsoft YaHei UI 等系统 fallback；macOS 用系统 UI 字体与 PingFang；Linux 用可用系统 sans 与 Noto CJK fallback。读数与精确值表的数字使用系统 UI 字体并开启 OpenType `tnum`（`theme::tabular_figures()`），不用带斜杠零的 mono；Windows 上 Segoe UI Variable 的“1”默认是比例宽，`tnum` 后与其他数字同宽，已用真实 DirectWrite 整形确认（`.trellis/tasks/11-07-gpui-airy-glass-material/research/numeric-font-probe.md`），原生像素与 macOS/Linux 未验收。代码、路径与命令文本仍用系统 mono（Consolas / Menlo / DejaVu Sans Mono 等）。GPUI 字体选择不是 CSS 字符串，按 OS 和可用字体配置 text system，再实测 CJK fallback。

使用系统字体是为避免启动字体下载和大字体资源；不打包商业字体。标签不强制英文大写；中文不加宽字距。20px 标题字距 -0.012em，14px 正文字距 0。数值右对齐，label 左对齐；无数量时显示“暂无数据”或不适用状态，不能用假零填充。

全局设置允许分别选择界面字体、代码/等宽用途字体及各自字号。默认沿用系统 UI 14px 与 mono 12px；界面基准范围 12–20px，mono 范围 11–20px，步长 1。正文、标题、元信息与读数按界面基准保持原比例（运行概览的四个指标受格宽限制，见 KPI 带）；代码/日志/路径与源码编辑区使用独立 mono 字号。固定/虚拟数据行容纳两套字号，实际行高与虚拟列表步幅保持一致；图标和窗口几何不随文字等比放大。

两个可搜索字体下拉共享 GPUI text system 本机可用家族目录，每进程缓存一次，不在 render 中枚举，不下载字体。不将目录宣称为完整等宽分类；代码用途保留对齐预览。缺失字体保留请求值并明确提示系统回退。四项偏好独立写入 GPUI 偏好文件，旧版缺字段沿用默认；主题切换、系统明暗变化与窗口保存不得重置它们。恢复默认只作用于字体和字号，保存失败明确说明本会话生效但未保存。字体目录、实际 face、CJK fallback 与 tnum 效果分别验证，不以请求字体日志代替真实渲染证据。

## Layout

默认窗口 1280×800 logical px，最小 960×640。无营销 hero、插画背景或页脚 CTA。侧栏 216px，页内分段胶囊行无边框、无固定高度；窗口底部没有状态栏，主内容一直铺到底边。主内容 padding 24px，窄窗 16px。间距来自 4/8/12/16/24/32。

侧栏上方是产品名和工作台状态，12px 版本号紧跟产品名。目的地按用途分组：运行概览单列在最上方，不带标题；「活动」含用量、Agent 会话；「平台」含 Claude Code、Codex、Grok、Antigravity、OpenCode；「管理」含 MCP 管理、命令、签到管理、同步；设置固定在目的地下方，不随中间区域滚动；最底部是执行环境状态块，见「Platform workbench and navigation」。默认首页是运行概览：先看本机是否已连上用量库和会话归档，再看该窗口内已经读到的记录费用、请求、token 和会话；需要同步用量或安装 llmusage 时，处理入口就在页头状态旁。平台对比只在读取成功后出现；没有记录的平台合并成一行文字，库不存在或查询失败时不铺零值。会话未索引写“未索引”，归档过期写“未更新”，不把归档里的未知写成 0。工作台初次进入使用浅色；设置里仍可改回跟随系统或深色。概览面板是一层半透明卡片，不是嵌套玻璃，也不是营销卡片墙。

**运行概览的面板材质**：指标、平台对比、图表、活动、分布和排行面板都用设置页的卡片：`card-bg` 底、1px `sheet-edge` 描边、8px 圆角，不加阴影和模糊；只有在 Acrylic 与 Vibrancy 下底色换成不透明的 `sheet-solid`。卡片是最后一层半透明面，里面不再放卡片。绘图区（逐日图、热力图、分布图，连同坐标轴标签和色阶图例）、精确值表、平台对比列表（列标题、平台行、合计行和“没有记录”一行）和排行列表放在 4px 圆角的不透明 `sheet-solid` 实色区里；实色区向卡片留白外扩左右 8px、上下 4px，所以内容的位置和尺寸不变，柱子、色块、行焦点环也不会伸出圆角。新增面板一律用 `features/overview/mod.rs` 的 `card` / `panel` 和 `reading_area`，不自己写底色。

**运行概览的三档布局**：内容宽 = 窗口宽 − 侧栏 − 1px 分隔线 − 两侧内边距，最宽 2000px，超出后居中；页头与面板同宽。面板间距 16px。档位、列宽和高度上下限的唯一来源是 `features/overview/geometry.rs`，它只读窗口宽度。

| 档位 | 条件 | 排列 |
| --- | --- | --- |
| 单列 | 窗口宽 < 1040 | 指标 2×2，图表、平台对比、活动、请求分布、排行依次向下；内边距 16px |
| 双列 | 窗口宽 ≥ 1040 且内容宽 < 1600 | 指标一行四格；图表（占剩余宽度）与平台对比（396px）并排；活动占满整行；请求分布与排行 1:1 |
| 宽屏 | 内容宽 ≥ 1600（窗口宽 ≥ 1865） | 第一行：指标竖排（248px）、图表（占剩余宽度）、平台对比（480px）；第二行：活动（910px）、请求分布与排行平分剩余宽度 |

- **对齐**：同一行面板的上下边对齐，内容顶部对齐。高度由该行最高的面板决定；图表与平台对比之外的面板只留出内容下方的余量，不拉伸内容。
- **绘图区高度**：单列固定 232px。双列基准 232px，只在平台列表更高时增高。宽屏基准 320px，吸收页面的多余高度，最高 560px；页面放不下时先收到基准，再放不下才纵向滚动。只有同一行的列表或竖排指标（大字号）需要更高时才超过上限，以保持下边对齐。
- **平台行高**：单列固定 46px。双列与宽屏先从列表高度中扣除列标题、合计行（40px）和“没有记录”一行，剩余高度由平台行均分，单行 40–140px，趋势图随行高变化。列表需要的高度超过绘图区时由绘图区补齐；行数少、到达 140px 时平台行靠上，余量留在列表下方。
- **分配方式**：标题、图例和说明行的高度随界面字号、语言和换行变化，不预估；布局引擎在同一帧内按上述上下限分配。
- **一屏**：默认字号下，2048×1080 窗口内所有面板可见，不滚动。任何宽度下整页都不横向滚动。
- **跨档**：各档只改变没有 id 的外层排列，面板的 id 路径不变；拖动窗口时保留页面滚动、热力图位置、精确数值表的滚动与焦点、展开状态和按钮焦点。
- SSH 环境只有页头、指标和平台事实行：单列 2×2，其余宽度一行四格，内容宽同样最多 2000px。

运行概览的内容：

1. **页头一行**：唯一 h1“运行概览” + 外壳 lens 胶囊（“汇总 / 监控”，英文 Summary / Monitoring；标题和侧栏仍写“运行概览 / Overview”）在左，整页作用的 7D/30D/90D 范围胶囊与“重新读取 / Reload”在右；其下一行状态（来源 · 查询窗口 · 截止日期与时区，演示数据另标），并写用量数据状态，例如 `Last successful sync (any source) MM-DD HH:mm / 上次成功同步（任意来源）MM-DD HH:mm`（报告时区）。重新读取只重读本机数据，不启动导入；它是 refresh-cw 图标加文字的 ghost 按钮。
   - **更新**：切换范围、重新读取和后台重读（导入或会话索引完成）都保留当前内容，只有第一次读取用加载占位。更新中范围胶囊显示目标范围，状态行把“本机用量 / Local usage”换成“正在更新 / Updating”，范围仍写当前内容的“截至某日的 N 日”；两者几乎等宽，开始更新时面板不跳动。失败时继续显示上一次成功的内容，状态行写“更新失败：原因 · 当前显示：…”，范围胶囊回到该内容的范围。只认最后一次选择，迟到的旧响应丢弃。切换执行环境一定清空，不留另一环境的读数和数据状态。SSH 概览是例外：#408 没有调整它的功能，“刷新 SSH 状态 / Refresh SSH facts”仍先清空上一份快照再读取，失败时只写原因。
   - **滚动**：更新中和失败时各处滚动不动。成功后页面和热力图保持原位，超出新内容时停在有效范围内；精确数值表只在范围改变时回到顶部。热力图第一次出现时露出最新一周。
   - **播报**：状态行是 `Role::Status` 加 polite live region，正在更新、更新完成和更新失败都在这里播报。无障碍名称写全：“正在更新… · 当前显示：… / Updating… · Showing: …”和“已更新 · … / Updated · …”。
   - **依据**：状态只读 llmusage 的 `run_log` 与 `worker_lock`，不清锁、不改记录。llmusage 会记录成功、失败、中止和运行中的同步。只看导入用量的命令，按记录顺序取最新一条。运行中的记录只有在锁未过期、且取锁不晚于记录开始时才写“正在同步”，否则写“上次同步未正常结束”；失败与中止写“上次同步失败”“上次同步已中止”。这三种异常同时保留上次成功时间，并写“较新的用量可能不完整”。失败的同步仍可能导入部分数据，所以不推断哪些日期“未导入”。取锁时间与记录开始时间按整秒比较（运行记录只写到秒），有 1 秒以内的误差；锁或记录的时间读不出时，不能证明有进程在写，按未正常结束处理。本应用启动的导入在排队、等锁时还没有运行记录，也写“正在同步”；首次导入时用量库还不存在，同样如此，不显示安装入口。
   - **过期**：最后一次成功同步的本地日期早于报告截止日，或没有成功记录（写“未记录成功同步”）。有成功时间时附“较新的用量可能不完整”。旧版 llmusage 缺少所需的表或字段时只写上次成功时间；记录读不出时写“无法读取同步记录”，不判定过期。
   - **入口**：只有过期或异常时，文字旁才有 warning 圆点和“同步用量 / Sync usage”。它打开用量页现有的确认面板，确认前不启动导入。“正在同步”优先于过期，不提供重复入口。用量库不存在时由状态行写明原因，并只提供“安装或更新 llmusage”；其他情况不显示安装入口。SSH 环境不显示本机状态和这两个入口。本应用的导入开始时重读状态，结束后状态与读数一起重读。入口随重读消失时，仍停在上面的键盘焦点交给“重新读取”，用户已移走的焦点不动；会话指标里的“打开 Agent 会话”链接同样处理。文案来自 `features/data_status.rs`，各处共用。
   - **会话归档**：同一状态行还写本机会话归档上次完整索引时间，例如 `会话归档上次完整索引 MM-DD HH:mm`（报告时区，跨年时带年份）。上次完整索引早于当前范围起始日，或有记录但时间无法确认时，写“会话归档未更新”并带 warning 圆点；未索引或无法读取时照实说明。概览只读归档，不建表、不迁移，也不启动索引；本机索引提交后自动重读。完整索引时间取扫描结束的时刻，只有所有来源都没有报错时才更新；加密或只能部分读取的会话来源不算失败。首次索引就有来源失败时，写“会话归档未更新”和“上次完整索引时间未知”，不写“未索引”。这一行与会话指标都用当前报告的首尾日期判断，页面跨过午夜后两处仍一致。SSH 环境不显示这一行。判断规则只在 `ccr_app::sessions::archive_index`，KPI 与 Agent 会话页共用。
2. **KPI 带**：一张卡片内 4 格，以 hairline 分隔，按档位排成 2×2、一行或竖排，不做同形卡片墙。记录费用、请求、Token、会话都只统计页面所选的 7D/30D/90D，边界按报告时区。四个读数同为 28/600，随界面字号缩放；大字号下格宽不足 5.5 个字宽（按读数字号，放得下 “Unavailable” 和六位数费用）时四格一起收小，但不因此小于 28px，也不折行、不截断。收小只看格宽，不看当前读数。每格三行：12px muted 标签、读数、12px 说明，行高固定，所以同一行的读数共用基线。说明位写周期对比或状态原因。记录费用取带估算覆盖信息的读数（与用量页同一读数）；费用不可用，或会话未索引、未更新、不可用时，读数位以同字号的 muted 文字写状态，不写 0。会话读数按上次完整索引的日期判断：早于范围起始日或时间未知写“未更新”；在范围内但早于截止日写数字，说明位注明“完整索引截至某日”，之后已写入的会话照常计入；不早于截止日写数字和周期对比，此时的 0 才是真实的 0。精确值、估算覆盖和派生的“日均 = 总量 ÷ 窗口天数”放在读数的 tooltip 与无障碍标签中，后者必须标“日均 / avg”。指标格只读：不是按钮，没有 hover 与焦点反馈；唯一例外是会话“未更新”时说明位里的“打开 Agent 会话 / Open Agent sessions”链接，它只打开该页，是否后台更新由该页按现有规则决定。
3. **平台对比**：一张卡片，标题“Platform comparison / 平台对比”，旁写“同一刻度 · 单日最高 N 次请求”。每个有记录的来源一行，按请求数从多到少，四列依次是名称（8px 色块 + 平台名）、逐日趋势、请求数和占比；行高见三档布局，行间 hairline，文字与列宽按界面字号缩放。在 396px 面板里放大字号时先收窄名称列的余量和趋势列，平台名、请求数和占比不裁切。
   - **读数**：占比 = 该来源请求数 ÷ 全部来源请求数，写整数百分比，有请求但不足 1% 写“<1%”。只有 Token、没有请求数的来源也算有记录，照样成行，写 0 次请求和 0%；图表画的是请求数，它不占系列，图中的“有记录天数”也按请求数计。来源 id 由 `ccr-usage` 归并：`antigravity`、`antigravity_ide`、`antigravity_app` 是一个 Antigravity，总数、逐日序列、筛选和排行同口径，界面不显示后两个原始 id。数据取自 `Dashboard::source_daily_series`，它包含所有有记录的来源，每日之和等于总数。
   - **趋势**：所有趋势图使用列表内同一个最大单日值，不按各自最大值缩放；柱高按绘制时的实际高度计算，非零值至少 1px。横轴覆盖所选范围的每一天，柱宽不超过 24px。颜色与逐日图同为 `theme::chart_series`。
   - **行数**：最多 6 行。有工作台的五个平台（Claude Code、Codex、Grok、Antigravity、OpenCode）只要有记录就单独成行，其他来源按请求数补满，选出的行仍按请求数排序；剩下的合并成“其余 N 个来源 / N other sources”和合计，这一行不占名额。
   - **没有记录**：五个平台中没有记录的合并成一行“没有记录：… / No records: …”，不写 0；其他来源没有记录时不列出。没有任何记录时只有这一行。
   - **操作**：有工作台的行是按钮，悬停用 muted 底、键盘焦点用 2px 焦点环，点击、Enter 或 Space 进入该平台的工作台；其他行和合计行只读，没有悬停、焦点和点击。每行的无障碍名称写平台、请求数和占比，例如“Codex · 1,234 次请求 · 占比 45%”。
   - 列表不滚动：窄宽时收窄趋势列，落在列表上的滚轮只滚整页。
4. **逐日请求图与活动**：图表面板含可展开的精确值表；表内存在轴向溢出时该方向滚轮留在表内不双层滚动整页。全部来自同一次报告，不新增查询；用量数据状态单独读取，报告读不出时仍能说明原因。还没有报告时只有图表面板，占满内容宽。
5. **请求分布与排行**：请求分布（Hourly / Weekday 胶囊）与排行（Models / Projects / Agents 胶囊，前 8）宽度相等。没有活动投影时不显示这两个面板，活动占满整行并说明原因。

运行概览的模块规则：

- **逐日请求图**：调用方只给宽高，柱子、刻度、日期和悬停命中都由 `features/overview/plot.rs` 按实际尺寸计算，改变尺寸时一起变化。
  - **范围**：画出所选范围内的每一天，开头和末尾没有记录的日子也占位，画虚线基线。有记录的天数少于范围天数时，标题旁写“N 天中 M 天有记录 / Records on M of N days”，不推断是没有用量还是尚未导入。
  - **系列**：所选范围内请求最多的 4 个有平台色的来源单独显示，并列时取堆叠顺序在前的；其余来源合并为中性色的“其他 / Other”。图中合计等于请求总数。选择与顺序只由 `features/overview/daily.rs` 决定，柱子、图例、悬停提示和精确值表的列都读同一组系列。
  - **刻度**：从 0 开始的整数刻度，间隔取 1、2、5 × 10ⁿ，最多 5 段；上限 ≥ 10,000 时缩写（5K、1.5M）。刻度数字在绘图区左侧，日期在零线下方，两者与柱子互不重叠；没有任何记录时只有 0。
  - **柱子**：每天一格，柱子在格内居中，宽度不超过 48px，间隔最多 3px。先按刻度定出整柱高度（有记录时至少 1px），再在其中分配各段：每段至少 2px，段间露出 1px 阅读面，抬高小段占用的高度从大段扣除，所以柱子不超过刻度上限。整柱放不下全部分段时，请求最少的段不画，数值仍在精确值表中。仅最上段有 2px 圆角。
  - **日期**：最多 7 个，居中写在对应柱子下方；宽度不够时减少数量，不重叠。
  - **悬停**：落在色块上读该来源，落在同一天的其他位置读当天合计；刻度栏和日期行不弹提示。
- **活动面板**：标题“Activity”，口径“Last 53 weeks · since YYYY-MM-DD”（起点在一年前，保留年份，避免被读成本月）。53 周 × 7 天网格，周一在上，只标周一/周三/周五；晚于报告截止日的格子不画。格子 = clamp(floor((面板宽 − 2 边框 − 32 内边距 − 28 星期标签列 − 52×2 格间距) / 53), 8, 14)，算出小于 8 时取 8 并在面板内横滚，星期标签列固定不动，默认露出最新一周，竖向滚轮仍只滚整页。色阶用 `theme::heat_level`，按非零日的四分位分 1–4 档。全部 53×7 色块合并在单个 `Canvas` 内一次绘制（不生成逐格布局/无障碍节点），鼠标悬停在有记录格上时按坐标 O(1) 命中显示 tooltip（`YYYY-MM-DD · N requests`），空格与未来格不弹 tooltip。摘要写活跃天、当前连续、最长连续、最忙日，与网格同一 53 周口径，始终放在网格下方。图例 Less ▢▢▢▢▢ More 紧贴网格下方并与网格右缘对齐，摘要排在图例之后。网格容器的无障碍标签就是摘要句。53 周内没有记录时写“No requests in the last 53 weeks”，不铺 0 格；投影读取失败时用虚线空态面板说明原因。
- **周期对比**：记录费用、请求、Token 和会话在各自说明位与紧邻的等长上一周期对比，写“较前 N 天 / vs previous N days”加中性墨色的上下箭头和百分比，不用红绿表示好坏；相等写“持平 0% / Unchanged 0%”，舍入为 0 的变化写“<0.1%”。无法比较时只写原因，不写百分比：上一周期无记录、上一周期读取失败、上期基数为零、估算覆盖不完整（仅费用）。周期与算法来自 `ccr_app::usage::read::read_comparison` 和 `PeriodChange`，文案来自 `features/usage_copy.rs`，用量页与概览共用，不另写一套。tooltip 与无障碍标签附上期读数。会话只有在归档覆盖到截止日时才显示对比，日期与用量的上一周期相同。
- **请求分布**：Hourly（24 柱）/ Weekday（7 柱，周一在前）胶囊，高度 160px，中性柱加 primary 峰值柱，说明写“Peak 14:00 · N requests · All history”。全为 0 时画虚线基线加文字。
- **排行**：Models / Projects / Agents 胶囊，取请求数大于 0 的前 8 行。名称单行省略并带 tooltip；Projects 显示路径末段，Agents 用平台显示名。行高 28px，比例条中性底、primary 填充，以当前榜首为满格；数字 tnum 右对齐。无行时写“No records”。
- **无障碍**：每张面板是以自己标题命名的 `Role::Group`，标题文字不再单独播报；指标带没有可见标题，名为“指标 / Key figures”。逐日图的绘图区读作一张图（`Role::Image`），名称写范围与图中合计，逐日数值由精确数值表读出；图例是列表。只有名称、没有角色的节点不会进入无障碍树，新增节点两者都要写。Windows 给纯文字节点（`Role::Label`）取名时只读 value，单设 `aria_label` 时读屏器拿到空名称；纯文字一律用 `shell/semantics.rs` 的 `named_text`，它同时写入两处。
- **口径**：四个指标、周期对比与逐日图跟随页面范围胶囊；活动面板标 53 周；分布与排行标 All history。不同口径的读数必须写明，不能放在同一口径标题下。全平台聚合数据不用平台身份色。

主列表与详情默认 3:2，列表至少 360px，详情至少 320px；空间不足时详情转为内容区内单页 drill-in，带明确返回操作，不把普通溢出塞进 modal。列表行单行 36px / 两行 56–60px，表头 32px，表格独立滚动；不要让整个窗口横向滚动。分页与 virtualization 必须保留键盘选择和 stable ID。

MCP 管理页自上而下：

1. **页头一行**：左侧是唯一 h1“MCP 管理”和外壳 lens 胶囊（MCP Manager / Configuration converter）；右侧是“重新读取”（ghost，refresh-cw）和“添加服务器”（primary，plus），空间不足时整组换行。下一行是 12px muted 描述，只写一句。平台内 MCP 不带全局胶囊，平台 tab 与唯一 h1 由外壳承载。
2. **工具栏**：左侧是 `badge::search_field`，placeholder 写“Search name or command / 搜索名称或命令”，按名称或命令做不区分大小写的子串匹配；其后是平台胶囊“All n | Claude Code n | Codex n | Antigravity n”。右侧是“预设”（star）和“批量与同步”（gallery-vertical-end）两个 ghost 按钮。平台计数在搜索之前按 catalog 计算，只列有条目的平台，项目文件来源计入 Claude Code。平台胶囊与搜索取交集，两者都过滤掉全部条目时，用虚线空态说明，并给出“清除搜索与平台”。平台作用域下不显示平台胶囊。
3. **来源健康条**：每个来源文件一个不可交互的 22px、4px 角 chip，内容是“指示符 + 短名 · 读数”。完整原句同时作为 aria label 和 tooltip；窄宽时在条内横向滚动。
   - 有条目：success 实心圆点加条目数。
   - 空：muted 实心圆点加“none”。
   - 未找到：空心圆点。
   - 未读取：空心圆点加虚线边；Grok 写“not listed”。
   - Invalid：triangle-alert，warning 语调；Unreadable：circle-alert，danger 语调。
4. **主体**：窗口宽度 ≥ `SPLIT_WIDTH`（1200）时，列表与 pane 按 3:2 并排，间距 16，列表 ≥ `LIST_MIN_WIDTH`（360），pane ≥ `DETAIL_MIN_WIDTH`（320）。外层列只负责尺寸，不带内边距和描边，实色阅读面板放在列内；列表与空态按内容收紧，超过可用高度时面板内滚动，实际详情继续填满。原因是 flex 基准为 0 时，taffy 会把条目自身的 padding + border 抬进基准，比例就不再是 3:2。
   - catalog 没有条目时，宽窗也只放列表列的空态面板，不并排第二块空面板。
   - pane 的内容按优先级决定：批量 > 编辑器 > 来源选择 > 预设 > 选中详情 > 空态。宽窗未选中时，pane 是虚线空态，汇总 catalog 读到的条数。不自动选中第一项；筛选让选中项不可见时，详情随之消失。
   - 窄窗 drill-in：pane 有内容时只渲染 pane，否则只渲染列表。进入 pane 后，焦点在下一帧移到 pane 的第一个控件。详情顶部有“返回列表”，返回后焦点回到原来的行。预设与来源选择用标题旁的“取消”，编辑器与批量用各自的关闭按钮。离页或重新读取后，延迟的焦点回调不再执行。
5. **列表行**：56px 两行（`MCP_ROW_HEIGHT`），左侧 16px 传输图标：square-terminal 表示 stdio，globe 表示只有 URL。
   - 第一行：14/500 名称，单行省略并带 tooltip；右侧是平台身份圆点加平台名。
   - 第二行：12px muted。先是命令（mono，省略并带 tooltip），只有 URL 时写“URL set (hidden)”；再接作用域“User”或“Project · 末段目录名”，完整项目键放在 tooltip。参数不显示。
   - 标签只在异常时出现：Disabled 表示 `disabled = true` 或 `enabled = false`，warning 语调，带 ban 图标；Read-only 表示这里不能写入的旧来源，neutral 语调，带 eye 图标。
   - 行的 aria label 是“平台 · 名称 [· disabled in the file] · 作用域 · 传输 [· read-only here]”。
6. **详情**：
   - 头部：40px 方块（primary 10% 底）里放传输图标；眉题是“平台 · 来源文件 · 作用域”（12 muted）；名称 20/600。
   - 操作行：“复制到…”、“编辑”、“删除”统一无图标，删除用 danger 文字，可换行。只读来源不给操作，只显示 eye 图标和一句说明。
   - 键值网格：标签在上，值在下；两列，窄时单列。字段依次是 Transport、Source、Command（mono，占整行，因为常是长路径；放在半宽单元格里会折成多行，把后续字段挤到折叠线以下）、URL（Set (hidden) / Not set）、Arguments（Set (hidden) / Not set）、Scope（项目键用 mono 并占整行）、State。State 写文件里 disabled / enabled 的原文，只有原文用 mono；未设置时用正文字体写“文件中未设置”。
7. **pane 内的其他内容**：
   - 预设行 56px：名称加一行描述和标签，单行省略，tooltip 补全；需要密钥时，用 warning 标签写出环境变量名。
   - 来源选择：“目标来源”和“项目目录”都有可见字段标签；项目目录输入框的 placeholder 是“Absolute path (optional) / 绝对路径（可选）”。
   - 批量：两种模式是 `semantics::tab` 胶囊。预设、来源、目标和“替换已有条目”都是 `badge::filter_chip`，未选中时有 control border；预设组上方显示 12px muted“预设”，替换开关归入“选项”组。选项行可换行。顶部说明是 12px muted 辅助句；替换开关的后果写在下方一句 muted 辅助文字里。“返回 MCP 列表”放在批量标题行右侧，较矮的分栏 pane 里也不会落到折叠线以下；确认区挂载时不显示它，返回由确认区的“继续编辑”承担。
   - 决策控件放在可变高度内容之前。编辑器的确认与保存，放在补丁文本区和表单之前；批量的“检查批量更改”、确认区与结果状态，放在设置选项和逐行列表之前。这样在 1280×800 的分栏 pane 里，主按钮和确认区的初始焦点都在视口内。
8. **诚实与掩码**：
   - 本页不启动服务器，也不推断进程状态，不出现 Running / Connected 一类徽章。计数只来自 catalog，未读取与不列出的来源照实写。
   - URL 值、args 值、env/header 的键名和值，不出现在列表、详情、aria label、tooltip 或快照里。
   - 编辑器补丁初值是 `{}`。URL、env/header 值输入框和批量凭据输入框保持 masked，批量凭据保存后清空。跨源复制得到的草稿不带凭据。

### Agent 会话标题与搜索（#396）

- **任务标题**：优先保留提供方的有效命名，否则跳过能确认的启动模板和注入上下文，取第一个有效用户请求。Codex 命名、事件和正文都先排除带有明确私有角色或类型的记录。无法推导时显示归档标识生成的短标识，不回退到文件名或会话 ID。列表与详情都单行省略，不把标题复制到 tooltip、无障碍标签或日志。
- **标题搜索**：即使还未刷新或来源已缺失，也按展示标题匹配，不匹配隐藏的启动模板。会话 ID 和项目路径仍能独立匹配。来源未变且摘要版本有效时，只补全缺失或无效的旧标题，不改原始转录、统计或活动时间。

### Agent 会话页结构

窗口高度低于随界面和等宽字号缩放的 `MIN_HEIGHT` 时采用紧凑布局：页面横向用 `NARROW_CONTENT_PADDING`，纵向内距、区间距和详情内距用 `CONTROL_GAP`。保留字号、行高、所有读数和操作，优先给可点击的列表与可滚动的转录留空间。页面自上而下：

1. **页头**：全局入口左侧是唯一 h1“Agent 会话 / Agent sessions”和一句 12px muted 描述，平台入口不重复标题。右侧依次是索引状态标签、“CCR 废纸篓”（仅本地全局或 Codex 作用域，已有提供方快照且 Codex 不是 NotInstalled 时显示；ghost，inbox）和“刷新索引”（primary，refresh-cw）。两颗按钮都是默认尺寸、图标加文字，与 MCP 管理页页头一致；空间不足时整组换行。
   - 索引状态与时间见下文「Agent 会话后台索引」。
2. **提供方 chip**：「来源探测 · 筛选归档 / Source scan · Filter archive」中的数字是发现的来源数，不是已索引会话总数。每个会话家族一个 `badge::filter_chip`，可多选；窄窗或紧凑布局时单行横向滚动，其余情况可换行。最近一次成功读取的提供方状态保留到下一次成功读取，列表失败不隐藏筛选。没有选中任何 chip 时表示全部提供方。chip 内容是“指示符 + 名称 · 读数”，完整句子同时作为 aria label：
   - 每个注册家族都能筛选或取消筛选历史归档。缺少探测读数时用 muted 实心圆点标「未知 / unknown」，不当作 0 或未安装；提供方当前不可用不代表已索引摘要不可读。
   - Available：平台身份圆点，比如“Codex · 3 sources”。NoData：muted 实心圆点，写“no files”。
   - NotInstalled：空心圆点加虚线边，写“not installed”。Error：circle-alert，danger 语调，写“unreadable”。提示浮层与无障碍描述只按已知类别给出本地化说明，其余写「未知错误 / Unknown error」，不透传错误原文。
   - 平台作用域锁定该家族，不渲染 chip，改用 muted 文字说明平台与同一来源读数，如「只显示 Claude 会话 · 来源探测：1 个来源 / Showing Claude sessions · Source scan: 1 source」。缺少该家族的读数时写「未知 / unknown」。
3. **工具栏**：左侧是 `badge::search_field`，placeholder 与 aria label 写“Search title, session ID or path / 搜索标题、会话 ID 或路径”；其后是两组互斥的 `semantics::tab` 胶囊：记录完整度“All records | Full record | Partial | Locked”（全部记录 | 完整记录 | 部分 | 锁定），来源状态“All sources | Live | Missing | Deleted”（全部来源 | 现存 | 缺失 | 已删除），两组有对应的 aria group label。用 tnum 显示筛选后本页会话数和「索引总数未知 / Indexed total unknown」，另标「最近活动优先 · 本地时间 / Latest activity first · Local time」，空间不足时换行。不从游标推算总数。读取中写「正在读取归档… / Reading the archive…」，同一查询保留缓存行，不报无匹配。未索引或读取失败时不显示数字。
   - 搜索按 Enter 立即查询；输入后防抖 300ms 再查询，每次输入让旧的防抖 token 过期，过期 token 到期后不执行。
   - 筛选变化（chip、胶囊、搜索）回到第一页，并关闭已打开的会话。
4. **操作反馈**：导出、克隆、移入或恢复的运行、失败与结果，在工具栏下方以一组 12px 文字陈述，带 `role=Status`。失败用 danger 墨色。空闲且没有结果时不渲染。切换平台作用域或环境不重放旧任务的反馈；在途写入仍保持互斥。
5. **主体**：窗口宽度 ≥ `SPLIT_WIDTH`（1200）时，列表与 pane 按 3:2 并排，间距 16，列表 ≥ `LIST_MIN_WIDTH`（360），pane ≥ `DETAIL_MIN_WIDTH`（320）。外层列只负责尺寸，不带内边距和描边，实色阅读面板放在列内，列表与空态按内容收紧、长列表限制在列高内，实际内容 pane 填满，原因同 MCP 管理页。1280×800 下列表约 576px、pane 约 384px。
   - pane 的内容按优先级决定：废纸篓 > 打开的会话 > 空态。宽窗未打开会话时，pane 是虚线空态，只汇总本页列出的行数。不自动打开第一行。
   - 没有可列出的会话、也没有打开的内容时，宽窗只放列表列，不并排一块空 pane。
   - 窄窗：打开会话时只保留页头和 pane（drill-in），不渲染提供方 chip 和工具栏，pane 顶部是“返回列表”；返回后 chip 和工具栏恢复。焦点在下一帧移到 pane 的第一个控件，返回后焦点回到列表，选中行不变。离页、重置详情或又打开别的会话后，延迟的焦点回调不再执行。
   - 窄窗打开废纸篓时，废纸篓按内容高度排在列表上方，列表保留 320px，整页纵向滚动。搜索框在工具栏里，废纸篓打开时宽窗与窄窗都可见、可点。
6. **列表**：`uniform_list` 放在 12px 实色面板内，基准行高 60px（`TWO_LINE_ROW_HEIGHT`），行底 hairline。列表容器是 `role=ListBox`，获得焦点后上下键移动选中，Enter 打开；点击直接打开。行是 `role=ListBoxOption`，带 `aria_selected`、位置与总数；行 id 仍是 `insights-row:{archive_id}`。选中行使用主题 `selection` 实色底和左侧 3px 强调色竖条，竖条不占排版宽度。切换选中行或从窄窗返回时，标记与 `aria_selected` 指向同一条归档。行高与列表期望高度都用 `data_row_height` 随字号缩放。
   - 第一行：平台身份圆点、14/500 任务标题、右侧 12px tnum 最近活动本地时间 `YYYY-MM-DD HH:mm:ss`。旧归档无法区分活动和删除时间时写「未知 / unknown」，排在时间已知的记录之后。时间不收缩，长标题先让出宽度。
   - 第二行：12px muted。「平台 · 变体 · 消息统计」不收缩、不省略，读数见「Agent 会话消息计数」的列表规则。其后的「· 项目路径」是唯一可伸缩的部分（mono，单行省略，不进 tooltip），摘要放不下时路径整段让出。
   - 标签只在异常时出现：Partial / Locked 用 warning 语调，未知完整度用 neutral 语调；来源 Missing 用 warning，Deleted 用 neutral。完整记录与现存来源不加标签。
   - 底部翻页条：当前作用域与筛选下按最后活动、归档标识依次倒序。仅确认还有匹配项（有 `next_cursor`）时显示 `insights-next`“Older sessions / 更早的会话”，末页即使满页也不显示；不在第一页时显示“Newest sessions / 最新的会话”。两者都不适用时不渲染翻页条。翻页保留已打开的会话；返回最新页或改变筛选从页首读起，搜索防抖期间不沿用旧关键词的游标。
   - 没有行时用虚线空态陈述原因：读取失败写脱敏原因；未索引给出「刷新索引」；已索引但本页为空时写「这里只检索归档，不代表提供方没有其他会话。」有筛选时给出「清除搜索与筛选」，清除后保留平台锁定。仅在筛选后的首页为空时提示无匹配；旧游标读空只说明本页无会话，保留返回最新页入口。
7. **会话 pane**：
   - 结构拆分为**上方固定决策区**与**下方虚拟化消息列表**；`session-pane` 在详情态不再整体滚动，由下方虚拟化消息列表填满剩余高度并独占转录滚动。
   - **固定决策区（始终挂载，不随消息列表滚动）**：窄窗 drill-in 的“返回列表”按钮；头部（16/600 任务标题，下方是 mono session id 和“平台 · 变体” neutral 标签；按 16 个全宽标题字为这组信息预留宽度，空间不足时将右侧 Codex 活跃会话的“导出 Markdown / 克隆会话 / 移入 CCR 废纸篓”整组移到下方，组内仍可换行；其他提供方不给操作）；克隆与移入的确认区（保留初始焦点进入取消、Tab 陷阱与 Esc 关闭合同）；完整度为 partial 或 locked 时的 warning 提示条（triangle-alert）；导出预览（保存与复制，预览框保留 `240px` 最大高度上限，打开时仅预览框在上限内按可用高度收缩，保证确认区与翻页按钮不落到折叠线以下、也不与转录区重叠）；读取中或失败时显示相应状态，成功后按「Agent 会话消息计数」的详情规则显示读数（`role=Status`，不重复平台与变体）。有更早消息时，读数后紧跟“更早的消息 / Earlier messages”按钮。
   - **虚拟化消息列表与正文共享**：消息列表使用 GPUI 可变高度 `list` + `ListState`，只挂载可见附近条目，条目稳定 id 为 `session-message:{ordinal}`。打开新会话、点击“更早的消息”翻页或重载详情时重置 `ListState` 并回到顶部；同页普通重渲染保持当前滚动位置。刷新索引不等于重载会话详情：索引更新后只重读会话列表，保留消息的展开状态和滚动锚点。详情到达时，视图侧一次性将正文和预览分段为 `SharedString`，render 不扫描或复制正文。提供方在同条结果上给出的布尔错误标记仅在进程内透传，不扩展 Tauri 线协议。
   - **工具输出（#398）**：独立结果以 `tool` 角色为准，不用工具名判断角色，也不配对相邻记录。同一条消息含正文和工具结果时保留原角色与单一序号，展开按原始顺序穿插，保留首尾空行。按钮只计保留输出的行数（含末尾空行）和 UTF-8 字节数。显式空结果保留消息身份，没有展开按钮。同一序号的多个结果无法确认同一工具名时不显示名称，明确的报错仍可见。收起输出仍显示正文或其长文预览，以及明确的报错。独立结果收起时只排角色、已有工具名、时间或序号和「展开输出 / Show output」及行数、大小，空间不足允许换行。不显示正文预览，不再套一层长消息折叠。仅在这条结果明确报告错误时标「工具报错 / Tool error」，与归档截断提示可并存。报错但没有输出时仍显示角色行和错误提示，不补正文，也不显示展开按钮。不从正文猜测状态，不补成功或耗时。展开后在原位显示保留的输出，底部用同一个按钮收起。助手附带调用仍显示助手正文。
   - **代码与终端（#398）**：工具输出和闭合的反引号或波浪线围栏（至少三个，结束符同种且不少于起始长度）用现有等宽字体与字号，保留围栏、缩进、空行及 Unicode，随面板宽度软换行。其余说明用正文，未闭合围栏、被截断的围栏以及单条达到 256 段预算时的余文按普通文本并入最后一段，正文与工具输出共用该上限。只排静态文本，不执行命令或解析链接、图片，不另设滚动区。
   - **非工具长消息与共用展收锚点**：非工具消息超过阈值（按显式行数与字节数取先命中者：**`> 24` 行或 `> 4 KiB`**，依据 #257/#258 实测数据确定）时默认折叠，详情到达时一次性预计算折叠预览 `SharedString`（前 **`≤ 12` 行且 `≤ 1 KiB`**，在安全 UTF-8 字符边界截断，末行省略号计入预算）、总行数与大小文本，render 零切分与零正文分配。折叠态在正文下方给出稳定 id `session-message-toggle:{ordinal}` 的小型 ghost 披露按钮（中英文「展开全文 · N 行 · X KiB / Expand full message · N lines · X KiB」↔「收起 · N 行 · X KiB / Collapse · N lines · X KiB」），支持 Tab / Enter / Space 键盘操作、可见焦点环与 `expanded` 语义，按钮的 `aria_label` 只描述动作与规模（行/大小），消息正文绝不进入 aria label、tooltip 或日志。工具和长消息共用这套控件与锚点。原按钮按当前状态接收无障碍 `Expand` 或 `Collapse`，无障碍点击请求同一目标状态；重复请求不反向切换，详情重载或翻页后旧请求不能作用于同序号按钮。展开状态按 `ordinal` 保存在视图侧：同页普通重渲染和后台索引后的列表重读保留，切换会话、点击“更早的消息”翻页、主动重载详情、变更筛选或离页（`suspend`）时清空。展开或收起时仅在 `ListState` 中重新测量该条目（`remeasure_items`），不改变远端条目的虚拟化挂载范围；在当前视口内原地展开保持顶部锚点不变，从展开后的超长消息内部滚到底部点击“收起”时将锚点对回该条顶部，始终停留在当前消息附近而不跳回列表顶部。归档已截断（`clipped == true`）的超长消息同时保留头部 warning 墨色的“Clipped in archive / 归档中已截断”提示，并在折叠按钮旁附 muted 说明“Expands archived copy only / 仅展开归档保留部分”，清晰区分存储层截断与视图层折叠。
   - **视觉、滚动所有权与键盘导航**：最新页内按原序单列正读，不配对、不合并。首条直接起排，角色行与正文相距 4px，消息间距 12px；非用户消息之后再出现用户提问时留 24px，不逐条画分隔线。用户（user 图标）用低强调主色底、8px 内距，无描边或阴影；助手（bot）直接在阅读面排正文，保留原段落。两者角色名半粗，正文用界面正文字号、1.6 倍行高。工具（square-terminal）与系统（info）用次要墨色、较紧行距，未知角色（book-open）保留原标识。角色名中英文随界面切换；mono 工具名是附加信息，不改变助手身份。时间用等宽数字，缺失时写 `#序号`。时间在右侧保留完整宽度，左侧图标与角色成组，长角色和工具名在剩余宽度内换行，不挤占正文；归档截断时单列 warning 墨色的“Clipped in archive / 归档中已截断”。[混合角色与重型场景](src/features/insights/sessions/heavy_fixture.rs)可通过 `CCR_HEAVY_FIXTURE_ROLES=1` 随 `prepare_native_heavy_session_fixture` 一并生成，`fixture.json` 中的 `mixed_archive_id` 指向合成 OpenCode 会话。内层可滚动区域（虚拟化转录列表、可滚动的左侧会话列表、导出预览框与宽窗非空废纸篓）在滚轮冒泡时停止传播，外层 `session-page` 仅在内容确实溢出时滚动，不形成双层滚动链。转录区为 `role=List`，可经 Tab 获得焦点并带可见焦点环，支持 `PageUp` / `PageDown` / 方向键 / `Home` / `End` 滚动；条目为 `role=ListItem`，仅角色、工具名、明确的工具错误、截断状态与时间/`#序号`进入条目无障碍标签，消息正文绝不进入 aria label 或 tooltip。
8. **CCR 废纸篓**：由页头“CCR 废纸篓”打开或重新读取，宽窗占据 pane。面板标题“CCR trash (Codex)”，右侧是 `session-trash-close`“关闭”；关闭后 pane 回到打开的会话或空态。
   - 恢复确认放在翻页与行之前；确认区挂载后，初始焦点进入“取消”，Tab 留在决定子树，Esc 返回并把焦点还给触发者（例如搜索框）。确认区挂载时，下面的行与翻页都 disabled。
   - 每页 6 行，行之间用 hairline。条目标题可能来自首问，只在行内和恢复确认区显示，不进入 tooltip 或无障碍标签。空废纸篓用虚线空态。
9. **诚实与掩码**：
   - 不编造会话数，不显示 Running 一类推断出的进程状态。列表用索引记录的完整度，详情取索引与本次读取中较保守的状态（locked 优先于 partial，partial 优先于 full）。例外：Antigravity 旧摘要为 locked，但本次确实读到部分消息时，详情按 partial 展示本页计数，总计未知；空页仍为 locked。
   - 会话正文只在 pane 内渲染，不进入 aria label、tooltip 或日志。离页时清除正文、导出预览、在途列表与详情请求和搜索防抖。
   - 列表与详情分别捕获环境、平台，各自带 gate 与 generation：快速连续打开两行时只显示后一行；筛选变化会丢弃在途的详情请求。Workbench 渲染器与用量页仍走单 snapshot 路径。

### Agent 会话后台索引（#394）

- 全局和平台入口先读本机归档，只有现有归档可后台增量索引。进入 SSH 不扫描，显式刷新仍须当前授权。若本轮报错且未写入任何会话，显示「索引失败」和本轮来源错误，上次完整成功时间不变。只在同一连接仍获授权时保留已有记录供阅读，不再生成导出预览。来源数及「无文件 / 未安装」均来自本轮捕获，不用旧记录所在目录推断。已有 Markdown 草稿只读，禁用复制和保存。本地索引或 SSH 捕获直接失败或中断后，重试期间仍只读，直到新报告核实来源才可重新导出。正常刷新开始时不撤销健康快照的权限。预览返回、按钮渲染、点击及选择保存路径后都要复核来源；重连或来源版本变化后须重新导出，列表补读不恢复旧草稿的交付权限。点击复制后，在后台核对原件版本和完整度；SSH 只核对当前连接已发布的本地快照。即使 Markdown 相同，核对失败也保留预览并标明只读，禁用复制和保存。仅当前预览的最后一次点击可交付。再次点击若因快照争锁或写入忙而未受理，上一次核对成功也不复制，核对失败仍使这份预览只读，不影响重新导出的预览。写入期间或核对途中发生写入操作时不复制，含同一本地归档上其他视图发起的写入；即使写入已因冲突结束，也须重新点击。操作反馈只在发起视图显示，等待选择保存路径不算写入。重连不继承旧数据或成功时间。完整扫描确认为空时清空旧列表，部分成功则展示新快照实际写入的记录。离页解除观察，不取消已受理任务。翻页、筛选、重绘和索引结束后的列表重读都不启动扫描。提供方来源数复用最近已提交的发现结果；首次索引前仅检查根目录是否存在，有目录但尚无读数时写「未知 / unknown」，允许筛选缓存，不显示假零。
- 复制校验未获受理时，在导出预览下方显示可访问的状态文字。队列已满时提示「读取队列繁忙，请重试」，应用退出时提示「应用正在退出」。不自动复制，不因此禁用复制或保存。再次点击复制时清除提示并重新核验；重新导出时也清除提示。取消选址、保存成功或目标冲突不清除提示，保存反馈独立显示。后一次点击未获受理时，前一次校验成功也不复制；同一预览仍在等待的校验若失败，则改为显示只读。
- 保存时若后台复核原件失败，即使导出的 Markdown 相同，也保留这份预览并标为只读，禁用复制和保存。恢复原件不能重新授权旧草稿；重新导出不受旧结果影响。目标文件已存在等写入失败不撤销预览权限。
- 页头保留一个高强调「刷新索引」入口，索引中不可重复提交，失败后可原位重试。`role=Status` 短标签区分未索引、正在索引、已更新、无变化、部分失败、失败和中断。完整成功时，写入摘要、标记来源缺失或仅补全标题都算「索引已更新」；标题条件更新没有命中不计入变化。已有空库完整扫描成功后显示「索引无变化」及本页 0 条，不再提示初始化；未建库或空库尚无完整成功记录时仍显示未索引空态。部分失败用 warning 而非成功色。紧邻的 12px 辅助文字注明当前环境上次完整成功时间（本机为归档中保存的时间，按报告时区显示，重启后仍在；SSH 为本次运行的捕获时间，写 UTC；未记录写未知），异常写提供方与安全类别，不显示路径、原始错误或正文。沿用主题间距，窄时换行，不另加卡片。
- 索引完成只重读当前筛选和游标，保留在途筛选或翻页的页首复位。读取期间打开的缓存行若已移出本页，按新打开的身份补读列表和标题，不重扫来源或重载详情。旧页即使读空也可回最新页。恢复完成沿用索引提交的列表更新，迟到的操作反馈不重置用户随后打开的转录。列表选择按归档身份维持；即使重命名或续写让记录移出本页，也只同步同一会话的详情标题，不替换正在读的正文，不抢焦点、不重置转录锚点、展开项和操作草稿。标题同步不授予操作权限。Codex 部分失败时，只允许归档与详情均为完整、身份一致且已核实的现存会话操作。实际操作还要复核当前原件的完整度与版本；失败来源不可提交。

### Agent 会话消息计数（#395）

每条可展示的消息只计一次，包括提供方返回的系统消息和未知角色。角色为 `tool`、带明确工具名或含工具结果的消息属于「工具相关」子集，同时满足多项也只计一次。普通发言人的名字不是工具名。助手附带调用仍是一条助手消息，独立返回另算一条消息。工具相关条数不是调用次数。可见读数与无障碍标签使用同一份文案。

- **列表**只报索引快照：「已索引 N 条消息（工具相关 Z 条）/ Indexed messages: N (Z tool-related)」。N 和 Z 都覆盖整段已索引会话，Z 为零时省略括号。旧口径、部分可读、锁定或无法核实时写「消息数未知 / Message count unknown」。
- **详情**只报本次读取：「本页 X 条消息（工具相关 Z 条）· 总计 Y 条 / Page messages: X (Z tool-related) · Total: Y」。X 和 Z 只计本页，Z 为零也显示。只有最新页完整读到末尾且总数可核实时才给出 Y，完整空记录为零。不用索引快照或页长代替总数。
- **详情无法核实总数时**（包括更早页、部分记录和锁定记录），锁定或本页没有可读消息时只写「消息数不可用 / Message count unavailable」。其余情况保留本页读数，末尾写「总计未知 / Total: unknown」。

### 用量分析（分阶段实施）

- 侧栏「用量」与平台目的地的「用量」tab 共用「概览 / 明细 / 记录」。前者可切换全部或单一来源，后者固定本平台。每处只显示一个页面标题。日期、来源、筛选和刷新集中在紧凑工具栏。同步范围在独立菜单中确认。
- 概览用一张实色阅读面承载四项读数。记录费用（llmusage 估算、USD）用 32/600，Token、请求、活跃天数用次一级读数。默认最近 30 个日历日，含今天。数据范围、时区和同步状态跟随页头。费用、Token、请求共用一张可切换的逐日趋势，另有可展开的精确值。Token 构成与排行在其后。
- 周期变化与紧邻之前的等长区间比较，显示实际区间和中性方向，今日未结束时明确标注。全局全部来源优先展示来源排行，单一来源或平台内优先模型。活动热力图标明自身的滚动日期区间。
- 窄窗读数改为 2×2，图表、构成和排行垂直排列，工具栏可换行。长表和热力图在自身区域处理溢出。读数遵循既有 tnum、图表颜色与可见焦点约定。Windows 验收覆盖两个入口、默认和最小窗口及核心键盘操作。[用量重设计规格 #228](https://github.com/bahayonghang/ccr/issues/228)

- 用量明细保留来源、模型、提供商和项目的完整排行及精确值。热力图独立使用滚动 366 个日历日，保留其他筛选。方向键可按天或周读取，Home / End 到首尾。记录按游标翻页，展开后用 Esc 返回选中行，变更报表筛选后回到第一页。[排行、热力图与记录 #232](https://github.com/bahayonghang/ccr/issues/232)

Windows 原生夹具已走查侧栏和平台用量。1280×800 浅色英文与 960×640 深色中文或英文样例覆盖日期与来源、组合筛选、费用状态、逐日精确值、上一周期、排行热力图、记录分页与焦点返回。合成同步覆盖确认、离页后恢复观察、取消清理及部分完成。受控 SSH 验证缺库与读取失败的区别。真实 SSH、生产导入及其他系统未在本轮实测。[用量重设计 #228](https://github.com/bahayonghang/ccr/issues/228)

### 签到管理（首次配置、手动工作台与自动签到策略）

**今日签到。** 总览给出可签到、已签到、待签到、待确认、失败与跳过的账户数。账户行、作业结果和流水用图标加文字区分临时失败、凭据失效、需验证和待确认。当日待确认的账户行和账户详情均显示「核实状态」，只读查询，无法核实时提示到站点人工确认。跳过时说明原因及下一步。仅成功回执展示本次奖励。

**异常恢复（#370）。** 总览、任务和流水按账户与原尝试提供操作。临时故障可选择「再试签到」。凭据失效先修复，人工验证须返回并主动复查，通过后再选择是否重试。权限不足提示所需权限，结果不明仅提供只读核实。每次再试都单独确认目标。取消时恢复原筛选和入口焦点。凭据保存后，若原修复入口已失效，焦点转到对应的「再试签到」。无法再试时，焦点回到同一行的账户入口或任务回执。原身份已变化时隐藏修复入口。[无头交互测试](src/features/checkin/recovery_tests.rs)覆盖重名、脱敏标识、连续修复、取消、站点变更和复查后换号。

从侧栏进入「签到管理」，即使当前执行环境为 SSH，仍使用本机应用存储。页头说明作用域。已有账户时默认打开签到总览，另有账户管理、提供商、签到记录、自动签到和导入导出分段。旧版 Windows 验收覆盖首次手动开户、多账户日常操作和两种尺寸的浅深主题首屏，不覆盖新版提供商目录和总览。[原生验收与截图](../.trellis/research/archive/2026-11/gpui-checkin-245/native.md) · [签到工作台规格 #245](https://github.com/bahayonghang/ccr/issues/245)

- **自动签到（#372、#373）。** 默认关闭。说明离页、最小化可运行，完全退出停止派发。顶部显示参与数、下次时间、读取时剩余时间和上次保存的结果，另列未保存数。账户排除原因区分其他客户端占用与结果未保存。关闭或暂停时，可见计划页跨日只读刷新。可启停、暂停至重启、恢复或确认立即执行。立即执行超过 1000 人时禁用并提示上限。全局策略与逐账户计划用并排实色阅读面，窄窗改为单列。下方最多 20 条自动尝试，保留已知失败原因和余额刷新失败标记。任务面板另列逐项结果和余额刷新状态。可用 Tab 聚焦摘要、排除原因和历史。账户详情和批量栏可修改继承、单独设置或关闭。草稿预览、取消、重新读取均不写库。保存已开启的全局策略可触发当天补签。证据限[无头窗口](src/features/checkin/schedule_tests.rs)和[回环服务](src/runtime/checkin/operations/schedule_tests.rs)。

- **首次配置（#359、#384、#387）。** 页头标明「本机签到」，与有账户态共享同一页头作用域与紧贴页头的分段导航位置，切换状态或分段无纵向跳动；每视图最多一个高强调主按钮（无库/空库时为「自定义提供商」，有站点无账户时为「添加账户」，有账户时为页头「一键签到」，提供商页已配态为「自定义提供商」）。无库与空库分别说明，读取失败可重试。无账户时第一分段为「签到总览」，展示选择提供商 → 添加账户 → 首次签到，以及导入入口。
- **96 家目录与 Schema（#380–#382、#384）。** 内置目录扩容至 96 家并由统一 Schema 校验（`aliases`、`tags`、`description`、`maintenanceStatus`、7 种协议方言 `newapi_v1` / `newapi_legacy` / `veloera` / `wong` / `sub2api` / `self_auto` / `cdk` 及未标注、平台接入声明 `platforms`）。总览首次配置与提供商页共用实色自适应卡片网格与紧凑表格双视图（`src/theme/catalog_badge.rs` 提供 6 组 Fluent 确定性低饱和首字母徽标，覆盖浅/深/OLED）。搜索同时匹配名称、域名、别名、标签与说明，可与横滚方言条、已配置/收藏置顶及能力筛选叠加；视图与收藏偏好持久化保存。无匹配时可一键清除筛选。目录声明与实测分开，异常配图标与文字。浏览、取消和筛选只读；明确添加站点后重读本机库，唯一匹配且地址一致才从卡片继续开户；取消开户保留已添加站点，恢复筛选、位置与触发按钮焦点。
- **站点详情抽屉与平台方案草稿（#383、#384、#386）。** 目录卡片与表格行可打开实色无阴影 `sheet-solid` 详情抽屉（`catalog_drawer.rs`，支持 Esc/遮罩关闭、焦点归还与滚动位置恢复），集中展示站点元数据、协议方言、能力路径、来源层、四态探活与平台接入区。对声明了 Claude Code / Codex 且通过严格 HTTPS 无参数校验的站点（或已配提供商行），提供「带入 Claude Code / Codex 配置方案」入口，仅预填名称与规范接口地址到未保存草稿，绝不携带任何签到凭据。
- **目录源管理与四态只读探活（#383）。** 默认零后台联网；目录顶部操作条整合「目录源」「检查目录更新」「探活当前筛选」，与筛选工具栏收纳进统一实色阅读面。支持官方托管社区源与用户显式添加的仅 HTTPS 自定义 JSON 目录源（Schema 与无秘密字段校验、失败保留上一有效缓存与内置目录、合并时本地已配置站点始终优先）。只读探活（不携带凭据、仅 GET、可随时取消）提供「在线 / 需人工验证 / 不可达 / 未检测」四态标签与摘要，抽屉内展示 HTTP 状态、延迟、UTC 探测时间与脱敏原因。
- **提供商联动与状态来源（#387）。** 已配置提供商卡片与账户表格行均以图标加文字直观呈现**协议方言**与**状态来源**（目录声明 / 官方缓存 / 自定义缓存 / 自定义、本机探活、本次实测、已知异常），且多种来源事实并列不互相掩盖。提供商页支持已配站点与下方探索目录双向联动定位与高亮（3px 左侧强调竖条与边框高亮）：已配站点「在目录中查看」清空冲突筛选并定位对应目录项；目录项已配时提供「定位已配」返回顶部并聚焦对应已配卡片。
- **日常签到与总览层次（#366、#387）。** 页头保留「一键签到」、次级刷新余额和本地重读。总览摘要在单张实色阅读面内以等宽数字（`tabular_nums`）突出今日完成比与平直进度条（无装饰渐变），按状态语调列出待签到/待确认/失败/跳过计数与已核实奖励；多单位资产在同一阅读面内以 1px hairline 分隔（无嵌套卡片墙），每单位一行并右对齐展示余额、总额度、已消耗与采样时间。真实零保留数值，另列缺失、过期、未知单位和不可用。账户页保留紧凑摘要与未按新鲜度筛选的历史快照。
- **总览下钻。** 筛选条收纳进统一实色阅读面；站点及账户筛选影响此总览，单位仅筛选金额，今日及近 7/30 天仅切换奖励范围，页头操作始终指向全部启用账户。宽窗并排展示近 30 天余额趋势和本机月历，窄窗单列。待处理异常恢复区块与最近签到各自收纳为 hairline 分隔的单张实色卡片，待处理项以语调图标标签区分凭据失效、需验证、临时失败、待确认与待签到，按稳定账户 ID 进入详情或修复凭据并返回恢复焦点。
- **账户与记录。** 保留账户、提供商、签到记录、导入导出的分段导航。账户工具栏提供名称搜索、站点筛选和添加入口，展开后可叠加今日状态、分组和标签。虚拟表格展示账户、启停、提供商（含第二行协议方言与状态来源）、今日状态、余额、自动签到和操作；`960×640` 窄窗折叠为紧凑双行卡片行并保留方言与状态来源徽标，无整窗横滚。批量栏区分已选、筛选隐藏和可刷新数量。删除前列出对象及关联数据，回执逐项展示结果。导入预览与覆盖风险在确认处可读。
- **导入导出（#376）。** 独立的实色阅读面收起签到与余额动作。系统选择器和绝对路径输入共用一份草稿。预览标明新增、冲突和默认跳过数量，覆盖单独确认。配置、今日统计和完整共享库备份分别说明范围。恢复确认时就近展示备份名称、UTC 时间、影响和操作。取消后焦点回到路径或恢复入口。新预览隐藏旧回执。当前证据限无头交互。
- **批量签到（#369）。** 确认时每页列出 6 个目标。提交后焦点进入实色任务面板的收起按钮。面板收起时保留进度、各状态计数及停止入口。展开后每页显示 12 项，图标与文字并列，余额结果单独标明。「手动任务」「定时签到」「余额采样」分别保留最近一批。至少两类有记录时显示对应选项，离页再回仍能切换。预览和回执隐藏旧标识中的凭据，历史回执用「已签到」避免跨日误导。证据限 GPUI 无头窗口和回环服务。
- **窗口与焦点。** 1280×800 默认字号下，主动作、分段和首批账户行或开户空态同屏。宽窗按需打开所选对象的详情，960×640 采用单列，工具栏换行。返回列表时保留筛选、位置与有效焦点。
- **重设计开户与凭据弹窗（#361、#382、#385）。** 开户、提供商编辑与凭据修复共用不透明 `flyout` 扁平弹窗外壳（固定页头/页脚、独立滚动正文、内联读取重试按钮与焦点陷阱）。分步开户采用连线步骤条，带入本站或先选站；支持 Cookie 与适用的个人令牌，集成**智能凭据解析**（本地识别 Cookie 串、请求头、JSON、`curl` 或 Bearer，仅回显脱敏键名），并提供分方言指引（含 Sub2API `/api/v1/*` 与 New API v1 续期提醒）、高级路径折叠区与明确跳过标注「尚未验证」。保存后进入新账户详情，首次签到单独确认，失败仍提示账户已保存。证据限[无头窗口和回环服务](src/features/checkin/enrollment_tests.rs)。[OAuth 开户 #251](https://github.com/bahayonghang/ccr/issues/251) 已按未计划关闭，未交付浏览器授权。
- **验证状态说明。** 已通过 GPUI 无头窗口测试、样式/图标守卫、1 MiB 栈预算检查及 Windows 11 原生双轨验收（8/8 视觉复核 PASS、剪贴板智能粘贴零密文泄露、方案草稿零写盘；详见 [`../.trellis/research/gpui-checkin-8-0/native.md`](../.trellis/research/gpui-checkin-8-0/native.md)，构建 SHA-256 `37b27174...`）。真实站点兼容性与未实测宿主矩阵仍留待 `#391` 人工签收。
- **用户令牌和人工验证（#362）。** 仅符合[固定 New API 协议](README.md#用户令牌与人工验证362)的自定义站点可主动选择令牌。分列身份、状态查询和提交所需权限，核对结果仅显示遮蔽身份。令牌只写，移除操作需确认。人工验证页先展示域名和原因，用户主动打开系统浏览器后才出现复查主操作。返回时恢复原账户焦点。未实测原生浏览器。

**旧库反馈（#363，隔离夹具，非 #245 原生验收范围）。** 旧库可读时保留账户、余额和流水。初读、导入预览或提交失败时，用警示图标和文字说明下一步。版本不兼容不得显示空目录或误报导入文件无效。备份失败提示检查空间和权限，导入备份失败时不推断此前的升级状态。原密钥缺失、不可读或不匹配时，编辑器和批量结果提示恢复原密钥。编辑账户时显示列表中的站点名称和来源地址。站点变更、地址待核对或凭据读取失败时，禁用凭据输入和高级编辑。重新读取并核对站点或恢复密钥后再重开编辑器。待升级库修改名称或启停状态也需要密钥。升级失败先重读，再说明如何定位共享库旁的备份。不能把恢复整库作为默认重试动作。按 Esc 退出编辑器后，若原入口已不可用，焦点回到重读按钮。

**账户详情（#365）。** 账户表格或签到记录宽窗按约 3:2 并排，窄窗下钻。实色阅读面分连接与凭据、基本信息、余额快照、月历、趋势和危险操作。适用的 CDK 在连接区展开。完整名称允许换行，隐藏凭据，删除前就地说明后果。选日核对每类尝试次数、奖励与采样来源，趋势按单位分别绘点，逐日数值可用 Tab 阅读。详情显示当前自动签到策略，可为此账户改选继承、单独设置或关闭（#372）。无头交互与隔离库覆盖核心操作，原生视觉待验。

**签到记录（[工单 367](https://github.com/bahayonghang/ccr/issues/367)）。** 工具栏显示起止日期、账户、提供商和关键词，状态筛选单选。今日摘要与总览采用同一可签到账户范围，匹配次数和页码单列。实色列表按本机时间倒序排列，时间附时区偏移，状态配图标和文字，奖励与前后余额右对齐。Tab 可聚焦脱敏原因与错误码。详情和凭据修复返回原按钮，目标失效时就地说明。隔离数据库和无头窗口覆盖核心交互，原生视觉和辅助技术效果待验。

**余额采样（#371）。** 总览分段下方用一行文字和次级操作呈现开关、周期、已确认范围与下次时间。删除最后一个账户后，空总览仍保留已开启计划的暂停入口。调整周期或重新授权时列出账户和站点，取消返回入口。低余额提示用警告图标、账户、站点、单位、阈值与样本时间说明来源。详情的余额区可按单位设置或关闭提醒。无法读取的设置在原位显示原因。核心交互已有无头测试，原生视觉待验。

后台任务运行时保留人工确认和草稿，确认暂时禁用，取消仍可用。如果用户在界面更新前提交，页面提示操作未受理，可在任务结束后重试。开户保留核对步骤，余额提醒保留输入值。若采样更新了账户记录，保存自动签到策略前须重新核对。

**通知与每日汇总（#374）。** 自动签到页下方用实色阅读面展示四个通知开关、系统请求状态和最近 100 条应用内消息。消息按任务显示结果分类，低余额记录首次低值时间，日汇总按本机日期和单位展示。查看详情后按原身份打开账户，返回恢复原控件。无法核实身份或消息不可用时就地说明。单条损坏保留其他消息与设置。Windows 系统文案只用固定类别，点击返回原消息。导入导出页空白时直接跳转，有草稿或操作待确认时保留现场并提供稍后打开入口。[无头交互与替身证据](src/features/checkin/schedule_tests.rs)不覆盖真实系统展示。

### 同步工作台

- 页头集中显示当前执行环境和 WebDAV 状态。重读配置、保存和显式连接测试各自独立；保留共享忙碌锁，结果、草稿和确认归属原执行环境。
- 主区用实色阅读面和紧凑行，按 CCR、Claude Code、Codex 展示五项配置资产，其后为普通同步文件夹。借用 Tauri 的资产分组和详情侧栏；视图内按钮按内容宽度排布。宽窗按需显示所选对象的详情、表单或结果，空详情释放宽度。960×640 窄窗采用单列并保留焦点返回。1280×800 默认字体下，首屏能看到 WebDAV 摘要、五项资产和普通文件夹入口。
- 仅显式远端检查产生状态短条。标出已确认存在、缺失、未知的数量，文字可独立理解；图例和读数参考 Tauri 用量图表。无适用探测快照时用状态文字。传输方向、作用范围、加密方式、覆盖与备份风险在相关决定处可见。
- 单项与全部资产共用传输面板。选定方向后核对执行环境、脱敏 WebDAV 目标、实际资产及后果。覆盖与明文 v1 导入独立且默认关闭。口令仅用于本次操作，离开、取消或提交时清空。结果回到当前环境的最近操作区，取消把焦点还给发起按钮。
- Windows 原生验收覆盖默认与最小逻辑窗口的浅深主题，以及设置、资产检查、传输确认和焦点返回。[Windows 验收记录](../.trellis/research/archive/2026-11/gpui-sync-234/native.md) · [同步重设计规格 #234](https://github.com/bahayonghang/ccr/issues/234)

### 命令工作台

> 状态：已验收。[Windows 验收记录](../.trellis/research/archive/2026-11/gpui-command-239/native.md) · [命令工作台重设计规格 #239](https://github.com/bahayonghang/ccr/issues/239)。借用 Tauri「命令面板 / 命令编排 / 实时运行账本」的三块结构，按本文件的材质、密度与诚实规则重排。

- **一页承载**：侧栏「命令」只有一个页面，不再有「收藏命令 / 最近命令」外壳 tab，也不再有手填收藏表单。页头左侧是唯一 h1「命令」和一句 12px muted 描述；右侧依次是当前执行环境、「N 条可运行」和任务状态三个 `badge::tag`。空闲时不显示任务状态标签；运行中用 info 语调，结束后用对应状态语调。合成进程 fixture 的 warning 句仍在页头下方。
- **分栏**：窗口宽度 ≥ `SPLIT_WIDTH`（1200）时，列表列宽为内容宽 × 34%，取 8 的倍数，并限制在 320–400px；工作列占其余宽度，两列间距 16，外层列不带内边距和描边。工作列依次放「命令编排」与「运行账本」两块 12px 实色阅读面板，间距 16；账本吸收剩余高度。窄于 1200 时用 drill-in：默认只显示列表；载入命令后只显示工作列（支持纵向滚动），顶部有「返回列表」。返回后焦点回到原行。任务运行中返回列表时，列表顶部显示一行状态，写「正在运行 ccr 命令 · 查看账本」。
- **列表面板**：自上而下依次是三段内容。
  - `semantics::tab` 胶囊「目录 n | 收藏 n | 最近 n」。
  - `badge::search_field`，placeholder 写「Search name or description / 搜索命令名或说明」。
  - 仅在目录中显示单选 `badge::filter_chip`：「可运行 n | 全部 n | 仅预览 n | 需专用页面 n」，默认是「可运行」。计数在搜索之前按 catalog 计算。`executable` 为真的命令归入可运行；`preview_only` 与 `interactive` 归入仅预览；`typed_only` 归入需专用页面。
  - 列表用 `uniform_list`，行高 56px，容器是 `role=ListBox`。上下键移动选中，Enter 或点击把命令载入编排区；行 id 稳定。
  - 目录行第一行是 mono 14/500 命令名。异常时才在右侧加 4px 角标签：仅预览和需专用页面用 neutral，`requires_confirmation` 用 danger「需确认」。第二行是 12px muted 的 title · description，单行省略并带 tooltip。
  - 收藏行第一行是显示名，第二行是 mono `ccr 命令 参数`（经脱敏展示）；行尾有 ghost「移除」。
  - 最近行第一行是 mono `ccr 命令`（最近只记录命令名与结果，不保存参数），失败时加 danger「失败」标签。第二行是 tnum `MM-DD HH:mm · N ms · 成功/失败`。
  - 最近分段的胶囊行右侧有 ghost「清空最近」。移除与清空沿用现有行内确认：显示对象与后果，初始焦点在「取消」，Esc 返回触发者。
  - 载入收藏或最近行不切换分段；点击最近行载入命令名与空参数。行里的命令已不在目录或不可运行时，仍可载入，由编排区说明原因。
  - 空态都用 `badge::empty_panel`：无收藏写「在编排区点“收藏”保存当前命令和参数」；无最近写「运行过的命令会出现在这里」；搜索无匹配时给出「清除搜索与筛选」。
- **命令编排**：头部是 12px muted 眉题「命令编排」、mono 20/600 命令名和 14px muted description。右侧依次是 ghost「命令帮助」（circle-question-mark）、ghost「收藏 / 取消收藏」（star）和 primary「运行」（play），空间不足时换行。运行中「运行」原位换成「取消」：ghost，用 danger 文字，保持宽度。
  - 下方是实色 neutral 预览井，mono 显示 `➜ ccr <命令> <参数>`，提示符用 muted。
  - 参数是有可见标签「参数」的单行输入，按空格分词，并支持双引号。引号未闭合时，输入下方显示 danger 句，并禁用运行。输入下方用 12px muted 列出 catalog 声明的可用参数与必填位置参数，分词结果仍由后端白名单校验。
  - 输入框内 Ctrl+Enter 等同「运行」。
  - 不可运行的命令显示一行 neutral 说明（lock），写明原因：仅预览命令在终端运行，需专用页面的命令在对应页面完成。此时运行禁用；命令帮助请求同样受后端白名单约束。
- **运行账本**：头部依次是眉题「运行账本」、16/600「输出」和 12px muted 副题。空闲时副题写「选择命令并运行后，任务状态与输出显示在这里」；有任务时写 `ccr 命令 参数 · 任务 <id 前 8 位> · 按通道分组`。右侧有 ghost「复制输出」和「清空」，「清空」在运行中禁用。
  - 有任务时显示 4 栏读数，以 hairline 分隔：状态（tone 标签）、耗时（tnum 秒，未知写「–」）、退出码（未知写「–」）和输出行数。截断时追加「已丢弃 N 行」，并在日志上方显示 warning 句。
  - 运行中显示一行 info 语调的「正在运行…」，`role=Status` 并以 polite 方式播报，不用脉冲动画。
  - 日志是实色代码区，mono 字号，行高跟随 mono 行高并虚拟化。左侧 40px muted 通道栏写 `sys / out / err`，err 栏用 warning 墨色，正文保持阅读色并按单行省略加完整原文 tooltip。按 system → stdout → stderr 分组排列，副题已写明「按通道分组」，不冒充时间顺序。单行超过 8 KiB 时截断并加「…」。
  - 运行中跟随到底部；用户向上滚动后停止跟随，回到底部后恢复。
  - 观察失败时显示 danger 句和「重试」，替代旧的「刷新状态」。SSH 主机报告 Unavailable 时，在账本内给出「在此 SSH 主机安装 CCR」。
  - 任务结束后，最近分段的计数与列表随之刷新。
- **诚实与边界**：本页只运行 CCR 白名单命令，不提供其他客户端预览，也不展示前台「执行」入口。收藏和最近保存在此桌面，跨执行环境共享，列表本身不执行命令；收藏前提示不要在参数里保存凭据；最近只记录命令名与结果，不保存参数（静止存储不留凭据）。切换执行环境时，仅当参数与载入时不同才算草稿。Windows 原生验收覆盖 1280×800 与 960×640 的浅深主题，以及选择命令、收藏载入、运行、取消、帮助、清空最近确认与窄窗返回。[Windows 验收记录](../.trellis/research/archive/2026-11/gpui-command-239/native.md) · [命令工作台重设计规格 #239](https://github.com/bahayonghang/ccr/issues/239)

## Elevation & Depth

材质由操作系统提供（`design-atlas` `style:native-glass` 跨平台系统背景路线，不 fork 上游 GPUI 引擎）。窗口材质由纯函数材质解析器（`src/material.rs`）按严格优先级决定，先命中先生效：

### 无条件覆盖优先级（高 → 低）

| 顺序 | 条件 | 结果 |
| --- | --- | --- |
| 1 | 系统高对比度开启，或 Windows/macOS 高对比度查询失败（Win32 `SPI_GETHIGHCONTRAST` / macOS `NSWorkspace.accessibilityDisplayShouldIncreaseContrast`） | 不透明 `Opaque`（全 `alpha == 1.0`） |
| 2 | `OLED 纯黑`（`theme = "black"`） | 不透明 `Opaque`（`#000000` 地面与全 `alpha == 1.0` OLED 链，保留已保存材质选择） |
| 3 | Windows `DirectComposition` 被禁用（`GPUI_DISABLE_DIRECT_COMPOSITION` 为 `1` 或 `true`） | 不透明 `Opaque` |
| 4 | 应用内减弱透明度（`transparency = "off"`），或跟随系统且系统透明关闭/读不到（WinRT `UISettings.AdvancedEffectsEnabled == false` / macOS `NSWorkspace.accessibilityDisplayShouldReduceTransparency == true`） | 不透明 `Opaque` |
| 5 | OS 能力上限（Linux 固定实色；Windows `< 17763` 或构建号未知固定实色；跨平台同步带来的不支持材质名诚实降级） | 不透明 `Opaque` |
| 6 | 用户材质选择（按当前宿主 OS 分层解析） | 见下表 |

另保留帧诊断开关 `CCR_GPUI_DIAG_DISABLE=material`（仅 `CCR_GPUI_FRAME_DIAGNOSTICS` 开启时生效）在解析后强制不透明用于 A/B 测量。

### 跨平台 OS 能力分层

| 宿主分层 | 检测依据 | 可选材质（由材质模块提供） | 默认材质 | 窗口背景与 DWM 过渡规则 |
| --- | --- | --- | --- | --- |
| Windows 11（`build >= 22621`） | `RtlGetVersion`（debug 可用 `CCR_GPUI_DEBUG_OS_BUILD` 覆盖） | `Mica` / `Mica Alt` / `Acrylic` / `实色`（选实色时条件展开 `solid_cleartype` 子开关） | `Mica` | `MicaBackdrop` / `MicaAltBackdrop` / `Blurred` / `SolidInstantMica`（`solid_cleartype = false` 保留 Mica 背板与实色根即时无闪切换）或 `Opaque`（`solid_cleartype = true` 写 `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_NONE`）；切向 Acrylic 前写 `DWMSBT_NONE` 清除残留 Mica；离开 Acrylic 时显式写 `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_DEFAULT` 恢复系统默认圆角 |
| Windows 10（`17763 <= build < 22621`） | `RtlGetVersion` | `实色` / `Acrylic`（隐藏 `Mica` 与 `Mica Alt`） | `实色` | `Opaque` / 主窗 `Blurred`，内联声明仅主窗生效、弹层与菜单保持不透明 |
| Windows 更低/未知构建 | `RtlGetVersion` | 仅只读 `实色` | `实色` | `Opaque` |
| macOS | 编译目标 + `NSWorkspace` 公开属性 | `磨砂（Vibrancy）` / `实色`（隐藏 Windows 专属选项） | `Vibrancy` | `Blurred`（`gpui-pre-macos` 原生 `NSVisualEffectView`） / `Opaque`；严禁在 macOS 请求 `Mica*` |
| Linux 及其他平台 | 编译目标 | 隐藏材质选择器，展示只读说明 | `实色` | `Opaque`（阶梯中性实色层） |

系统查询只使用文档化 API 与环境变量，不读未文档化注册表；任一查询失败按不透明回退。启动时、窗口激活、系统外观回调以及 `UISettings` 系统设置变化时重新查询并解析；`WindowBackgroundAppearance::` 与全部 DWM 材质/圆角调用严格收口在 `src/material.rs` 与 `src/material/` 内。

层次靠浅色层和细线，不靠阴影：

- 侧栏在 Mica 与 Mica Alt 下不铺面层，直接露出窗口材质；在 Acrylic 与 Vibrancy 下铺一层 `sheet`，因为系统不统一它们的亮度。内容区始终铺一层 `sheet`；设置卡片与运行概览面板是 `sheet` 上的 `card-bg`，运行概览面板在 Acrylic 与 Vibrancy 下改为实色 `sheet-solid`。半透明面层到卡片为止，不嵌套，不做卡片内模糊。侧栏与内容区顶部各具 1px `sheet-edge` 细线，二者之间以 1px `sheet-edge` 竖线分隔，顶角齐平无 8px 缺口。执行环境状态块画在侧栏底部，不另铺背景。不透明条件（高对比度、OLED 纯黑、减弱透明度、系统不支持）下根节点铺实色 `window-bg`，侧栏露出它，`sheet` 与卡片换成 `opaque()` 或 OLED 链的实色。
- 表格、列表、输入、代码 / 日志与图表绘图区是不透明 `sheet-solid`，在所有材质与 OLED 下都不透明。
- 其他页面的面板仍是 12px 实色阅读面，不随运行概览改动。
- 卡片、面板、侧栏和内容区都不投影；所有设置下拉、菜单与 tooltip 继续保持无阴影不透明 `flyout` / `tip` 基线（`src/shell/flyout.rs`、`src/shell/flat_tooltip.rs`）。只有模态对话框保留阴影，背后是不透明 `scrim`。

弹层在 Mica 上保持扁平（[工单 #330](https://github.com/bahayonghang/ccr/issues/330)）。Kit 0.12 的 tooltip、`popover_style` 弹层与应用内通知都在组件内部写死外阴影（来源见 Known Gaps），`theme.shadow = false` 管不到它们；深色 Mica 上这些阴影与前景色描边环会显出亮晕。因此：

- **Tooltip**：所有 tooltip 都经过一个共享扁平辅助 `src/shell/flat_tooltip.rs`，它是唯一构造 Kit `Tooltip` 的地方：不透明 `tip` 填充、1px `sheet-edge`、4px 圆角、无阴影，走 GPUI 原生 tooltip 通道（无整面淡入）。不用 Kit 组件的 `.tooltip("…")` 字符串捷径，它在组件内部另建带阴影的 Tooltip。按钮的说明 tooltip 挂在外层包装上，按钮节点本身保留同一句无障碍描述（UIA HelpText 不变）；按钮禁用时说明照常可见。
- **菜单与下拉**：自绘无阴影弹层（`src/shell/flyout.rs`）：不透明 `flyout`、1px `stroke-strong`、8px 圆角，弹层角色为菜单、选项为菜单项；↑ ↓ Home End 移动，Enter / Space 选择，Escape 关闭，关闭后焦点回到触发控件；点外部关闭。全局设置的界面字体与等宽字体选择（原 Kit `Select`）改为自绘：触发控件保留 ComboBox 角色、名称与当前值；展开后直接键入即筛选（不区分大小写的子串），筛选词为空时 Space 选择高亮项，已有筛选词时 Space 作为空格输入。字体弹层在触发控件下方展开：与触发控件左对齐、同宽，顶边在触发控件底边下 4px，不遮住当前值；超出窗口时贴窗口边缘（留 8px），不翻转方向。当前字体项除半粗字重外，以菜单项的 toggled（勾选）状态暴露给辅助技术（UIA Toggle 模式 ToggleState On，其余项 Off）。侧栏底部的执行环境菜单使用同一弹层外观，左边与切换按钮对齐，底边在按钮顶边上 4px，向上展开，不遮住按钮；与窗口边缘至少留 8px，主机较多时在菜单内滚动。不使用 Kit `.dropdown_menu(`、`.context_menu(`、`PopupMenu`、`Select`、`Combobox`。
- **通知**：应用不使用 Kit 应用内通知（toast）；“发送系统通知”由操作系统绘制，不属于应用弹层。
- **模态对话框**：退出确认等全窗模态对话框垂直与水平居中（`AlertDialog::centered()`，基准宽 `464px`、`12px` 圆角，窄窗自动收窄并保留 `24px` 视口边距），入场与退场固定 `DialogEntrance::None`（不做整面透明度淡入淡出）。在半透明材质计划（Mica / Mica Alt / Acrylic / Vibrancy）下，背后使用通透磨砂遮罩 `scrim`（Kit `overlay` 槽，保留底层工作区与窗口系统材质可见；因上游 GPUI 无元素级 `backdrop-filter: blur`，遮罩不做像素级高斯模糊），对话框本体采用分层毛玻璃面 `dialog-surface`、`1px stroke-strong` 外描边、半透明态框内 `1px` 顶部微高光边与收敛双层柔影（无 8-bit 色带与阴影透底）；在高对比度、减弱透明度、OLED 纯黑及实色模式下，`scrim` 与 `dialog-surface` 均无条件退回 `alpha == 1.0` 实色且关闭内高光。弹窗继承根层 `theme::body_font`（含 CJK `FontFallbacks`），仅用 `400 / 600` 双字重（`style_guard` 禁 `FontWeight::MEDIUM`）：`24px` 内边距、左侧 `36px` 柔底危险语调 Lucide 图标徽章、`18px/600` 标题 + `14px/400 (1.55)` 说明文案（`8px` 间距、不截断），底部右对齐 `36px` 胶囊双按钮——危险红主按钮（「退出」，`≥ 4.5:1`）与中性描边次按钮（「继续使用」，边界 `≥ 3.0:1`、保持默认安全初始焦点）。工作区内的签到业务配置模态弹窗卡片本体保持不透明 `flyout`、1px `stroke-strong`、8px 圆角且无阴影（扁平弹层），背景使用工作区半透明遮罩 `theme::modal_backdrop`。内容区内联确认区（`AlertDialog` 角色）不是浮层，不投影。
- **样式守卫**：`tests/style_guard.rs` 扫描 `src/**/*.rs`（跳过测试文件与 `#[cfg(test)]` 项），以下情况失败：`Tooltip::new(` 出现在扁平辅助之外；`.tooltip(` 不经扁平辅助；出现 `.dropdown_menu(`、`.context_menu(`、`PopupMenu::`、`Select::new(`、`Combobox::new(`、`push_notification(`（前五个都经 Kit `PopupMenu` / `popover_style` 写死阴影与描边环，`push_notification(` 写死 `toast_shadow` 与整面淡入，来源见 Known Gaps #330 段）；`WindowBackgroundAppearance::` 出现在材质模块（`src/material.rs` 与 `src/material/`）之外。

## Shapes

主/次按钮均 pill，输入 8px（设置搜索框 6px），列表可选背景 4px，设置卡片与运行概览面板 8px，其内部实色区 4px，其他页面的内容面板 12px，侧栏与内容区 `sheet` 顶角齐平无圆角；窗口本身就是外框，不再有 20px 圆角框架。分段胶囊容器 20px 角（单行即 pill，换行时与内侧 pill 同心），内部选项、平台文字 tab 与筛选 chip 为 pill（选中态使用无投影、无边框的主色调 tonal 填充与主色墨水）；主侧栏与设置侧栏导航行统一为 6px 圆角中性 `nav-selection` 选区 + 3px 左侧圆角强调色指示条（400/600 字重）。形状区分可点与不可点：非交互的状态标签是 4px 角矩形，交互的筛选 chip 是 pill；虚线空态面板 8px。图标使用一个集合，优先 Kit 的 Lucide 资源；品牌独立复用仓库生成的蓝色 CCR mark，不重绘或染色。实际依赖/资源开销在构建时记录。主操作不使用 emoji 图标。

保留克制与柔和控件；数据列表不用 pill 包每一项。菜单与下拉使用 8px 外角，全窗模态对话框使用 12px 外角，tooltip 为 4px；弹层都不投影，只有模态对话框保留收敛双层阴影。

## Components

### 全局设置

双栏设置工作台（参考 `rustyfiles` 与 `design-atlas` `desktop-shell-settings.md`）：
- **左侧导航栏（`232px`）**：容纳设置标题（`20/600`）、摘要元信息、实时搜索框（`control-edge` 边框、`6px` 圆角、清除按钮、`/` 与 `Ctrl+F` 聚焦、`Esc` 清空）及 4 个分类导航行（外观 / 工作台偏好 / 执行环境 / 诊断），行高 `36px`、`6px` 圆角中性选区底 + `3px` 左侧强调色竖条，支持 `Up`/`Down`/`Home`/`End`/`Enter`/`Space` 键盘导航并保留稳定 `settings-nav-*` 标识。
- **窄窗自动折叠**：在非滚动外层容器测量设置页可用宽度；可用宽度 `<= 760px`（含 `960×640` 最小窗）自动折叠为 `56px` 纯图标条（保留 `3px` 左侧指示条并挂载扁平 tooltip），搜索框收拢为图标触发按钮；严禁在滚动容器内插入全尺寸定位探针。
- **右侧详情画布（`max-w: 980px`）**：直接落在半透明 `sheet` 上（移除旧整块大实色外框），独立纵向滚动。
- **无阴影设置原语（仅 `400 / 600` 字重）**：通用自绘无阴影下拉（复用 `flyout::surface` + 键盘导航 + 焦点归还）、扁平无障碍开关（关闭态 `control-edge >= 3:1`、开启态强调色）、`64px` 标准设置卡片（`8px` 圆角、`1px` 描边、`18px` 左侧图标，文字剩余宽度 `< 120px` 时右侧控件自动换行，禁止卡中卡）与整行可点击展开卡（`64px` 头部、内嵌控件防冒泡、`1px` `divider` 接 `56px` 缩进 / `48px` 子行）。
- **跨分页实时搜索与高亮**：声明式索引覆盖全部 4 页标题、描述、已折叠展开卡子行与中英文/配置关键词；选中结果后经导航草稿守卫（保护执行环境未保存 SSH 草稿）自动切页、展开所属折叠卡、滚动居中定位并施加约 `1.8s` 强调高亮（遵守系统减弱动态）。
- **四页职责**：
  1. **外观**：按「主题与材质」「文本与字体」「语言」分组，承载主题下拉（`跟随系统 / 浅色 / 深色 / OLED 纯黑`）、按 OS 分层的背景材质展开卡（含 Win11 `solid_cleartype` 与透明跟随策略、内联诚实原因）、6 组精选强调色与守护系统强调色跟随、界面/等宽字体可展开预览与字号步进器及语言下拉。
  2. **工作台偏好**使用 `64px` 基准卡片承载关闭行为下拉（`退出前询问 / 直接退出`）、独立的「关闭到托盘」「登录时自动启动」开关、脱敏偏好配置摘要与显示入口及「退出 CCR」。顶部保留偏好读写/失败重试状态条。窄窗按内容增高，开关的无障碍名称包含状态说明。#375 的两个开关默认关闭。托盘就绪才接管关闭窗口，显式退出仍按原策略。图标丢失或不可用时保留偏好，展示当前回退行为与「取消重试」。主窗口无法恢复时使用系统提示框，默认「重试恢复」，明确提示退出会丢失未保存的更改。已选择直接退出时，托盘退出无需恢复窗口。诊断分别呈现图标状态与隐藏恢复实测记录。进入或重新激活工作台偏好时核对登录启动，区分未注册、核对中、已注册、冲突、失败与不可用。注册成功不代表实际启动。开关与「重新核对」按钮互换时保留键盘焦点。原设置页截图和 UIA 计数不覆盖这两项，Windows 原生菜单、系统提示框、隐藏恢复和自启待单独授权实测。
  3. **执行环境**：平滑嵌入 `max-w: 980px` 画布，保留 Local / WSL / SSH 主机管理、连接探测、凭据掩码与未保存草稿确认守卫。
  4. **诊断**：保留本机托盘、隐藏恢复与系统通知自检，并新增只读「显示与材质诊断」卡片，实时呈现 OS 能力分层与构建号、当前生效材质计划与原因、高对比度/透明效果/DirectComposition/减弱动态状态及强调色 WCAG 守卫结果。

偏好文件保持 `version: 1` 与坏文件拒绝覆盖保护，扩展 `theme = "black"`、`backdrop`、`solid_cleartype`、`accent_preset`、`accent_follow_os` 并平滑迁移旧版缺失新增字段的文件（含旧版 `transparency = "off" | "on" | "system"`），未来未知枚举值安全降级，跨设备不支持材质名保留读取并在运行时诚实降级。旧文件缺少 `close_to_tray` 时按关闭处理，已有值必须是布尔类型，损坏时拒绝覆盖。多实例保存偏好时持有同目录 `preferences.json.lock` 文件锁。关闭到托盘和退出前询问分别记录用户的选择。保存失败或队列已满后，只有重新选择或点击「重试保存」才会再次提交失败字段。其他保存合并磁盘上的最新值。已打开的窗口维持本次会话的托盘状态。

### Platform workbench and navigation

The sidebar keeps all 13 destinations. Each 32px row has one 16px Lucide icon,
an 8px gap and a left-aligned label; all icons share one alignment column.
Group headings omit the trailing hairline and group routes by whitespace: each
heading uses 12px regular (`400`) `sidebar-muted` ink (≥ 4.5:1 on the system material samples),
left-aligns with the navigation icon column, sits 24px below the previous row
(20px top padding plus the 4px row gap), and places its first row 4px below the
heading. The brand row has 12px of breathing room above the first destination.
The rail has 12px padding and 4px row gaps. The 12px version number sits beside
the product name. Settings stays pinned below the scrollable routes, separated
from them by its top hairline, and sits directly above the execution environment
block, which is the last item of the sidebar. Selection shares the
Fluent `6px` neutral selection surface (`nav-selection`, hover/press stepped neutrally)
paired with a `3px` wide rounded accent indicator pill (`1.5px` end radius) flush along
the row's inner left edge, no drop shadow, no inset highlight rim, and no opaque border.
Sidebar rows use two weights only (`400` unselected, `600` selected — never `500`),
and keyboard focus keeps an independent 2px ring.
Platform icons are neutral by default and show their identity color only on
hover or selection; non-platform icons turn primary when selected.

平台图标（[工单 #420](https://github.com/bahayonghang/ccr/issues/420)）：五个平台目的地继续使用 Lucide 图标——Claude Code `Bot`、Codex `Cpu`、Grok `Asterisk`、Antigravity `Globe`、OpenCode `SquareTerminal`，不使用平台标志，也不仿制。2026-12-23 核查后，五家的公开条件都没有明确允许第三方应用把标志染成中性色和平台色；来源、条件和重新核查的时机见 [`gpui-platform-marks.md`](../.trellis/research/gpui-platform-marks.md)。图标集的许可证只覆盖图形文件，不等于商标授权；要采用某个平台的标志，先更新这份记录。图标不单独承担含义：平台名称文字和可访问名称始终保留。默认、悬停和选中状态的图标在浅色、深色、OLED 纯黑和高对比度下对实际绘制的底色对比度 ≥ 3:1；`src/shell/platform_icon_tests.rs` 从当前主题和已绘制的窗口读取颜色与底色，平台色或侧栏底色改动后会重新检查。

图标资源（[工单 #329](https://github.com/bahayonghang/ccr/issues/329)）：应用注册的资源源是 `src/assets.rs` 的 `AppAssets`，即 Kit 默认组件图标包（`gpui_kit::assets::Assets`，只含 `default-icons.txt` 列出的 106 个）加上应用用 Kit `icon_assets!` 选入的额外 Lucide 图标（编译期嵌入，无网络、无运行时查找）。源码里每个 `IconName::` 都必须能从 `AppAssets` 读出 SVG，否则原生窗口只画空白；`tests/icon_assets.rs` 扫描 `src/**/*.rs` 守住这一点。新增默认包外的图标时，把它加入 `src/assets.rs` 的额外列表。

Context tabs (lenses) render as a content-width segmented capsule, without a
full-width bar, bottom border or fixed 48px height. There is exactly one h1
per page, mounted in one of two ways:

- **Embedded (Dashboard: Summary and Monitoring; MCP Manager: MCP Manager
  and Configuration converter).** The shell owns the lens
  state and a small `page_header::LensBar` view; it hands that view to the
  page once, and the page renders it inside its own heading row, so the title
  and the capsule share one line. The bar reads the shell's current
  destination/lens at render time and calls the shell's `go` on click, so
  keyboard order, `toggled` state and test ids (`tool-overview`,
  `tool-monitoring`, `tool-mcp`, `tool-converter`) are unchanged. The shell
  renders no row above the page. Like every lens option, these draw the focus
  ring only for keyboard focus (`semantics::keyboard_ring`).
  Switching lens moves the capsule to another page, and Kit keeps button focus
  per element path, so the bar owns a stable focus anchor: after a keyboard
  activation it returns focus to the activated option on the next frame, only
  while the shell still shows that destination and lens.
- **Platform destinations.** No capsule. The page header renders grouped text
  tabs (Workbench │ Profiles · Accounts · Settings │ MCP · Instructions ·
  Extensions │ Usage · Sessions), the single h1 is the current tab name and the
  platform appears only as small muted context text. There is no cross-platform
  selector and no second platform row; classification lives in toolbar filters.
  The shell renders no row above the page. Group spacing is 16px with a
  decorative hairline, group names are accessible names only, and narrow
  windows scroll inside the tab row, revealing the selected tab, never wrapping
  or shrinking type.
- **Context row (remaining lens destinations).** Those pages host several lens
  entities, so the shell still renders the capsule above the page with the
  platform name as a muted context label; the page's own heading follows
  directly below. A destination moves to the embedded form by giving every page
  it hosts an `embed_lens` slot in its heading row and adding it to
  `Shell::embeds_lens`.

The brand row embeds the generated app PNG with its original colors and alpha;
the Windows executable embeds the matching existing ICO as resource ID 1.
侧栏最底部是执行环境状态块（[工单 #418](https://github.com/bahayonghang/ccr/issues/418)），排在设置下方，始终可见。原来的窗口底部状态栏已删除，时钟和 `01–04` 链接不再提供。

- 切换按钮两行：第一行是环境名称，过长时省略，悬停提示和无障碍名称给出完整文字；第二行是圆点加状态文字，文字放不下时折行，不截断。菜单打开时不显示悬停提示。
- 用量数据提示只在本机数据过期或同步异常时出现，圆点加一句短文字，与运行概览页头用同一份状态和文案（`src/features/data_status.rs`）。不写日期，也没有同步按钮；点击进入运行概览。数据正常、正在同步、没有用量库、同步记录读不出和会话归档过期时都不显示，SSH 环境下也不显示。
- 提示在启动、重新读取用量、本应用的导入开始与结束、切换执行环境后重读，读取在后台进行。提示不变时不重绘侧栏。
- 状态块是独立的焦点范围：F6 进入时停在切换按钮，块内用 Tab 移动，上下键不移动目的地选区。提示消失时，链接上的焦点交还给切换按钮。
- 文字用 `sidebar-muted`，行底用侧栏的悬停与按下色，对系统材质样本保持文字 4.5:1、圆点 3:1。执行环境与连接状态的变化由独立的状态节点向读屏播报。

The block names the sole current execution environment. Local displays Ready. Its dot and text show not connected, connecting, connected, unreachable, host key approval required, or credentials missing. Connection failure retains the selected SSH host; it never exposes local destination data. The source configuration indicator inside local Overview still means configured, not successful data retrieval.

平台目的地固定捕获的平台与环境。唯一 h1 为当前 tab 名，平台作为小号上下文；页头只含当前页动作。导航是按任务分组的文字 tab，选中项使用无投影、无边框的主色调实色 tonal 填充（light 13% `#E2ECF5` / dark 16% `#293B50`，hover / pressed / 选中单调递增，与未选中同为 500 字重）、primary 墨水与 toggled 语义，组间 16px 与装饰 hairline，组名只作无障碍名称。

组名「连接与设置」「定制」「活动」只作无障碍名称，页面不另画组标题。各平台只列出自己有的 tab，顺序固定：

- Claude：工作台 │ 配置方案·账户·设置 │ MCP·指令·扩展 │ 用量·会话
- Codex：工作台 │ 配置方案·账户·设置·供应商·模型 │ MCP·指令·扩展 │ 用量·会话
- Grok：工作台 │ 配置方案·账户·设置 │ 用量
- Antigravity：工作台 │ 设置 │ MCP·指令·扩展 │ 用量
- OpenCode：工作台 │ 设置·供应商 │ 指令·扩展 │ 用量

平台 tab 的稳定 id 以 `platform_items` 为准：账户是 `tool-auth`，指令是 `tool-files`，设置是 `tool-settings`。`tool-accounts`、`tool-agents`、`tool-plugins`、`tool-slash-commands`、`tool-subscription` 不是平台 tab id。来源：Claude 会话 `fce481ba-17bb-4131-87d1-a167a8434b19` 第 45 轮，用户回复「按推荐」确认了该轮 Q9 与 Q11；`ccr-desktop/src/shell/platform_navigation.rs` 的 `platform_items` 与同文件测试已按此实现。

大于 1600 逻辑宽嵌入标题行，否则放标题下一行；窄窗单行局部横滚，选中项自动 reveal，有可见溢出提示。没有跨平台选择或第二排平台导航，分类进入工具栏筛选。

同一页不重复放与 tab 相同的导航按钮。状态所需下一步只在该状态旁出现一次。保持 Tab/方向键顺序、F6、真实焦点恢复与异步 generation；导航换行位置不改变实体所有者。嵌入 MCP/用量/会话在命令层重验平台作用域，全局能力不被共享布局改动删除。

延迟导航焦点恢复须匹配导航代次、本地环境及当前 tab；用户已把焦点移到其他控件时不再恢复。离页后再返回同一 tab 也不能让旧代次回调生效。

Codex has a separate local rolling-usage reading for five hours, seven days
and all history, with an explicit UTC observation time. It is not account
quota or the llmusage 30-day calendar report. An explicit read action explains
that the domain scanner refreshes its derived cache. Missing sessions remain
unknown; partial scan diagnostics and usage-record counts remain visible.

Common Claude collection forms keep their save/review controls above the
variable-height fields. Confirm/cancel stay visible inside the editor rather
than falling beneath a tall form's clipped viewport.

### Claude Code workbench

工作台依次呈现接入事实、费用口径、费用 KPI、近 30 天趋势与模型/订阅、Token 与缓存。状态仅陈述捕获的当前运行方案、安全端点主机、模型、认证与凭据观测，不把文件发现说成网络可用。

接入区为按内容高度收紧的摘要，标题与当前运行方案在左，刷新与详情开关在右；安全端点、模型、凭据观测及本机观测不证明网络可用的说明保持常显。供应商和认证方式在同一阅读面的可展开详情内，不使用独占整行的居中刷新按钮。长字段与较大字号可换行，保留现有安全主机掩码、未知/错误/在途和刷新 busy/disabled 语义。

费用为记录的 API 价目估算，非账单；今日、本月截至今日、已导入全部历史各标窗口，历史给出已知起点。无今日行写“尚无已导入记录”，真实零与未知不同。同步时间明确是否全局，最新记录日独立，不推断数据完整。默认订阅不能冒充已保存设置。

本月主读数 32/600，其余数值 24/500，缺失状态 16px，系统 UI 字体与 tnum。三栏实色 KPI 带用 hairline 分隔，不单独染本月背景；小于 1040 时两列、第三格跨两列。金额统一格式，非零小额保留阈值与精确值通道。

宽窗主列加右栏，右栏为内容宽 24%，按 8px 对齐并限制 280 至 360px，列间 16px。主列为费用图与缓存，右栏为模型费用与订阅。小于 1200 单列顺序为状态、KPI、趋势、模型、订阅、缓存。内容按实际高度排布并可纵滚，不用空白面板拉伸填屏。

逐日费用用 216px 柱图，保留日历位置与缺口；不补零，不跨缺口连线。`theme::chart_series` 提供颜色，图形对比至少 3:1，精确值表可在同面板展开，hover 与键盘焦点均可读。缓存使用同窗数据，输出包含推理且不重复加算；命中率是 token 比率，分母零显示不可计算。

只有明确保存的订阅模式与有效正月费显示订阅价值比：本月截至今日记录费用除以整月月费，不按天折算，不称回本或实付节省。设置在原位展开，保存取消在字段之前，保留 CAS、失败草稿与离页清理。项目费用、工具费用和会话效率不在本轮首页。

订阅摘要只有 subscription 模式显示套餐与月费；模式和已知套餐使用既有中英文文案，未知值保留原文。其他平台首页的费用摘要同样使用两位小数、真实零 `$0.00` 与非零小额 `<$0.01`；精确费用仍由既有明细通道提供。各平台首页刷新和配置页返回、刷新使用 ghost 禁用语义，刷新带 RefreshCw 图标。

全局概览与用量页的成功同步时间明确标“任意来源”，不冒充当前筛选平台的新鲜度。概览项目榜和独立 Claude 观测页区分空数据、项目未归属与部分归属；不将缺失归属显示成 0 个项目。工具和已观测会话的缺失费用写“未记录”，真实零保持零；默认会话按调用数排列。热力图标明本地时间或 UTC，并按每条事件发生时的报告时区分桶。

### Profiles 工作面

Claude Code、Codex、Grok 的配置方案页优先支持在二三十个方案中比较并应用。目录按下列规则组织卡片、预览与领域操作。[规格 #220](https://github.com/bahayonghang/ccr/issues/220) · [运行状态 #221](https://github.com/bahayonghang/ccr/issues/221) · [卡片与应用 #222](https://github.com/bahayonghang/ccr/issues/222)

页头沿用外壳的唯一标题。其下用一条按内容收紧的摘要写明当前执行环境、CCR 记录和运行文件核对结果；「解除当前方案」紧邻摘要，依据领域服务的准入结果，确认时说明该平台对运行覆盖与凭据的实际影响，保留已存方案。工具栏左边是 300px 本地化搜索、状态、筛选、排序及命中数／总数，右边是内容宽度的「新建方案」和次级管理。供应商与标签在筛选内分组，已选条件可单独清除。控件空间不足时换行。

默认用整块可用宽度排 1–3 列紧凑卡片，卡间 12px、卡内 12–16px、12px 圆角。卡面材质见下段。首行是 17px 半粗平台色名称与相邻状态；下方用 12px 标签对齐供应商、安全主机（必要时含端口）、模型和配置的认证方式。少量业务标签与内容宽度的「应用」按钮放卡尾，多余标签以「+N」进入详情。模型缺省写「未指定」，按平台翻译认证方式；从环境或会话取凭据的方案显示其来源。卡面不重复平台名。卡片按字号增高，长名称和关键状态可读全。

**平台卡片材质**。卡片左上方承接一片平台色光，斜向淡出至阅读底；两端色都预合成到 `sheet-solid`，卡面不透明，不透出窗口材质，也不再画顶部内亮边。Claude 用橙黄与栗棕字，Codex 用清蓝与深蓝字，Grok 用石墨紫灰，Antigravity 用极光青。暗色采用低明度色面和浅色墨；按钮有独立的浅填充、描边、按下态及 2px 焦点环。卡尾以细分隔收束，辅助字段及未指定值降低一阶，实值保留正文色；卡宽足够时成对排列字段。平台色只标识平台，运行状态用原有语义徽章。Antigravity 将此材质用于工作台现有的当前状态和近 30 天用量卡，两卡在宽窗并排，窄窗或大字号时换行；汇总读数在 460px 基准宽的阅读区内右对齐，保留刷新与无数据提示。[设计规格 #225](https://github.com/bahayonghang/ccr/issues/225) · [方案卡 #226](https://github.com/bahayonghang/ccr/issues/226) · [Antigravity #227](https://github.com/bahayonghang/ccr/issues/227) · [Windows 原生对照与对比度](../.trellis/research/archive/2026-11/gpui-platform-cards-225/native.md)

CCR 标记、运行文件核对、方案启禁、界面选择是独立事实。状态用有文字的 4px 角非交互标签；运行匹配与禁用可同时出现，偏离用 warning，读取失败附安全原因。选中用加深的卡边，键盘位置用独立的 2px 焦点环，交互筛选沿用 pill。来源各有口径：

- Claude 只读核对有效 CCR 标记指向的方案。API Key 用真实应用时的有效认证模式及完整托管 env 键集合，比对缺键、多键与值；用户自有字段不参与。订阅只说明 CCR 托管覆盖是否已清除。没有有效标记显示「无当前标记」，多个同形方案不反查或认领。读取时不修复旧目录或设置，凭据值不离开领域比对。
- Codex 沿用运行配置匹配规则，匹配结果只说明配置一致。Grok 区分未激活、匹配、偏离与恢复基线缺失。读取中、无匹配、文件缺失、格式无效和不可读按实际原因显示；独立观测失败仍保留已读目录。Local/SSH 只取当前捕获环境的路径。以上结果均限于配置文件。

首次不自动选卡，不留空详情栏。宽窗打开后才分出详情，空间不足时进入带返回的单页；返回恢复选择、筛选、滚动与原卡焦点。点击卡片或按键预览只打开详情；每张卡的独立按钮捕获该卡的目标，禁用项写「启用并应用」。编辑、复制、删除和导出由实际平台能力决定；删除用 danger。详情的凭据默认掩码，完整内容需独立确认。长目录保留稳定 ID、虚拟化与键盘导航。

空集合与筛选无匹配分别陈述；名称、安全端点、模型、供应商、标签或启用状态的筛选不改变集合事实。筛掉选中项同时清除详情与动作目标；清除筛选恢复列表，不自动选择或应用方案。

单项编辑在 pane，集合 TOML/导入/高级补丁用整页工作区。保存/确认/取消在可变字段前且滚动可达。字段只按真实平台能力出现；空凭据保留旧值，明确清除才清除。只提交 dirty keys，保留未知兄弟；CAS 失败留草稿，不能强制覆盖新版本。

导入先预览冲突，同名默认保留；整组替换先备份再确认，提交重验 revision 与当前项保护。编辑、导入、恢复均不自动应用；反馈写“已保存，运行配置未更新”。明文不进 aria/tooltip/日志，实际离页清空；有未保存草稿先确认去留。

敏感确认初始焦点到取消，双向 Tab 留在决定子树，Esc 还给触发者，底层行不可交互。晚回包与焦点回调按环境、平台、目标和 generation 校验。

### 资源与能力边界

账户、设置、指令局部重排，按对象、来源和实际作用域陈述。Claude 扩展新清单首期只读真实元数据，旧无效数组保留并标注，不自动迁移、删除、安装或执行。其他平台已有真实文件能力保留原 owner，不因共用外观降级或扩权。

三个平台的账户 tab 已实现运行凭据与已保存账户两段首屏，Windows 夹具核验了选中、切换、取消和焦点返回。[原生验收记录](../.trellis/research/archive/2026-11/gpui-profiles-auth-220/native.md)

先在紧凑的「运行凭据」摘要写明所选环境检测到的事实及匹配的已存账户名，再用一块实色阅读面展示「已保存账户」。两处分区标题 16/600，账户名为主文字，12px 说明给出来源。已检测但无账户匹配、未检测、无效、存储不支持与不可读分别显示；Grok 的已检测仅说明运行认证文件存在。账号行只展示安全投影提供的身份资料。[账户首页 #223](https://github.com/bahayonghang/ccr/issues/223) · [Codex 专项操作 #224](https://github.com/bahayonghang/ccr/issues/224)

已保存账户保留单选 ListBox。行随字号容纳文字，以细线分隔；当前匹配账户在名称旁有「当前账户」文字徽章，选中用中性底，聚焦另有可见环。首次不自动选择；选中后出现针对该账户的切换、删除及平台支持的管理操作（重命名仅 Codex）。取消危险操作还焦到触发者，删除确认写出账户名。重读后只保留仍存在的选择，账户操作提交后清除选择。运行账户 A、选中 B 时，「保存当前登录」与「清除运行认证」仍作用于运行凭据；保存时才展开带标签的命名输入。Grok 保留已有账户命名和匹配语义。

Codex 把 OAuth、添加 API 账户／导入、手动配额和回调诊断放到可发现的按需入口。首页收起长表单；展开说明目标、输入和后果，活动任务及终态反馈可找回。OAuth 的收到回调与提交是两个阶段；配额分运行、所选和全部账户，并显示查询时间、缺失、失败或历史数据。展开不会发起网络请求，沿用演示和 SSH 能力限制。草稿、敏感会话、确认与迟到结果沿用原有生命周期。账户 tab 只呈现凭据及账户来源；后台保留设置文档的 CAS 令牌，配置来源开关仍在设置 tab。 [Windows 窗口、键盘与隔离配额验收](../.trellis/research/archive/2026-11/gpui-profiles-auth-220/native.md)

设置类页面按「运行设置」「供应商目录」「CCR 元数据」分组，组标题旁写来源文件名，下一行写实际作用域，不合并语义：运行设置是平台自己的用户级设置文件（Claude/Codex/Grok/OpenCode 设置与 OpenCode TUI），修改不改动已保存的配置方案或账户；Antigravity 的 Gemini 兼容旧版文件写明客户端是否读取未验证且此处只读。OpenCode 设置文件里的供应商条目单列为供应商目录，编辑条目不更改已选模型；Codex 供应商目录与模型列表由 CCR 保存，独立于平台运行设置，分别标为供应商目录与 CCR 元数据。设置类 tab 只显示设置那部分：不渲染凭据观测和已保存账户；没有账户 tab 的平台（OpenCode、Antigravity）也不写「不支持账户」占位。配置来源是设置 tab 的页内开关：打开后在设置表单之后展开只读来源清单，表单与保存仍在原位可用，不整页替换；展开区复用同一个来源视图，键盘激活后收起时焦点回到开关。展开区标题同样是 16/600 分区标题，页面唯一 h1 仍由外壳页头承载。

发现、空结果、不可读、未接入、客户端加载未验证分别呈现。安装元数据或配置引用不等于运行加载。只读发现不隐式联网；无项目根不假装扫描了项目。生产 render 不读文件/SQLite、不创建 runtime 或进程，仍由共享服务后台提供有界快照。

Claude 扩展的同名条目不合并：各来源下照常列出，在条目下方用辅助色小字写「同名“x”也见于：来源 · 位置」。比对只在同一命名空间内进行：子代理按 frontmatter `name`，技能（目录名）与旧命令（文件名）互比，插件按 `name@marketplace` 的 `@` 前名称。优先级只写研究票已列出的文档规则（技能优先于同名旧命令；同名子代理只加载其一但哪一个未写明），其余写「客户端生效未验证」。插件自带的子代理/技能/命令需要跟随安装路径，列为未接入。旧版 CCR 条目卡片默认提供「脱敏导出」（凭据形态的值与 `plugins[].config` 全部掩码），「导出完整副本（含凭据）」先确认；确认与临时输出紧跟该卡片，确认期间卡片动作禁用。临时输出只在本页显示，落盘只走「将当前输出保存到新文件…」，只写新文件；关闭或离页清空输出并作废在途读取与保存对话框。旧数组本身不写入。

- **按钮**：normal 用 primary/secondary 或透明次按钮；hover 提升一个中性色阶；键盘焦点显示 2px 环（见「焦点环」）；pointer pressed 可瞬时 scale(0.96) 并在 100ms 内复原，hitbox 不变；keyboard activation 仅即时状态反馈，无动画。disabled 不触发，loading 保持宽度且有文字状态，error 配相邻说明。
- **焦点环**：只在最后一次输入来自键盘时显示，Tab、方向键和 F6 移动焦点时都会显示。首次打开页面、鼠标点击和窗口重新激活时不显示；焦点本身和 Tab 顺序不变，窗口重新激活后按下任意键即重新显示。普通元素用 `focus_visible`，Kit 1.1 的 Button 原生按键盘输入状态显示焦点环。窗口重新激活由外壳统一处理（`semantics::hide_keyboard_ring`）。唯一例外是运行概览精确数值表的行，见「精确值行焦点」。
- **输入**：14px 文本、8px 角、border-control；focus/invalid 分别使用 focus/danger 与文字。支持组合输入、选区、复制粘贴、撤销与系统编辑键。密码遮蔽默认开启，明文不得进入截图或日志。
- **导航**：主侧栏与设置侧栏统一采用 Fluent 6px 圆角中性选区底（`nav-selection`，不叠加整行主色调填充）+ 左侧紧贴内缘的 `3px` 宽强调色圆角竖条（`1.5px` 圆角、上下各缩进 `8px`、无阴影、不挤压 `10px` 图标左边距）；未选中 `400`、选中 `600`（禁用 `500` 字重），键盘焦点保留独立 2px ring。平台图标默认中性，hover 或选中时显示平台身份色；非平台图标选中时为主色。分组标题去掉右侧 hairline，以留白分组（行间距 4px、组前 24px、标题到首行 4px），使用 12px regular（`400`）`sidebar-muted` 墨水（对 `window-bg` 与系统材质样本 ≥4.5:1）并与导航图标列左对齐；Settings 固定在底部，上方保留分隔 hairline，下方是执行环境状态块；12px `sidebar-muted` 版本号位于品牌名称旁，可访问名称为「CCR 版本号」。侧栏中间区域放不下时可滚动：默认界面字号下 1280×800 完整显示全部目的地，960×640 或更大字号下滚动，设置始终可见；键盘焦点移到被滚动隐藏的目的地时自动滚入视野，鼠标点击不触发滚动。Tab 与方向键行为按原生语义区分，不与文本编辑键冲突；F6 依次切换目的地列表、主内容区和侧栏底部的状态块，Shift+F6 反向。
- **表格/列表**：列角色固定，数字使用 tabular figures 右对齐。行 hover 与 selection 用中性色阶，频繁点击行不缩放，避免文字抖动，这是高频数据操作的明确运动例外。过长名称可 tooltip 补全，关键数值/操作名必须完整或按语义缩短，不能靠省略号掩盖。
- **任务反馈**：queued/running/cancel_requested/terminal 状态可见。页内进度文本与可恢复错误优先，toast 不作为唯一结果渠道。取消请求不得立即写“已取消”。
- **确认**：只用于不可逆/敏感操作的业务确认，列明对象和后果；普通导航与展开不用弹窗。确认区域挂载后将初始焦点转入真实决策按钮，即使此前焦点在侧栏；取消或离页后的延迟回调不得重新抢焦点。Tab/Shift+Tab 留在决定子树，Esc 返回安全状态，焦点回到触发者。测试须覆盖从外部焦点真实打开的路径，不能手动把焦点塞进确认框后声称初始转移通过。
- **图表**：有明确问题才显示；趋势用线、比较用条形。高度 160 至 240px（Overview 逐日图含刻度与日期行，高度见「运行概览的三档布局」），图例与 exact-value table 可达；低对比色必须有表格/文字通道。数据更新不播放入场动画。Overview 逐日图、平台对比的趋势图与请求分布柱图均采用单 `Canvas` 批量绘制以消除长窗口下数百布局/监听器开销；逐日图的规则见「运行概览的模块规则」。系列色是平台身份色相、饱和度 ×0.72（`theme::chart_series`），图例使用同一函数，对阅读面图形对比度 ≥3:1；悬停按坐标 O(1) 命中分别展示单系列段与整日 tooltip，滚轮滚动时自动收起。
- **精确值行焦点**：Overview 精确值表默认收起；展开后最新在上，每段连续全零日（含单日）折叠为一行“MM-DD – MM-DD · no records (N days)”/“MM-DD – MM-DD · N 日无记录”，折叠行与日期行同样可聚焦。表格体采用 `uniform_list` 虚拟化（仅挂载 `240px` 视口内的可见行，行高随当前界面字号等比缩放并固定步幅），通过 `OverviewExactRow` 上下文键位（`Tab` / `Shift+Tab`）实现全表跨虚拟视口连续焦点遍历并在首尾行平滑交回 `Root` 默认焦点链。真实行焦点始终显示预留的 2px ring 边框，跟随逻辑 focus，不由最后一次输入模态隐藏。内容更新后焦点跟随同一日期的行，不停在原行号；该行不再存在时（包括并入折叠行）焦点移到“精确数值”展开按钮。Tab/Shift+Tab 同时 reveal 表格与外层页面中的当前行；UIA focused 或 headless bounds 通过不能替代原生可见边框验收。
- **状态**：empty 说明原因并给已有下一步；loading 保留布局，运行概览已有内容时保留内容；error 显示可重试原因；unsupported 与未接入明确区分。演示 fixture 必须带“演示数据”标识，生产无伪造数字。
- **状态标签（`badge::tag`）**：不可交互的 4px 角矩形，22px 高，12/500，1px edge，单行不换行；颜色只来自 `theme::tone_colors` 的五种语调，不用 Kit 的 Tag/Badge。文字本身传达状态，颜色不单独表意。只在异常或需要强调的状态上出现，不给每个列表项都套标签。
- **筛选 chip（`badge::filter_chip`）**：可交互的 28px pill，12/500（选中与未选中同一字重，切换不跳动），toggled 语义表达选中，并沿用 `semantics::button` 的 disabled 与 tab stop。未选：透明底加 hairline 边、辅助文字，hover / pressed 步进至主色调 tonal 填充；选中：与分段胶囊共用主色调实色 tonal 填充（light 13% / dark 16%）、primary 墨水、无投影、无边框；禁用：透明底、muted 文字、hairline 边，选中样式不得覆盖禁用色。不可选的来源由页面再加虚线边。点击后立即切换，无动画。
- **身份圆点（`badge::dot` / `hollow_dot` / `identity`）**：8px 实心圆，圆点旁必须有名称或状态文字。`hollow_dot` 是 1px 描边空心圆，表示 missing / not-read。`identity` 是身份圆点加平台名，身份色范围见 Colors。
- **搜索框（`badge::search_field`）**：前缀 16px muted 的 search 图标，必须有 placeholder，固定宽 300px（合同范围 280–320px），8px 角；窄容器内不超出父宽。id 与 aria 由调用方给定。
- **工具栏**：一行，筛选在左、操作在右，空间不足时换行，不出现全宽按钮。
- **两行列表行**：基准行高 56–60px（MCP 56、Agent sessions 60），放在 12px 实色阅读面板内，行间 hairline 分隔，hover/selection 用中性色阶与 4px 角，不缩放。第一行是名称，第二行是 meta，数字 tnum，超长省略，仅非敏感字段可用 tooltip 补全；异常才显示状态标签。
- **来源健康条**（不适用于 Agent 会话的归档筛选）：每个来源一个 chip：状态圆点、短名、读数。未读取用虚线边，Invalid/Unreadable 用 warning/danger 语调；完整原句作为 aria label 与 tooltip。窄宽在条内横向滚动，不换行撑高。
- **虚线空态面板（`badge::empty_panel`）**：1px dashed border-subtle，8px 角，居中排列 24px muted 图标、14/500 原因、12px muted 说明和可选下一步。下一步由调用方传入真实可聚焦控件，面板不伪造动作。
- **分区标题（`badge::section_heading`）**：16/600 标题，同基线 12px muted 口径文字（如“All history”“Last 53 weeks”），让读数范围一眼可知。

## Do's and Don'ts

### Do

- 用真实配置、真实任务和就绪原因建立首页信息层级。
- 将 DB/扫描/网络移到后台，只更新相关 entity。
- 用稳定 ID 虚拟化长列表，让滚动与后台导入并行。
- 为每个操作实现键盘焦点、busy/disabled/error 与返回路径。
- 在 light/dark、中文/英文、最小窗口及 DPI 变化下复核。
- 系统条件使透明效果不可用时，在“背景材质”卡片折叠与展开态均内联写明原因；用户的选择照常保存，条件满足后生效。

### Don't

- 不使用默认卡片墙、渐变文字、紫蓝霓虹或动态装饰背景；应用不自绘渐变光场、光斑、外框阴影和场景边距，材质只来自跨平台原生系统背景（Win11 Mica/Mica Alt/Acrylic、Win10 Acrylic、macOS Vibrancy、Linux 实色）。
- 不叠玻璃，不把半透明材质盖在文字、图标、图片、列表等高频内容上；常规阅读面采用实色 `sheet-solid`。半透明面层最多两层：内容区 `sheet`，其上的设置卡片或概览面板 `card-bg`。平台卡片的平台色渐变预合成为不透明面。
- 不在材质模块之外设置窗口背景或 DWM 材质/圆角调用；不在系统条件不满足时请求透明材质；不在 macOS 请求 Mica/MicaAlt；不在 DirectComposition 被禁用时留透明根（会显示为黑色）。
- 不读未文档化注册表判断透明效果、高对比度或系统强调色；不引入 HyperGlass 实时折射或 fork 上游 GPUI 引擎；在设置页与主侧栏新建/重构组件不使用 `FontWeight::MEDIUM (500)`。
- 不在系统条件强制实色时把“开启”显示为已生效；不在主题、明暗或窗口位置变化时重置透明效果偏好。
- 不随系统 RTL 语言镜像界面；依赖升级不得改变现有外观；材质路线只按本合同的系统背景规则变更。
- 不在 render 中读取文件/SQLite、创建 runtime、启动进程。
- 不用每帧轮询、常驻 spinner 或隐藏页面刷新维持“活跃感”。
- 不把平台色扩散到背景，不把变化值自动解释为成功/失败。
- 不用浏览器 mock 截图声称 GPUI 原生 UI 已验证。
- 不绕过扁平 tooltip 辅助直接构造 Kit `Tooltip` 或用组件 `.tooltip("…")` 字符串捷径；不用带写死阴影的 Kit 弹层（`.dropdown_menu(`、`PopupMenu`、`Select`、`Combobox`、应用内通知），菜单与下拉一律自绘无阴影；不给弹层或对话框加整面透明度淡入淡出。

## Responsive Behavior

| 宽度 | 布局 |
| --- | --- |
| ≥ 1865px | 同下；运行概览进入宽屏档，内容最宽 2000px，超出后居中 |
| ≥ 1200px | 216px 侧栏 + list/detail，主区 padding 24px；运行概览为双列档 |
| 1040 至 1199px | 侧栏保留，按可用宽度切到 list/detail drill-in；运行概览仍为双列档 |
| 960 至 1039px | 184px 侧栏，主区 padding 16px，详情为单页；运行概览为单列档 |
| < 960px | 不支持作为桌面最小窗口，不缩字号硬挤 |

分别验收 960×800、1280×640、960×640、1280×800，不只检查一个等比例缩小样本；运行概览另加 2048×1080 与 2560×1440。测试 100/150/200% DPI 与跨显示器移动。键鼠桌面密集控件可为 32/36px 高，这是对 web 44px touch-target 默认的显式例外；触摸模式若未来进入范围需另做 44px 目标，不假称已有移动端支持。

## Iteration Guide / Agent Prompt Guide

1. 先改本文件，再改唯一 Rust token 层。新增角色不能偷偷复用不同含义 token。
2. “实现配置列表：sheet-solid #FFFFFF、正文 #1A1A1A 14px/400、行高36px、选中用 tonal selected #E0EAF4/4px、数值等宽右对齐、主区padding24px、标题20px/600/-0.012em；采用虚拟化并提供键盘选择。”
3. “实现深色任务区：背景 sheet-solid #2B2B2B、正文 #FFFFFF 14px/400、辅助 #B0B0B0 12px、控件边界 control-edge（白 0.5442，合成 #A3A3A3）、输入角8px；取消中与取消完成分开显示，不播放列表入场动画。”
4. “实现保存按钮：蓝色底（light #1F6CB0 / dark #82C0FF）配独立对比文字（light #FFFFFF / dark #0B1524）14px/500、pill角、逻辑高度36px、水平padding16px、focus（light #0A1F3D / dark #C2E0FF）的2px环与2px间隔；pointer按压0.96，键盘无动画，loading保持宽度。”
5. Significant change 后从真实窗口重新看第一屏：环境是否清楚、状态是否真实、主操作是否明确、是否新增无意义容器。

## Known Gaps and Native QA

2027-01-02，退出确认弹窗居中、通透磨砂遮罩、分层毛玻璃卡片、字体回退修复与危险红胶囊按钮精修的原生验收。环境：Windows 11、168 DPI（175% 缩放）、隔离夹具目录；同一 Release 构建（SHA-256 `7b6016bf4757…`）；截图仅存本机。
- **已实测通过**：6 组原生 Release 场景（`1280×800` × 浅色 Mica / 深色 Mica / 浅色 Acrylic / 应用内不透明实色 / OLED 纯黑中文，及 `960×640` 浅色 Mica 英文）`PrintWindow(PW_RENDERFULLCONTENT=2)` 采集与裁剪核验、`DwmGetWindowAttribute` 回读与 `CCR_GPUI_FONT_DIAGNOSTICS=1`（全部解析为 `Segoe UI Variable Text`，中英文均无宋体/衬线回退）。弹窗在宽窄视口均严格居中（`dx = -0.5px`、`dy = -0.5px`），卡片固定 `464px` 宽（`464.0×185.1dp`），中英文正文均自然 2 行均衡换行无拆词与孤词；半透明材质链侧栏区采样 50–134 种颜色可识别底层内容，不透明实色与 OLED 纯黑链严格退回单色（1 色）。Windows UI Automation 树（35 节点）在中英文下均完整暴露弹窗分组（`ControlType.Group`）、标题/说明（`ControlType.Text`）与「继续使用 / Keep working」「退出 / Quit」按钮（`ControlType.Button`）。
- **独立视觉复核与三轮收敛（v1 → v2 → v3，最终 `PASS`）**：首轮由独立只读视觉复核捕获浅色 28px 宽阴影 8-bit 同心色带、半透明卡片内透出底层阴影核、1px 顶部内高光与外边框重叠、次按钮描边对比度偏低与 OLED 徽章发灰等问题；经两轮收敛（卡片表面抬升至 Light `0.94` / Dark `0.92`、紧致双层阴影 `14px + 4px` 并在 OLED 省略、`offset.y = 2px` 顶部内高光、中性描边次按钮 `#767676 / #7A7A7A / #6E6E6E` 实测 `3.04–4.43:1`、危险红主按钮实测 `6.47:1` 浅色 / `5.74:1` 深色与 OLED、OLED 卡片描边 `#3D3D3D`、宽度由 `432px → 448px → 464px` 消除中文 `任/务，` 拆词与英文 `finish.` 孤词），v3 6/6 场景复核全绿。自动化门禁同步覆盖：`theme::tests`（16/16，含最差黑白与 6 组材质样本对比度）、`close_tests`（8/8，含宽窄视口居中、14/18px 字号缩放与全键盘焦点守卫）、`tests/style_guard.rs`（3/3，已将 `src/shell/close.rs` 纳入 `FontWeight::MEDIUM` 禁令）、`tests/icon_assets.rs`（3/3，`LogOut` 图标嵌入）与 `tests/native_shell.rs`（28/28）。
- **未验证（不记通过）**：前景交互桌面的真实壁纸合成 `BitBlt` 截屏（本轮 `PrintWindow` 在非激活隔离窗口下采集）；`dark-opaque` 与 `dark-acrylic` 组合的独立原生截图（实色与深色 token 链已由单测与 `light-opaque` / `dark-mica` / `oled-black` 覆盖）；真实切换系统高对比度、系统减弱透明度与系统浅/深模式开关；`100% / 125% / 150% / 200%` 多档 DPI 矩阵（本轮仅实测 `168 DPI / 175%`）；系统读屏器实机语音播报；macOS Vibrancy 与 Linux 原生渲染。
- **范围外观察（`OUT_OF_SCOPE_NOTED`）**：`960×640` 英文截图底层侧栏 `Commands` 项在 `Settings` 分隔线上方存在既有垂直裁切（非弹窗改动引入）；另外 `src/features/checkin/history_tests.rs` 的 `record_detail_does_not_cache_or_read_another_identity` 在每月 1 日插入 `stamp(3)` 未来日期导致既有断言失败，本次未修改范围外业务测试。

2026-12-23，运行概览与侧栏重构的原生验收（[工单 #421](https://github.com/bahayonghang/ccr/issues/421) · [父规格 #408](https://github.com/bahayonghang/ccr/issues/408)）。环境：Windows 11 build 26300、系统深色、透明效果开启、高对比度关闭；同一个 Release 构建（SHA-256 `2607f5de…`）；合成数据与隔离目录，截图仅存本机。
- **已实测**：960×640、1280×800、2048×1080 × 深浅主题 × 中英文共 12 张截图，2048×1080 一屏放下全部面板，五个平台图标都正常显示；960×800、1280×640；150% 缩放显示器，以及窗口在 125% 与 150% 显示器之间往返；只有一天有记录、9 个来源、五个平台都有记录、会话归档过期、同步未正常结束五种数据；Mica、Mica Alt、OLED 纯黑、应用内关闭透明效果、Acrylic 配明暗两种背景。壁纸为彩色时，浅色 Mica 侧栏为 `#F9F0F2` 一类的淡色，文字可读。
- **键盘与无障碍树**：真实按键走完概览、侧栏、设置和执行环境，Tab 31 步回到起点；F6 与 Shift+F6 双向循环；精确数值表可逐行进入；同步入口可到达并打开；执行环境菜单向上展开，方向键、Home、End 有效，Esc 后焦点回到状态块。窗口切走再切回后焦点保留、不显示焦点环。UI Automation 树中的文字、标题、列表和控件都有名称，选中、展开与焦点状态正确。
- **滚动**：按 #260 的测量规程，7D 与 90D × 精确数值表收起与展开各测两轮，窗口 p95 最高 5.28 ms，单帧最大 6.20 ms，[记录](../.trellis/research/gpui-overview-scroll-260-baseline.md)。
- **发现并修正**：Acrylic 下概览面板在背景明暗相反时不可读，改为实色；纯文字、标题和排行列表在系统无障碍树中没有名称。
- **已知限制**：窗口首次激活时，UI Automation 客户端读不到键盘焦点，切走再切回后正常；焦点本身和焦点环不受影响。原因推断在上游无障碍适配库，本次没有改动它。
- **未验证**：100% 与 200% 缩放、系统高对比度、系统层面关闭透明效果（都需要更改系统设置）；live region 属性与系统读屏器的实际播报；macOS 与 Linux。

2026-12-23，大字号下的指标读数（[工单 #421](https://github.com/bahayonghang/ccr/issues/421) · [父规格 #408](https://github.com/bahayonghang/ccr/issues/408)）。无头测试覆盖窗口宽 960、1040、1280、1865、2048，界面字号 12–20，中英文的全部状态词和长数字：读数不超出格子，四格字号相同。无头环境没有真实字体，拉丁字符宽度取自 Segoe UI Semibold，中文按每字 1em 计算。**未验证**：大字号的原生窗口截图；界面字体改为其他字体时的实际宽度。

2026-12-23，运行概览三档布局（[工单 #416](https://github.com/bahayonghang/ccr/issues/416) · [父规格 #408](https://github.com/bahayonghang/ccr/issues/408)）。无头测试在 960×640、1280×800、2048×1080、2560×1440 四种窗口读取真实窗口的面板边界，确认：三档排列与列宽；0、1、6、9 个来源且字号 14/20px 时，图表与平台对比下边误差不超过 1px；2048×1080 扣除标题栏后不滚动，项目页签带归属说明时也一样；跨档拖动后滚动、焦点和展开状态不变。无头环境没有真实字体，每字固定 0.6em；396px 面板的列宽按 Segoe UI 的实际字宽核对。三种窗口尺寸的原生截图见本节首条，真实字体下换行正常。

2026-12-23，执行环境移到侧栏底部，删除状态栏（[工单 #418](https://github.com/bahayonghang/ccr/issues/418) · [父规格 #408](https://github.com/bahayonghang/ccr/issues/408)）。无头测试覆盖：用量数据提示的出现条件、与页头文案一致、重读时机，以及提示不变时侧栏不重绘；切到 SSH 再返回；F6 / Shift+F6 从六个起点的双向循环；960×640 与 1280×800、界面字号 14 与 20 下状态块、设置和目的地互不遮挡，菜单不超出窗口；六个材质样本上的文字与圆点对比度。1280×800 默认字号下显示提示时，全部目的地仍无需滚动。原生截图见本节首条。**未验证**：系统读屏器对连接状态变化的实际播报。

2026-12-23，切换范围不清空页面，焦点环与胶囊命名（[工单 #419](https://github.com/bahayonghang/ccr/issues/419) · [父规格 #408](https://github.com/bahayonghang/ccr/issues/408)）。无头测试覆盖：更新中、失败和成功后的内容、范围胶囊与四处滚动位置；连续切换与迟到响应；本机与 SSH 双向切换；精确数值行的焦点去向；真实外壳中首次打开、Tab、方向键、F6、鼠标点击和窗口重新激活时已绘制的焦点环。原生截图见本节首条。**未验证**：系统读屏器对 live region 的实际播报。

2026-12-23，逐日请求图与平台色（[工单 #412](https://github.com/bahayonghang/ccr/issues/412) · [父规格 #408](https://github.com/bahayonghang/ccr/issues/408)）。无头测试从真实窗口的已绘制色块确认：7D/30D/90D 下柱宽不超过 48px，柱子、刻度与日期互不重叠；同日相差近千倍的两个来源都可见，且柱子不超过刻度上限；改变图表和平台行尺寸后，柱子、刻度、悬停和趋势一致。色差与对比度由 `src/theme/platform_palette_tests.rs` 检查。原生截图见本节首条。

2026-12-23，运行概览面板改用设置页卡片，侧栏去掉面层（[工单 #409](https://github.com/bahayonghang/ccr/issues/409) · [父规格 #408](https://github.com/bahayonghang/ccr/issues/408)）。无头测试从真实窗口的已绘制色块确认：侧栏在 Mica 与 Mica Alt 下没有任何底色，在 Acrylic 与 Vibrancy 下恰好一层 `sheet`，在高对比度与 OLED 下只有 `window-bg`；内容区只有一层 `sheet`；概览面板是唯一新增的半透明层，绘图区、表格和列表不透明；六个材质样本上的对比度达标。同日在 Windows 11、125% 缩放下采集了 Mica Alt 与 Acrylic × 深浅主题的原生截图（合成数据，仅存本机），发现 Acrylic 侧栏在背景明暗相反时不可读，随后把 Acrylic 侧栏退回面层。退回面层后的 Acrylic 截图和彩色壁纸下的观感见本节首条。**未验证**：macOS Vibrancy 实机。

2026-12-08，设置页双栏重构、Fluent 导航统一与跨平台原生材质体系（[父规格 #350](https://github.com/bahayonghang/ccr/issues/350) · `#351–#357`）已完成全量工程门禁（`just gpui-ci`、`just desktop-test-ui`、`tests/style_guard.rs` 新增设置/侧栏 `400/600` 字重与主题外色值字面量守卫、`tests/icon_assets.rs` 与 `6×6` 对比度单测全绿）及 Windows 11 Build 26300（120 DPI、release SHA-256 `639e77f3…`）原生验证：
- **已实测通过**：轨 A 非激活 `1280×800` / `960×640` × 浅/深/OLED 截图及全部 4 个设置分页 UIA 无障碍树快照（外观 56 / 工作台偏好 34 / 执行环境 34 / 诊断 36 节点）；沙箱 `PrintWindow(PW_RENDERFULLCONTENT=2)` 覆盖浅/深 × Mica / Mica Alt / Acrylic / Solid（即时与 ClearType）+ OLED 覆写 + Terracotta 强调色 + 诊断页读数 + 实时搜索跳转高亮；`DwmGetWindowAttribute`（attr 20/38/33）核验全部明暗、背板与实时进程内 `Acrylic → Mica → Acrylic → Solid ClearType` 切换（首轮由独立视觉子代理捕获 `gpui-pre-windows` 离开 Acrylic 未关闭 `ACCENT_ENABLE_ACRYLICBLURBEHIND` 导致的黑底回归，已在 `src/material.rs` 无 fork 修正并复拍 14/14 PASS，离开 Acrylic 后 `attr33` 恢复 `0 = DWMWCP_DEFAULT`）；ETW `Microsoft-Windows-DXGI` Event 42 实测 60s 空闲仅呈现 `1` 帧（对照主动切页 `6` 帧），满足 `<= 1` 帧预算。[原生验收记录](../.trellis/research/gpui-settings-350/native.md)
- **未实测项（不记通过）**：用户交互 `Default` 桌面真前台 `BitBlt` 实时壁纸合成截屏（本机终端运行在隔离沙箱桌面，未跨桌面抓屏）、设置卡片窄窗控件自动折行的原生截图（`< 120px` 折行规则由无头测试 `controls.rs` 覆盖；`960×640` 最小窗因内容区宽 `671px > 618px` 未触发折行）、macOS 实机 Vibrancy / 无障碍回退 / `NSColor.controlAccentColor` 按明暗极性解析、真实 Windows 10 发行版 release、Linux 实机、系统高对比度/透明效果/浅色模式/减弱动态实时切换，以及 `100% / 150% / 200%` DPI 矩阵（本轮仅实测 `120 DPI`）。评审返修终版 release SHA-256 为 `87ba7a89…`（仅含非视觉生命周期/守卫/边界修正，全量 `just gpui-ci` 620 项 Rust + 17 项 Python 测试全绿）。

2026-12-07，#324 复核修正（[父规格 #324](https://github.com/bahayonghang/ccr/issues/324)）。一、模态 `scrim` 在 Mica 链上改为不透明：轨 B 原生（release、合成 fixture、120 DPI、系统深色）在浅 / 深 Mica 上打开退出确认对话框，侧栏带由对话框前的 7–12 种壁纸色调变为单一 #AAAAAA / #161616（与预期偏差 0），卡片左侧内容区同色；卡片下方保留阴影（浅色最暗 #959595、83 行回到 scrim；深色最暗 #131313、44 行，只差 3 级）；约 160 ms 粒度的连续截帧中，第一张可见帧已等于稳定帧。二、系统设置变化（`UISettings` 两个事件）现在也重新查询并解析材质，与 DWM 明暗写入共用一个系统设置源；只有 headless 测试覆盖，真实系统开关未验证。[复核原生记录](../.trellis/research/gpui-mica-324/review-fix/native.md)

2026-12-07，高对比度只强制实色，没有高对比度配色（[父规格 #324](https://github.com/bahayonghang/ccr/issues/324) 用户故事 16“高对比可读的配色”的复核结论，后续项）。R1 第 3 行在系统高对比度开启或读不到时把窗口解析为不透明并在外观页说明原因；除此之外应用照常使用自己的浅 / 深 token，不读取也不使用系统高对比度主题色（`GetSysColor` / `UISettings.UIElementColor`），文字、边界与焦点环不会换成用户选择的高对比度配色。高对比度开启时的原生渲染未验证（需要更改系统设置）。需要另开工单设计高对比度配色。

2026-12-07，Mica 路线原生验收收口（[工单 #331](https://github.com/bahayonghang/ccr/issues/331) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324)）。Windows 11 build 26300、120 DPI、系统深色、透明效果开启的 release 构建上已实测：1280×800 / 960×640 × 浅 / 深 × Mica / 实色，运行概览、Agent 会话、配置方案卡片、全局设置与透明效果分区共 40 张轨 B 截图，`DWMWA_SYSTEMBACKDROP_TYPE` 回读 2、明暗回读与应用一致、无近黑区域；Mica 与实色以侧栏区域区分（Mica 11–26 种色调，实色恰为 `window-bg`），同一壁纸前后侧栏像素差异 0；轨 A UI Automation 快照与升级前基线比较，非预期差异 0；空闲帧：release、5 s 预热、60 s 无输入只呈现 1 帧（分钟翻转）。原先时钟每 30 s 无条件重绘、空闲呈现 2 帧，已改为分钟文本变化才重绘；键盘焦点遍历、一个悬停、一个禁用、一个错误状态与 Mica 截图上的次要文字（≥ 6.0:1）和输入框边线（≥ 3.1:1）。计数用系统 ETW（DXGI Present_Start），没有使用 PresentMon。`slop_check.mjs` 对 Rust 目录退出码 2，机械门禁未运行，已人工走查 anti-slop §3 / §6。标题栏由 DWM 绘制，实色时并非单色，采样线不能区分两种材质。新鲜上下文复核（独立子代理）判定 fix：外观页主题、语言与透明效果选项的选中与悬停填充在 #327 把 `sidebar` 设为透明后变成全透明，选中项与未选中同底，已改为 tonal 三态与主色墨水并复拍。早于本波次、未修，留作后续：焦点进入视口外控件时滚动容器不跟随（概览下部分段按钮、设置透明效果分区）；960×640 运行概览“其他来源”列文字在卡片右缘被裁切；禁用按钮只靠墨色区分；Agent 会话提供方 chip 在演示 fixture 中全部“未安装”而列表有 36 条归档会话（chip 照实陈述提供方主目录扫描结果，fixture 没有提供方安装标记）；侧栏、设置分页与标题中的中文 500 字重明显重于同行拉丁文字（原因推断为微软雅黑 UI 没有 500 字面，未证实）；配置方案工具栏唯一主操作“新建方案”是 `small` + `compact`，比卡片上的“应用”还小。记为未验证：系统透明效果关闭、高对比度开启、系统浅色、运行中切换系统明暗后的首帧、系统减少动态（均需更改系统设置，未获授权）；Windows 10 / 21H2 release（只有 debug 构建号覆盖）；100% / 150% / 200% DPI；Snap Layouts 弹出层；任务页 `Lock` / `CircleQuestionMark` 图标的原生复看；系统读屏器播报与输入法组合输入；macOS / Linux 原生渲染。[原生验收记录](../.trellis/research/gpui-mica-324/ticket-331/native.md)

2026-12-07，串行原生验收发现的缺陷修正（[工单 #329](https://github.com/bahayonghang/ccr/issues/329) · [工单 #330](https://github.com/bahayonghang/ccr/issues/330)）。窗口透明效果“开启”项（`Layers`）、设置“执行环境”tab（`Server`）与任务页的 `Lock`、`CircleQuestionMark` 不在 Kit 默认图标包内，原生窗口画成空白；改为由 `AppAssets` 额外嵌入。字体弹层原先以容器顶边为锚点，盖住触发控件（顶边只低 4px），改为从触发控件底边下方展开。字体菜单的当前项原先只有视觉标记：`aria_selected` 在 `MenuItem` 上不生成 UIA SelectionItem，因为 `accesskit_windows 0.35.3` 只给 RadioButton / MenuItemRadio / ListBoxOption / ListItem / MenuListOption / Tab / TreeItem / GridCell 提供该模式（`vendor/accesskit_windows/src/node.rs` 的 `is_selection_item_pattern_supported`）；改为 `aria_toggled`，`MenuItem` 由此获得 Toggle 模式，控件类型仍是菜单项。改用 `MenuItemRadio` 也能得到 SelectionItem，但 UIA 控件类型会变成 RadioButton，所以不采用。原生复检记录在 [#329 原生记录](../.trellis/research/gpui-mica-324/ticket-329/native.md) 与 [#330 原生记录](../.trellis/research/gpui-mica-324/ticket-330/native.md) 的“复检”一节。

2026-12-07，Mica 上的扁平弹层与样式守卫（[工单 #330](https://github.com/bahayonghang/ccr/issues/330) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324)）。Kit 0.12 源码核查结论（引用格式同[升级研究记录](../.trellis/research/gpui-mica-324/upgrade-probe.md) §3.6）：
- Tooltip 写死 `.shadow_md()`（`gpui-component@0.12.0/src/tooltip.rs:116-131`），但实例样式在其后 refine，扁平辅助用 `.shadow_none()` 清除；组件 `.tooltip("…")` 字符串捷径在组件内部构造 Tooltip（`button/button.rs:932-950`、`tooltip.rs:284-301`），并走 150ms 整面淡入（`tooltip.rs:245-254`），应用层改不到，所以不用。
- `popover_style` 写死 `popover_shadow`：前景色描边环加两层墨色阴影（`styled.rs:36-75`、`:186-194`），Select、Combobox、PopupMenu / `.dropdown_menu(`、Popover、DatePicker 与编辑器弹层共用，应用层无法清除，所以全部不用，菜单与下拉改为自绘（`src/shell/flyout.rs`）。
- 应用内通知写死 `toast_shadow`，出入场做整面透明度动画、阴影随透明度三次方缩放（`notification.rs:434`、`:495-540`）。本应用不使用，以样式守卫禁止 `push_notification(`。
- 对话框阴影 `dialog_shadow`（`dialog/dialog.rs:383-399`、`:961`）按合同保留；默认 `SlideDown` 入场固定 250ms（`dialog/dialog.rs:25`、`:605-615`），不受主题动效时长控制，应用改为 `DialogEntrance::None`。
- Kit 输入框右键菜单是操作系统原生菜单（`input/editor.rs:121-125`），不在应用弹层范围内。
- 自绘字体选择的键入筛选只接收按键字符，不支持输入法组合输入（中文字体名需按英文族名筛选）；原 Kit `Select` 搜索框支持输入法。
- 原生（串行验收后补记）：浅 / 深 Mica 上 tooltip、自绘菜单与字体弹层外 6 px 前后逐像素相同（无光晕、无软阴影），退出对话框第一张可见帧已完整不透明；菜单关闭时设置页 UI Automation 快照与 #327 比较的非预期差异为 0。字体弹层盖住触发控件的缺陷已修正并复检。未验证：系统读屏器对菜单项 Toggle 状态的播报、窗口底部空间不足时弹层的贴边表现。[源码核查与迁移清单](../.trellis/research/gpui-mica-324/ticket-330/audit.md) · [#330 原生记录](../.trellis/research/gpui-mica-324/ticket-330/native.md)

2026-12-07，材质路线改为 design-atlas 系统背景（Fluent / Mica）（[工单 #327](https://github.com/bahayonghang/ccr/issues/327) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324)）。（本段的状态栏分隔线规则已被 #408 取代：#418 删除了整条状态栏。）状态栏两条 1px 竖向分隔线（#325 发现升级后显现）按新合同保留为装饰 `sheet-edge` 细线：它们分隔环境、路由快捷键与时钟三组信息，属装饰 hairline，不适用 3:1。应用内“窗口透明效果”三态偏好、窗口激活与系统设置变化时重新查询、DWM 明暗四时机同步、扁平 tooltip / 弹层与样式守卫由 #328–#330 完成，原生结果见各自段落与 #331 收口段。Windows 11 build 26300 / 120 DPI release 原生冒烟已实测：Mica 时 `DWMWA_SYSTEMBACKDROP_TYPE` 回读 2，透明侧栏同一行呈多种壁纸色调；`GPUI_DISABLE_DIRECT_COMPOSITION=1` 时根节点为单一实色 `window-bg`（浅 #F3F3F3 / 深 #202020），无黑色未合成区域。实测发现：系统为深色时 DWM 明暗跟随系统，应用浅色下 Mica 呈深色、侧栏浅色墨水可读性不足；#328 已修正，原生回读见下一段。记为未验证：系统浅色下的浅色 Mica、系统透明效果关闭、高对比度开启、Windows 10 / 21H2 release、100% / 150% / 200% DPI、系统实时切换明暗后首帧、macOS / Linux 原生渲染。[原生冒烟与截图](../.trellis/research/gpui-mica-324/ticket-327/native.md)

2026-12-07，窗口明暗与应用主题同步（[工单 #328](https://github.com/bahayonghang/ccr/issues/328) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324)）。headless 测试已覆盖四个时机：首帧前、设置切换、系统外观回调（回调内与随后前台轮次各一次）、窗口激活与系统设置变化，每次都写入应用的实际明暗。串行原生验收（系统深色）已实测：应用浅色时 `DWMWA_USE_IMMERSIVE_DARK_MODE` 回读 0、深色时 1，Mica 侧栏与标题栏明暗随应用；设置页即时切换随之翻转；外部写入后窗口重新激活 17 ms 内恢复应用值；首帧前 5 ms 采样的第一个样本已是应用值。系统为浅色的宿主条件，以及跟随系统时系统切换后材质、标题栏与 token 是否一致，需要更改系统明暗，未获授权，未验证。[#328 原生记录](../.trellis/research/gpui-mica-324/ticket-328/native.md)记为未验证：系统实时切换明暗后，首帧由哪一次写入恢复应用值。按源码推断是外观观察者里那次写入（它在 GPUI 同步写回系统值之后的前台任务里运行），随后前台轮次的写入只是兜底；但它与 `ColorValuesChanged` 写入、窗口激活写入的实际到达顺序没有观测，恢复之前是否有一帧以系统明暗绘制也没有观测。[源码复核与 headless 证据](../.trellis/research/gpui-mica-324/ticket-328/notes.md)

2026-12-07，外观页加入“窗口透明效果”三态偏好与运行时切换（[工单 #329](https://github.com/bahayonghang/ccr/issues/329)）。无头外壳测试用固定系统条件覆盖：同一窗口内三态切换同时交换根填充与 token 链、字号不被重置；窗口重新激活后按新的系统透明效果与高对比度重新解析并更新原因说明；主题切换不重置偏好；保存失败沿用会话内生效提示。重新查询的时机见 Elevation & Depth：启动、窗口激活、GPUI 转发的系统明暗变化（`observe_window_appearance`），以及 #324 复核后补上的系统设置变化。GPUI 自身不向应用转发高对比度或透明效果开关的 `WM_SETTINGCHANGE`；应用改为订阅 `UISettings` 的 `AdvancedEffectsEnabledChanged`（透明效果开关）与 `ColorValuesChanged`（系统配色，高对比度切换时按文档推断会触发），与 DWM 明暗写入共用一个前台合并的系统设置源。headless 测试覆盖“系统设置变化通知 → 重新查询固定系统条件 → 重新解析材质”；真实系统开关触发这些事件、以及高对比度快捷键是否触发 `ColorValuesChanged`，需要更改系统设置，未验证；激活时的重新查询仍是兜底。串行原生验收已实测：同一进程内 Mica → 不透明 → Mica 往返（浅 / 深，`DWMWA_SYSTEMBACKDROP_TYPE` 一直回读 2，以侧栏像素区分）、以已保存的“关闭”启动时 attr 38 始终为 0、`GPUI_DISABLE_DIRECT_COMPOSITION` 与构建号低于 22621（debug 覆盖）时的原因文字，以及三态选项的 UIA 与键盘操作。记为未验证：真实系统里切换透明效果或高对比度后回到窗口的更新（需要更改系统设置，未获授权）。[#329 原生记录](../.trellis/research/gpui-mica-324/ticket-329/native.md)

2026-12-07，GPUI 栈升级到 `gpui-kit 0.12.0` / `gpui-pre 0.3.15`（Windows 无障碍补丁迁到 `accesskit_windows 0.35.3`，桌面独立工具链 Rust 1.100.1），除状态栏两条既有 1px 竖向分隔线（`src/shell/status.rs` 的 `border_l_1`）由于 gpui-pre 0.3.15 改为实色边带绘制而变得可见外，其余像素差均不超过 4 级（抗锯齿 / 抖动）；分隔线保留与否尚待确认，本次未修改（已被 #408 取代：#418 删除了整条状态栏和 `src/shell/status.rs`）。升级前后 1280×800 浅 / 深的运行概览、全局设置与列表 / 详情页轨 A 截图和 UI Automation 快照对照、Alt+F4 关闭及 Mica 机制源码复核见 [升级研究记录](../.trellis/research/gpui-mica-324/upgrade-probe.md)。[父规格 #324](https://github.com/bahayonghang/ccr/issues/324) · [工单 #325](https://github.com/bahayonghang/ccr/issues/325)

2026-12-01，运行概览滚动流畅度与 Gemini 式 tonal 选中态及侧栏无 hairline 分组改造（[父规格 #260](https://github.com/bahayonghang/ccr/issues/260) · `#261–#266` 与最终收口 [工单 #267](https://github.com/bahayonghang/ccr/issues/267)）在首轮 `#267` `GATE_FAILED` 归因基础上补齐四项局部画布/虚拟化改造（平台 sparkline 单 `Canvas`、逐日堆叠柱图单 `Canvas` + 容器级 O(1) 动态 tooltip + `≤7` 分桶刻度、精确值表 `uniform_list` 虚拟化与整行高度对齐视口 + 跨视口 `Tab`/`Shift+Tab` 焦点遍历、53 周热力图全格单 `Canvas` + O(1) 悬停 tooltip 与容器摘要句、分布柱图单 `Canvas` + 动态 tooltip），在 Windows 11 Build 26300 原生 Release 构建（SHA-256 `efb8d72d...`，120 DPI，`Segoe UI` 14px）完成全矩阵复测与视觉复核：
- **性能门禁（VERIFIED，8/8 全部 PASS）**：同机同合成密集概览夹具、`1280×800` 40 ticks/s 持续滚轮（终版二进制 8 场景共 1,756 样本 / 46 采样窗，侧栏像素差全程 `0.0000`），全部 8 组场景均满足 `p95 ≤ 8.0 ms && max ≤ 16.7 ms` 门禁：7D 收起 p50 `5.74–6.04 ms` / p95 `6.46–7.95 ms` / max `9.17–9.86 ms`；7D 展开精确值表 p50 `6.69 ms` / p95 `7.51 ms` / max `8.93 ms`；90D 收起 p50 `6.21–6.48 ms` / p95 `7.18–7.50 ms` / max `8.14–10.09 ms`（较基线下降 `-54%..56%`）；90D 展开精确值表 p50 `6.71 ms` / p95 `7.37 ms` / max `11.25 ms`（较基线下降 `-71%`）；冷机空载同构复测（`bf6d8132...`）进一步稳定在 p50 `5.49–6.27 ms` / p95 `5.92–6.97 ms` / max `6.57–8.54 ms`。详见 [基线与全阶段实测报告](../.trellis/research/gpui-overview-scroll-260-baseline.md)。
- **视觉验收（VERIFIED，通过）**：覆盖 `1280×800` 与 `960×640` × 浅/深主题 × 中/英文共 32 张原生截图（含首轮 22 张前后对照与本轮画布化/90D/虚拟化精确值表 10 张复核截图，归档于 `../.trellis/research/gpui-overview-scroll-260/`）。确认分段胶囊、平台文字 tab、侧栏行与设置左侧 tab 的 tonal 选中态均无投影、无不透明边框，浅色 `10%/12%/14%`（`#E9F0F7/#E4EDF6/#E0EAF4`）在 `surface`/`sheet`/`tab-well` 全部合成样本上严格单调递增且满足全部对比度门槛；独立键盘焦点环清晰可辨；侧栏分组标题已去 hairline 且与图标列左对齐；画布化后的 sparkline、7D/90D 逐日堆叠柱图、53 周热力图、分布柱图与虚拟化精确值表在深浅主题与宽窄视口均无几何偏移或裁切。
- **本轮未实测矩阵（`NOT_PROVEN`，不记通过）**：100% / 150% / 200% DPI 与跨显示器 DPI 切换（本轮仅实测 Windows 120 DPI）、macOS / Linux 原生渲染、DirectX GPU 侧 PresentMon / PIX 帧耗时与 `material` GPU 合成开销、系统读屏器实机播报、系统高对比 / 减少动态偏好切换及中文 IME 原生输入。

（历史记录：以下两段描述 2026-12-07 之前的应用自绘材质，已被系统背景 Fluent / Mica 路线取代，不再是当前合同；证据只对应当时的构建。）2026-11-30，蓝色轻盈毛玻璃改版（天青至长春花蓝紫光场、冷调蓝灰中性阶、`sky` 主操作蓝与青蓝 `info` 语调）已在 Windows 11 release 原生窗口完成 1280×800（1600×1000 物理 px）与 960×640（1200×800 物理 px）× 浅 / 深全矩阵复核，覆盖运行概览、53 周活动热力图、Agent 会话（含实时 `正在索引…` info 标签与主蓝按钮对照）、全局设置（含实时主题切换与焦点环）及 Claude / Codex / Grok / Antigravity 平台卡片。首轮（`9302aa34`）发现深色侧栏三态相对 `chrome` 存在明度倒挂，已在唯一 token 层（`d7c79f35`：深色 `chrome #10192B@58%`、`overlay #202C42`、`nav_colors` 复用 `tab_selected` 并补齐单调抬升单测）修复并重拍确认；随后独立新鲜上下文复核（`rev-blue-design` / `rev-blue-spec` / `rev-blue-std`）指出浅色 Antigravity sparkline 峰/非峰柱相近及合同细节漂移，已在 `1f42f70a` 将浅色 `sparkline_neutral` 细调为 `#8792A1`（对白 3.16:1，对 Antigravity `#617081` 1.61:1）、同步合同并重拍浅色概览确认（3 条既有布局/排版发现按 #253 范围边界记录于验收报告）。`design-atlas` 网页静态扫描器 `slop_check.mjs` 对纯 Rust 目录返回 exit 2（机械门禁未运行，不记作通过），已完成 `anti-slop.md` 第 3 节与第 6 节人工走查。**本轮未实测矩阵（不记通过）**：100% / 150% / 200% DPI 与跨显示器 DPI 切换矩阵（本轮仅实测 Windows 120 DPI）、macOS / Linux 原生渲染、系统读屏器实机播报、系统高对比 / 减少动态偏好切换、中文 IME 原生输入复测与连续拖窗帧耗时。[父规格 #253](https://github.com/bahayonghang/ccr/issues/253) · [原生验收工单 #256](https://github.com/bahayonghang/ccr/issues/256) · [Windows 原生截图、像素实测与 Anti-Slop 走查记录](../.trellis/research/gpui-blue-glass-253/native.md)

2026-11-19，应用内毛玻璃的两项修正已分别验收，并在同一构建的 Windows 原生运行概览复核了组合效果。窗口使用中文 30 天演示数据，1280×800 逻辑像素，120 DPI。亮暗两组分别隔离了光斑和阴影，也在实际窗口验证了键盘切区、菜单关闭后的焦点返回。[父规格 #217](https://github.com/bahayonghang/ccr/issues/217) · [背景光斑 #218](https://github.com/bahayonghang/ccr/issues/218) · [侧栏与纸面 #219](https://github.com/bahayonghang/ccr/issues/219) · [前后图、像素剖面与逐项记录](../.trellis/research/archive/2026-11/gpui-airy-glass-217/native.md)

03 已将语义 token 实现在 `src/theme.rs` 并通过 Kit Theme 同步 Base/Component；`src/shell/` 呈现已接入的 Local 配置、命令收藏/历史与会话内主题/语言设置。列表采用稳定领域 ID 的虚拟化，详情提供返回，F6/Tab 与编辑键分别处理。无持续装饰动画；按钮即时 pressed 色反馈，常用行操作不做缩放。

01/02 已有 Windows 实际原生输入、读取筛选、错误恢复与正常退出证据；03 新外壳的原生核心验证另记任务 evidence。2026-10-18 用户明确不做窗口尺寸、缩放或 DPI 矩阵，该部分 user-deferred，不能记通过。保留设计最小窗口与自适应实现，并不以未运行矩阵阻止已批准后续工程。

待分别验证：03 原生 light/dark、中英文、中文 IME、字体 fallback、焦点恢复、屏幕阅读器 role/name/state，以及 macOS/Linux 实际原生运行。按钮同节点 disabled/busy 标记已实现；现有 Kit snapshot/debug 接口不能完整观测这些 flags，不能以 None 或 headless 标签证明系统读屏已通过。03 的普通输入保留编辑能力；04 的 Inspect/导出临时区使用 readonly，并有实际控件输入抑制测试。确认决策按钮使用 Kit 原有 focus trap；这些 headless 结果不替代系统读屏验证。未检测到系统 reduced-motion API，应用不启用装饰性运动，键盘即时响应。

当前不存在需要“换成真实内容”的业务占位数据；实施 fixture 只用于测试，生产数据应通过 ccr-app/领域 API 注入，不能在 view 中硬编码用户数、余额或认证成功。

04 配置集与配置目录复用连续列表/详情工作面，编辑区在内容区展开，字段超长时独立滚动。破坏性操作显示对象、后果和确认/取消；源码、导出和转换使用明文提示与临时文本区，离开页面清除缓冲。Grok 的部分完成状态和 CAS 冲突持续显示在页内，不使用成功 toast 掩盖未完成阶段。草稿关闭后清除仅适用于该草稿的冲突恢复文案；已提交警告或部分完成结果保留，不随普通只读状态刷新丢失。04 的真实原生核心流程由父会话另行采集，本条实施说明不等于原生验收或性能通过。

## 2026-10-27 视觉增量能力与证据边界

（历史记录，2026-10-27。）当时唯一 theme.rs 映射 light/dark 的 field、sheet/base/reading/overlay、主次辅助文字、action、output 与状态角色；当前角色以 Colors 与 Elevation & Depth 为准（`window-bg`、`sheet`、`sheet-solid`、`flyout`、`tip` 等，没有 field）。材质能力研究见 `.trellis/tasks/archive/2026-11/10-17-gpui-03-shell/research/airy-glass-capabilities.md`；2026-11-07 起由 `.trellis/tasks/11-07-gpui-airy-glass-material/design.md` 的“已知静态场景”论证取代实色降级，`theme::Material` 是材质唯一来源，合成对比度单测覆盖 light/dark 全部承载文字的半透明面（2026-12-07 起由系统背景 Fluent / Mica 路线取代：材质解析在 `src/material.rs`，中性层与两条 token 链在 `src/theme.rs`，见 Elevation & Depth）。单测与 headless 绘制断言不等于原生像素验收。历史原生证据仍对应原构建，新增配色、焦点、弹层和核心业务需新构建实测；S1/S2、UIA/IME、macOS/Linux 与用户延期矩阵继续分别记录。

### 本轮三页复核补充合同

MCP 与会话的列表阅读面按内容收紧，超出列高时在面板内滚动（可滚动时截断滚轮向整页冒泡）；列保持 3:2，无 padding 或 border。未选详情与空废纸篓按内容收紧，背景在下方透出；会话详情采用上方固定决策区 + 下方虚拟化转录列表填满剩余高度并独占滚动（不向整页冒泡），宽窗非空废纸篓填满并独立滚动，窄窗废纸篓随整页滚动。MCP 与会话页头、工具栏的 ghost 禁用态透明且 muted。MCP 详情的复制、编辑、删除统一不用图标。会话工具栏搜索匹配标题、会话 ID 或路径；分段组标注“记录完整度”“来源状态”，首项为“全部记录”“全部来源”；本页会话数与筛选胶囊共享一行。身份点对齐标题行。更早会话为带 ChevronRight 的 ghost 按钮。转录用留白区分轮次，以低强调底色标记用户提问、开放式正文呈现助手答复，系统与工具次要但保留图标和文字，未知角色保留原文（见会话 pane 的视觉与键盘合同，#397 原生视觉待验）；列表与详情的读数见「Agent 会话消息计数」；工具输出默认收起且不预览，展开后与闭合代码围栏一样用等宽字体（#398 原生视觉与性能待验）；非工具消息 `> 24` 行或 `> 4 KiB` 时默认折叠为预计算的前 `≤ 12` 行且 `≤ 1 KiB` 预览，下方提供带行数/大小的「展开全文 / 收起」键盘可达切换按钮（与「归档中已截断」共存并注明仅展开归档保留部分），切换时仅重测该条并保持视口锚点。

## #161 实施与证据边界（2026-11-10）

上述为批准的生产设计合同；当前工作区已进入实现，完成情况逐项记录在 `.trellis/research/gpui-claude-redesign-161-implementation.md`。不能把本合同更新、cargo check 或旧构建截图记为重设计已验收。四个指定 release 原生场景须逐项实测。MSVC 链接器已恢复，测试与 release 构建可运行；原生截图只对应各自记录的构建。
