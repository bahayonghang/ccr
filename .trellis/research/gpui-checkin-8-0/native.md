# CCR 8.0.0 签到管理 3.0：Windows 11 原生双轨验收记录

[父规格 #379](https://github.com/bahayonghang/ccr/issues/379) · [验收工单 #390](https://github.com/bahayonghang/ccr/issues/390) · 日期 2026-12-19

## 1. 测试环境与被测构建

- **主机**：Windows 11 (`10.0` build `26300`)，主显示器 `120 DPI`（`125%` 缩放）。
- **被测生产 release 二进制**：`ccr-desktop/target/release/ccr-gpui.exe`（`8.0.0`，无额外 fixture feature）
  - 首轮采集（`#389` 发布构建，4/8 PASS、4/8 FIX_NEEDED）：SHA-256 `86ab4cb1de34dbcf9e50e51376465e89d2a4234da4802e7be15cba34d6efcdaf`
  - 终版复拍（合入 `ea669cf1` 与 `1454ded0` 返修后，**8/8 PASS**）：SHA-256 `37b27174c78e5fe599bee204244ba2afc051f7aad6c36842ffada3fb6be2467f`
- **CLI 发布产物对照**：`target/release/ccr.exe`（`ccr 8.0.0`），SHA-256 `f5641789272769de7868d12a7123e06b73ba34f8ea6360069fdad46b92558053`
- **数据隔离**：使用系统临时目录中的独立合成夹具（`--fixture-profiles` / `--fixture-registry`、独立 `desktop-gpui/preferences.json` 设 `confirm_quit = false` 以及含 `migrations` v18 的合成多方言 `checkin.db`），不读取或修改个人配置，不访问任何真实第三方站点；采集脚本位于仓库外临时目录，每次运行后通过 `WM_CLOSE` 退出。
- **采集方法与桌面隔离边界**：终端运行于隔离桌面环境，遵守安全边界未跨桌面抓屏；全部截图由 `PER_MONITOR_AWARE_V2` 宿主调用 `PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT = 2)` 捕获，配合 .NET `UIAutomationClient`（`AutomationElement.FromHandle`）与 `DwmGetWindowAttribute`（attr `20` / `38` / `33`）核验。

## 2. 终版 8 场景双轨验收矩阵（`37b27174...`）

| 场景 | 逻辑尺寸 | 物理客户区 | 主题 / 语言 | `attr20` / `attr38` / `attr33` | UIA 节点 | 视觉复核 | 截图 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 01 首次配置与目录网格 | `1280×800` | `1600×1000` | Light / EN | `0` / `2` (Mica) / `0` | `716` | **PASS** | [截图](01-catalog-1280-light-en.webp) |
| 02 表格视图与详情抽屉 | `1280×800` | `1600×1000` | Dark / ZH | `1` / `2` (Mica) / `0` | `563` | **PASS** | [截图](02-drawer-1280-dark-zh.webp) |
| 03 开户弹窗与智能粘贴 | `1280×800` | `1600×1000` | Dark / EN | `1` / `2` (Mica) / `0` | `94` | **PASS** | [截图](03-modal-1280-dark-en.webp) |
| 04 一键带入方案草稿 | `1280×800` | `1600×1000` | Light / EN | `0` / `2` (Mica) / `0` | `21` | **PASS** | [截图](04-draft-1280-light-en.webp) |
| 05 多方言工作台总览 | `1280×800` | `1600×1000` | OLED / ZH | `1` / `0` (不透明) / `0` | `65` | **PASS** | [截图](05-workbench-1280-oled-zh.webp) |
| 06 窄窗账户表方言与来源 | `960×640` | `1200×800` | Light / EN | `0` / `2` (Mica) / `0` | `76` | **PASS** | [截图](06-accounts-960-light-en.webp) |
| 07 窄窗提供商管理页 | `960×640` | `1200×800` | Dark / ZH | `1` / `2` (Mica) / `0` | `770` | **PASS** | [截图](07-providers-960-dark-zh.webp) |
| 08 窄窗目录表格与操作条 | `960×640` | `1200×800` | OLED / EN | `1` / `0` (不透明) / `0` | `441` | **PASS** | [截图](08-catalog-960-oled-en.webp) |

全部 8 张采样像素统计：非 OLED 场景 `near_black_ratio = 0.0`；OLED 场景 `0.0193`–`0.0247`（纯黑 `#000000` 地面清晰分层）。全部 8 张左下角均清晰显示 **`CCR 8.0.0`**（注：该标签当前仅视觉渲染，未单独暴露 UIA `aria_label` 节点）。

## 3. 核心交互与零泄露实证

1. **智能粘贴脱敏回显与零密文泄露（`03-modal-1280-dark-en`）**
   - 经真实系统剪贴板 `Ctrl+V` 粘贴含合成令牌的 `curl -H 'Cookie: session=<REDACTED>' -H 'New-Api-User: 4242' https://anyrouter.top/api/user/self` 至掩码 `Session cookie` 输入框。
   - UIA 树实时回显：**`cURL · Detected: api_user, session`**。
   - 全 UIA 树（`Name` / `Value` / `HelpText`）扫描合成令牌命中数：**`0`**（`leaked_secret = false`）。
   - 弹窗顶部无误导性全局刷新图标（仅保留关闭按钮 `×`），带连线步骤条正确停在 `3 Credentials`（前两步已勾选），两项折叠区均带箭头图标且 `Note, group and tags` 具备清晰焦点环。
   - 备注：自动化脚本在单一旧元素引用上读取 `ExpandCollapsePattern` 时未重查节点（返回 `Collapsed->Collapsed`）；折叠区展开/收起与 `aria_expanded` 契约已由无头测试 `collapsible_sections_expose_expanded_semantics_and_round_trip_cookies_losslessly` 覆盖。
2. **一键带入方案草稿与零写盘（`04-draft-1280-light-en`）**
   - 自 `Codex.cab` 详情抽屉点击带入 Claude Code 配置方案草稿后，页面正确展示：`Unsaved profile draft · Source: Codex.cab · Active environment: Local · Only name and base URL are prefilled. No check-in credentials are carried. Enter your key and click Save — nothing is written to disk until you save.`
   - `Base URL` 输入框预填 `https://codex.cab` 且首屏可见，凭据框为空并获焦；`profiles.toml` 字节数为 **`0`**，`profiles.db` **不存在**（零磁盘写入）。
3. **多方言与状态来源标签（`06-accounts-960-light-en`、`07-providers-960-dark-zh`）**
   - UIA 实测账户行完整呈现：`New API v1 · 目录声明`、`Sub2API · 目录声明`、`Wong · 目录声明`、`未标注 · 自定义`，且 `960×640` 窄窗折叠卡片模式下不再残留宽表错位表头。
4. **窄窗目录表格与同步/探活操作条（`08-catalog-960-oled-en`）**
   - `960×640` OLED 英文下真实展示 `Sources` / `Check updates` / `Probe filtered` 操作条与 `Provider` / `Status` / `Actions` 表格行，零整窗横滚与文字裁切。

## 4. 首轮发现 → 返修 → 二轮复核闭环

- **首轮独立视觉审查（`86ab4cb1...`）**：`4/8 PASS`，`4/8 FIX_NEEDED`，命中 `04-draft`（全宽拉伸 `Save`、重复环境标注、重复未迁移红字）、`06-accounts`（窄窗残留宽表错位表头与徽标拉宽）、`07/08`（`RedAPI` 卡片重复两行黄色警告、`1 accounts` 单复数错误）及 `08` 未滚至表格视图。
- **同期双轴 `/code-review` 修复**：一并修清 Sub2API 开启签到探测误套 `BalanceOnly`、探测/Sub2API 响应体大小上限、loopback `.no_proxy()` 收窄、Veloera 非 2xx/`success:false` 状态错误映射、`catalog_sources` `run_id` 竞态、`status.rs` `saturating_sub`、双端校验器严格对齐、`maintenanceStatus: active` 中文由「维护中」改为「正常」、`catalog_drawer` 补齐 `checkin_status_path` 与「未标注」字段标签、移除死函数 `search_hint`、签到弹窗改为无阴影扁平弹层等（提交 `ea669cf1`、`1454ded0`）。
- **二轮独立只读视觉子代理复核（`37b27174...`）**：**`8/8 PASS，0/8 FIX_NEEDED`**。

## 5. 二轮非阻塞细节观察（后续按需微调，不阻断 8.0.0）

- `N1/N2`（`07-providers-960-dark-zh`）：`960px` 窄窗下 `RedAPI (Sub2API) · 无效地址 · 请核对地址或协议` 末尾折出单字「议」，底部按钮换行略松散。
- `N3`（`08-catalog-960-oled-en`）：横滚方言条右缘可考虑补轻微渐隐/溢出提示（`Sub2API` / `Self-auto` / `Unspecified` 位于横滚区）。
- `N4`（`05-workbench-1280-oled-zh`）：右上角「已核实奖励」标签与正文前缀重复；月历底部文字贴近视口滚动线。
- `N5`（`01-catalog-1280-light-en`）：96 家目录源 `description` 当前为中文，EN 界面下呈中英混排。
- `N6`（`03-modal-1280-dark-en`）：`> Edit all cookies (advanced)` 为内容宽度 pill，`> Note, group and tags` 为全宽条，略不对称；已同步修正 `ccr-desktop/DESIGN.md` 第 443 行，明确签到业务配置模态弹窗为无阴影扁平弹层。
- `N7`（`04-draft-1280-light-en`）：`Advanced field patch` 位于首屏滚动折叠线边缘。
- `N8`（`05-workbench-1280-oled-zh`）：OLED 总览三列资产数字着色偏语义色，均有文字标签。

## 6. 未实测项（`NOT_PROVEN` 诚实边界）

- **交互 `Default` 桌面真前台 `BitBlt` 合成截屏**：因隔离桌面安全边界，未直接采样用户真实壁纸透出与前台窗口遮挡。
- **macOS / Linux / Windows 10 实机渲染**：仅由条件编译与跨平台单测覆盖，未在对应 OS 实机运行 release 构建。
- **多 DPI 缩放矩阵**：本机仅实测 `120 DPI / 125%` 缩放，未实测 `100%` / `150%` / `200%` 与跨显示器 DPI 切换。
- **实时修改宿主系统设置**：高对比度、透明效果关闭、系统减弱动态等运行中切换（未获授权改动宿主设置）。
- **物理读屏器实机（Narrator / NVDA / VoiceOver）**：本轮仅核验 UIA 自动化树。
- **真实第三方线上站点兼容性与端到端签到**：严格留待人工验收票 `#391` 在隔离测试账号下抽验。
