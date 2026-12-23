# GPUI 运行概览滚动性能基线与归因分析（#260 / #261）

> 关联 Spec：[Spec #260](https://github.com/bahayonghang/ccr/issues/260) · Tickets：[01 #261](https://github.com/bahayonghang/ccr/issues/261) · [02 #262](https://github.com/bahayonghang/ccr/issues/262) · [03 #263](https://github.com/bahayonghang/ccr/issues/263) · [04 #264](https://github.com/bahayonghang/ccr/issues/264) · [05 #265](https://github.com/bahayonghang/ccr/issues/265) · [06 #266](https://github.com/bahayonghang/ccr/issues/266) · [07 #267](https://github.com/bahayonghang/ccr/issues/267)  
> 阶段：修复前基线 → 分阶段对照 → 首轮 `GATE_FAILED` 归因 → 局部画布化与精确值表虚拟化终版实测与视觉验收（`#267` 性能门禁与视觉验收 **全部 PASS**）· 采集类型：**Windows 11 原生 Release 实测**  
> 路径脱敏说明：所有夹具目录均位于仓库与个人目录之外的「隔离临时目录」，以下文档与代码均不包含真实用户数据或本机系统用户名。

---

## 1. 基准环境与构建元数据

| 项目 | 实测值 |
| --- | --- |
| 操作系统 | Microsoft Windows 11 专业版 `10.0.26300` (Build 26300) |
| CPU | Intel(R) Core(TM) Ultra 9 275HX（24 核 / 24 逻辑处理器） |
| GPU / 驱动 | NVIDIA GeForce RTX 5090 Laptop GPU (`32.0.16.2140`) / Intel(R) Graphics (`32.0.101.6733`) |
| DPI / 缩放 | 120 DPI（1.25× 缩放） |
| 窗口尺寸（主基线） | 1280 × 800 逻辑像素（客户区 1600 × 1000 物理像素） |
| 字体与语言 | 系统 UI 字体（`CCR_GPUI_FONT_DIAGNOSTICS=1` 实证 `requested=Segoe UI, resolved=Segoe UI`），14px，浅色主题，中文 |
| GPUI 后端 | `gpui-kit =0.7.3` → 实际启用 `gpui-pre =0.3.9` + `gpui-pre-windows =0.3.9`（`gpui-fast` 未启用） |
| 基准基线提交 | `a17b0e3e`（分支 `perf/overview-scroll-tab-style`，仅叠加 `#261` 夹具与诊断开关，未含任何性能优化） |
| Release 二进制 | `ccr-desktop/target/release/ccr-gpui.exe`（62,529,536 字节，thin LTO，`codegen-units = 1`） |
| Release SHA-256 | `18a184bd3f37c5635190b1c513fe6da49ed73fc50dd80109799cb6a4357339a3` |
| 滚动输入方式 | 原生 Win32 `PostMessageW(hwnd, WM_MOUSEWHEEL, ±120 << 16, screen_xy)`，间隔 25 ms（40 ticks/s），上下往返持续滚轮（单程 5–7 格、18–20 轮，确保全程停留在有效可滚区间内不触底夹断）；每阶段以 `PrintWindow(PW_CLIENTONLY \| PW_RENDERFULLCONTENT)` 前后帧区域像素变化率（`body_pixel_diff_mid`）核验真实滚动，且 `sidebar_pixel_diff_mid = 0.0000` |
| 探针覆盖边界 | `CCR_GPUI_FRAME_DIAGNOSTICS=1` 仅覆盖 **CPU 绘制链路**（`Shell::render` → 子视图 `render` → `request_layout` / 文本整形 → Taffy `compute_layout` → `prepaint` → `paint` 尾随零尺寸 canvas），**不包含** GPU 提交、DirectX 合成、DWM 呈现或 vsync 等待耗时 |

---

## 2. 合成密集概览夹具与零开销诊断开关

### 2.1 合成密集概览夹具（`dense_fixture.rs`）

实现文件：[`ccr-desktop/src/features/overview/dense_fixture.rs`](../../ccr-desktop/src/features/overview/dense_fixture.rs)（`#[cfg(test)]` 下编译，零生产包体积影响）。

| 维度 | 规格 |
| --- | --- |
| 隔离安全检查 | 强制目标路径为绝对路径，拒绝位于仓库检出目录内、拒绝直接写入用户主目录、拒绝覆盖已存在的非空目录 |
| 逐日多来源用量（`usage/llmusage.db`） | 复用 `ccr_usage::fixtures::create_projection_db`（Schema v19）；以当日为 `as_of`，最近 90 天每天覆盖全部 4 个主平台（`claude` / `codex` / `antigravity` / `opencode`）+ 交替覆盖 3 个次平台（`grok` / `kimi_code` / `pi`），7D / 30D / 90D 均满载且 `pricing_status = 'priced'` |
| 53 周活动热力图 | 覆盖 `trend_start..=as_of`（共 365 天，其中 **344 天活跃 + 21 天 L0 静默**），4 档非零量级梯度保证热力图 0 / 1 / 2 / 3 / 4 全部色阶均出现 |
| 分布与排行 | 全部 24 小时桶与 7 星期桶有记录（峰值 `14:00`）；10 个合成模型（`synth-*`）、10 个合成项目（`/workspace/synth-*`，完整项目归属）、7 个平台 Agent |
| 同步新鲜度与会话归档 | `run_log` 与 `source_sync_status` 写入当日成功同步时间戳（非过期）；`archive.db` 写入 36 条合成会话记录（近 7 日 14 条、前 7 日 10 条、历史 12 条），KPI 会话数与近 7 日对比均有真实正数 |
| 启动清单与隔离偏好 | 生成 `fixture.json`（含全部 5 个绝对路径与 `launch_args` 数组）及可选 `desktop-gpui/preferences.json`（主题、语言、窗口尺寸、字号、`confirm_quit: false`） |

### 2.2 复现命令

1. 构建 Release 二进制：

```powershell
just gpui-build
```

2. 在「隔离临时目录」生成合成密集概览夹具：

```powershell
$env:CCR_DENSE_OVERVIEW_FIXTURE_ROOT = "<隔离临时目录>"
$env:CCR_DENSE_OVERVIEW_FIXTURE_THEME = "light"
$env:CCR_DENSE_OVERVIEW_FIXTURE_LANG = "zh"
$env:CCR_DENSE_OVERVIEW_FIXTURE_WIDTH = "1280"
$env:CCR_DENSE_OVERVIEW_FIXTURE_HEIGHT = "800"
cd ccr-desktop
python scripts/desktop.py cargo test --locked --lib features::overview::dense_fixture::tests::prepare_native_dense_overview_fixture -- --ignored --nocapture
```

3. 使用 `fixture.json` 中的 5 个隔离参数开启探针运行：

```powershell
$env:CCR_GPUI_FRAME_DIAGNOSTICS = "1"
# 可选归因开关（仅在 CCR_GPUI_FRAME_DIAGNOSTICS 开启时生效；关闭时零开销且不改默认外观）：
# $env:CCR_GPUI_DIAG_DISABLE = "chrome" | "heatmap" | "insights" | "material"
.\ccr-desktop\target\release\ccr-gpui.exe `
  --fixture-profiles "<隔离临时目录>\profiles.toml" `
  --fixture-registry "<隔离临时目录>\config.toml" `
  --insights-usage-root "<隔离临时目录>\usage" `
  --insights-archive-db "<隔离临时目录>\archive.db" `
  --insights-provider-home "<隔离临时目录>\home"
```

### 2.3 诊断 A/B 开关零开销边界

实现文件：[`ccr-desktop/src/frame_diagnostics.rs`](../../ccr-desktop/src/frame_diagnostics.rs)（`DIAG_DISABLE_ENV_VAR = "CCR_GPUI_DIAG_DISABLE"`），挂载点：[`ccr-desktop/src/shell/mod.rs`](../../ccr-desktop/src/shell/mod.rs)、[`ccr-desktop/src/shell/sidebar.rs`](../../ccr-desktop/src/shell/sidebar.rs)、[`ccr-desktop/src/shell/status.rs`](../../ccr-desktop/src/shell/status.rs)、[`ccr-desktop/src/features/overview/header.rs`](../../ccr-desktop/src/features/overview/header.rs)、[`ccr-desktop/src/features/overview/mod.rs`](../../ccr-desktop/src/features/overview/mod.rs)。

- 当 `CCR_GPUI_FRAME_DIAGNOSTICS` 未开启时，`frame_diagnostics::overrides()` 在 `if !enabled()` 直接短路返回全 `false`，不读取 `CCR_GPUI_DIAG_DISABLE` 环境变量、不分配内存、不改变默认外观与行为（已由单测 `diag_overrides_require_diagnostics_enabled_and_parse_known_layers` 覆盖）。
- A/B 消融保持页面几何尺寸不变（如禁用 `chrome` 时保留等宽侧栏与 28px 状态栏占位、禁用 `material` 时保留 `inset` 与边框宽度），保证同口径对比。

---

## 3. 修复前全矩阵基线实测（1280 × 800, 120 DPI, 40 ticks/s）

验收门槛（Spec #260）：1280 × 800、40 ticks/s 持续滚轮下，7D 与 90D 的稳态 **p95 ≤ 8.0 ms 且 max ≤ 16.7 ms**。

### 3.1 汇总对照表（VERIFIED，Windows 11 Release 原生实测）

| 场景（1280 × 800, 14px, 浅色中文） | 指针逻辑位置 | 稳态样本 / 窗数 | p50 中位（范围） | p95 中位（范围） | 最大帧 `max` | 中段内容像素差 | 相对门槛（p95≤8 / max≤16.7） |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **7D · 精确值表收起 · KPI 带** | `(748, 187)` | 242 / 7 窗 | **8.73 ms** (8.35–8.98) | **9.64 ms** (9.27–9.81) | **11.25 ms** | `0.3780` | p95 超限 +1.64 ms |
| **7D · 精确值表收起 · 热力图** | `(586, 231)` | 202 / 6 窗 | **9.38 ms** (8.15–9.76) | **10.70 ms** (9.18–10.86) | **11.46 ms** | `0.3579` | p95 超限 +2.70 ms |
| **7D · 精确值表收起 · 洞察行** | `(748, 574)` | 203 / 6 窗 | **8.87 ms** (8.68–9.22) | **9.50 ms** (9.24–9.91) | **10.16 ms** | `0.3663` | p95 超限 +1.50 ms |
| **7D · 精确值表展开 · KPI 带** | `(748, 187)` | 273 / 7 窗 | **9.67 ms** (9.28–10.21) | **10.53 ms** (10.14–11.08) | **12.17 ms** | `0.3377` | p95 超限 +2.53 ms |
| **90D · 精确值表收起 · KPI 带** | `(748, 187)` | 242 / 7 窗 | **14.14 ms** (13.32–14.53) | **15.20 ms** (14.50–15.83) | **16.22 ms** | `0.3570` | p95 超限 +7.20 ms |
| **90D · 精确值表收起 · 热力图** | `(586, 231)` | 203 / 6 窗 | **14.20 ms** (12.69–14.27) | **15.11 ms** (14.69–16.15) | **16.48 ms** | `0.3451` | p95 超限 +7.11 ms |
| **90D · 精确值表收起 · 洞察行** | `(748, 574)` | 202 / 6 窗 | **14.11 ms** (13.57–14.32) | **15.09 ms** (14.63–15.31) | **17.07 ms** | `0.3478` | **p95 与 max 双超限** |
| **90D · 精确值表展开 · KPI 带** | `(748, 187)` | 281 / 8 窗 | **23.31 ms** (22.71–24.91) | **25.24 ms** (24.53–27.42) | **28.29 ms** | `0.3161` | **全帧击穿 60Hz（~42 FPS）** |

> 全部 8 个场景中，侧栏区域像素变化率 `sidebar_pixel_diff_mid` 均为 `0.0000`，主区滚动变化率均在 `0.31–0.38`，确认滚轮事件真实滚动了概览主内容。

### 3.2 修复前逐窗原始探针输出

**7D · 精确值表收起 · 指针位于 KPI 带（242 样本）**：
- `CCR native frame timing: samples=27 p50=8.67ms p95=9.81ms max=9.90ms`
- `CCR native frame timing: samples=41 p50=8.73ms p95=9.52ms max=10.06ms`
- `CCR native frame timing: samples=41 p50=8.77ms p95=9.32ms max=9.41ms`
- `CCR native frame timing: samples=41 p50=8.74ms p95=9.71ms max=10.47ms`
- `CCR native frame timing: samples=41 p50=8.98ms p95=9.76ms max=10.97ms`
- `CCR native frame timing: samples=41 p50=8.64ms p95=9.27ms max=11.25ms`
- `CCR native frame timing: samples=10 p50=8.35ms p95=9.64ms max=9.64ms`

**7D · 精确值表收起 · 指针位于热力图（202 样本）**：
- `CCR native frame timing: samples=27 p50=9.57ms p95=10.86ms max=11.46ms`
- `CCR native frame timing: samples=41 p50=9.38ms p95=10.73ms max=10.83ms`
- `CCR native frame timing: samples=41 p50=8.64ms p95=9.67ms max=9.90ms`
- `CCR native frame timing: samples=41 p50=8.15ms p95=9.18ms max=9.44ms`
- `CCR native frame timing: samples=41 p50=8.85ms p95=9.83ms max=10.20ms`
- `CCR native frame timing: samples=11 p50=9.76ms p95=10.70ms max=10.70ms`

**7D · 精确值表收起 · 指针位于洞察行（203 样本）**：
- `CCR native frame timing: samples=27 p50=8.85ms p95=9.50ms max=9.54ms`
- `CCR native frame timing: samples=41 p50=8.68ms p95=9.49ms max=9.56ms`
- `CCR native frame timing: samples=41 p50=8.81ms p95=9.45ms max=9.53ms`
- `CCR native frame timing: samples=41 p50=8.87ms p95=9.24ms max=9.59ms`
- `CCR native frame timing: samples=41 p50=9.22ms p95=9.91ms max=10.16ms`
- `CCR native frame timing: samples=12 p50=9.10ms p95=9.81ms max=9.81ms`

**7D · 精确值表展开 · 指针位于 KPI 带（273 样本，尾窗 9 样本已列）**：
- `CCR native frame timing: samples=27 p50=9.67ms p95=11.08ms max=11.24ms`
- `CCR native frame timing: samples=41 p50=9.58ms p95=10.32ms max=10.50ms`
- `CCR native frame timing: samples=41 p50=10.21ms p95=10.95ms max=11.31ms`
- `CCR native frame timing: samples=41 p50=9.93ms p95=10.49ms max=10.69ms`
- `CCR native frame timing: samples=41 p50=9.67ms p95=10.14ms max=10.69ms`
- `CCR native frame timing: samples=41 p50=9.30ms p95=10.73ms max=11.20ms`
- `CCR native frame timing: samples=41 p50=9.28ms p95=10.53ms max=12.17ms`
- `CCR native frame timing: samples=9 p50=9.25ms p95=10.74ms max=10.74ms`

**90D · 精确值表收起 · 指针位于 KPI 带（242 样本）**：
- `CCR native frame timing: samples=27 p50=13.48ms p95=15.54ms max=16.22ms`
- `CCR native frame timing: samples=41 p50=13.32ms p95=14.50ms max=15.68ms`
- `CCR native frame timing: samples=41 p50=14.53ms p95=15.59ms max=15.99ms`
- `CCR native frame timing: samples=41 p50=14.31ms p95=14.81ms max=15.13ms`
- `CCR native frame timing: samples=41 p50=14.14ms p95=15.20ms max=15.71ms`
- `CCR native frame timing: samples=41 p50=14.21ms p95=14.91ms max=15.28ms`
- `CCR native frame timing: samples=10 p50=13.97ms p95=15.83ms max=15.83ms`

**90D · 精确值表收起 · 指针位于热力图（203 样本）**：
- `CCR native frame timing: samples=27 p50=14.27ms p95=16.15ms max=16.48ms`
- `CCR native frame timing: samples=42 p50=14.20ms p95=15.22ms max=15.72ms`
- `CCR native frame timing: samples=41 p50=14.14ms p95=15.11ms max=15.43ms`
- `CCR native frame timing: samples=41 p50=14.21ms p95=14.96ms max=15.03ms`
- `CCR native frame timing: samples=41 p50=12.69ms p95=14.69ms max=16.46ms`
- `CCR native frame timing: samples=11 p50=13.83ms p95=15.09ms max=15.09ms`

**90D · 精确值表收起 · 指针位于洞察行（202 样本）**：
- `CCR native frame timing: samples=27 p50=14.16ms p95=15.31ms max=15.53ms`
- `CCR native frame timing: samples=41 p50=14.03ms p95=15.09ms max=15.80ms`
- `CCR native frame timing: samples=41 p50=14.04ms p95=14.98ms max=15.33ms`
- `CCR native frame timing: samples=41 p50=14.11ms p95=15.02ms max=15.64ms`
- `CCR native frame timing: samples=41 p50=13.57ms p95=15.20ms max=17.07ms`
- `CCR native frame timing: samples=11 p50=14.32ms p95=14.63ms max=14.63ms`

**90D · 精确值表展开 · 指针位于 KPI 带（281 样本）**：
- `CCR native frame timing: samples=25 p50=24.91ms p95=27.42ms max=28.29ms`
- `CCR native frame timing: samples=41 p50=23.64ms p95=25.47ms max=26.00ms`
- `CCR native frame timing: samples=41 p50=23.39ms p95=25.18ms max=25.62ms`
- `CCR native frame timing: samples=41 p50=23.22ms p95=24.76ms max=26.42ms`
- `CCR native frame timing: samples=41 p50=23.21ms p95=24.59ms max=24.90ms`
- `CCR native frame timing: samples=41 p50=23.29ms p95=26.70ms max=27.27ms`
- `CCR native frame timing: samples=41 p50=23.31ms p95=24.53ms max=25.22ms`
- `CCR native frame timing: samples=10 p50=22.71ms p95=25.24ms max=25.24ms`

---

## 4. 诊断开关 A/B 分层归因（1280 × 800, 指针位于 KPI 带, 218 样本/组）

### 4.1 A/B 消融汇总表

| 消融开关（`CCR_GPUI_DIAG_DISABLE`） | 7D p50 / p95 / max | 7D p50 差值（占比） | 90D p50 / p95 / max | 90D p50 差值（占比） | 归因判定 |
| --- | --- | --- | --- | --- | --- |
| **基线（无关闭）** | **8.73** / 9.64 / 11.25 ms | — | **14.14** / 15.20 / 16.22 ms | — | 基线对照 |
| `heatmap`（跳过活动热力图） | **6.10** / 6.66 / 7.05 ms | **-2.63 ms (-30.1%)** | **11.51** / 12.34 / 13.84 ms | **-2.63 ms (-18.6%)** | **VERIFIED**：单帧固定开销最大项（~2.63 ms，源于每帧 `HeatGrid::new` 日期解析/排序/格式化 + 371 格子与 53 周列布局） |
| `insights`（跳过洞察行） | **7.48** / 8.12 / 9.95 ms | **-1.25 ms (-14.3%)** | **13.20** / 14.68 / 16.22 ms | **-0.94 ms (-6.6%)** | **VERIFIED**：首屏外洞察行（24 柱分布 + 前 8 排行）每帧固定占 ~0.94–1.25 ms |
| `chrome`（跳过侧栏/状态栏/lens） | **7.77** / 8.47 / 9.67 ms | **-0.96 ms (-11.0%)** | **13.19** / 14.06 / 15.55 ms | **-0.95 ms (-6.7%)** | **VERIFIED**：外壳 chrome 未以 cached view 隔离，滚动时每帧被迫重绘占 ~0.95 ms |
| `material`（纯实色、去光斑与外阴影） | **8.98** / 9.59 / 10.66 ms | **+0.25 ms (~0%)** | **14.64** / 15.73 / 16.98 ms | **+0.50 ms (~0%)** | **VERIFIED（CPU 侧非主因）**：静态材质/光斑/外阴影在 CPU `render → paint` 阶段无额外开销；**GPU 合成侧为 `NOT_PROVEN`** |
| `chrome,heatmap,insights,material`（四项全关） | **3.92** / 4.26 / 5.85 ms | **-4.81 ms (-55.1%)** | **9.09** / 9.69 / 13.80 ms | **-5.05 ms (-35.7%)** | **VERIFIED**：四项独立差值之和（`2.63+1.25+0.96=4.84 ms`）与联合消融（`4.81 ms`）高度自洽；**剩余 7D→90D 的 +5.17 ms 增量直接定位在 90D 逐日堆叠柱图 + 平台带 sparkline（360 + 450 布局节点与 tooltip 闭包）** |

### 4.2 A/B 逐窗原始探针输出

- **`chrome` 禁用**：
  - 7D：`samples=31 p50=7.77ms p95=9.04ms max=9.33ms` / `samples=41 p50=7.73ms p95=8.35ms max=9.01ms` / `samples=41 p50=7.81ms p95=8.47ms max=9.67ms` / `samples=41 p50=7.85ms p95=8.63ms max=8.70ms` / `samples=41 p50=7.77ms p95=8.13ms max=8.48ms` / `samples=23 p50=7.58ms p95=8.32ms max=8.51ms`
  - 90D：`samples=30 p50=12.86ms p95=14.16ms max=14.32ms` / `samples=41 p50=13.31ms p95=14.06ms max=14.56ms` / `samples=41 p50=12.30ms p95=13.62ms max=14.08ms` / `samples=41 p50=13.31ms p95=14.14ms max=15.55ms` / `samples=41 p50=12.99ms p95=13.77ms max=13.95ms` / `samples=24 p50=13.19ms p95=13.98ms max=14.17ms`
- **`heatmap` 禁用**：
  - 7D：`samples=31 p50=6.25ms p95=6.71ms max=6.84ms` / `samples=41 p50=5.98ms p95=6.43ms max=6.83ms` / `samples=41 p50=6.10ms p95=6.46ms max=6.58ms` / `samples=41 p50=5.88ms p95=6.49ms max=6.54ms` / `samples=41 p50=5.90ms p95=6.66ms max=6.81ms` / `samples=23 p50=6.41ms p95=7.03ms max=7.05ms`
  - 90D：`samples=31 p50=11.51ms p95=12.89ms max=13.15ms` / `samples=41 p50=11.53ms p95=12.63ms max=13.84ms` / `samples=41 p50=11.55ms p95=12.24ms max=12.90ms` / `samples=41 p50=11.25ms p95=12.01ms max=12.19ms` / `samples=41 p50=11.28ms p95=11.99ms max=12.62ms` / `samples=23 p50=11.29ms p95=12.34ms max=12.55ms`
- **`insights` 禁用**：
  - 7D：`samples=31 p50=7.61ms p95=8.62ms max=8.71ms` / `samples=41 p50=7.32ms p95=8.12ms max=8.24ms` / `samples=41 p50=7.80ms p95=8.70ms max=9.95ms` / `samples=41 p50=7.32ms p95=8.07ms max=9.00ms` / `samples=41 p50=7.47ms p95=8.01ms max=8.21ms` / `samples=23 p50=7.48ms p95=8.10ms max=8.34ms`
  - 90D：`samples=31 p50=13.20ms p95=14.63ms max=15.97ms` / `samples=41 p50=12.88ms p95=14.55ms max=15.57ms` / `samples=41 p50=13.49ms p95=15.00ms max=15.65ms` / `samples=41 p50=13.14ms p95=14.19ms max=14.86ms` / `samples=41 p50=13.39ms p95=15.49ms max=16.22ms` / `samples=23 p50=12.95ms p95=14.68ms max=15.21ms`
- **`material` 禁用**：
  - 7D：`samples=31 p50=9.44ms p95=10.36ms max=10.66ms` / `samples=41 p50=8.98ms p95=9.47ms max=10.41ms` / `samples=41 p50=8.84ms p95=9.59ms max=10.07ms` / `samples=41 p50=9.20ms p95=9.85ms max=9.98ms` / `samples=41 p50=8.83ms p95=9.45ms max=10.31ms` / `samples=23 p50=8.80ms p95=9.35ms max=9.50ms`
  - 90D：`samples=31 p50=14.51ms p95=15.76ms max=16.04ms` / `samples=41 p50=14.90ms p95=16.53ms max=16.98ms` / `samples=41 p50=14.43ms p95=15.21ms max=15.82ms` / `samples=41 p50=14.83ms p95=15.73ms max=15.95ms` / `samples=41 p50=14.48ms p95=15.62ms max=15.77ms` / `samples=23 p50=14.64ms p95=15.61ms max=16.90ms`
- **四项同时禁用（`chrome,heatmap,insights,material`）**：
  - 7D：`samples=31 p50=3.92ms p95=4.27ms max=4.33ms` / `samples=41 p50=3.77ms p95=4.29ms max=4.34ms` / `samples=41 p50=3.92ms p95=4.26ms max=5.85ms` / `samples=41 p50=3.94ms p95=4.21ms max=4.46ms` / `samples=41 p50=3.83ms p95=4.15ms max=4.32ms` / `samples=23 p50=3.87ms p95=4.08ms max=4.08ms`
  - 90D：`samples=31 p50=8.78ms p95=9.59ms max=9.72ms` / `samples=41 p50=8.94ms p95=9.41ms max=9.59ms` / `samples=41 p50=9.25ms p95=9.83ms max=13.80ms` / `samples=41 p50=8.96ms p95=9.44ms max=9.75ms` / `samples=41 p50=9.09ms p95=9.69ms max=10.15ms` / `samples=23 p50=9.39ms p95=9.76ms max=9.77ms`

---

## 5. 探针边界、关键洞察与对 #262–#267 的指导

1. **CPU 侧已证瓶颈（VERIFIED）**：
   - **7D 场景（p50 8.73 ms / p95 9.64 ms）**：热力图（`2.63 ms`）+ 洞察行（`1.25 ms`）+ 外壳 chrome（`0.96 ms`）合计占去 `4.84 ms`（55%）。完成 `#262`（消除每帧读数/热力图重算与字符串格式化）+ `#263`（cached view 隔离侧栏/状态栏/lens）+ `#264`（热力图静态格合并绘制）后，7D 有望稳定压入 `p95 ≤ 8 ms`。
   - **90D 场景（p50 14.14 ms / p95 15.20 ms）与精确值表展开（p50 23.31 ms / p95 25.24 ms）**：四项全关后 90D 仍比 7D 多出 **`+5.17 ms`**（`3.92 → 9.09 ms`），展开 90 行精确值表再增加 **`+9.17 ms`**。原因在于 90D 下平台带 sparkline（4 × 90 = 360 节点）与逐日堆叠柱图（90 × 5 ≈ 450 带 id 与 tooltip 闭包的节点）以及展开后的 90 行表格仍处于整页非虚拟化布局树中。本轮将严格按 `#262` / `#263` / `#264` 范围实施并逐阶段复测；若 `#267` 实测 90D 仍未降至 `p95 ≤ 8 ms`，将按 Spec #260 约定如实标记 `GATE_FAILED` 并给出逐日图/sparkline 合并绘制或页面级虚拟化的后续 Spec 建议。
2. **GPU 侧边界（`NOT_PROVEN`）**：
   - 现有 `CCR_GPUI_FRAME_DIAGNOSTICS` 仅计量 CPU 侧 `Shell::render → paint`，不包含 DirectX 11/12 GPU 命令提交、全窗 160° 渐变 + 双光斑图 + 半透明 `chrome`/`sheet` 混合以及 `frame_shadow` 多带大半径阴影的片元填充耗时。
   - 若后续 CPU 帧耗时已低于 `8 ms` 但肉眼在高刷屏或核显上仍感到掉帧，建议在 Windows 上使用 **PresentMon**（测量 `msBetweenPresents` / `msUntilDisplayed` 与丢帧率）及 **PIX for Windows / RenderDoc** 对单帧 DirectX DrawCall 与 GPU Frame Time 采样，并与 `CCR_GPUI_DIAG_DISABLE=material` 做 GPU 侧 A/B 对比。

---

## 6. Stage 02（#262 概览读数模型）实测对照

> 关联提交：`cdb350659f65faf55f939e262664686866873d88`（`perf(概览): ⚡ 引入报告与语言键控的概览读数模型消除每帧重算 #262`）  
> Release 构建：`ccr-desktop/target/release/ccr-gpui.exe`（62,562,816 字节，SHA-256 `f6107304825133febdd77ef91bc9a841e400a6382f9c4f84a8a67cf8c1fa5d9b`），同机 Windows 11 Build 26300、120 DPI、同一密集合成概览夹具与 40 ticks/s `WM_MOUSEWHEEL`。

### 6.1 Stage 02 vs 基线（#261）对比

| 场景（1280 × 800, 14px, 浅色中文） | 基线 #261 (p50 / p95 / max) | Stage 02 #262 (p50 / p95 / max) | 样本数 | 观察 |
| --- | --- | --- | --- | --- |
| 7D · 收起 · KPI 带 | 8.73 / 9.64 / 11.25 ms | **9.16** / 9.95 / 10.58 ms | 235 | 与基线基本持平（+0.43 ms 在波动内，max -0.67 ms） |
| 7D · 收起 · 热力图 | 9.38 / 10.70 / 11.46 ms | **9.39** / 10.25 / 12.62 ms | 202 | p50 持平，p95 -0.45 ms |
| 7D · 收起 · 洞察行 | 8.87 / 9.50 / 10.16 ms | **10.02** / 12.22 / 14.39 ms | 194 | 波动偏高 |
| 90D · 收起 · KPI 带 | 14.14 / 15.20 / 16.22 ms | **15.38** / 16.58 / 18.44 ms | 235 | 实证 P2 纯 Rust 推导在 Release LTO 下仅占亚毫秒级，主导开销在 GPUI 元素树布局/绘制 |
| 90D · 收起 · 热力图 | 14.20 / 15.11 / 16.48 ms | **14.16** / 14.94 / 17.99 ms | 194 | 基本持平（p95 -0.17 ms） |
| 90D · 收起 · 洞察行 | 14.11 / 15.09 / 17.07 ms | **14.55** / 15.99 / 19.26 ms | 194 | 基本持平 |
| 90D · 精确值表展开 · KPI 带 | 23.31 / 25.24 / 28.29 ms | **24.37** / 26.27 / 28.24 ms | 270 | 基本持平 |

### 6.2 Stage 02 逐窗原始探针输出

- 7D 收起 · KPI：`samples=30 p50=9.57ms p95=10.35ms max=10.52ms` / `samples=41 p50=8.98ms p95=9.97ms max=10.37ms` / `samples=41 p50=8.87ms p95=9.45ms max=9.83ms` / `samples=41 p50=8.87ms p95=9.88ms max=10.33ms` / `samples=41 p50=9.30ms p95=9.95ms max=10.15ms` / `samples=41 p50=9.16ms p95=9.63ms max=10.58ms`
- 7D 收起 · 热力图：`samples=30 p50=8.74ms p95=9.93ms max=10.59ms` / `samples=41 p50=9.49ms p95=10.25ms max=10.48ms` / `samples=40 p50=9.39ms p95=10.23ms max=10.73ms` / `samples=40 p50=9.72ms p95=10.83ms max=12.62ms` / `samples=41 p50=9.23ms p95=10.47ms max=11.73ms` / `samples=10 p50=8.81ms p95=9.99ms max=9.99ms`
- 7D 收起 · 洞察行：`samples=30 p50=9.74ms p95=12.61ms max=12.91ms` / `samples=41 p50=10.18ms p95=12.22ms max=13.23ms` / `samples=41 p50=10.02ms p95=11.94ms max=13.48ms` / `samples=41 p50=10.10ms p95=13.31ms max=14.39ms` / `samples=41 p50=9.07ms p95=10.40ms max=11.16ms`
- 90D 收起 · KPI：`samples=30 p50=15.60ms p95=16.58ms max=16.78ms` / `samples=41 p50=15.79ms p95=17.27ms max=18.44ms` / `samples=41 p50=15.05ms p95=16.53ms max=17.30ms` / `samples=41 p50=14.71ms p95=16.35ms max=17.18ms` / `samples=41 p50=15.38ms p95=16.56ms max=17.81ms` / `samples=41 p50=14.98ms p95=17.25ms max=18.44ms`
- 90D 收起 · 热力图：`samples=30 p50=14.74ms p95=17.90ms max=17.99ms` / `samples=41 p50=14.08ms p95=14.94ms max=15.31ms` / `samples=41 p50=14.05ms p95=14.88ms max=15.64ms` / `samples=41 p50=14.25ms p95=14.83ms max=15.04ms` / `samples=41 p50=14.16ms p95=15.16ms max=16.84ms`
- 90D 收起 · 洞察行：`samples=30 p50=14.55ms p95=15.99ms max=16.01ms` / `samples=41 p50=15.22ms p95=16.70ms max=17.12ms` / `samples=41 p50=14.39ms p95=15.78ms max=17.58ms` / `samples=41 p50=15.13ms p95=16.68ms max=17.79ms` / `samples=41 p50=14.47ms p95=15.75ms max=19.26ms`
- 90D 精确值表展开 · KPI：`samples=29 p50=24.49ms p95=26.40ms max=27.13ms` / `samples=39 p50=24.85ms p95=27.07ms max=28.24ms` / `samples=40 p50=24.37ms p95=26.27ms max=26.33ms` / `samples=41 p50=23.68ms p95=25.07ms max=25.73ms` / `samples=39 p50=24.40ms p95=27.71ms max=27.92ms` / `samples=41 p50=23.48ms p95=25.26ms max=25.82ms` / `samples=41 p50=23.65ms p95=24.62ms max=26.80ms`

---

## 7. Stage 03（#262 + #263 外壳 chrome cached view 隔离）实测对照

> 关联提交：`dbedbe42cad52e2bc6fdbc8c1aa20701be1a203b`（`perf(外壳): ⚡ 拆分侧栏与状态栏实体并以 cached view 隔离外壳 chrome #263`）  
> Release 构建：`ccr-desktop/target/release/ccr-gpui.exe`（62,564,864 字节，SHA-256 `816f08c930ffd789cd842b310dea914083eddab54029685eee3f238ef0c87249`），同机同夹具同滚轮注入。

### 7.1 Stage 03 vs Stage 02 / 基线对比

| 场景（1280 × 800, 14px, 浅色中文） | 基线 #261 (p50 / p95) | Stage 02 #262 (p50 / p95) | Stage 03 #263 (p50 / p95 / max) | 相对 Stage 02 变化 |
| --- | --- | --- | --- | --- |
| 7D · 收起 · KPI 带 | 8.73 / 9.64 ms | 9.16 / 9.95 ms | **8.24** / 9.41 / 10.04 ms（235 样本） | **-0.92 ms**（精确兑现 #261 A/B 预测 -0.96 ms） |
| 7D · 收起 · 热力图 | 9.38 / 10.70 ms | 9.39 / 10.25 ms | **8.29** / 9.21 / 13.17 ms（193 样本） | **-1.10 ms**（p95 -1.04 ms） |
| 7D · 收起 · 洞察行 | 8.87 / 9.50 ms | 10.02 / 12.22 ms | **8.36** / 9.41 / 10.46 ms（195 样本） | **-1.66 ms**（相对基线 -0.51 ms） |
| 90D · 收起 · KPI 带 | 14.14 / 15.20 ms | 15.38 / 16.58 ms | **14.56** / 16.19 / 20.07 ms（235 样本） | **-0.82 ms** |
| 90D · 收起 · 热力图 | 14.20 / 15.11 ms | 14.16 / 14.94 ms | **13.81** / 15.47 / 17.82 ms（194 样本） | **-0.35 ms** |
| 90D · 收起 · 洞察行 | 14.11 / 15.09 ms | 14.55 / 15.99 ms | **14.10** / 15.54 / 19.40 ms（194 样本） | **-0.45 ms** |
| 90D · 精确值表展开 · KPI 带 | 23.31 / 25.24 ms | 24.37 / 26.27 ms | **23.38** / 25.98 / 36.44 ms（266 样本） | **-0.99 ms** |

### 7.2 Stage 03 逐窗原始探针输出

- 7D 收起 · KPI：`samples=30 p50=8.09ms p95=9.55ms max=10.04ms` / `samples=41 p50=8.06ms p95=8.96ms max=9.28ms` / `samples=41 p50=8.22ms p95=9.13ms max=9.34ms` / `samples=41 p50=8.24ms p95=8.95ms max=9.29ms` / `samples=41 p50=8.31ms p95=9.41ms max=9.79ms` / `samples=41 p50=8.53ms p95=9.53ms max=9.63ms`
- 7D 收起 · 热力图：`samples=29 p50=8.48ms p95=9.21ms max=9.28ms` / `samples=41 p50=8.29ms p95=9.12ms max=9.30ms` / `samples=41 p50=8.33ms p95=9.30ms max=9.48ms` / `samples=41 p50=8.27ms p95=8.89ms max=13.17ms` / `samples=41 p50=8.26ms p95=9.25ms max=9.66ms`
- 7D 收起 · 洞察行：`samples=31 p50=8.55ms p95=9.50ms max=9.83ms` / `samples=41 p50=8.19ms p95=9.03ms max=9.65ms` / `samples=41 p50=8.27ms p95=9.41ms max=9.50ms` / `samples=41 p50=8.36ms p95=9.16ms max=9.73ms` / `samples=41 p50=8.43ms p95=9.63ms max=10.46ms`
- 90D 收起 · KPI：`samples=30 p50=14.58ms p95=16.59ms max=16.64ms` / `samples=41 p50=14.39ms p95=16.19ms max=16.81ms` / `samples=41 p50=14.15ms p95=15.81ms max=16.55ms` / `samples=41 p50=14.42ms p95=15.76ms max=20.07ms` / `samples=41 p50=14.67ms p95=16.18ms max=16.51ms` / `samples=41 p50=14.56ms p95=17.45ms max=18.20ms`
- 90D 收起 · 热力图：`samples=30 p50=13.91ms p95=15.47ms max=16.21ms` / `samples=41 p50=13.94ms p95=16.00ms max=16.30ms` / `samples=41 p50=13.79ms p95=14.64ms max=15.09ms` / `samples=41 p50=13.81ms p95=16.11ms max=17.82ms` / `samples=41 p50=13.73ms p95=14.86ms max=15.31ms`
- 90D 收起 · 洞察行：`samples=30 p50=14.30ms p95=15.77ms max=15.97ms` / `samples=41 p50=14.63ms p95=16.38ms max=19.40ms` / `samples=41 p50=14.00ms p95=15.25ms max=16.16ms` / `samples=41 p50=13.98ms p95=15.54ms max=16.31ms` / `samples=41 p50=14.10ms p95=15.44ms max=16.17ms`
- 90D 精确值表展开 · KPI：`samples=27 p50=25.53ms p95=33.29ms max=33.43ms` / `samples=36 p50=24.66ms p95=34.19ms max=36.44ms` / `samples=40 p50=22.88ms p95=26.22ms max=27.66ms` / `samples=41 p50=23.38ms p95=24.92ms max=26.01ms` / `samples=41 p50=22.43ms p95=24.16ms max=26.61ms` / `samples=40 p50=23.69ms p95=25.71ms max=29.06ms` / `samples=41 p50=22.47ms p95=25.98ms max=27.02ms`

> 注（`gpui-pre 0.3.9` `LensBar` 缓存边界）：工具栏挂载的 `LensBar`（平台页与非嵌入式目的地）通过 `Shell::toolbar()` 以 `.cached(...)` 隔离并已由无头集成测试验证零重渲染；嵌入式 `LensBar`（运行概览等 4 个页面）位于纵滚容器 `overview-root` 内部，而 `gpui-pre` 的 `ViewElementCacheKey` 以 `bounds` 为键，滚动期间 `bounds.origin.y` 每帧变化，因此嵌入式位置无法从 `.cached()` 获益（且仅含 2 个胶囊按钮，每帧成本极小）。

---

## 8. Stage 04（#262 + #263 + #264 热力图静态格合并绘制与横轴锁定）实测对照

> 关联提交：`d817431edcb6ad91c36bef7a6e170af30afe56db`（`perf(概览): ⚡ 合并热力图静态格绘制并锁定横向容器滚轮轴向 #264`）  
> Release 构建：`ccr-desktop/target/release/ccr-gpui.exe`（62,565,376 字节，SHA-256 `bf7e9b731b7440207464c4ae2d09aa1ec8cd5d7a55d9ade009b68fdf859c8956`），同机 Windows 11 Build 26300、120 DPI、空载 CPU 采集。

### 8.1 Stage 04 vs Stage 03 / 基线对比

| 场景（1280 × 800, 14px, 浅色中文） | 基线 #261 (p50 / p95 / max) | Stage 03 #263 (p50 / p95) | Stage 04 #264 (p50 / p95 / max) | 相对 Stage 03 / 基线变化 |
| --- | --- | --- | --- | --- |
| 7D · 收起 · KPI 带 | 8.73 / 9.64 / 11.25 ms | 8.24 / 9.41 ms | **7.26** / 8.07 / 8.98 ms（236 样本） | -0.98 ms / **-1.47 ms (-16.8%)** |
| 7D · 收起 · 热力图 | 9.38 / 10.70 / 11.46 ms | 8.29 / 9.21 ms | **7.35** / 8.06 / 10.19 ms（195 样本） | -0.94 ms / **-2.03 ms (-21.6%)** |
| 7D · 收起 · 洞察行 | 8.87 / 9.50 / 10.16 ms | 8.36 / 9.41 ms | **7.43** / 8.36 / 10.57 ms（195 样本） | -0.93 ms / **-1.44 ms (-16.2%)** |
| 90D · 收起 · KPI 带 | 14.14 / 15.20 / 16.22 ms | 14.56 / 16.19 ms | **12.87** / 14.05 / 16.94 ms（235 样本） | -1.69 ms / **-1.27 ms (-9.0%)** |
| 90D · 收起 · 热力图 | 14.20 / 15.11 / 16.48 ms | 13.81 / 15.47 ms | **12.47** / 13.34 / 14.86 ms（195 样本） | -1.34 ms / **-1.73 ms (-12.2%)** |
| 90D · 收起 · 洞察行 | 14.11 / 15.09 / 17.07 ms | 14.10 / 15.54 ms | **13.18** / 14.39 / 16.60 ms（194 样本） | -0.92 ms / **-0.93 ms (-6.6%)** |
| 90D · 精确值表展开 · KPI 带 | 23.31 / 25.24 / 28.29 ms | 23.38 / 25.98 ms | **22.10** / 24.15 / 29.36 ms（276 样本） | -1.28 ms / **-1.21 ms (-5.2%)** |

> 归因说明：取消 53 个周列 flex 容器并把 L0 空格合并进单次 `Canvas` 绘制后，7D 与 90D 均回收约 `0.9–1.7 ms`（在密集夹具 365 天中有 344 天为保留独立元素的活跃格、仅 21 天为 L0 空格的极端高压下仍可见显著下降，普通稀疏用户数据上收益会更大）。

### 8.2 Stage 04 逐窗原始探针输出（空载 CPU）

- 7D 收起 · KPI：`samples=31 p50=6.93ms p95=8.83ms max=8.98ms` / `samples=41 p50=7.26ms p95=7.82ms max=7.92ms` / `samples=41 p50=6.77ms p95=7.75ms max=7.82ms` / `samples=41 p50=7.21ms p95=7.69ms max=7.92ms` / `samples=41 p50=7.41ms p95=8.16ms max=8.43ms` / `samples=41 p50=7.34ms p95=8.07ms max=8.14ms`（尾窗 `samples=6 p50=8.00ms p95=8.33ms max=8.33ms`）
- 7D 收起 · 热力图：`samples=31 p50=7.51ms p95=8.06ms max=8.51ms` / `samples=41 p50=7.74ms p95=8.83ms max=10.19ms` / `samples=41 p50=7.35ms p95=8.33ms max=8.86ms` / `samples=41 p50=7.26ms p95=7.83ms max=8.16ms` / `samples=41 p50=7.24ms p95=7.71ms max=7.84ms`（尾窗 `samples=7 p50=6.50ms p95=7.11ms max=7.11ms`）
- 7D 收起 · 洞察行：`samples=31 p50=7.43ms p95=8.36ms max=8.40ms` / `samples=41 p50=7.22ms p95=8.44ms max=8.51ms` / `samples=41 p50=7.22ms p95=7.95ms max=8.30ms` / `samples=41 p50=7.60ms p95=7.98ms max=10.57ms` / `samples=41 p50=7.44ms p95=8.49ms max=8.78ms`（尾窗 `samples=7 p50=7.74ms p95=8.78ms max=8.78ms`）
- 90D 收起 · KPI：`samples=30 p50=13.00ms p95=14.05ms max=14.43ms` / `samples=41 p50=12.86ms p95=13.61ms max=14.51ms` / `samples=41 p50=12.79ms p95=14.34ms max=16.94ms` / `samples=41 p50=13.10ms p95=14.24ms max=14.89ms` / `samples=41 p50=12.73ms p95=13.85ms max=14.03ms` / `samples=41 p50=12.87ms p95=13.77ms max=14.45ms`（尾窗 `samples=7 p50=12.85ms p95=13.42ms max=13.42ms`）
- 90D 收起 · 热力图：`samples=31 p50=12.38ms p95=13.34ms max=13.52ms` / `samples=41 p50=12.47ms p95=13.75ms max=14.86ms` / `samples=41 p50=12.44ms p95=13.14ms max=13.54ms` / `samples=41 p50=12.47ms p95=13.29ms max=13.70ms` / `samples=41 p50=12.66ms p95=13.64ms max=14.30ms`（尾窗 `samples=7 p50=12.27ms p95=14.22ms max=14.22ms`）
- 90D 收起 · 洞察行：`samples=30 p50=13.00ms p95=14.80ms max=16.60ms` / `samples=41 p50=13.39ms p95=14.66ms max=15.33ms` / `samples=41 p50=13.61ms p95=14.21ms max=14.56ms` / `samples=41 p50=13.18ms p95=14.27ms max=14.34ms` / `samples=41 p50=12.98ms p95=14.39ms max=15.10ms`（尾窗 `samples=8 p50=13.01ms p95=14.04ms max=14.04ms`）
- 90D 精确值表展开 · KPI：`samples=31 p50=22.48ms p95=25.20ms max=29.36ms` / `samples=40 p50=22.10ms p95=23.83ms max=27.18ms` / `samples=41 p50=21.97ms p95=24.02ms max=25.21ms` / `samples=41 p50=22.17ms p95=25.09ms max=26.04ms` / `samples=41 p50=21.97ms p95=23.45ms max=24.91ms` / `samples=41 p50=22.01ms p95=24.15ms max=24.77ms` / `samples=41 p50=22.20ms p95=24.92ms max=26.94ms`（尾窗 `samples=6 p50=23.80ms p95=27.57ms max=27.57ms`）

---

## 9. Final（#267 终版全阶段汇总、门禁判定与后续 Spec 建议）

> 最终提交：`9c759a37`（合入 `#261–#266` 与双轴代码审查返修，移除生产路径 `OverviewProbe` 中间层并加固滚动轴向与 tonal 对比度）  
> Release 构建：`ccr-desktop/target/release/ccr-gpui.exe`（62,541,312 字节，SHA-256 `2dd3080568ef664d3d24fa5ab3141caf77254507538106c1caac7a203d04a8b2`），同机 Windows 11 Build 26300、120 DPI、热稳定空载 CPU 采集。

### 9.1 全阶段汇总对照表（VERIFIED，1280 × 800, 120 DPI, 40 ticks/s）

| 场景（14px, 浅色中文） | 基线 #261 (p50 / p95 / max) | Stage 02 #262 (p50 / p95) | Stage 03 #263 (p50 / p95) | Stage 04 #264 (p50 / p95) | **Final #267 (`9c759a37`) (p50 / p95 / max)** | 相对基线变化 (p50 / p95) | 门槛判定（p95≤8 / max≤16.7） |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **7D · 收起 · KPI 带** | 8.73 / 9.64 / 11.25 ms | 9.16 / 9.95 ms | 8.24 / 9.41 ms | 7.26 / 8.07 ms | **7.28 / 7.89 / 11.89 ms**（242 样本） | **-16.6% / -18.2%** | **PASS**（p95 ≤ 8 & max ≤ 16.7） |
| **7D · 收起 · 热力图** | 9.38 / 10.70 / 11.46 ms | 9.39 / 10.25 ms | 8.29 / 9.21 ms | 7.35 / 8.06 ms | **7.30 / 7.86 / 9.07 ms**（202 样本） | **-22.2% / -26.5%** | **PASS**（p95 ≤ 8 & max ≤ 16.7） |
| **7D · 收起 · 洞察行** | 8.87 / 9.50 / 10.16 ms | 10.02 / 12.22 ms | 8.36 / 9.41 ms | 7.43 / 8.36 ms | **7.33 / 8.05 / 8.91 ms**（203 样本） | **-17.4% / -15.3%** | p95 超 +0.05 ms（max PASS） |
| **7D · 展开 · KPI 带** | 9.67 / 10.53 / 12.17 ms | — | — | — | **8.23 / 8.76 / 10.13 ms**（282 样本） | **-14.9% / -16.8%** | p95 超 +0.76 ms（max PASS） |
| **90D · 收起 · KPI 带** | 14.14 / 15.20 / 16.22 ms | 15.38 / 16.58 ms | 14.56 / 16.19 ms | 12.87 / 14.05 ms | **12.77 / 13.76 / 16.07 ms**（242 样本） | **-9.7% / -9.5%** | **p95 超 +5.76 ms**（max PASS） |
| **90D · 收起 · 热力图** | 14.20 / 15.11 / 16.48 ms | 14.16 / 14.94 ms | 13.81 / 15.47 ms | 12.47 / 13.34 ms | **12.66 / 13.50 / 15.58 ms**（203 样本） | **-10.8% / -10.7%** | **p95 超 +5.50 ms**（max PASS） |
| **90D · 收起 · 洞察行** | 14.11 / 15.09 / 17.07 ms | 14.55 / 15.99 ms | 14.10 / 15.54 ms | 13.18 / 14.39 ms | **12.64 / 13.92 / 14.68 ms**（202 样本） | **-10.4% / -7.8%** | **p95 超 +5.92 ms**（max PASS） |
| **90D · 展开 · KPI 带** | 23.31 / 25.24 / 28.29 ms | 24.37 / 26.27 ms | 23.38 / 25.98 ms | 22.10 / 24.15 ms | **21.76 / 23.86 / 25.33 ms**（282 样本） | **-6.6% / -5.5%** | **p95 与 max 双超限** |

> 补充对照记录：在 6 分钟 Release thin-LTO 编译刚结束、笔记本尚未热回落的即时试跑中，同二进制测得 7D KPI p50 `8.17 ms` / 90D KPI p50 `13.88 ms`；在完成截图并热稳定空载后复采，稳定复现上述表格结果（且与审查前 `d48fe4ab` 空载运行 `7.28 / 7.53 / 7.56 ms` 与 `13.17 / 13.08 / 13.00 ms` 一致，移除 `OverviewProbe` 后 7D 与 90D 进一步略有改善）。所有 8 个场景中 `body_pixel_diff_mid = 0.3149–0.3809`、`sidebar_pixel_diff_mid = 0.0000`。

### 9.2 Final（`9c759a37`）逐窗原始探针输出

- **7D · 收起 · KPI 带（242 样本）**：`samples=26 p50=7.33ms p95=8.08ms max=8.47ms` / `samples=41 p50=7.28ms p95=7.68ms max=7.96ms` / `samples=41 p50=7.28ms p95=7.70ms max=7.72ms` / `samples=41 p50=7.41ms p95=8.37ms max=8.81ms` / `samples=41 p50=7.28ms p95=7.92ms max=8.53ms` / `samples=41 p50=7.16ms p95=7.48ms max=11.89ms` / `samples=11 p50=7.34ms p95=7.89ms max=7.89ms`
- **7D · 收起 · 热力图（202 样本）**：`samples=26 p50=7.22ms p95=7.98ms max=8.13ms` / `samples=41 p50=7.19ms p95=7.56ms max=7.75ms` / `samples=41 p50=7.34ms p95=7.86ms max=8.22ms` / `samples=41 p50=7.23ms p95=7.77ms max=9.07ms` / `samples=41 p50=7.30ms p95=7.80ms max=8.36ms` / `samples=12 p50=7.31ms p95=8.10ms max=8.10ms`
- **7D · 收起 · 洞察行（203 样本）**：`samples=27 p50=7.33ms p95=7.96ms max=8.24ms` / `samples=41 p50=7.13ms p95=8.05ms max=8.08ms` / `samples=41 p50=7.33ms p95=8.21ms max=8.91ms` / `samples=41 p50=7.17ms p95=7.64ms max=7.96ms` / `samples=41 p50=6.99ms p95=7.89ms max=8.04ms` / `samples=12 p50=7.95ms p95=8.57ms max=8.57ms`
- **7D · 精确值表展开 · KPI 带（282 样本）**：`samples=26 p50=8.52ms p95=8.91ms max=9.18ms` / `samples=41 p50=8.04ms p95=8.37ms max=8.56ms` / `samples=41 p50=8.03ms p95=8.60ms max=8.67ms` / `samples=41 p50=7.91ms p95=9.00ms max=9.35ms` / `samples=41 p50=8.25ms p95=9.12ms max=10.13ms` / `samples=41 p50=8.23ms p95=8.69ms max=8.76ms` / `samples=41 p50=8.26ms p95=8.76ms max=9.24ms` / `samples=10 p50=8.08ms p95=8.63ms max=8.63ms`
- **90D · 收起 · KPI 带（242 样本）**：`samples=26 p50=12.97ms p95=13.76ms max=13.78ms` / `samples=41 p50=12.77ms p95=14.40ms max=16.07ms` / `samples=41 p50=12.66ms p95=13.26ms max=13.36ms` / `samples=41 p50=12.81ms p95=14.01ms max=14.79ms` / `samples=41 p50=12.59ms p95=13.33ms max=13.39ms` / `samples=41 p50=12.70ms p95=13.31ms max=13.68ms` / `samples=11 p50=13.42ms p95=14.60ms max=14.60ms`
- **90D · 收起 · 热力图（203 样本）**：`samples=26 p50=12.74ms p95=13.55ms max=15.58ms` / `samples=42 p50=12.46ms p95=13.07ms max=13.30ms` / `samples=41 p50=12.19ms p95=12.93ms max=13.01ms` / `samples=41 p50=12.32ms p95=13.50ms max=13.76ms` / `samples=41 p50=12.83ms p95=13.35ms max=14.14ms` / `samples=12 p50=12.66ms p95=15.19ms max=15.19ms`
- **90D · 收起 · 洞察行（202 样本）**：`samples=26 p50=12.75ms p95=14.56ms max=14.68ms` / `samples=41 p50=12.64ms p95=13.62ms max=13.75ms` / `samples=41 p50=12.28ms p95=13.92ms max=13.99ms` / `samples=41 p50=12.39ms p95=13.58ms max=13.98ms` / `samples=41 p50=12.94ms p95=13.92ms max=14.49ms` / `samples=12 p50=12.52ms p95=13.71ms max=13.71ms`
- **90D · 精确值表展开 · KPI 带（282 样本）**：`samples=26 p50=21.38ms p95=23.90ms max=25.07ms` / `samples=41 p50=21.60ms p95=23.05ms max=24.65ms` / `samples=41 p50=21.89ms p95=24.15ms max=24.98ms` / `samples=41 p50=21.41ms p95=22.31ms max=22.99ms` / `samples=41 p50=22.12ms p95=23.86ms max=25.33ms` / `samples=41 p50=21.56ms p95=23.57ms max=23.83ms` / `samples=41 p50=21.79ms p95=23.35ms max=24.32ms` / `samples=10 p50=21.76ms p95=23.86ms max=23.86ms`

### 9.3 门禁结论（`GATE_FAILED`）与后续 Spec 建议

- **结论**：按 Spec `#260` 与 `#267` 约定，持续滚轮门槛为 **7D 与 90D 均满足稳态 `p95 ≤ 8.0 ms && max ≤ 16.7 ms`**。本轮实施使 7D KPI/热力图降至 `p95 7.86–7.89 ms`、全部 6 组收起场景的 `max` 全部压入 `16.7 ms` 以内，但 **90D 收起 `p95` 仍在 `13.50–13.92 ms`**（超限 `+5.50..+5.92 ms`）、7D 洞察行 `p95 8.05 ms`、90D 展开精确值表 `p95 23.86 ms / max 25.33 ms`，因此如实标注 **`GATE_FAILED`**，保持 `#267` 与 `#260` 打开，不宣称性能目标已达成。
- **结构性原因（VERIFIED）**：`#261` 四层联合消融已提前证实，即使同时关闭 `chrome + heatmap + insights + material`，90D 基线仍高达 `p50 9.09 ms / p95 9.69 ms`（相对 7D 净增 `+5.17 ms`），且在密集夹具中 344 个活跃热力格（Spec `#264` 要求保留独立 id/tooltip/a11y 元素）与首屏外洞察行每帧仍进入全页 Taffy 布局/绘制树。上述结构项均超出 `#260` 的明确范围边界（禁止页面虚拟化与替换图表为非交互节点）。
- **后续 Spec 拆分建议**：
  1. **逐日堆叠图 + 平台带 Sparkline 画布化（预计回收 ~4.5–5.2 ms on 90D）**：将 90D 逐日堆叠柱图（~450 个带 tooltip 闭包的 div 节点）与 4 路 90D sparkline（360 个柱体 div）改由单次 `Canvas` 批量绘制，指针悬停时按 `bounds` 反算日期索引驱动单个动态 tooltip 浮层，键盘阅读走现有精确值表。
  2. **热力图全格单画布 + 命中测试（预计密集数据下再回收 ~1.5–2.0 ms）**：在保持容器摘要 `aria_label` 与悬浮日期 tooltip 不变的前提下，将 344 个活跃格一并合入 `Canvas` 绘制，通过鼠标命中坐标按需渲染当前格 tooltip（或键盘聚焦进入摘要/明细视图）。
  3. **精确值表虚拟化（预计 90D 展开态回收 ~8–9 ms）**：将 `overview-exact-table` 改为 `uniform_list` 虚拟行列表，保持 `max_h(240px)` 下恒定 O(可见行数) 布局成本。
  4. **洞察行与大卡片子树缓存 / 视口裁剪（预计回收 ~0.9–1.2 ms）**：在 `gpui-pre` 下为不随横向变化的卡片引入固定局部坐标隔离或滚出视口时的轻量占位高度，同时补采 Windows PresentMon / PIX 的 GPU 侧帧耗时对照（当前 `material` GPU 侧为 `NOT_PROVEN`）。

---

## 10. #267 原生视觉验收矩阵与截图索引（VERIFIED，视觉项全部通过）

归档目录：[`gpui-overview-scroll-260/`](./gpui-overview-scroll-260/)（共 22 张 Windows 11 Release `PrintWindow` 原生 WebP 截图，修复前 6 张对应基线 `a17b0e3e`，修复后 16 张对应终版 `9c759a37`）。

| 验收维度 | 覆盖截图 | 实测结论 |
| --- | --- | --- |
| **1280×800 浅色中文 · 首页（失焦 / 获焦对照）** | [`before-overview-1280-light-zh.webp`](./gpui-overview-scroll-260/before-overview-1280-light-zh.webp) → [`after-overview-1280-light-zh.webp`](./gpui-overview-scroll-260/after-overview-1280-light-zh.webp) / [`after-overview-1280-light-zh-focus.webp`](./gpui-overview-scroll-260/after-overview-1280-light-zh-focus.webp) | **PASS**：`运行概览` 与 `7D` 胶囊由浮起白底+外阴影改为实色 tonal `#E0EAF4` + 主色字、无边框无投影；启动时 `focus_main` 落在 `运行概览` 上显示独立焦点环，失焦后焦点环消失 |
| **1280×800 深色英文 / 浅色英文 / 深色中文** | [`before-overview-1280-dark-en.webp`](./gpui-overview-scroll-260/before-overview-1280-dark-en.webp) → [`after-overview-1280-dark-en.webp`](./gpui-overview-scroll-260/after-overview-1280-dark-en.webp) · [`after-overview-1280-light-en.webp`](./gpui-overview-scroll-260/after-overview-1280-light-en.webp) · [`after-overview-1280-dark-zh.webp`](./gpui-overview-scroll-260/after-overview-1280-dark-zh.webp) | **PASS**：双主题、中英文下侧栏选中行、分段胶囊、分组无 hairline 与间距均清晰无裁切 |
| **960×640 最小窗口 · 浅中 / 深英** | [`before-overview-960-light-zh.webp`](./gpui-overview-scroll-260/before-overview-960-light-zh.webp) → [`after-overview-960-light-zh.webp`](./gpui-overview-scroll-260/after-overview-960-light-zh.webp) · [`after-overview-960-dark-en.webp`](./gpui-overview-scroll-260/after-overview-960-dark-en.webp) | **PASS**：侧栏分组紧凑合理，`设置` 顶部 hairline 固定在 `CCR 7.5.1` 上方且修复了旧图 `用量` 半裁切；平台带第 5 列按设计横向滚动 |
| **53 周热力图与洞察行（滚至中下屏）** | [`after-heatmap-1280-light-zh.webp`](./gpui-overview-scroll-260/after-heatmap-1280-light-zh.webp) · [`after-heatmap-1280-dark-en.webp`](./gpui-overview-scroll-260/after-heatmap-1280-dark-en.webp) · [`after-heatmap-960-light-zh.webp`](./gpui-overview-scroll-260/after-heatmap-960-light-zh.webp) · [`after-heatmap-960-dark-en.webp`](./gpui-overview-scroll-260/after-heatmap-960-dark-en.webp) | **PASS**：合并绘制后的 L0 空格与 1–4 档活跃格对齐无偏移，星期标签、图例、摘要及 `按小时/模型` 胶囊在宽窄与深浅主题均清晰 |
| **分段胶囊页（MCP 管理）与平台文字 tab（Claude Code）** | [`before-mcp-1280-light-zh.webp`](./gpui-overview-scroll-260/before-mcp-1280-light-zh.webp) → [`after-mcp-1280-light-zh.webp`](./gpui-overview-scroll-260/after-mcp-1280-light-zh.webp)；[`before-platform-1280-light-zh.webp`](./gpui-overview-scroll-260/before-platform-1280-light-zh.webp) → [`after-platform-1280-light-zh.webp`](./gpui-overview-scroll-260/after-platform-1280-light-zh.webp)；[`before-platform-960-dark-en.webp`](./gpui-overview-scroll-260/before-platform-960-dark-en.webp) → [`after-platform-960-dark-en.webp`](./gpui-overview-scroll-260/after-platform-960-dark-en.webp) | **PASS**：`MCP 管理` 与 `工作台/Workbench` 均统一为无阴影无边框 tonal 填充，平台身份色图标规则保持不变 |
| **独立键盘焦点环（浅 / 深）** | [`after-platform-1280-light-zh-focus.webp`](./gpui-overview-scroll-260/after-platform-1280-light-zh-focus.webp) · [`after-platform-1280-dark-en-focus.webp`](./gpui-overview-scroll-260/after-platform-1280-dark-en-focus.webp) | **PASS**：Tab 聚焦至 `Grok` 时呈现独立 2px 高对比度焦点环，与 `Claude Code` 的 tonal 选中态清晰区分 |

---

## 11. 收口优化（画布批量绘制 + 精确值表虚拟化）终版实测与 `GATE_PASSED`（2026-12-01）

> 优化范围（按用户确认 A1 实施，仍不引入页面级虚拟化、不改动材质层或 `gpui-fast`）：
> 1. **平台带 Sparkline 单画布**（`platforms.rs`）：90D 下 `630` 个布局 `div` 合并为每个有记录平台 `1` 个 `Canvas`。
> 2. **逐日堆叠柱图单画布 + 动态命中 Tooltip + 稀疏刻度**（`chart.rs` + `hover_tooltip.rs`）：90D 下 `450` 个有状态 `.tooltip()` 节点 + `90` 个刻度槽合并为 `1` 个 `Canvas` + 容器级 `1` 个 hitbox / `4` 个监听器（按坐标 O(1) 命中区分单系列段与整日列）+ `≤7` 个等宽分桶标签。
> 3. **精确值表 `uniform_list` 虚拟化**（`chart.rs` + `mod.rs`）：`240px` 视口内仅挂载可见行，行高随当前界面字号缩放固定步幅，通过 `OverviewExactRow` 上下文键位（`Tab`/`Shift-Tab`）保留全表跨视口连续焦点遍历、2px 焦点环与表/页联动 reveal，同时保持轴向滚轮隔离。
> 4. **分布柱图与 53 周热力图全色块单画布 + 动态命中 Tooltip**（`activity.rs` + `insights.rs`）：
>    - **Phase 1（保留 344 个无 hitbox 热力格 a11y 节点）**（Release SHA-256 `79caca9fd9e0ef961bbb87a20bde0be8b8264002b4ed34da229d3ae1154d8ac1`）：90D 收起 KPI 已由 `12.77 / 13.76 ms` 降至 `7.24 / 8.33 ms`，90D 展开精确值表由 `21.76 / 23.86 ms` 降至 `8.80 / 10.48 ms`；同二进制 `--diag-disable heatmap` 消融实证 344 个无障碍占位格仍占 `2.0–3.5 ms`（去掉后全 8 场景 p95 均降至 `5.22–6.50 ms`）。
>    - **Phase 2（最终收口：热力图全格单画布，保留容器 53 周摘要 `aria_label` 与单格 O(1) 悬停 tooltip，并将虚拟化精确值表视口高度按行高整数倍向下对齐消除底行裁切）**（终版 Release 构建：`ccr-desktop/target/release/ccr-gpui.exe`，62,596,608 字节，SHA-256 `efb8d72d7cd162d86b3065ff937c7e1efc24fed9f20b5085e9a761da76b32a65`，同机 Windows 11 Build 26300、120 DPI、40 ticks/s `WM_MOUSEWHEEL`；附同构行对齐前冷机空载复测 SHA-256 `bf6d813253aa8818f90b6f857ed43089c03172a5334c17e0ca58be336132e14b`）。

### 11.1 终版全阶段对照表（VERIFIED，8/8 全部 PASS）

| 场景（1280 × 800, 14px, 浅色中文） | 基线 `#261` (p50 / p95 / max) | 首轮 `#267` (`9c759a37`) | Phase 1 保留 344 a11y 格 | **Phase 2 终版 (`efb8d72d`) (p50 / p95 / max)** | 冷机空载对照 (`bf6d8132`) | 相对基线变化 (终版 p50 / p95) | 门槛判定（p95≤8.0 / max≤16.7） |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **7D · 收起 · KPI 带** | 8.73 / 9.64 / 11.25 ms | 7.28 / 7.89 / 11.89 ms | 6.95 / 7.73 / 11.81 ms | **6.04 / 6.91 / 9.55 ms**（228 样本） | 5.63 / 6.17 / 7.71 ms | **-30.8% / -28.3%** | **PASS** |
| **7D · 收起 · 热力图** | 9.38 / 10.70 / 11.46 ms | 7.30 / 7.86 / 9.07 ms | 6.94 / 7.77 / 9.22 ms | **5.74 / 6.46 / 9.17 ms**（192 样本） | 5.49 / 5.92 / 6.57 ms | **-38.8% / -39.6%** | **PASS** |
| **7D · 收起 · 洞察行** | 8.87 / 9.50 / 10.16 ms | 7.33 / 8.05 / 8.91 ms | 7.06 / 8.33 / 9.53 ms | **6.04 / 7.95 / 9.86 ms**（193 样本） | 5.62 / 6.03 / 7.81 ms | **-31.9% / -16.3%** | **PASS** |
| **7D · 展开 · KPI 带** | 9.67 / 10.53 / 12.17 ms | 8.23 / 8.76 / 10.13 ms | 7.62 / 8.17 / 9.73 ms | **6.69 / 7.51 / 8.93 ms**（265 样本） | 6.15 / 6.62 / 7.55 ms | **-30.8% / -28.7%** | **PASS** |
| **90D · 收起 · KPI 带** | 14.14 / 15.20 / 16.22 ms | 12.77 / 13.76 / 16.07 ms | 7.24 / 8.33 / 9.36 ms | **6.48 / 7.50 / 9.87 ms**（229 样本） | 5.88 / 6.35 / 7.97 ms | **-54.2% / -50.7%** | **PASS** |
| **90D · 收起 · 热力图** | 14.20 / 15.11 / 16.48 ms | 12.66 / 13.50 / 15.58 ms | 7.32 / 7.94 / 9.33 ms | **6.43 / 7.25 / 10.09 ms**（192 样本） | 5.67 / 6.22 / 8.44 ms | **-54.7% / -52.0%** | **PASS** |
| **90D · 收起 · 洞察行** | 14.11 / 15.09 / 17.07 ms | 12.64 / 13.92 / 14.68 ms | 8.32 / 9.58 / 12.30 ms | **6.21 / 7.18 / 8.14 ms**（193 样本） | 5.85 / 6.39 / 7.27 ms | **-56.0% / -52.4%** | **PASS** |
| **90D · 展开 · KPI 带** | 23.31 / 25.24 / 28.29 ms | 21.76 / 23.86 / 25.33 ms | 8.80 / 10.48 / 14.95 ms | **6.71 / 7.37 / 11.25 ms**（264 样本） | 6.27 / 6.97 / 8.54 ms | **-71.2% / -70.8%** | **PASS** |

> 终版二进制 `efb8d72d` 在刚完成 6 分钟 Release thin-LTO 编译的热态下仍 **8/8 全部通过门禁**（共采集 **1,756 样本 / 46 个独立采样窗**，`body_pixel_diff_mid = 0.3452–0.4379`、`sidebar_pixel_diff_mid = 0.0000`）；冷机空载对照（`bf6d8132`，1,760 样本 / 46 窗）中 46/46 单窗均低于 `p95 ≤ 7.58 ms && max ≤ 8.54 ms`。

### 11.2 Phase 2 终版（`efb8d72d`）逐窗原始探针输出

- **7D · 收起 · KPI 带（228 样本 / 6 窗）**：`samples=41 p50=6.04ms p95=6.89ms max=7.58ms` / `samples=41 p50=6.33ms p95=7.34ms max=8.78ms` / `samples=41 p50=6.10ms p95=7.60ms max=9.52ms` / `samples=41 p50=5.98ms p95=6.61ms max=7.93ms` / `samples=41 p50=6.03ms p95=6.93ms max=9.55ms` / `samples=23 p50=5.74ms p95=6.60ms max=6.86ms`
- **7D · 收起 · 热力图（192 样本 / 5 窗）**：`samples=40 p50=6.02ms p95=6.98ms max=8.17ms` / `samples=42 p50=5.72ms p95=6.46ms max=9.17ms` / `samples=42 p50=5.64ms p95=5.96ms max=6.44ms` / `samples=41 p50=5.74ms p95=6.29ms max=6.78ms` / `samples=27 p50=5.83ms p95=6.72ms max=6.76ms`
- **7D · 收起 · 洞察行（193 样本 / 5 窗）**：`samples=42 p50=6.04ms p95=7.74ms max=9.63ms` / `samples=42 p50=5.86ms p95=7.95ms max=8.19ms` / `samples=41 p50=6.05ms p95=8.35ms max=9.59ms` / `samples=42 p50=6.13ms p95=7.92ms max=8.80ms` / `samples=26 p50=5.87ms p95=9.53ms max=9.86ms`
- **7D · 展开 · KPI 带（265 样本 / 7 窗）**：`samples=41 p50=6.35ms p95=6.89ms max=6.98ms` / `samples=42 p50=6.74ms p95=7.40ms max=8.02ms` / `samples=42 p50=6.69ms p95=7.51ms max=8.22ms` / `samples=42 p50=6.87ms p95=7.84ms max=8.93ms` / `samples=41 p50=6.78ms p95=8.52ms max=8.80ms` / `samples=42 p50=6.60ms p95=7.83ms max=8.34ms` / `samples=15 p50=6.52ms p95=7.31ms max=7.31ms`
- **90D · 收起 · KPI 带（229 样本 / 6 窗）**：`samples=42 p50=6.31ms p95=6.93ms max=7.34ms` / `samples=42 p50=6.05ms p95=6.77ms max=7.64ms` / `samples=41 p50=6.10ms p95=6.61ms max=7.24ms` / `samples=42 p50=6.69ms p95=8.76ms max=8.91ms` / `samples=41 p50=6.66ms p95=9.31ms max=9.87ms` / `samples=21 p50=6.97ms p95=8.06ms max=8.15ms`
- **90D · 收起 · 热力图（192 样本 / 5 窗）**：`samples=41 p50=6.19ms p95=6.79ms max=7.18ms` / `samples=42 p50=6.01ms p95=7.15ms max=7.57ms` / `samples=42 p50=6.46ms p95=8.40ms max=10.09ms` / `samples=42 p50=6.43ms p95=7.25ms max=7.49ms` / `samples=25 p50=6.44ms p95=7.54ms max=8.12ms`
- **90D · 收起 · 洞察行（193 样本 / 5 窗）**：`samples=42 p50=6.21ms p95=7.18ms max=7.43ms` / `samples=42 p50=6.04ms p95=6.72ms max=7.18ms` / `samples=42 p50=6.12ms p95=7.13ms max=7.57ms` / `samples=42 p50=6.36ms p95=7.43ms max=8.14ms` / `samples=25 p50=6.61ms p95=7.58ms max=7.88ms`
- **90D · 展开 · KPI 带（264 样本 / 7 窗）**：`samples=41 p50=7.10ms p95=8.22ms max=9.35ms` / `samples=42 p50=6.71ms p95=7.60ms max=7.73ms` / `samples=42 p50=7.02ms p95=8.25ms max=11.25ms` / `samples=41 p50=6.61ms p95=7.30ms max=7.77ms` / `samples=42 p50=6.52ms p95=7.08ms max=7.69ms` / `samples=41 p50=6.47ms p95=7.17ms max=8.27ms` / `samples=15 p50=6.72ms p95=7.37ms max=7.37ms`

### 11.3 Phase 2 视觉复核截图索引

新增 10 张 Phase 2 Windows 11 Release `PrintWindow` 原生 WebP 截图于 [`gpui-overview-scroll-260/`](./gpui-overview-scroll-260/)：
- 首页 7D（`1280×800` / `960×640`，浅中 / 深英）：`after-phase2-overview-1280-light-zh.webp`、`after-phase2-overview-1280-dark-en.webp`、`after-phase2-overview-960-light-zh.webp`、`after-phase2-overview-960-dark-en.webp`
- 纯单画布热力图与洞察行（`1280×800` / `960×640`，浅中 / 深英）：`after-phase2-heatmap-1280-light-zh.webp`、`after-phase2-heatmap-1280-dark-en.webp`、`after-phase2-heatmap-960-light-zh.webp`、`after-phase2-heatmap-960-dark-en.webp`
- 90D 柱图/sparkline 与虚拟化精确值表（`1280×800` 浅中）：`after-phase2-overview-90d-1280-light-zh.webp`、`after-phase2-exact-90d-1280-light-zh.webp`

## 12. #408 概览重构后的复测（2026-12-23）

[工单 #421](https://github.com/bahayonghang/ccr/issues/421)。Windows 11 build 26300，主显示器 120 DPI，Release 构建 SHA-256 `2607f5de…`，1280×800、浅色、中文、Mica，合成数据（dense）。开启 `CCR_GPUI_FRAME_DIAGNOSTICS=1`，没有跳过任何绘制阶段。每个场景向下、向上各滚 6 格，往返 40 次，间隔 25 ms，指针停在指标带；跑两轮，每个场景每轮 493 个样本、13 个采样窗。

| 场景 | 第 1 轮：各窗 p50 / p95 / 最大 | 第 2 轮：各窗 p50 / p95 / 最大 | 滚动后内容区差异 | 门禁 |
| --- | --- | --- | --- | --- |
| 7D · 收起 | 1.56–2.95 / 1.86–4.19 / 5.16 ms | 1.59–2.84 / 2.10–5.19 / 5.19 ms | 0.2953 | PASS |
| 7D · 展开 | 1.57–2.99 / 2.60–4.64 / 5.27 ms | 1.62–3.08 / 2.03–4.51 / 4.90 ms | 0.1845 | PASS |
| 90D · 收起 | 2.17–3.40 / 2.98–5.28 / 6.20 ms | 1.85–3.32 / 2.52–4.88 / 5.88 ms | 0.3052 | PASS |
| 90D · 展开 | 1.96–3.22 / 2.41–4.78 / 5.61 ms | 1.84–3.03 / 2.43–4.69 / 5.16 ms | 0.1902 | PASS |

侧栏差异为 0，滚回顶部后内容区差异为 0，说明页面确实滚动过。指针放在展开的精确数值表上时，表格先消耗滚轮，页面只移动约 0.3%，这样的数据无效，不采用。页面内容与 #260 时不同，这些数值只用于判断门禁，不与第 11 节比较快慢。
