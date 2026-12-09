# #350 / #357 设置页双栏重构、Fluent 导航与跨平台原生材质：Windows 11 原生验收记录

[父规格 #350](https://github.com/bahayonghang/ccr/issues/350) · [收口工单 #357](https://github.com/bahayonghang/ccr/issues/357) · 日期 2026-12-08

## 1. 测试环境与被测构建

- **主机**：Windows 11 (`10.0` build `26300`)，主显示器 `120 DPI`（`125%` 缩放）。
- **宿主系统条件（全程只读查询，未改动任何系统设置）**：系统深色（`systemDark = true`）、透明效果开启（`AdvancedEffectsEnabled = true`）、高对比度关闭（`SPI_GETHIGHCONTRAST = false`）、客户端区域动画关闭（`SPI_GETCLIENTAREAANIMATION = false`）、系统强调色 `#E2241A`。
- **被测 release 二进制**：
  - 评审返修终版（`just gpui-ci` 全绿，含生命周期/守卫/边界修复）：`ccr-gpui.exe` SHA-256 `87ba7a895b73af24ad1caab298baa4f442dc433ecc6760dc0ad301fd4b703b0e`；
  - 截图验收终版（含 `3a708c1f` Acrylic → Mica 残留合成属性修复，14/14 视觉复核 PASS）：`ccr-gpui.exe` SHA-256 `639e77f3782506dd3e2906ef0cdbe51b15163f86cc10761d9987586e540d6613`；
  - 首轮采集（用于全矩阵及发现缺陷对照）：`ccr-gpui.exe` SHA-256 `3d5b5709a55749f7b3f4299d381ca4306c782df729d49c72158a6dfe720a3037`。
- **数据隔离**：全部采集使用系统临时目录中的独立合成 fixture（`--fixture-profiles` / `--fixture-registry` 与独立 `desktop-gpui/preferences.json`，`confirm_quit = false`），不读取或修改真实用户配置；全部采集脚本存放于仓库外临时目录，每次运行以 `WM_CLOSE` 正常退出（退出码 `0`）。
- **桌面隔离说明（重要诚实边界）**：本会话终端运行于隔离沙箱桌面（非用户交互 `Default` 桌面），遵守安全边界铁律未跨桌面越权；因此跨桌面 `BitBlt` / `GetForegroundWindow()` 返回 `ERROR_ACCESS_DENIED (5)` / `0`。本报告中全部 Windows 11 原生截图均通过 `PER_MONITOR_AWARE_V2` 宿主调用 `PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT = 2)` 捕获，配合真实 `DwmGetWindowAttribute`（attr 20 / 38 / 33）、`UIAutomationClient`（`FromHandle`）与系统 ETW `Microsoft-Windows-DXGI` 完成验收；用户交互 `Default` 桌面上的真前台无遮挡桌面合成器 `BitBlt` 采样如实列入第 6 节「未实测项」。

## 2. 轨 A：非激活布局、窄窗折叠与 4 分页 UI Automation 快照

全部 6 组场景均在不激活窗口、不抢占焦点的条件下经由 `UIAutomationClient`（`TogglePattern` / `SelectionItemPattern`）导航至设置页并以 `PrintWindow(PW_RENDERFULLCONTENT=2)` 采集：

| 场景 | 逻辑尺寸 | 物理客户区 | 主题 / 材质 | `attr20` 明暗 | `attr38` 背板 | `attr33` 圆角 | 退出码 | 证据 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 宽窗浅色 Mica | `1280×800` | `1600×1000` | Light / Mica | `0` | `2` (`DWMSBT_MAINWINDOW`) | `0` | `0` | [截图](trackA-1280-light.webp) |
| 宽窗深色 Mica | `1280×800` | `1600×1000` | Dark / Mica | `1` | `2` (`DWMSBT_MAINWINDOW`) | `0` | `0` | [截图](trackA-1280-dark.webp) |
| 宽窗 OLED 纯黑 | `1280×800` | `1600×1000` | Black / Mica(覆写) | `1` | `0`（不透明实色） | `0` | `0` | [截图](trackA-1280-oled.webp) |
| 窄窗浅色折叠 | `960×640` | `1200×800` | Light / Mica | `0` | `2` (`DWMSBT_MAINWINDOW`) | `0` | `0` | [截图](trackA-960-light.webp) |
| 窄窗深色折叠 | `960×640` | `1200×800` | Dark / Mica | `1` | `2` (`DWMSBT_MAINWINDOW`) | `0` | `0` | [截图](trackA-960-dark.webp) |
| 窄窗 OLED 折叠 | `960×640` | `1200×800` | Black / Mica(覆写) | `1` | `0`（不透明实色） | `0` | `0` | [截图](trackA-960-oled.webp) |

### 4 个设置分页 UI Automation 无障碍树快照（`1280×800` 深色）

| 分页 | UIA 标签名 | 切换方式 | 节点总数 | 关键语义核验 | 证据 |
| --- | --- | --- | --- | --- | --- |
| 外观 | `Appearance` | `SelectionItemPattern.Select` | `56` | `Edit("Search settings")`、`Tab("Settings pages")`（宽度 290px 物理 = 232px 逻辑）、`ComboBox("Color mode")`、`Button/ComboBox("Window backdrop")`、`Group("Accent color presets")`（6 个色板 Toggle 按钮） | [UIA](trackA-1280-dark-appearance.uia.json) |
| 工作台偏好 | `Workbench preferences` | `SelectionItemPattern.Select` | `34` | `ComboBox` 关闭行为、`Button` 偏好文件目录与退出入口 | [UIA](trackA-1280-dark-workbench.uia.json) |
| 执行环境 | `Execution environment` | `SelectionItemPattern.Select` | `34` | Local / WSL / SSH 主机管理卡片与新增主机入口 | [UIA](trackA-1280-dark-environment.uia.json) |
| 诊断 | `Diagnostics` | `SelectionItemPattern.Select` | `36` | 运行时诊断与只读显示/材质诊断卡片全部可读 | [UIA](trackA-1280-dark-diagnostics.uia.json) |

## 3. 沙箱轨 B：跨材质矩阵、DWM 属性回读、圆角恢复、强调色与搜索跳转

全部场景在 `1280×800`（`1600×1000` 物理客户区）采集，完整 JSON 遥测见 [summary.json](summary.json)：

| 场景 | `attr20` | `attr38` | `attr33` | 侧栏空白区颜色数 / 主色 | 标题栏中线主色 | 证据 |
| --- | --- | --- | --- | --- | --- | --- |
| Light + Mica | `0` | `2` (`MAINWINDOW`) | `0` | `4` 色（`#F9F0F3` / `#F9F0F4`） | `#F5F2F6` | [截图](trackB-light-mica.webp) |
| Light + Mica Alt | `0` | `4` (`TABBEDWINDOW`) | `0` | `19` 色（`#E1D6DB` / `#E2D6DB`） | `#DCD9DD` | [截图](trackB-light-mica-alt.webp) |
| Light + Acrylic | `0` | `0`（SWCA Acrylic） | `0` | `6` 色（沙箱 `PrintWindow`） | `#FFFFFF` | [截图](trackB-light-acrylic.webp) |
| Light + Solid（即时切换） | `0` | `2`（保留 Mica 背板） | `0` | `1` 色纯实色 `#F3F3F3`（20,370 px） | `#F5F2F6` | [截图](trackB-light-solid-instant.webp) |
| Light + Solid（ClearType） | `0` | `0`（不透明交换链） | `0` | `1` 色纯实色 `#F3F3F3`（20,370 px） | `#F5F2F6` | [截图](trackB-light-solid-cleartype.webp) |
| Dark + Mica | `1` | `2` (`MAINWINDOW`) | `0` | `6` 色（`#241E20` / `#231E20`） | `#211F21` | [截图](trackB-dark-mica.webp) |
| Dark + Mica Alt | `1` | `4` (`TABBEDWINDOW`) | `0` | `30` 色（`#1D000B` / `#17030C`） | `#0D070F` | [截图](trackB-dark-mica-alt.webp) |
| Dark + Acrylic | `1` | `0`（SWCA Acrylic） | `0` | `6` 色（沙箱 `PrintWindow`） | `#000000` | [截图](trackB-dark-acrylic.webp) |
| Dark + Solid（即时切换） | `1` | `2`（保留 Mica 背板） | `0` | `1` 色纯实色 `#202020`（20,370 px） | `#211F21` | [截图](trackB-dark-solid-instant.webp) |
| Dark + Solid（ClearType） | `1` | `0`（不透明交换链） | `0` | `1` 色纯实色 `#202020`（20,370 px） | `#211F21` | [截图](trackB-dark-solid-cleartype.webp) |
| OLED 纯黑（保留 Mica 偏好） | `1` | `0`（无条件覆写不透明） | `0` | `1` 色纯实色 `#000000`（20,370 px） | `#211F21` | [截图](trackB-oled-mica-override.webp) |
| Dark + Mica + Terracotta 强调色 | `1` | `2` (`MAINWINDOW`) | `0` | `6` 色（`#241E20`）；双侧栏 3px 指示条与色板同步 `#F2A072` | `#211F21` | [截图](trackB-dark-mica-accent-terracotta.webp) |

- **标题栏采样观察（与 `#331` 一致）**：Windows 11 原生非客户区标题栏由 DWM 绘制，`SolidInstantMica` 保留 Mica 背板时标题栏仍带系统色调；区分材质以 `DWMWA_SYSTEMBACKDROP_TYPE`（attr 38）与侧栏像素分布为准。
- **实时进程内材质切换与圆角恢复（`Acrylic → Mica → Acrylic → Solid ClearType`）**：
  - 初始 Acrylic：`attr20 = 1`、`attr38 = 0`、`attr33 = 0`。
  - **首轮缺陷发现与修复（`3a708c1f`）**：独立视觉子代理在首轮重演 `Acrylic → Mica` 时发现侧栏与标题栏呈现纯 `#000000` 黑底。源码核查定位到上游 `gpui-pre-windows 0.3.15` 在 `Blurred` 分支调用 `SetWindowCompositionAttribute(..., state=4)`（`ACCENT_ENABLE_ACRYLICBLURBEHIND`），而在 `MicaBackdrop` / `MicaAltBackdrop` 分支仅写 `DWMWA_SYSTEMBACKDROP_TYPE` 未关闭残留亚克力属性。修复方案（零 fork）：在 `src/material.rs::refresh` 离开 `MaterialPlan::Acrylic` 切向非 `Opaque` 背板前先调用一次 `window.set_background_appearance(WindowBackgroundAppearance::Opaque)`（触发 `ACCENT_DISABLED`），再写入目标 Mica 背板与 `DWMWCP_DEFAULT`。
  - 修复后复测 `Acrylic → Mica`：`attr20 = 1`、`attr38 = 2`（`DWMSBT_MAINWINDOW`）、`attr33 = 0`（`DWMWCP_DEFAULT`），侧栏与标题栏恢复 `#202020`，`interior_near_black_ratio = 0.0`（[复拍截图](trackB-acrylic-to-mica-corner-recovery.webp)）。
  - 复测 `Mica → Acrylic`：`attr38 = 1`（`DWMSBT_NONE`，确认 `DwmOp::ClearSystemBackdrop` 在进入 Acrylic 前清除了残留 Mica）。
  - 复测 `Acrylic → Solid + ClearType`：`attr20 = 1`、`attr38 = 1`（`DWMSBT_NONE`）、`attr33 = 0`（`DWMWCP_DEFAULT`），侧栏纯实色 `#202020`（[复拍截图](trackB-acrylic-to-solid-cleartype-recovery.webp)）。
- **实时搜索跳转高亮**：在设置搜索框输入 `ClearType` 匹配 `ClearType solid swap chain — Appearance`，点击后自动展开「窗口背景材质」折叠卡并高亮 `ClearType` 子行（[截图](trackB-dark-mica-search-jump.webp)）。
- **诊断页实时读数**：清晰展示 `Windows 11 (build 26300)`、`Mica · AppMica`、`High contrast: Off · Transparency effects: On · DirectComposition: Enabled · Reduce motion: On`、`Preset: Default (#82C0FF) · WCAG AA verified`（[截图](trackB-dark-mica-diagnostics.webp)）。

## 4. 60 秒空闲帧预算实测（ETW `Microsoft-Windows-DXGI`）

本机未安装 PresentMon，沿用 `#331` 口径使用系统自带 `logman` 订阅 `Microsoft-Windows-DXGI` 并由 `tracerpt` 导出 CSV，按精确 PID 统计 `Event ID == 42`（`Present_Start`，`Type == Start`）：

| 运行 | 时长 | PID | 匹配 DXGI 总行数 | `Present_Start` (Event 42) 帧数 | 退出码 | 结论 |
| --- | --- | --- | --- | --- | --- | --- |
| 主动切页对照（切换 3 个设置分页） | ~6 s | `21468` | `54` | `6` | `0` | 计数器有效（非零呈现） |
| 60 秒静置（5 s 预热后静置设置页） | `60.0 s` | `42916` | `9` | **`1`** | `0` | **PASS（`1 <= 1` 帧预算，状态栏分钟翻转）** |

## 5. 独立只读视觉子代理复核结论

- **审查角色**：独立只读 `self` 子代理（新鲜上下文，仅审阅 `DESIGN.md` 与 14 张 `.webp` 截图，返回纯文本结论）。
- **首轮结论**：`13/14 PASS`，`1/14 FIX_NEEDED`（捕获 `trackB-acrylic-to-mica-corner-recovery.webp` 侧栏纯黑缺陷）。
- **次轮复核（修复 `3a708c1f` 重编复拍后）**：**`14/14 PASS`**。确认：双栏 `232px` 导航栏与主侧栏共用 `3px` 强调色左竖条、OLED 纯黑 `#000000` 分层清晰、`960×640` 自动折叠 `56px` 图标条且卡片零水平溢出、Mica Alt 色调更饱和、Solid 即时/ClearType 纯实色、Terracotta 强调色同步双侧栏指示条、搜索跳转自动展开与高亮清晰、诊断页读数完整、离开 Acrylic 切回 Mica 与 Solid ClearType 均无黑底与圆角异常。

## 6. 未实测项（诚实边界，不宣称已验证）

- **交互 `Default` 桌面真前台 `BitBlt` 合成截屏**：因沙箱隔离桌面边界无法直接对用户交互桌面抓屏，本轮使用 `PrintWindow(PW_RENDERFULLCONTENT=2)` + `DwmGetWindowAttribute` + DXGI ETW 完成验证；跨桌面实时壁纸透出（尤其是 Acrylic 实时模糊透出用户真实壁纸）与前台焦点遮挡检查仍记为未实测。
- **设置卡片窄窗控件自动折行原生截图**：`< 120px` 剩余文字宽度自动折行逻辑已由无头 UI 测试（`src/shell/settings/controls.rs`）验证；在最小支持窗口 `960×640` 下，折叠 `56px` 导航条后右侧内容区宽 `671px`（大于最宽字体卡片的 `618px` 折行阈值），故 `trackA-960-*.webp` 保持单行排布、未触发折行截图。
- **macOS 实机渲染**：`NSVisualEffectView` Vibrancy、macOS `NSWorkspace` 减弱透明度 / 增加对比度 / 减弱动态实机回调、`NSColor.controlAccentColor` 按应用明暗极性（`NSAppearance`）解析与 VoiceOver 无障碍读屏。
- **真实 Windows 10 发行版（`17763 <= build < 22621`）**：仅由单元测试与纯函数矩阵覆盖，未在真 Windows 10 主机实测 release 构建。
- **Linux 实机渲染**：仅由条件编译与纯函数矩阵覆盖，未在 Linux Wayland/X11 实机运行。
- **实时修改系统设置开关**：系统高对比度开启、系统透明效果关闭、系统浅色模式、系统减弱动态运行中切换（均需改动宿主 Windows 设置，未获授权）。
- **DPI 缩放矩阵**：`100%` / `150%` / `200%` DPI 及跨显示器 DPI 切换（本机仅实测 `120 DPI / 125%`）。
