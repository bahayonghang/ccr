# #328 窗口明暗跟随应用主题：串行原生验收

[工单 #328](https://github.com/bahayonghang/ccr/issues/328) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324) · 日期 2026-12-07 · 实现者记录见 [notes.md](notes.md)

## 环境

- Windows 11 Pro build 26300，主显示器 120 DPI（125%），客户区 1600×1000 物理 px（1280×800 逻辑 px）。
- 宿主条件只读查询（未修改任何系统设置）：系统与应用均为**深色**（`AppsUseLightTheme=0`），透明效果开启，高对比度关闭。见 [native-summary.json](native-summary.json) 的 `host`。
- 被测程序：集成分支 `feat/gpui-mica-324` @ `b8cb95e3` 的 release `ccr-gpui.exe`，`just desktop-build` 确认与 HEAD 一致，SHA-256 `3d0840f9bc2f567c94265ac50994a7b5f2a6efa4af40c1caebd3ce9468c7c062`。
- 输入：合成 dense-overview fixture，每次启动前复制到临时运行目录；不读取真实用户配置。
- 轨 B 采集（编排笔记 `tools\` 目录，仓库外）：`w4.py`（PER_MONITOR_AWARE_V2；切前台并确认 `GetForegroundWindow()==hwnd`；截图前用 `WindowFromPoint` 网格确认整个可见框未被遮挡，否则拒绝保存；`DwmGetWindowAttribute` 读 `DWMWA_USE_IMMERSIVE_DARK_MODE`(20) 与 `DWMWA_SYSTEMBACKDROP_TYPE`(38)；16 ms 轮询器带时间戳），`t328.py` 为本票流程，`host_state.py` 只读宿主条件。
- 采样线：标题栏中线与透明侧栏空白行（与 #327 `mica_smoke.py` 相同位置）；明暗按平均亮度判定：< 0.25 为深、> 0.6 为浅。

每张截图的同名 `.json` 记录轨道（B）、DPI（120）、客户区（1600×1000）、窗口框、前台标志、attr 20 / 38、两条采样线与近黑比例。

## 结果

| 项 | 判定 | attr 20 | attr 38 | 侧栏行 | 标题栏行 | 证据 |
| --- | --- | --- | --- | --- | --- | --- |
| N1 应用浅色 / 系统深色 | **通过** | 0 | 2 | 浅，11 种色调，亮度 0.95 | 浅，0.95 | [截图](native-n1-app-light.webp) · [json](native-n1-app-light.json) |
| N2 应用深色 / 系统深色 | **通过** | 1 | 2 | 深，6 种色调，亮度 0.125 | 深，0.126 | [截图](native-n2-app-dark.webp) · [json](native-n2-app-dark.json) |
| N3 设置页即时切换 | **通过** | 见下表 | 2 | 随 attr 20 翻转 | 随 attr 20 翻转 | 见下表 |
| N4 失活后重新激活 | **通过** | 外部写 1 后，激活 17 ms 内回到 0 | 2 | 浅 | 浅 | [截图](native-n4-reactivated-light.webp) · [json](native-n4-reactivated-light.json) |
| N5 运行中切换系统明暗 | **未验证** | — | — | — | — | 需要更改系统明暗设置，本轮未获授权 |
| N6 设置变更钩子 | **未验证** | — | — | — | — | 需要切换系统透明效果或强调色，本轮未获授权 |
| 退出 | **通过** | — | — | — | — | 所有运行 Alt+F4 退出码 0；子进程日志中无 `CCR window dark mode: … failed`，无 panic |

- **#327 发现已修复**：#327 的 `smoke-mica-light.webp` 中，应用浅色在深色系统上得到深色 Mica。本轮 N1 的 attr 20 回读 0，侧栏与标题栏都为浅色 Mica，侧栏文字可读。
- **首帧前写入**：N1 / N2 从窗口可见起每 5 ms 采样，第一个样本已是应用值（N1：0，N2：1），没有出现系统值（1）的样本。见 json 的 `startup_transitions`。

### N3：同一进程内切换主题（设置 → 外观）

启动为应用浅色，用 UIA 依次调用主题选项。延迟 = UIA 调用返回到轮询器首次读到目标值的时间。

| 步骤 | 期望 attr 20 | 读回 | 延迟 | 侧栏 / 标题栏 | 标题区文字 | 证据 |
| --- | --- | --- | --- | --- | --- | --- |
| 起始（浅色） | 0 | 0 | — | 浅 / 浅 | — | [截图](native-n3-0-start-light.webp) |
| 深色 | 1 | 1 | 8 ms | 深 / 深 | `深色` | [截图](native-n3-1-dark.webp) |
| 浅色 | 0 | 0 | 15 ms | 浅 / 浅 | `浅色` | [截图](native-n3-2-light.webp) |
| 跟随系统（系统深色） | 1 | 1 | 11 ms | 深 / 深 | `跟随系统 (深色)` | [截图](native-n3-3-system.webp) |

三次都远低于 500 ms，无需重启。UIA 中主题选项的 Toggle 状态与所选一致。

### N4：激活时重申应用值

应用浅色。用一个不与 CCR 重叠的临时窗口夺取前台（CCR 失活已确认），然后从采集进程向 CCR 窗口外部写 `DWMWA_USE_IMMERSIVE_DARK_MODE=1`（HRESULT 0，读回 1，模拟 GPUI 在系统切换时写入系统值），再激活 CCR：

- 激活后 17 ms 读回 0；之后侧栏与标题栏为浅色。
- 失活期间读回保持 1：本票的写入时机是首帧、系统外观回调、激活与系统设置变更，失活窗口不会被重写，符合合同。

## 未验证

- N5、N6，以及“应用深色 / 系统浅色”“应用浅色 / 系统浅色”：都需要改系统明暗、透明效果或强调色，本轮未获授权，没有改动任何系统设置。
- 运行中系统切换后的首帧由哪一次写入恢复（Known Gap，见 [notes.md](notes.md)）。
- 其他 DPI 与多显示器 DPI 切换。
