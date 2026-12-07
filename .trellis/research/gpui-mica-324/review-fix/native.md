# #324 复核修正：Mica 上退出确认对话框的不透明 scrim（轨 B 原生记录）

[父规格 #324](https://github.com/bahayonghang/ccr/issues/324) §6 / 用户故事 24 / [#330](https://github.com/bahayonghang/ccr/issues/330) 验收：“对话框保留阴影，背后为不透明 `scrim`”。修正后两条 token 链的 `scrim` 都是黑 0.30 预合成到 `window-bg` 的实色（浅 #AAAAAA / 深 #161616），见 `ccr-desktop/DESIGN.md` Colors。

## 条件

- 构建：本分支 `1ff513ba` 的 release `ccr-gpui.exe`（`just desktop-ci` 的 desktop-build 产物）；合成 fixture（`fixture/pristine`，无真实配置），偏好 `transparency: "on"`、`confirm_quit: true`、窗口 1280×800 逻辑像素。
- 宿主：Windows 11 build 26300、120 DPI（客户区 1600×1000 物理像素）、系统深色、透明效果开启；未更改任何系统设置。
- 轨 B：开跑前等待用户空闲 ≥ 30 s（`GetLastInputInfo`）；每次按键与截图前确认 `GetForegroundWindow()==hwnd` 且窗口未被遮挡；运行中出现非脚本输入即中止该主题。两主题均一次通过，无中止。
- 步骤：截取对话框前整窗 → `Ctrl+Q` 打开退出确认，同时连续整窗截帧 0.7 s → 稳定后整窗截图 → UI Automation 定位按钮 → 通过对话框自己的“退出”按钮（UIA Invoke）退出，退出码 0，日志无 panic。

## 结果

| 检查 | 浅色 Mica | 深色 Mica |
| --- | --- | --- |
| `DWMWA_SYSTEMBACKDROP_TYPE` / 明暗回读 | 2 / 0 | 2 / 1 |
| 对话框前侧栏带（Mica 色调） | 12 种颜色，占比 > 0.5% 的 11 种（#F4F2F4、#F6F1F5、#F5F2F5 …） | 7 种（#211F21、#221F21、#212021 …） |
| 对话框打开后同一侧栏带 | 1 种：#AAAAAA，100%，与预期偏差 0 | 1 种：#161616，100%，偏差 0 |
| 卡片左侧内容区 | #AAAAAA 100% | #161616 100% |
| 卡片下方阴影（中心列，自卡片底边） | 最暗 #959595，83 行后回到 #AAAAAA | 最暗 #131313，44 行后回到 #161616（只差 3 级，肉眼不明显） |
| 第一张可见帧 | 约 150 ms 处，侧栏带与整窗都已等于稳定帧，无中间帧 | 约 173 ms 处，同上 |

对话框背后已是单一不透明颜色，侧栏不再透出壁纸色调；卡片保留 Kit 阴影；首帧即完整不透明。

截帧间隔约 160–170 ms（整窗 `ImageGrab`），只能说明这一粒度内没有半透明中间帧，不能排除更短的过渡；对话框入场已在 #330 改为 `DialogEntrance::None`，headless 测试另断言首帧即满强度。

## 证据

- 汇总：[native-s2-summary.json](native-s2-summary.json)（`checks` 各项为真；`shadow` 一节以卡片底边为起点，`column_below_card` 起点是按钮下沿，含卡片内边距，仅作定位参考）
- 浅色：`native-s2-light-0-before.webp` / `-1-dialog.webp` / `-2-dialog-crop.webp` / `-3-first-frame.webp` 及对应 JSON
- 深色：`native-s2-dark-*` 同上

## 未验证

- 系统浅色宿主、透明效果关闭、高对比度开启时的对话框（需要更改系统设置）。
- 100% / 150% / 200% DPI、多显示器跨 DPI。
- 系统设置变化（`UISettings` 事件）触发的材质重新解析在真实系统开关下的表现：本轮只有 headless 测试覆盖（`shell::system_settings_tests`），未原生验证。
