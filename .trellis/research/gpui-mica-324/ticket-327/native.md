# #327 Mica 主链：Windows 原生冒烟与截图

[工单 #327](https://github.com/bahayonghang/ccr/issues/327) · [父规格 #324](https://github.com/bahayonghang/ccr/issues/324) · 日期 2026-12-07

## 环境

- Windows 11 Pro build 26300，120 DPI（125%），客户区 1600×1000 物理 px（1280×800 逻辑 px）。
- 系统设置（只读查询，未修改）：透明效果开启，应用与系统均为**深色模式**。
- 被测程序：本切片 release 构建 `ccr-gpui.exe`，SHA-256 `fd07c1af601408ecd565c54959fb6f1161bfc39661ae6a71206f88c0a7f9e6ec`。
- 输入：协调会话准备的合成 dense-overview fixture，每次启动前复制到临时运行目录；不读取真实用户配置。
- 采集脚本放在仓库外的编排笔记 `tools\` 目录：Track A 用 `capture_pages.py`（PrintWindow，不激活窗口），Track B 用新增的 `mica_smoke.py`（PER_MONITOR_AWARE_V2，切到前台并确认 `GetForegroundWindow() == hwnd`，读 `DWMWA_SYSTEMBACKDROP_TYPE`，按 `DWMWA_EXTENDED_FRAME_BOUNDS` 截屏）。

## Track B：前台冒烟

| 运行 | 前台确认 | `DWMWA_SYSTEMBACKDROP_TYPE` | 侧栏空白行（197 px） | 标题栏中线（400 px） | 客户区近黑像素比例 | 证据 |
| --- | --- | --- | --- | --- | --- | --- |
| Mica，应用浅色 | 是 | **2**（DWMSBT_MAINWINDOW） | 4 种色 `#221F20…#241E20` | 3 种色 `#211F21…#212021` | 0 | [json](smoke-mica-light.json) · [截图](smoke-mica-light.webp) |
| Mica，应用深色 | 是 | **2** | 4 种色，同上 | 3 种色，同上 | 0 | [json](smoke-mica-dark.json) · [截图](smoke-mica-dark.webp) |
| `GPUI_DISABLE_DIRECT_COMPOSITION=1`，浅色 | 是 | 0（未写入） | 1 种色，实色 `#F3F3F3` | 3 种色，同上 | 0.000004（6 像素，文字抗锯齿） | [json](smoke-nodcomp-light.json) · [截图](smoke-nodcomp-light.webp) |
| `GPUI_DISABLE_DIRECT_COMPOSITION=1`，深色 | 是 | 0 | 1 种色，实色 `#202020` | 3 种色，同上 | 0 | [json](smoke-nodcomp-dark.json) · [截图](smoke-nodcomp-dark.webp) |

读法：

- Mica 运行中，窗口背景在首帧前设定，DWM 回读为 2。透明侧栏下的同一行有多种壁纸色调，说明这里透出的是系统材质，不是实色。
- 禁用 DirectComposition 后，解析器给出不透明计划，DWM 背板类型保持默认 0。根节点铺满单一实色 `window-bg`（浅 `#F3F3F3` / 深 `#202020`），客户区没有黑色未合成区域。
- 标题栏属于 DWM 非客户区。Windows 11 在 `DWMSBT_AUTO` 下也会给原生标题栏画系统材质，所以两种运行的标题栏中线读数相同。区分 Mica 与不透明计划以侧栏行为准；原生标题栏按合同保留。
- **发现（交给 #328）**：本机系统为深色模式，DWM 的深色标志跟随系统，所以“应用浅色 + Mica”的窗口材质呈深色。浅色侧栏文字落在深色 Mica 上，可读性不足（见 [smoke-mica-light.webp](smoke-mica-light.webp)、[mica-overview-light.webp](mica-overview-light.webp)）。应用主题与 DWM 明暗同步由 #328 负责。“系统浅色 + 应用浅色”的 Mica 外观需要更改系统设置，本轮**未验证**。

## Track A：页面截图（PrintWindow，不激活）

| 页面 | 浅色 | 深色 |
| --- | --- | --- |
| 运行概览 | [截图](mica-overview-light.webp) · [UIA](mica-overview-light.uia.json) | [截图](mica-overview-dark.webp) · [UIA](mica-overview-dark.uia.json) |
| 全局设置 | [截图](mica-settings-light.webp) · [UIA](mica-settings-light.uia.json) | [截图](mica-settings-dark.webp) · [UIA](mica-settings-dark.uia.json) |

运行记录（pid、hwnd、DPI、客户区尺寸、前台标记、退出码）：[浅色](capture-light.run.json) · [深色](capture-dark.run.json)。两次运行都以退出码 0 正常关闭。

深色截图中，侧栏透明，坐在 Mica 上；内容区 sheet 只有起始侧顶角为 8px，顶边与起始边各有 1px `sheet-edge`；阅读面、图表绘图区保持实色。浅色截图受上述 DWM 明暗问题影响。

## 未验证

- 系统浅色模式下的浅色 Mica 外观；系统透明效果关闭；高对比度开启（这三项需要更改系统设置）。
- Windows 10 / 21H2（build < 22621）真机。
- 100% / 150% / 200% DPI 与跨显示器 DPI 切换。
- 运行中切换系统明暗或透明效果后的首帧（重新查询由 #329 负责）。
- macOS / Linux 原生渲染。
