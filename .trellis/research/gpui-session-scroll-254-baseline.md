# GPUI Agent 会话转录区滚动性能基线与根因验证（#254 / #257）

> 关联 Spec：[Spec #254](https://github.com/bahayonghang/ccr/issues/254) · Ticket：[会话滚动 01 #257](https://github.com/bahayonghang/ccr/issues/257)  
> 阶段：修复前基线（Pre-fix Baseline）· 采集类型：**Windows 11 原生 Release 实测** + Headless 布局矩阵辅证

---

## 1. 基准环境与构建元数据

| 项目 | 实测值 |
| --- | --- |
| 操作系统 | Windows 11 专业版 `10.0.26300` (Build 26300) |
| CPU | Intel(R) Core(TM) Ultra 9 275HX |
| GPU / 驱动 | NVIDIA GeForce RTX 5090 Laptop GPU (`32.0.16.2140`) / Intel(R) Graphics (`32.0.101.6733`) |
| 主显示器 / DPI | 2560 × 1440 物理像素（2048 × 1152 逻辑像素），120 DPI（1.25× 缩放） |
| 窗口尺寸（主基线） | 1280 × 800 逻辑像素（客户区 1600 × 1000 物理像素，120 DPI） |
| 窗口尺寸（E5 复现） | 1280 × 640 / 960 × 640 逻辑像素（1600 × 800 / 1200 × 800 物理像素，120 DPI，20px 界面字号） |
| GPUI 后端 | `gpui-kit =0.7.3` → 实际启用 `gpui-pre =0.3.9` + `gpui-pre-windows =0.3.9`（`gpui-fast` 仅存在于锁文件可选依赖中未启用；`gpui-pre 0.3.9` 的 `elements/div.rs:3339-3385` 与 `elements/list.rs:1601-1614` 与 E1/E5 描述机制完全一致） |
| 基准基线提交 | `89945619`（分支 `perf/session-transcript-scroll`，叠加 #257 探针与 fixture 代码） |
| Release 二进制 | `ccr-desktop/target/release/ccr-gpui.exe`（62,535,680 字节，thin LTO，`codegen-units = 1`） |
| Release SHA-256 | `5f053881a3a3573c0e8388f7f6cc1dcaf4a6396c02f68ed5b56ec6251bba4bb3` |
| 滚动输入方式 | 原生 Win32 `PostMessageW(hwnd, WM_MOUSEWHEEL, ±120 << 16, screen_xy)`，间隔 25 ms（40 ticks/s），上下循环持续滚轮输入；每阶段由 `PrintWindow` 客户区截图与区域像素变化率核验确实发生滚动 |
| 测试模式区分 | 第 4、5 节所有帧耗时数据均为 **Windows 原生 Release 窗口实测**；第 6 节 E5 同时给出 **Headless GPUI 矩阵** 与 **原生 Release 窗口截图/像素差验证** |

---

## 2. 帧耗时诊断探针（`CCR_GPUI_FRAME_DIAGNOSTICS`）

### 2.1 设计与零开销边界

实现文件：[`ccr-desktop/src/frame_diagnostics.rs`](../../ccr-desktop/src/frame_diagnostics.rs)，挂载点：[`ccr-desktop/src/shell/mod.rs`](../../ccr-desktop/src/shell/mod.rs) 与 [`ccr-desktop/src/lib.rs`](../../ccr-desktop/src/lib.rs)。

- **环境变量**：`CCR_GPUI_FRAME_DIAGNOSTICS`（与 [`ccr-desktop/src/theme.rs`](../../ccr-desktop/src/theme.rs) 中的 `CCR_GPUI_FONT_DIAGNOSTICS` 保持同一命名与 stderr 输出风格）。
- **默认关闭**：未设置或为 `""` / `"0"` / `"false"` / `"off"` 时关闭；开关结果经 `OnceLock<bool>` 进程级缓存。
- **关闭态零额外开销**：`Shell::render` 仅执行一次缓存读取，`begin_frame()` 返回 `None`，不读取时钟、不附加探针节点、不分配样本缓冲、不加锁、不写 stderr。
- **开启态采样口径**：
  - 起点：`Shell::render` 入口处 `Instant::now()`；
  - 终点：作为 `ccr-shell` 最后一个子元素挂载的 `.absolute().size_0()` 无 hitbox 尾随 `canvas` 的 `paint` 回调；
  - 覆盖范围：完整单帧 CPU 绘制链路（`Shell::render` → `InsightsView::render` 等全部子视图 → `request_layout` 与文本整形/折行 → Taffy `compute_layout` → `prepaint` → `paint`），不含帧间空闲等待与 vsync 睡眠；
  - 统计周期：每满 `1.0s` 或样本数达 `512` 帧时向 stderr 输出一行，进程退出时调用 `frame_diagnostics::flush()` 刷出尾部样本；分位数采用与 `ccr_app::monitoring::LatencyWindow` 一致的 nearest-rank 算法。
- **隐私边界**：stderr 仅输出固定 ASCII 统计行，不含任何会话正文、会话 ID、文件路径或凭据：

```text
CCR native frame timing: samples=14 p50=75.55ms p95=82.93ms max=82.93ms
```

> 同步小改：[`ccr-desktop/src/theme.rs`](../../ccr-desktop/src/theme.rs) 在 `apply_typography` 应用偏好字体后也复用 `log_font_diagnostics`，以便配合 `CCR_GPUI_FONT_DIAGNOSTICS=1` 在字体 A/B 中直接证明偏好加载后的真实解析字体。

### 2.2 复现与运行命令

1. **构建 Release 二进制**（在仓库根或 `ccr-desktop/` 下运行）：

```powershell
just gpui-build
```

2. **生成隔离的重会话 fixture 目录**（绝对路径须位于个人 HOME / 仓库跟踪目录之外的空目录或新目录）：

```powershell
# A 组：系统 UI 字体（默认 14px，1280x800，100 条左侧会话列表）
$env:CCR_HEAVY_SESSION_FIXTURE_ROOT = "<abs-temp-dir>\heavy-sys"
$env:CCR_HEAVY_FIXTURE_LIST_ROWS = "99"
$env:CCR_HEAVY_FIXTURE_UI_FONT = ""
$env:CCR_HEAVY_FIXTURE_UI_SIZE = "14"
$env:CCR_HEAVY_FIXTURE_WIDTH = "1280"
$env:CCR_HEAVY_FIXTURE_HEIGHT = "800"
$env:CCR_HEAVY_FIXTURE_LANG = "zh"
cd ccr-desktop
python scripts/desktop.py cargo test --locked --lib features::insights::sessions::heavy_fixture::tests::prepare_native_heavy_session_fixture -- --ignored --nocapture

# B 组：CJK 可变衬线字体（仅替换目录与 CCR_HEAVY_FIXTURE_UI_FONT）
$env:CCR_HEAVY_SESSION_FIXTURE_ROOT = "<abs-temp-dir>\heavy-cjk-vf"
$env:CCR_HEAVY_FIXTURE_UI_FONT = "Source Han Serif SC VF"
python scripts/desktop.py cargo test --locked --lib features::insights::sessions::heavy_fixture::tests::prepare_native_heavy_session_fixture -- --ignored --nocapture
```

3. **开启探针运行原生 Release 二进制**（使用 `fixture.json` 中的 5 个路径）：

```powershell
$env:CCR_GPUI_FRAME_DIAGNOSTICS = "1"
$env:CCR_GPUI_FONT_DIAGNOSTICS = "1"
.\ccr-desktop\target\release\ccr-gpui.exe `
  --fixture-profiles "<fixture-root>\profiles.toml" `
  --fixture-registry "<fixture-root>\config.toml" `
  --insights-usage-root "<fixture-root>\usage" `
  --insights-archive-db "<fixture-root>\archive.db" `
  --insights-provider-home "<fixture-root>\home"
```

---

## 3. 合成重会话 Fixture 结构与复用 API

实现文件：[`ccr-desktop/src/features/insights/sessions/heavy_fixture.rs`](../../ccr-desktop/src/features/insights/sessions/heavy_fixture.rs)（`#[cfg(test)]` 下编译，零生产包体积影响）。

### 3.1 合成数据构成（无任何真实用户数据）

| 维度 | 规格 |
| --- | --- |
| 主重会话文件 | `home/.codex/sessions/2026/11/06/rollout-000-heavy.jsonl`（最新时间戳，固定位于列表第 0 行） |
| 总消息数 / 首页消息数 | 120 条（20 条更早分页消息 `ordinal 0..20` + 首页 100 条 `ordinal 20..120`，满足 `has_older == true`） |
| 首页正文总载荷 | **1,573,039 字节（1.50 MiB）**，共 **9,517 行**（显式换行；在 384px 宽 pane 折行后 > 20,000 视觉行） |
| 6 条超长消息（逼近 256 KiB） | 位于首页索引 `3, 18, 35, 55, 75, 92`（`ordinal 23, 38, 55, 75, 95, 112`），目标大小分别为 220 / 235 / 245 / 250 / 240 / 268 KiB；其中索引 `92` 经 `clip_utf8` 截断至 `<= 256 KiB` 且 `clipped == true` |
| 8 条中等长度消息 | 位于首页索引 `8, 24, 42, 50, 62, 70, 82, 88`，行数 24～120 行（约 2.8～14.6 KiB），供 #259 评估折叠阈值 |
| 86 条短消息 | 混合 `user` / `assistant` / `tool` 角色的中英文双语合成消息（2～6 行，180～600 B），首条 `[synthetic-msg-020]` 与末条 `[synthetic-msg-119]` 便于虚拟化测试断言 |
| 兄弟对照会话 | 可配置 `extra_list_sessions`（原生基准设为 `99`，与重会话共组成 **100 行** 左侧列表供连续滚动对照；单测可传 `2` 保持毫秒级构建） |
| 隔离配置与偏好 | 自动生成空 `profiles.toml` / `config.toml` / `usage/`、真实迁移并索引的 `archive.db`、`fixture.json` 及可选 `desktop-gpui/preferences.json` |

### 3.2 供 #258 / #259 复用的 Rust API

```rust
// 在 ccr-desktop/src/features/insights/sessions/tests.rs 中直接导入：
let (_root, owner, services, info) = super::heavy_fixture::build_in_tempdir(2);
// info 字段：
// - heavy_archive_id: String
// - sibling_archive_ids: Vec<String>
// - page_message_count: usize (= 100)
// - total_message_count: usize (= 120)
// - first_page_ordinal_range: (u32, u32) (= (20, 119))
// - long_message_ordinals: Vec<u32> (= [23, 38, 55, 75, 95, 112])
// - clipped_ordinal: u32 (= 112)
// - page_total_bytes / page_total_lines
```

---

## 4. 修复前 Windows Release 基线与界面字体 A/B 实测

所有数据来自同机同一 Release 二进制（SHA-256 `5f053881...`）、同一 100 条重会话 + 100 行列表 fixture、1280 × 800 逻辑像素（120 DPI）、40 ticks/s 连续滚轮输入。

### 4.1 汇总对照表（A：系统 UI 字体 vs B：CJK 可变衬线字体）

| 场景（1280 × 800, 14px, 中文） | A：系统 UI 字体 (`Segoe UI` + `Microsoft YaHei UI`) | B：CJK 可变衬线 (`Source Han Serif SC VF`) | 对比 / 观察 |
| --- | --- | --- | --- |
| 解析字体证明 (`CCR_GPUI_FONT_DIAGNOSTICS=1`) | `requested=Segoe UI, resolved=Segoe UI` | `requested=Source Han Serif SC VF, resolved=Source Han Serif SC VF` | 两端均实证命中目标字体 |
| **对照 1：左侧会话列表（右 pane 空态，`uniform_list`）** | **p50 3.25–3.40 ms**（稳态中位 **3.28 ms**）<br>**p95 3.56–3.85 ms**（228 样本 / 6 窗，像素变化 35.9%） | **p50 3.07–3.44 ms**（稳态中位 **3.26 ms**）<br>**p95 3.62–4.00 ms**（227 样本 / 6 窗，像素变化 30.0%） | **两种字体几乎无差异（~3.3 ms，>240 FPS CPU 预算）** |
| **首次打开重会话（冷帧峰值）** | 首次加载重排峰值 **796.96 ms**（复测 825.66 ms） | 首次加载重排峰值 **612.72 ms** | 均造成明显 0.6–0.8 s 卡死 |
| **对照 2：左侧会话列表（右 pane 已打开重会话）** | **p50 75.45–78.48 ms**（稳态中位 **77.66 ms**）<br>**p95 80.39–91.40 ms**（67 样本 / 6 窗，像素变化 43.3%） | **p50 94.37–146.18 ms**（中位 **99.00 ms**）<br>**p95 98.88–173.19 ms**（47 样本 / 5 窗，像素变化 38.7%） | **跨列污染**：`InsightsView` 单视图导致滚左侧列表也被迫重排/重绘右侧全部 100 条消息，暴跌 **23×–30×** |
| **目标：右侧重会话转录区持续滚轮** | **p50 72.64–77.03 ms**（稳态中位 **75.55 ms**）<br>**p95 78.86–92.66 ms**（91 样本 / 7 窗，像素变化 29.8%） | **p50 114.96–172.38 ms**（稳态 6 窗中位 **142.78 ms**）<br>**p95 160.55–275.42 ms**（50 样本 / 7 窗，像素变化 27.5%） | **主瓶颈**：A 组已慢于 60Hz 预算 **4.5×**（~13 FPS）；B 组在非虚拟化场景下再放大 **~1.9×**（~6–7 FPS，峰值 **275.42 ms**） |

### 4.2 逐窗原始探针输出（便于 #258 / #259 逐窗复核）

**Run A — 系统 UI 字体（`Segoe UI` + `Microsoft YaHei UI`）**：
- 左侧纯列表对照（空 pane，228 样本）：
  - `samples=41 p50=3.40ms p95=3.85ms max=4.17ms`
  - `samples=41 p50=3.25ms p95=3.76ms max=3.95ms`
  - `samples=41 p50=3.28ms p95=3.69ms max=3.98ms`
  - `samples=41 p50=3.27ms p95=3.56ms max=3.83ms`
  - `samples=44 p50=3.30ms p95=3.67ms max=3.75ms`
  - `samples=20 p50=2.98ms p95=3.17ms max=3.23ms`
- 打开重会话：
  - `samples=5 p50=4.01ms p95=796.96ms max=796.96ms`
- 左侧列表（右 pane 已打开重会话，67 样本）：
  - `samples=3 p50=78.48ms p95=81.58ms max=81.58ms`
  - `samples=14 p50=77.51ms p95=81.67ms max=81.67ms`
  - `samples=14 p50=75.45ms p95=80.39ms max=80.39ms`
  - `samples=14 p50=77.81ms p95=91.40ms max=91.40ms`
  - `samples=14 p50=78.22ms p95=88.34ms max=88.34ms`
  - `samples=8 p50=76.72ms p95=81.14ms max=81.14ms`
- 右侧转录区持续滚轮（91 样本）：
  - `samples=14 p50=73.42ms p95=92.66ms max=92.66ms`
  - `samples=14 p50=75.52ms p95=80.68ms max=80.68ms`
  - `samples=15 p50=72.64ms p95=78.86ms max=78.86ms`
  - `samples=14 p50=76.08ms p95=82.79ms max=82.79ms`
  - `samples=14 p50=76.20ms p95=83.75ms max=83.75ms`
  - `samples=14 p50=75.55ms p95=82.93ms max=82.93ms`
  - `samples=6 p50=77.03ms p95=79.51ms max=79.51ms`

**Run B — CJK 可变衬线字体（`Source Han Serif SC VF`）**：
- 左侧纯列表对照（空 pane，227 样本）：
  - `samples=40 p50=3.44ms p95=3.97ms max=4.82ms`
  - `samples=41 p50=3.26ms p95=4.00ms max=4.16ms`
  - `samples=41 p50=3.26ms p95=3.62ms max=3.72ms`
  - `samples=41 p50=3.28ms p95=3.74ms max=3.79ms`
  - `samples=44 p50=3.20ms p95=3.72ms max=4.48ms`
  - `samples=20 p50=3.07ms p95=3.79ms max=4.29ms`
- 打开重会话：
  - `samples=5 p50=8.50ms p95=612.72ms max=612.72ms`
- 左侧列表（右 pane 已打开重会话，47 样本）：
  - `samples=6 p50=146.18ms p95=173.19ms max=173.19ms`
  - `samples=9 p50=130.72ms p95=135.74ms max=135.74ms`
  - `samples=11 p50=99.00ms p95=120.49ms max=120.49ms`
  - `samples=12 p50=94.37ms p95=98.88ms max=98.88ms`
  - `samples=9 p50=95.65ms p95=128.55ms max=128.55ms`
- 右侧转录区持续滚轮（50 样本）：
  - `samples=9 p50=127.09ms p95=160.55ms max=160.55ms`
  - `samples=9 p50=135.75ms p95=166.46ms max=166.46ms`
  - `samples=8 p50=138.80ms p95=188.50ms max=188.50ms`
  - `samples=6 p50=172.38ms p95=275.42ms max=275.42ms`
  - `samples=8 p50=153.23ms p95=178.92ms max=178.92ms`
  - `samples=8 p50=146.75ms p95=176.31ms max=176.31ms`
  - `samples=2 p50=114.96ms p95=121.21ms max=121.21ms`

---

## 5. E6 结论（CJK 可变衬线字体）

**结论：E6 为显著放大器（VERIFIED AS AMPLIFIER，约 1.9× 稳态放大），但不是主因。**

1. **排除“仅字体导致卡顿”**：使用默认系统 UI 字体（`Segoe UI` + `Microsoft YaHei UI`）时，非虚拟化重会话转录区滚动就已经达到 **p50 ~75.6 ms / p95 ~83–93 ms（~13 FPS）**，比空白右 pane 下的左侧列表（3.3 ms）慢 **23 倍**；首次打开更是高达 **797–826 ms**。主因确认为 E1 + E2 + E3 + E4（单次滚轮触发整视图重建 100 条消息、每帧克隆 1.50 MiB 正文并全量遍历 9,517 行文本排版/字形）。
2. **确认可变衬线字体的显著放大效应**：在未虚拟化转录区上，`Source Han Serif SC VF` 将持续滚动稳态帧耗时从 **75.6 ms 推升至 142.8 ms（~1.9×）**，p95 尾部推升至 **160–275 ms（~2.1×–3.0×）**，对应体感从 ~13 FPS 恶化到 ~4–7 FPS（明显阻尼与输入堆积）。
3. **验证虚拟化收益的普适性**：在已虚拟化的左侧 `uniform_list`（空 pane，仅约 8 行可见）上，`Source Han Serif SC VF` 与系统 UI 字体同为 **~3.3 ms**。这说明只要 #258 完成消息列表虚拟化、#259 折叠超长单条消息，使单帧可见文本量回到数十行以内，用户即可在继续使用 CJK 可变衬线字体的同时保持 < 8–16 ms 的流畅滚动。

---

## 6. E5 结论（外层页面与内层容器双层滚动链）

**结论：E5 成立（VERIFIED，有明确触发条件）——默认 1280 × 800 / 14px 不触发，但较矮分栏窗或窄窗配合大字号时必然触发双层同时滚动。**

### 6.1 代码根因

- 外层 [`session-page`](../../ccr-desktop/src/features/insights/sessions/mod.rs)（第 42 行）与内层 [`session-pane`](../../ccr-desktop/src/features/insights/sessions/pane.rs)（第 55 行）均设置了 `.overflow_y_scroll()`，且 `session-body` 固定了 `min_h(320.)`。
- 在 `gpui-pre 0.3.9` 中，`Div::paint`（`elements/div.rs:3339-3385`）与 `List::paint`（`elements/list.rs:1601-1614`）的 `ScrollWheelEvent` 冒泡处理器**都不调用 `cx.stop_propagation()`**。因此当指针位于内层 `session-pane` 或 `session-cards` 内时，每次滚轮事件都会先滚动内层容器，再冒泡到外层 `session-page`。

### 6.2 Headless 矩阵与 Windows 原生实测证据

诊断命令：`python scripts/desktop.py cargo test --locked --lib features::insights::sessions::tests::diagnose_e5_scroll_chain_matrix -- --ignored --nocapture`

| 窗口尺寸 | 界面字号 | 目标容器 | Headless `header_dy` / `inner_dy`（单次 `-120px` 滚轮） | Windows Release 实测（25 次滚轮） | 是否触发 E5 双层滚动 |
| --- | --- | --- | --- | --- | --- |
| 1280 × 800 | 14px | `session-pane` | `0.0` / `-120.0` | `header_changed = 0.0000`, `pane_changed = 0.2978` | **否**（外层无溢出） |
| 1280 × 800 | 20px | `session-pane` | `0.0` / `-120.0` | — | **否**（外层无溢出） |
| 1280 × 640 | 14px | `session-pane` | `0.0` / `-120.0` | — | **否** |
| **1280 × 640** | **20px** | **`session-pane`** | **`-17.5` / `-137.5`**（同时滚两层！） | **`header_changed = 0.1846`, `body_changed = 0.5272`**（截图证实页头“Agent 会话”滚出顶缘的同时，右 pane 转录区也滚至第 7 行日志） | **是（VERIFIED）** |
| **1200 × 640** | **20px** | **`session-pane`** | **`-17.5` / `-137.5`** | — | **是（VERIFIED）** |
| 960 × 640 | 14px | `session-cards` / `session-pane` | `0.0` / 仅内层滚 | — | **否** |
| **960 × 640** | **20px** | **`session-cards`** | **`-9.5` / `-10288.5`** | **`header_changed = 0.1798`, `body_changed = 0.4969`**（截图证实页头上移的同时，列表从 #000 滚至 #027–#030） | **是（VERIFIED）** |
| 960 × 640 | 20px | `session-pane` (drill-in) | `0.0` / `-120.0` | — | **否**（drill-in 隐藏了 chip 与工具栏，释放了顶部高度） |

### 6.3 对 #258 的直接指导

- 复现条件精确为：`header + providers + toolbar + 间距 + BODY_MIN_HEIGHT(320) + 内边距 > session-page 可用高度`（常见于 640px 最小窗高 + 18–20px 大字号，或额外挂载操作反馈条 / 窄窗废纸篓时）。
- E5 **不是** 1280 × 800 滚动粘滞的主因，但确实违背 #254 User Story 10。建议 #258 在拆出固定决策区 + 虚拟化消息列表时：
  1. 移除 `session-pane` 自身的 `.overflow_y_scroll()`，由虚拟化消息 `list` 独占转录滚动；
  2. 在内层滚动容器（虚拟化消息 `list` 与左侧 `session-cards` 容器）的冒泡阶段截断 `ScrollWheelEvent` 传播（或仅在 `session-page` 实际需要滚动的场景才挂载外层滚动），防止滚轮同时带动整页。

---

## 7. 给 #259 的超长消息默认折叠阈值建议

基于本次 Windows Release 实测数据推算单条超长消息的帧预算占比：

- **非虚拟化净文本开销**：
  - 系统 UI 字体：`75.6 ms（右 pane）- 3.3 ms（基础外壳）= 72.3 ms` 对应 `1,573 KiB`（9,517 行）≈ **46 ms / MiB**；
  - `Source Han Serif SC VF`：`142.8 ms - 3.3 ms = 139.5 ms` 对应 `1,573 KiB` ≈ **89 ms / MiB**（尾部峰值 ~175 ms / MiB）。
- **单条 256 KiB 消息在虚拟化后的估算帧代价**：
  - 即使 #258 完成列表虚拟化，当**单条** 256 KiB 消息滚入视口时，GPUI 仍需在一帧内完成其 ~1,450 显式行（384px 宽下 > 4,000 视觉折行）的排版与绘制：
    - 系统 UI 字体：单条约 **11.5 ms**，叠加 3.3 ms 基础外壳后达 **~15 ms**（已逼近 60Hz 16.67 ms 红线，相邻两条或高刷屏即掉帧）；
    - `Source Han Serif SC VF`：单条约 **22–44 ms**，仅这一条消息就会直接击穿 60Hz 预算。
- **推荐阈值与折叠预览预算（供 #259 实施参考）**：
  - **触发折叠阈值**（取较小者，即任一超限即默认折叠）：**`> 24 行`（显式换行）或 `> 4 KiB`（4,096 UTF-8 字节）**；
  - **折叠态预览上限**：展示前 **`12–16 行`**（同时按安全 UTF-8 边界截断不超过 **`2 KiB`**），下方提供「展开全文（共 N 行 · X KiB）/ 收起」按钮；
  - **预算核算**：
    - 86 条普通对话（2～6 行，< 700 B）**0% 误折叠**，保持自然阅读流；
    - 8 条中等输出（24～120 行）与 6 条 220～256 KiB 工具日志均默认折叠，单条折叠后最大载荷 ≤ 2 KiB，文本代价降至 **< 0.1 ms（系统 UI）/ < 0.2 ms（CJK 可变衬线）**；
    - 视口内同时出现 6～8 条消息时，总帧耗时预计稳定落在 **~4–6 ms（稳态 > 120 FPS 预算）**，且用户仍可随时按需展开单条全文阅读。

---

## 8. #258 修复后实测对照（固定决策区 + 虚拟化消息列表 + SharedString + E5 修复）

> 关联 Ticket：[会话滚动 02 #258](https://github.com/bahayonghang/ccr/issues/258)  
> 采集构建：`ccr-desktop/target/release/ccr-gpui.exe`（62,510,592 字节，SHA-256 `0f3648d5116beaec50c03ea9320e4d6050ba7bf49f7330b9b8a37f87cd2eb09b`），同机 Windows 11 Build 26300、120 DPI（1.25×）、同一 100 条重会话 + 100 行左侧列表合成夹具、1280 × 800（1600 × 1000 物理像素）、14px 中文、40 ticks/s Win32 `WM_MOUSEWHEEL`。

### 8.1 修复前（#257）vs 修复后（#258）Windows Release 对比表

| 场景（1280 × 800, 14px, 中文） | 组别 | 修复前（#257） | 修复后（#258） | 变化倍数 / 结论 |
| --- | --- | --- | --- | --- |
| 对照 1：左侧列表（右 pane 空态） | A: `Segoe UI` | p50 **3.28 ms** / p95 **3.56–3.85 ms** | p50 **3.21 ms** (3.17–3.57) / p95 **3.36–3.71 ms**（209 样本） | 持平（基线一致） |
| 对照 1：左侧列表（右 pane 空态） | B: `Source Han Serif SC VF` | p50 **3.26 ms** / p95 **3.62–4.00 ms** | p50 **3.03 ms** (2.92–3.23) / p95 **3.20–3.47 ms**（209 样本） | 持平（基线一致） |
| 首次打开重会话（冷帧峰值） | A: `Segoe UI` | **796.96 ms**（复测 825.66 ms） | **87.20 ms** | **~9.1×–9.5× 加速** |
| 首次打开重会话（冷帧峰值） | B: `Source Han Serif SC VF` | **612.72 ms** | **76.45 ms** | **~8.0× 加速** |
| 对照 2：左侧列表（右 pane 已打开重会话） | A: `Segoe UI` | p50 **77.66 ms** / p95 **80.39–91.40 ms** | p50 **4.15 ms** (4.10–4.19) / p95 **4.41–4.58 ms**（205 样本） | **18.7× 加速**（跨列污染消除） |
| 对照 2：左侧列表（右 pane 已打开重会话） | B: `Source Han Serif SC VF` | p50 **99.00 ms** / p95 **98.88–173.19 ms** | p50 **3.89 ms** (3.54–4.07) / p95 **4.12–4.50 ms**（205 样本） | **25.4× 加速**（跨列污染消除） |
| **目标：右侧重会话转录区（40Hz 上下滚轮）** | A: `Segoe UI` | p50 **75.55 ms** / p95 **78.86–92.66 ms** | p50 **5.57 ms** (4.15–5.68) / p95 **4.55–6.70 ms**（268 样本；`hdr_diff=0.0000`, `decision_diff=0.0000`, `transcript_diff=0.2755`） | **13.6× 加速（稳态 < 6.7 ms）** |
| **目标：右侧重会话转录区（40Hz 上下滚轮）** | B: `Source Han Serif SC VF` | p50 **142.78 ms** / p95 **160.55–275.42 ms** | p50 **5.32 ms** (3.89–5.56) / p95 **4.17–8.48 ms**（271 样本；`hdr_diff=0.0000`, `decision_diff=0.0004`, `transcript_diff=0.2775`） | **26.8× 加速（字体悬崖消除）** |
| 持续向下穿越超长消息段（280 ticks） | A: `Segoe UI` | — | p50 **5.66 ms** (5.36–5.88) / p95 **5.88–6.49 ms** / 边界峰值 **94.50 ms**（281 样本） | 稳态流畅，但单条 220–256 KiB 进视口仍触发单帧尖峰 |
| 持续向下穿越超长消息段（280 ticks） | B: `Source Han Serif SC VF` | — | p50 **5.38 ms** (5.07–5.41) / p95 **5.75–6.44 ms** / 边界峰值 **57.70 ms**（282 样本） | 同上，直接印证 #259 折叠价值 |

### 8.2 E5 双层滚动链修复验证（Headless 10 格矩阵 + Windows Release 原生截图）

- **Headless 10 格矩阵**（`diagnose_e5_scroll_chain_matrix`）：全部 10 组组合（含原触发条件 `1280×640 @ 20px`、`1200×640 @ 20px`、`960×640 @ 20px`）均转为 `header_dy=0.0`、`double_scrolled=false`。
- **Windows Release 原生截图像素差实测**（构建 `0f3648d5...`）：
  - `1280 × 640 @ 20px`（中文，重会话打开，在外层 `session-page` 处于可上/下滚动的中位时，对可见 `session-transcript` 分别投递 25 次向下与 25 次向上滚轮）：
    - 向下：`header_changed = 0.0000`, `decision_changed = 0.0000`, `transcript_changed = 0.3312`；
    - 向上：`header_changed = 0.0000`, `decision_changed = 0.0000`, `transcript_changed = 0.3312`；
    - 截图确认固定决策区（含“更早的消息”）与下方转录区无重叠且完全静止，仅转录区滚动。
  - `960 × 640 @ 20px`（中文，列表页，`session-cards` 25 次向下滚轮）：`header_changed = 0.0000`, `body_changed = 0.5097`（#257 修复前为 `header_changed = 0.1798`）。

### 8.3 给 #259 的实测观察（单条 220–256 KiB 消息的边界单帧尖峰）

- 虚拟化 + `SharedString` 已将稳态滚动压到 **p50 5.3–5.7 ms / p95 5.8–8.5 ms**（远低于 60Hz 16.67 ms 线，并同时消除 CJK 可变衬线字体的稳态放大效应）。
- 但逐窗 `max` 数据清晰暴露出剩余毛刺：每当滚动跨越到单条未折叠的 **220–256 KiB** 消息（如索引 3 / `ordinal 23`，约 1,450 显式行）首次进入视口或从视口外重新进入布局时，GPUI 必须在单帧内对这一整条超长文本完成 `layout_as_root` 与文本折行，触发 **`85.75–94.85 ms`**（`Segoe UI`）与 **`56.22–58.59 ms`**（`Source Han Serif SC VF`）的单帧卡顿（以及首次打开重会话时因索引 3 位于首屏过绘区内触发的 `76.45–87.20 ms` 冷帧）。
- 这直接证实了 **#259（超长消息默认折叠，阈值 `> 24 行` 或 `> 4 KiB`）** 的必要性：默认折叠后，单条消息进视口和首次打开的 `max` 峰值都将从 ~60–95 ms 压至 **< 10 ms**，彻底消除穿越超长工具输出时的单帧掉帧。

---

## 9. #259 超长消息折叠实测（默认折叠 + 展开/收起锚点保持）

> 关联 Ticket：[会话滚动 03 #259](https://github.com/bahayonghang/ccr/issues/259)  
> 折叠规则：触发阈值 `> 24` 显式行或 `> 4 KiB`（4,096 UTF-8 字节，先命中者生效）；默认预览 `≤ 12` 行且 `≤ 1 KiB`（1,024 UTF-8 字节，安全字符边界截断 + 省略号），在详情到达时一次性预计算为 `SharedString`；切换展开/收起调用 `ListState::remeasure_items(index..index + 1)`，从超长展开消息内部滚到底部收起时将锚点对回该条顶部。  
> 采集构建：`ccr-desktop/target/release/ccr-gpui.exe`（62,537,728 字节，SHA-256 `b6f71f10b1508bc3235e5f7a07f2fe5c154495d57ce67f6a5d818e421f813f6b`），同机 Windows 11 Build 26300、120 DPI（1.25×）、同一 100 条重会话 + 100 行左侧列表合成夹具、1280 × 800 逻辑像素（1600 × 1000 物理像素）、14px 中文、40 ticks/s Win32 `WM_MOUSEWHEEL`。

### 9.1 全链路对照表（#257 修复前 vs #258 虚拟化 vs #259 虚拟化 + 默认折叠）

| 场景（1280 × 800, 14px, 中文） | 字体组别 | 修复前（#257） | 虚拟化后（#258） | 虚拟化 + 默认折叠（#259） | 对比结论 |
| --- | --- | --- | --- | --- | --- |
| 首次打开重会话（冷帧峰值） | A: `Segoe UI` | **796.96–825.66 ms** | **87.20 ms** | **7.83 ms**（复测 `7.95 / 8.32 ms`） | **~102× 加速（vs #257）/ ~11.1×（vs #258）** |
| 首次打开重会话（冷帧峰值） | B: `Source Han Serif SC VF` | **612.72 ms** | **76.45 ms** | **6.80–7.34 ms**（首次冷字形缓存 `23.92 ms`） | **~83×–90× 加速（vs #257）/ ~10.4×–11.2×（vs #258）** |
| 左侧列表（右 pane 已打开重会话） | A: `Segoe UI` | p50 **77.66 ms** / p95 **80.39–91.40 ms** | p50 **4.15 ms** / p95 **4.41–4.58 ms** | p50 **4.24 ms** (4.06–4.35) / p95 **4.51–4.77 ms**（170 样本，`diff=0.1170`） | 维持 ~4 ms 高刷稳态 |
| 左侧列表（右 pane 已打开重会话） | B: `Source Han Serif SC VF` | p50 **99.00 ms** / p95 **98.88–173.19 ms** | p50 **3.89 ms** / p95 **4.12–4.50 ms** | p50 **4.08 ms** (4.03–4.16) / p95 **4.46–4.75 ms**（204 样本，`diff=0.1694`） | 维持 ~4 ms 高刷稳态 |
| **右侧重会话转录区（40Hz 上下滚轮）** | A: `Segoe UI` | p50 **75.55 ms** / p95 **78.86–92.66 ms** | p50 **5.57 ms** / p95 **4.55–6.70 ms** / max **85.75–94.85 ms** | p50 **3.86 ms** (3.66–4.05) / p95 **4.35–5.00 ms** / **max 5.11 ms**（295 样本，`hdr=0, tr=0.2328`） | **19.6× p50 加速；单帧毛刺彻底消除（< 5.2 ms）** |
| **右侧重会话转录区（40Hz 上下滚轮）** | B: `Source Han Serif SC VF` | p50 **142.78 ms** / p95 **160.55–275.42 ms** | p50 **5.32 ms** / p95 **4.17–8.48 ms** / max **56.22–58.59 ms** | p50 **3.77 ms** (3.32–3.97) / p95 **4.09–6.05 ms** / **max 6.96 ms**（261 样本，`hdr=0, dec=0, tr=0.2705`） | **37.9× p50 加速；CJK 可变衬线全段 < 7 ms** |
| **持续向下穿越超长消息段（280 ticks）** | A: `Segoe UI` | — | p50 **5.66 ms** / p95 **5.88–6.49 ms** / 边界峰值 **94.50 ms** | p50 **3.98 ms** (3.86–4.03) / p95 **4.58–4.99 ms** / **max 5.34 ms**（286 样本） | **边界单帧峰值压降 17.7×（94.50 → 5.34 ms）** |
| **持续向下穿越超长消息段（280 ticks）** | B: `Source Han Serif SC VF` | — | p50 **5.38 ms** / p95 **5.75–6.44 ms** / 边界峰值 **57.70 ms** | p50 **3.92 ms** (3.31–4.22) / p95 **4.23–6.40 ms** / **max 6.62 ms**（290 样本） | **边界单帧峰值压降 8.7×（57.70 → 6.62 ms）** |

### 9.2 定向实测：滚动经过同一条超长消息（`ordinal 23`，220 KiB / 1,318 行）折叠态 vs 展开态

对同一条 220 KiB 工具日志消息（首页索引 3），在原生 Windows Release 窗口分别记录：① 折叠态下 40Hz 往返穿越 8 轮（192 ticks）；② 原位点击「展开全文 · 1318 行 · 220 KiB」（`PrintWindow` 前后截图验证顶部阅读行 0px 位移、全文无缝向下展开）；③ 展开态下 40Hz 往返穿越 8 轮（256 ticks）：

| 字体组别（1280 × 800, 14px, 中文） | 状态 | 样本数 / 窗口数 | p50（中位 / 范围） | p95 范围 | 最大帧耗时 `max` | 观察 |
| --- | --- | --- | --- | --- | --- | --- |
| A: `Segoe UI` | **展开前（默认折叠）** | 170 / 6 窗 | **4.08 ms** (3.97–4.28) | **4.50–5.34 ms**（首窗 6.62） | **6.62 ms**（稳态 4.80–5.52 ms） | 稳态与穿越全程 < 7 ms（>144Hz 预算） |
| A: `Segoe UI` | **展开后（全文 220 KiB）** | 242 / 8 窗 | **5.58 ms** (4.53–5.81) | **6.12–93.53 ms** | **99.39 ms**（每轮进视口 `87.20–99.39 ms`；点击展开单帧 `99.17 ms`） | 单条超长消息每次重入视口均触发 ~90–99 ms 卡顿（约为折叠态峰值的 **15×–18×**） |
| B: `Source Han Serif SC VF` | **展开前（默认折叠）** | 172 / 6 窗 | **4.02 ms** (3.97–4.26) | **4.56–5.18 ms**（首窗 6.66） | **6.66 ms**（稳态 5.26–5.65 ms） | CJK 可变衬线下同样全程 < 7 ms |
| B: `Source Han Serif SC VF` | **展开后（全文 220 KiB）** | 249 / 8 窗 | **5.69 ms** (4.44–5.83) | **6.21–57.86 ms** | **62.19 ms**（每轮进视口 `58.24–62.19 ms`；点击展开单帧 `59.54 ms`） | 单条超长消息每次重入视口均触发 ~58–62 ms 卡顿（约为折叠态峰值的 **~10×–11×**） |

### 9.3 定向穿越逐窗原始探针输出

**Group A（`Segoe UI`）— 折叠态穿越 `ordinal 23`（170 样本）**：
- `samples=4 p50=4.05ms p95=6.62ms max=6.62ms`
- `samples=33 p50=3.97ms p95=4.50ms max=5.08ms`
- `samples=33 p50=4.14ms p95=5.34ms max=5.37ms`
- `samples=34 p50=4.08ms p95=4.72ms max=4.88ms`
- `samples=33 p50=4.03ms p95=4.63ms max=4.80ms`
- `samples=33 p50=4.28ms p95=5.21ms max=5.52ms`

**Group A（`Segoe UI`）— 展开后穿越 `ordinal 23`（242 样本，展开触发单帧 `99.17ms`）**：
- `samples=20 p50=4.53ms p95=8.02ms max=8.04ms`
- `samples=32 p50=5.80ms p95=7.26ms max=99.39ms`
- `samples=31 p50=5.81ms p95=93.53ms max=95.42ms`
- `samples=32 p50=5.60ms p95=6.44ms max=94.72ms`
- `samples=32 p50=5.76ms p95=8.05ms max=93.09ms`
- `samples=32 p50=5.51ms p95=6.12ms max=87.20ms`
- `samples=32 p50=5.53ms p95=6.77ms max=98.54ms`
- `samples=31 p50=5.55ms p95=6.39ms max=99.00ms`

**Group B（`Source Han Serif SC VF`）— 折叠态穿越 `ordinal 23`（172 样本）**：
- `samples=5 p50=4.26ms p95=6.66ms max=6.66ms`
- `samples=33 p50=4.00ms p95=4.56ms max=5.65ms`
- `samples=33 p50=3.97ms p95=4.76ms max=5.26ms`
- `samples=34 p50=4.01ms p95=4.69ms max=5.29ms`
- `samples=33 p50=4.03ms p95=5.18ms max=5.30ms`
- `samples=34 p50=4.02ms p95=5.14ms max=5.30ms`

**Group B（`Source Han Serif SC VF`）— 展开后穿越 `ordinal 23`（249 样本，展开触发单帧 `59.54ms`）**：
- `samples=20 p50=4.44ms p95=6.38ms max=6.56ms`
- `samples=32 p50=5.66ms p95=8.15ms max=62.19ms`
- `samples=33 p50=5.71ms p95=7.37ms max=61.86ms`
- `samples=33 p50=5.81ms p95=57.86ms max=58.24ms`
- `samples=34 p50=5.45ms p95=7.30ms max=60.67ms`
- `samples=32 p50=5.73ms p95=6.73ms max=61.67ms`
- `samples=33 p50=5.58ms p95=6.21ms max=58.29ms`
- `samples=32 p50=5.83ms p95=6.46ms max=60.29ms`
