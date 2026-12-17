# CCR Desktop (GPUI)

独立原生桌面客户端，Cargo package / bin 为 `ccr-gpui`，窗口标题为
`CCR Desktop (GPUI)`，应用身份为 `io.github.ccr.gpui`。它使用自己的 workspace、
Cargo.lock 和 `target/`；根 CLI 与现有 Tauri 命令继续独立构建。

当前默认界面接入原生外壳与 Local 的 Claude / Codex / Grok 配置集。读取、筛选、校验和写入都由有界后台 worker 调用现有领域 owner；列表按稳定名称虚拟化，凭据显示通过领域脱敏。结构化编辑保留读取时的 revision，省略字段表示保留，明确 null 表示清除；冲突保留草稿，只能重读或取消。

三个平台的「配置方案」会在页头显示当前环境与运行文件的核对结果。Claude 只比较 CCR 标记方案的托管字段，订阅模式仅报告覆盖是否清除；Codex 对照运行配置，Grok 同时区分偏离和缺少恢复基线。打开卡片可预览，卡尾的「应用」或「启用并应用」直接作用于该卡。宽窗可并排看目录和详情，窄窗按 Esc 回到原卡。原生样例使用隔离的 27 条方案。[Windows 夹具与实测记录](../.trellis/research/archive/2026-11/gpui-profiles-auth-220/native.md)

「账户」先显示当前环境的凭据文件观测，再列出已保存账户。选择账户后可以明确切换；保存当前登录时才展开命名表单。清除只针对正在运行的认证，删除针对确认框点名的已存账户。不支持的存储仍可查看已存账户和刷新，文件写入操作禁用。

Claude 页提供“配置集 / 配置目录”操作模式，共享列表并保留各自校验与删除策略。配置目录还提供复制、受管备份恢复、导入、脱敏导出和操作历史；配置集提供明确警告后的规范明文源码/导出。Codex 支持受控环境变量与脚本导出预览。Grok 保留分阶段改名结果和激活/漂移/入口状态缺失的删除保护，强制停用并删除需要单独确认，入口状态缺失不提供强制。

本地源码和导出文本仅在当前 feature 的临时实体中保存，取消或离开页面即清除；离开不把已开始的持久写入伪报为取消。转换页只预览现有 Claude Code JSON 与 Codex TOML 转换，不写文件或执行脚本。收藏/最近命令继续由 ccr-db owner 管理，未制造命令执行记录。

底部状态栏切换全局「当前执行环境」，保存本地或 SSH 主机选择；重启后对保存的 SSH 主机自动连接一次。连接失败仍停留在该主机，随环境页面显示原因与重试入口，不回落本地数据。全局设置分为外观、工作台偏好、执行环境、诊断四页；执行环境页管理主机、信任指纹以及 agent / 私钥 / 密码认证。密码与私钥口令只进入系统凭据库，不参与同步或导出。

GPUI 使用 russh 持久连接与 SFTP，平台设置/方案/账户、指令/扩展、MCP、Agent 会话和命令/安装均通过已捕获的环境权限路由。尚不支持的细分操作明确拒绝；不把安装记录当作客户端已加载。SFTP 写入保留版本比较、前像备份与原子替换；服务端必须支持 `posix-rename@openssh.com`。它不提供服务端原子 CAS，不能排除比较到 rename 之间的外部写入。重连后旧请求和草稿快照不得取得新会话权限。Tauri 的系统 OpenSSH 实现保持独立。WSL 作为可切换环境仍延期，设置不自动探测发行版；fixture 不连接真实主机。

平台页已接入固定路径下的设置字段补丁、原始版本源码编辑、Claude/Codex/Grok 账户与 OpenCode/Codex 供应商操作。用量与会话页通过共享应用层读取 Home/Usage 和归档会话，保留精确数值、过滤、分页与 provider fidelity。Codex OAuth 已接入共享控制器、手动回调和取消清理；用量导入已接入安装的 llmusage CLI、状态与取消，Codex quota 请求沿用现有服务并明确触发。Codex 账户页提供登录、添加／导入、配额和回调诊断四个入口。展开只显示任务内容，退出前可保留或丢弃草稿。三种配额目标和 OAuth 的回调、提交、取消均用隔离替身验证，Windows 原生窗口另行检查了按键和焦点。演示模式禁用真实授权与外部配额请求。

侧栏和 Claude Code、Codex、Grok、Antigravity、OpenCode 平台内的「用量」共享概览、明细与记录。概览默认最近 30 天，提供费用、Token、请求、活跃天数、上一等长周期和逐日精确值。明细包含排行与独立覆盖 366 天的请求热力图，记录可翻页和展开。平台内固定本平台。刷新只读取当前报表；同步使用独立的来源和日期范围，明确确认后才启动导入。Windows 合成导入的启动步骤见下方原生 fixture 说明。[用量重设计 #228](https://github.com/bahayonghang/ccr/issues/228)

`just gpui-dev --probe` 保留 **01 原生输入探针**，仅使用内存状态，不读取个人配置。
早期里程碑（`10-17-gpui-01-foundation` 至 `10-17-gpui-04-profiles`）的编译、headless interaction 与原生运行任务记录已完成归档，未运行项不表示支持已验证。

## 开发

在仓库根运行：

```text
just gpui-help
just gpui-doctor
just gpui-dev
just gpui-build-debug
just gpui-build
just gpui-package
just gpui-ci
just gpui-test-ui
just gpui-audit
```

也可进入本目录，将根命令的 `gpui-` 前缀替换为 `desktop-` 后运行，例如 `just desktop-dev`。根只转发至子 justfile，确保 Cargo 从本目录加载
`.cargo/config.toml`。构建与测试使用 `--locked`；构建入口验证 Cargo metadata，
拒绝将 target 重定向到根 CLI、Tauri 或其他目录的环境覆盖。`gpui-clean` 再次验证 workspace / target 的绝对路径及链接目标，仅清理本目录 `target/`。

若官方状态与文件身份确认 PATH 中的 Cargo 是会自动迁移 target 的 mbx shim，
桌面命令仅在子进程中选择当前项目的 rustup Cargo，并配对同一工具链的 rustc/rustdoc。
这保留桌面本地 target，不修改全局 PATH 或 mbx 设置；普通 Cargo 继续原样使用。
无法确定 shim 身份时明确失败，避免静默改用共享目录。边界与真实退出码由 Python 回归覆盖。
如果报错显示 `ccr-desktop/target` 指向外部目录，先停止使用该目录的构建，再移开链接本身，
保留链接指向的产物。重新运行 `just gpui-dev` 会在工作区创建实际的 `target/` 目录。
运行桌面 Cargo 命令时，从 `ccr-desktop/` 进入以加载其 `.cargo/config.toml`，避免对桌面工作区运行 `mbx adopt`。

`gpui-ci` 顺序执行 fmt-check、check、lint、默认并行 test、release build；
不会隐式执行 fmt 或 version-sync 修复。`gpui-fmt` 是单独的显式修复命令。

`gpui-dev` 将参数作为独立 argv 转发，fixture 路径包含空格时应按当前 shell 的规则引用。
`gpui-package` 生成当前主机的未签名便携 ZIP，输出到独立 `target/package/`。
它先在 `target/sidecar/` 构建同版本 CCR CLI，校验版本，再将 CLI SHA256 仅注入 GPUI
release 编译子进程；包内并排提供两个可执行文件、LICENSE 和双文件哈希清单。
这保留命令工作台的 release sidecar 身份校验，不依赖用户 PATH 中另一份 CCR。
该命令不生成安装器、不签名、不发布，也不代表其他操作系统的构建或原生验收已通过。
`gpui-test-ui` 使用 GPUI Kit 的真实控件和 headless window，不能替代操作系统
IME、屏幕阅读器、DPI 或原生截图验收。所有新入口在 Windows / Unix 都保留失败退出码。

## 平台先决条件

- Windows：MSVC C++ Build Tools、Windows SDK、DirectX 11 GPU / 驱动。
- macOS：Xcode command line tools、Metal GPU / 驱动、图形会话。
- Linux：C/C++ linker、pkg-config、fontconfig、freetype2、xkbcommon、xkbcommon-x11、Wayland / XCB
  开发库、Vulkan GPU / 驱动以及 X11 / Wayland 图形会话。

Linux doctor 同时检查 `xkbcommon` 和 `xkbcommon-x11` 的 pkg-config 开发入口；缺失时
显示错误并返回非零。Ubuntu 的后者由 `libxkbcommon-x11-dev` 提供
`xkbcommon-x11.pc` 和未版本化的 `libxkbcommon-x11.so` 链接入口，参见
[官方文件清单](https://packages.ubuntu.com/noble/amd64/libxkbcommon-x11-dev/filelist)。
仅有 runtime `libxkbcommon-x11.so.0` 不足以完成链接；doctor 不会自动安装开发包。

doctor 只读检查工具与 Cargo 路径；Windows 的链接器/SDK 由实际构建验证，GPU 必须
启动原生窗口验证。它不安装系统软件，不将打印的先决条件清单计为已验证。
GPUI 栈为 `gpui-kit 0.12.0`（精确解析 `gpui-pre` / `gpui-pre-windows 0.3.15`），Windows
无障碍适配器为打补丁的 `accesskit_windows 0.35.3`。gpui-pre 0.3.15 需要 Rust 1.100 才稳定的 API，
因此本独立 workspace 由 `ccr-desktop/rust-toolchain.toml` 固定 Rust 1.100.1、声明 MSRV 1.100；
仓库根 CLI / Tauri 仍使用 1.98.0。详见[依赖选择与验证](dependencies.md)。

## 设计与验证

[DESIGN.md](DESIGN.md) 是已批准的原生设计源（`design-atlas` `style:native-glass` 跨平台系统背景路线，不 fork 上游 GPUI 引擎）；唯一 token 与强调色守卫映射位于 `src/theme.rs` 与 `src/theme/accent.rs`。窗口材质由 `src/material.rs`（及 `src/material/dwm.rs`、`system.rs`、`root.rs`）按严格优先级（高对比度 > OLED 纯黑 > DirectComposition > 减弱透明度/应用关闭 > OS 能力上限 > 用户选择）解析：Windows 11（`build >= 22621`）提供 Mica / Mica Alt / Acrylic / 实色（条件展开 ClearType 不透明交换链开关，离开 Acrylic 前先清除残留亚克力属性并恢复默认圆角）；Windows 10（`17763 <= build < 22621`）提供实色 / Acrylic；macOS 提供 Vibrancy / 实色；Linux 固定阶梯实色。主侧栏与双栏设置页导航栏统一为 `6px` 圆角中性选区 + `3px` 左侧强调色竖条（仅 `400 / 600` 字重）。全局设置采用 `232px` 导航栏 + 实时跨分页搜索跳转高亮（`<= 760px` 自动折叠为 `56px` 图标条）与 `max-w: 980px` 卡片化四页（外观、工作台偏好、执行环境、诊断），支持 System / Light / Dark / OLED 纯黑、6 组精选强调色与 WCAG AA 守护的系统强调色跟随，以及诊断页只读显示/材质状态读数。全部下拉、开关、卡片与 tooltip 保持无阴影不透明 `flyout` / `tip` 基线，`tests/style_guard.rs` 强制无阴影弹层、单点窗口背景归属、设置/侧栏无 `FontWeight::MEDIUM` 与主题模块外无硬编码十六进制色值。偏好文件保持 `version: 1` 与坏文件拒绝覆盖保护，保存在独立 `ccr/desktop-gpui/preferences.json`。Windows 11 Build 26300（120 DPI）原生验收（轨 A 非激活布局与 4 分页 UIA、沙箱 `PrintWindow` 材质/DWM/圆角恢复/搜索跳转/诊断、ETW 60s 空闲 `1` 帧及独立视觉复核 14/14 PASS）见 [设置重构与跨平台材质原生验收](../.trellis/research/gpui-settings-350/native.md)；用户交互 `Default` 桌面真前台 `BitBlt`、macOS 实机 Vibrancy 与无障碍回退、真实 Windows 10 发行版、Linux 实机、系统高对比度/透明开关实时切换与 150% DPI 仍记为未实测项。

### 窗口关闭与登录启动（#375）

关闭窗口默认询问，仍可选择直接退出。「设置 → 工作台偏好」另有两个相互独立、默认关闭的 Windows 开关。其他平台和演示模式不连接系统后端，保留前台使用和原退出策略。

- **关闭到托盘**只在图标与恢复入口就绪时隐藏原窗口，任务继续运行。可从图标或托盘菜单恢复。若图标丢失，只唤回由托盘隐藏的窗口，已最小化的窗口保持原状。无法恢复时，应用保留监视器，尝试重建丢失的图标，并通过系统提示框提供「重试恢复」和「退出 CCR」。默认重试，草稿保留在原窗口。连续恢复失败不会自动退出。
- **托盘暂时不可用时**，关闭窗口仍按原策略处理。已选择的偏好会保留到下次启动，可在工作台偏好中「取消重试」。诊断页分别显示图标状态和实际隐藏、恢复记录。
- **多开窗口**各自保留本次运行的托盘状态和退出确认策略。切换设置分区、保存窗口位置或退出时，会保留其他实例最新保存的两项选择。队列已满或保存失败时，更改只对当前会话生效。重新选择或点击「重试保存」才能再次提交失败的选项。
- **退出 CCR** 可从托盘、设置、应用菜单或 Ctrl/Cmd+Q 触发。若选择直接退出，托盘退出无需先恢复窗口。若选择退出前询问，原窗口无法显示时由系统提示框确认，明确退出会放弃未保存的更改。退出时保存窗口状态，停止派发新任务，等待在途任务报告实际结果。直接调用平台应用退出仍受 GPUI 缺少公开 veto hook 限制，不能保证经过窗口确认。
- **登录时自动启动**只注册当前用户的 Windows `Run` 值 `io.github.ccr.gpui`，不安装服务。即使托盘不可用也可核对和注销。进入工作台偏好或重新激活该页时会重读状态。注册和注销都在同一笔注册表事务内复核归属后修改，再回读核对。其他注册项不会被替换，冲突或失败时可重新核对。已注册仍可能被 Windows 禁止启动。移动可执行文件前请先注销。
- **登录启动去重**覆盖本机普通启动、指定本机 Insights 路径和登录启动。同一 Windows 会话中，手动和登录启动相遇时仅保留先到的实例，重复登录启动也会退出。纯手动启动仍可多开。无法核对会话标记时，只允许手动前台启动。

`src/shell/lifecycle/tests.rs` 和 `src/shell/settings/workbench.rs` 使用能力替身、隔离偏好、受控任务和 GPUI 测试窗口，覆盖图标丢失、连续恢复失败后的草稿保留与退出选择、偏好保留和撤销、注册项被替换、两种启动顺序、手动多开、退出观察者与在途终态，以及三主题下启动失败、冲突和重新核对时的键盘焦点。测试窗口支持模拟失活，不支持真实最小化。Windows 图标、系统提示框、菜单操作、隐藏与聚焦、最小化、注册表事务、登录启动和实例去重须另行授权实测，记录并恢复原设置。实际签到联验另行进行。

按用户 2026-10-18 指令，本轮只验证核心导航、读取筛选、错误重试、取消/退出、中英文、主题和输入。窗口尺寸/缩放/DPI 矩阵明确 user-deferred，未计通过。原生中文 IME、系统字体 fallback、屏幕阅读器与其他 OS 仍分别以实际证据为准。
性能比较必须先采集同机 Tauri release 基线，再测 GPUI release；空探针不代表完整迁移性能。
提供上文的本机便携打包入口；签名、安装器和发布仍未提供。

## 安全 fixture 原生验证

### Windows 托盘和登录启动专用验收

仅在获准操作真实系统后使用。普通 `ccr-gpui` 的演示模式保持系统集成关闭，包括启用全部 Cargo 特性时。独立验收程序沿用正常的登录参数解析、会话去重、托盘和当前用户登录项。**托盘与 Windows 登录项是真实的**，配置、工作台偏好和业务数据使用隔离夹具。

1. 在 `ccr-desktop` 运行 `python scripts/desktop.py cargo build --locked --features native-lifecycle-fixture --bin ccr-gpui-lifecycle`。默认构建不包含此程序。
2. 运行 `python scripts/desktop.py cargo test --locked --features native-lifecycle-fixture --lib runtime::lifecycle_fixture::tests::prepare_native_lifecycle_fixture -- --ignored --exact --nocapture --skip export_bindings`。此显式准备测试会在系统临时目录下新建 `ccr-lifecycle-<随机后缀>`，输出 `CCR_LIFECYCLE_FIXTURE=<目录名>`，用夹具内的锁生成空白合成 `profiles.db`、`profiles.toml`、`config.toml` 和专用标记 `.ccr-lifecycle-fixture`。
3. 将 `target/debug/ccr-gpui-lifecycle.exe` 复制到刚生成的目录，保留文件名。启动前检查整棵夹具目录，遇到重解析点、多硬链接文件、缺少必要文件、标记不符或目录数据库不可读均拒绝启动。运行中保持夹具独占，不替换文件或引入链接。
4. 先记录当前用户 CCR 登录项原状。验收程序仅接受无参数启动或单独的 `--autostart`。设置 `CCR_FIXTURE_SETTINGS=1` 可直达设置。登录项指向临时目录中的验收程序，缺少标记时不会改为读取本机配置。
5. 结束前关闭夹具创建的登录项并核对原状，确认没有运行中的夹具实例，再清理临时目录。遇到既有登录项冲突时保留原项。

### 普通隔离夹具

仅对已经由 `ccr-config` API 创建的独立测试 catalog 使用以下参数；不把真实配置复制为测试数据，
不修改 `HOME`。路径须成对传入，profiles 参数传领域 API 的 legacy 路径，领域 owner 会读取其旁的
`profiles.db`。读取本身不创建或迁移 catalog。执行明确的编辑/应用动作会修改这些测试 catalog；辅助运行目录、锁、历史与其他平台 catalog 均限制在 profiles 所在目录下的 `desktop-profile-fixture/`。传入 registry 路径始终原样用于 marker；不要把真实配置路径传作 fixture。同目录通用配置备份位于声明的 profiles 父目录，fixture 的清理入口只由该已声明目录内部绑定，保留原有深度与扩展名规则；运行、锁和历史路径不随清理根改变。

```text
just gpui-dev --fixture-profiles <fixture>/profiles.toml --fixture-registry <fixture>/config.toml
just gpui-dev --fixture-profiles <fixture>/profiles.toml --fixture-registry <fixture>/config.toml --fixture-read-delay-ms 3000
```

fixture 窗口明确标注“演示数据”，慢读取额外标注“受控慢读取”。延迟范围为 0 至 30000ms，
缺少成对 fixture 路径时拒绝使用延迟参数，生产源不会受此参数影响。验证操作：

1. 读取期间在筛选框输入中英文并删除，输入立即呈现；改变筛选会取消旧读取订阅并增加 generation。
2. 读取完成后点击行或用列表焦点下的上下键选择，详情只展示脱敏凭据；刷新重新调用领域查询。
3. 空筛选、无匹配名称、缺少 catalog、格式错误分别检查 loading / empty / error 与重试；
   修复 fixture 后点刷新，不在产品端自动初始化或迁移。
4. 慢读取期间关闭窗口，订阅请求取消，已经开始的领域 I/O 完成后才结束任务。退出 hook 请求清理；
   GPUI 的 hook 只有 200ms 预算，event loop 返回后 runtime owner 仍会最终 join 全部已启动工作。

运行时通知每订阅容量 128，进度 100ms 合并，权威终态独立保留并优先读取，不依赖丢弃式进度通知。
最多接纳 128 个任务，最多 4 个 blocking worker。命令工作台复用共享命令策略和进程网关，保留每流最多500行/512KiB，原生日志按 mono 行高虚拟化，单行显示不超过8KiB。离页后任务由应用持有，返回后自动恢复保留的快照和订阅；终态不会被迟到的运行状态覆盖。
这些机制和 headless 交互测试不等同于原生截图、三平台或性能验收。

观测域的独立数据根必须一次提供三个绝对路径：

```text
just gpui-dev --fixture-profiles <absolute-fixture>/profiles.toml --fixture-registry <absolute-fixture>/config.toml --insights-usage-root <absolute-usage-root> --insights-archive-db <absolute-archive.db> --insights-provider-home <absolute-provider-home>
```

缺少用量数据库时显示明确错误，不伪造零值或自动同步。读取与会话正文均经有界后台运行时；离开页面清除临时正文并拒绝过期结果。打开页面不自动启动用量导入、配额刷新或登录；这些操作需要明确触发，fixture 仍拒绝真实主机导入和外部服务。

原生观测 fixture 的三个路径须原样使用生成的 `fixture.json` 字段；不要重新拼接或移除 Windows `\\?\` 前缀，否则会改变来源身份。

原生同步验收可在上述参数后追加 `--fixture-usage-import cancel` 或
`--fixture-usage-import partial`。profiles 的父目录须位于当前源码 checkout 的
`outputs/desktop/` 下，目录中须有 `.ccr-gpui-usage-import-fixture`，内容为
`ccr-gpui-usage-import-fixture-v1`（UTF-8，无换行）。profiles、registry 和三个观测路径
也须在该目录内。菜单以「合成导入」标示演示；只在确认同步后启动，固定产生所选来源的
演示进度，不启动 llmusage 子进程、连接 SSH 或写入用量库和 Claude 工具记录。
`cancel` 可在运行后 30 秒内点「取消导入」，界面先显示等待清理，再显示已取消。
`partial` 报告新增 2 条和 1 个来源错误，供核对部分更新及报表条件保留。普通 fixture
仍禁用导入。

### 签到旧库与恢复（#363）

打开、重读、查看历史或预览导入不升级本机库。旧版 Tauri 数据库缺少 `extra_config`、`error_code` 或 `builtin_id` 时，读连接使用临时默认值。首次需要补列的写入会验证已有凭据和原设备密钥，在共享数据库旁创建并校验 `checkin-pre-<UUID>.bak`，再在同一写锁下事务补列。不会借此执行其他业务的升级或回填提供商身份。

- 密钥不匹配时恢复原设备密钥，不要重新生成。旧库待升级时，改名也要先恢复密钥。已兼容的库仍可修改名称和启停状态。多个客户端同时首次开户时共用最先写入的密钥。首次开户时若无法创建密钥，请检查本机存储空间和写入权限。
- 批量删除按账户逐项提交。若另一端升级了数据库，本次删除会停止。回执会列出已删除、失败和未尝试的账户。请使用兼容的 CCR 版本重读，核对剩余账户后再操作。
- 只改名称时，保留其他客户端刚写入的凭据、启停状态和提供商地址。凭据读取失败时仍能修改已兼容库中的名称和启停状态。恢复密钥后需重开编辑器。编辑器会显示所选站点的地址。若另一端改过凭据或站点地址，请取消编辑，重新读取列表并核对站点后再编辑。密钥可用但 Cookie 格式有误时，请编辑账户更换 Cookie。
- 确认导入时会在写锁内核对数据库版本和本机数据。数据已变更时需要重新预览。导入保留本机额外配置和最近签到、余额更新时间。若中途某一条写入失败，之前成功的条目可能已经提交，请按回执和备份核对。备份成功后若导入中断，回执会保留备份名。若整笔事务回滚，导入数量为零。
- 命令收藏、历史及观察器复用主库池，不会触发旧签到表升级。完整 Tauri 初始化在修改旧签到表前也会检查凭据和备份。导入预览或提交遇到目标库版本不兼容时，请换用匹配的客户端。
- 备份失败先检查磁盘和权限，升级失败先重读。仍不可读时关闭所有使用共享库的客户端，另存当前数据库及其 WAL 等附属文件，核对故障时间附近的备份、完整性和关联数据。备份含其他业务数据，整库恢复可能覆盖之后的变更，不自动回滚；原设备密钥须另行保管。
- `src/runtime/checkin/operations/compat_tests.rs` 使用合成 SQLite、临时密钥及锁目录、完整应用迁移和旧版 SQL，覆盖新旧客户端往返及并发更新。`src/features/checkin/credentials.rs` 的无头窗口验证表单提交，并在 960×640、20px 字号及浅色、深色、OLED 下检查密钥、导入备份、升级和未来版本的错误提示，检查 Esc 退出后的焦点回退。未运行历史版本的 Tauri 二进制，也未在真实用户库、原生窗口或真实站点操作。

### 查询签到记录（#367）

在「签到记录」按本机日期、状态、提供商、账户和关键词组合筛选。日期按 `YYYY-MM-DD` 填写，起止日都包含在内，留空表示该侧不限。关键词按字面匹配脱敏后的账户名、提供商名和原因。每页最多 20 次尝试，同一账户同一天的多次执行分别保留。上方今日摘要与总览一致，只统计启用且站点已启用并支持签到的账户，与筛选命中数分开。

按 Tab 可聚焦完整脱敏原因和错误码。已签记录中的固定原因「今日已签到」在流水及其辅助功能标签中显示为「当日已签」，指记录对应的日期。站点自定义原因和数据库原文保持不变。结果待确认时先核实站点状态。成功记录只显示明确奖励，保留零值，排除旧版标注为余额差推断的金额。

账户序号帮助辨认同名项，实际跳转会复核本机账户和提供商的 ID 与创建时间。原账户或站点已删除或被替换时，记录会提示无法打开。旧库只保存关联 ID，无法恢复改名前的名称。详情与流水并排显示时，可以保留详情继续翻页和修改筛选。

旧库中 SQLite 自动写入的时间按 UTC 解读，随后转为本机日期。详情会再次复核账户与站点，并排除早于当前账户或站点创建时间的签到和余额。修复凭据后会重读原页，保留筛选并在原按钮仍可用时恢复焦点和滚动位置。

改名后可继续按原筛选查看记录。翻页或修改条件时，如果原账户或站点已删除或被替换，页面会提示清除筛选，或刷新后重新选择。某个账户的余额快照时间异常时，其他账户和签到记录仍可查看。

在 `ccr-desktop` 运行 `python scripts/desktop.py cargo test --locked --lib -- --skip export_bindings features::checkin::tests::history record_repair_restores` 可复查隔离 SQLite 和无头窗口中的跨日边界、重名、改名、ID 复用、翻页返回、修复保存、重试及敏感字段遮蔽。这些测试未覆盖真实站点、原生窗口、输入法和屏幕阅读器。

### 签到配置、统计与导入恢复（#376）

「签到管理 → 导入导出」始终使用本机库。「选择文件」和「另存为」只填入路径，也可直接输入绝对路径。选择、取消、预览均不建库、不生成密钥、不联系站点。演示环境仅接受夹具目录内的路径。

- **导入。** 先核对新增、冲突和默认跳过数。加密 Cookies 需要原设备密钥。已有密钥损坏时，预览会在建库或备份前停止。只使用可信配置，并为每个账户提供来源站点。同名或同 ID 的站点必须指向同一部署，内置协议、请求路径和认证方式都要一致。请检查地址中的空白字符及 WAF、Cloudflare 缓存冲突。覆盖需要单独确认，不能更改已有账户的站点或用户 ID。解密失败或源文件、密钥、目标数据变化时，核对后重新预览。
- **导出。** 选择新文件，已有文件不会被覆盖。设备配置包含站点及 Cookie 账户的名称、用户 ID 和加密 Cookies，未包含令牌账户、备注、分组、标签、流水、余额、缓存和扩展凭据。请保管好文件及原密钥，单独拷贝配置无法在其他设备上解密。今日统计按本机日期汇总支持签到的启用账户，导出账户、完成、未完成和失败计数。待确认或跳过的计数非零时另列。每个账户只计一次，当天成功优先。
- **恢复。** 已有库导入前会在签到存储的 `backups/` 下保存经校验的完整共享库快照。首次建库没有旧库备份。「核对上次导入备份」可在重启后查看最近一次有备份且实际写入的导入。核对文件名、UTC 时间及影响后确认。恢复前另存 `pre-restore-*.db`。恢复只还原受影响的站点与账户，撤销新增项，保留流水、余额和其他功能数据。后续配置变更、新关联或快照校验失败会阻止操作。整库备份可能含其他应用数据，请妥善保管。此入口不用于回滚数据库升级。

隔离证据见 [GPUI 替身操作](src/features/checkin/tests.rs) 和 [合成 SQLite 回归](../crates/ccr-checkin/src/managers/checkin/export_transfer/tests.rs)。覆盖选择与取消、改错、跳过与覆盖、保留历史和本机资料、旧库日期、错密钥、损坏快照、并发变化和恢复失败回滚。未实测系统对话框、原生视觉、真实账号或远端服务。

### 签到账户表格与批量管理（#364）

- 在账户编辑器展开备注、分组和标签。标签用中文或英文逗号分隔。它们保存在本机共享库的 `extra_config.ccr_account_profile` 中，属于明文资料，请勿填写凭据。
- 可按名称、提供商、今日状态和余额排序。今日状态按本地日期汇总，已完成优先，读取失败显示未知。余额来自已保存的快照。自动签到暂显示「未配置」。
- 点击账户查看详情，勾选复选框加入批量操作。方向键和 Home、End 可移动行焦点。更改筛选条件会保留已勾选的账户，批量栏显示隐藏数量。「全部启用」始终覆盖所有启用账户。
- 删除确认后先在签到目录的 `backups` 下生成并校验 `pre-delete-*.db` 整库备份。备份失败时不删除。批量启停和删除逐项检查账户及提供商。若上一项完成后，下一账户的签到记录或余额已与备份不同，会保留该账户并在回执中标记失败。恢复整库前先保留后续变更。
- 确认后如有其他客户端更换账户凭据，排队中的该项不会发送。请求已发出时站点可能已经处理，响应不会写到身份已变更的账户。旧失败结果中的「编辑凭据」只对原账户有效。
- `src/features/checkin/account_table_tests.rs` 使用临时数据库和无头窗口检查重名账户、跨筛选多选、1,100 行键盘定位与返回、无密钥编辑、目标变更、取消和备份。该组用例未连接真实站点，未验证原生窗口和系统缩放。

### 账户详情与历史分析（#365）

点击账户名称打开详情，勾选框仍只控制批量范围。宽窗并排查看列表与详情，窄窗用「返回账户」回到原来的搜索、排序和滚动位置。详情显示完整名称、归属、备注、分组、标签和余额采样时间。进入详情、切月和选日只读本机库，凭据保持隐藏。账户调度覆盖由 #372 接入。

月历按本机日期列出成功、当日已签、失败、待确认和跳过的次数。成功或当日已签都计入签到天数。同一账户同一天只取首次可核实的成功奖励，按单位分别展示，保留零值。当日已签、旧版余额差推断和单位不明的金额不计入奖励。即使未记录上次签到时间，月历仍可显示签到记录。没有余额采样不能用来判断是否签到。

趋势可选所选月、7/30/90 天或自定天数。余额按当天末次实测，缺采样时注明沿用来源日期。末次读数损坏或单位不明会中断沿用，无法排序的采样时间会使该账户余额历史不可用。超过本次读取时刻前 24 小时的快照标为过期。展开「逐日数值」后可用 Tab 查看各日结果，原始余额快照保留同日多次实测。

连接测试、编辑、启停、适用站点的 CDK 和危险区删除都针对详情中的账户。发送或写入前会复核目标。刷新时发现站点或账户身份变更，会丢弃旧的 CDK 草稿和该身份的操作错误提示。删除须再次确认，先校验本机数据库备份，再移除所列账户及关联记录。原账户或站点已被替换时，请重新读取并选择。

在 `ccr-desktop` 下运行 `python scripts/desktop.py cargo test --locked --lib checkin -- --skip export_bindings` 复核临时 SQLite、回环和无头交互用例。#365 未验证真实站点、原生窗口、屏幕阅读器或显示缩放。

### 手动签到与待确认记录（#368）

今日数量按账户汇总，只纳入已启用且站点支持签到的账户。当前站点均按本机日期计算。只有已知站点提供明确的重置规则时才可覆盖本机日界。账户或提供商重建前的流水保留在历史中，不计入新身份的今日结果。

同一账户已有请求时请等待。成功和今日已签都算一次完成，只有成功回执中的明确奖励计入统计。余额刷新失败不撤销完成结果。预查没有明确成功证据、用户标识不一致或站点拒绝访问时，系统会停止提交。未填写 API 用户时，系统会用预查取得的站点用户标识核对回执和后续只读查询。只有明确尚未提交的临时故障可安全重试。已提交后若站点返回无效代码、网关超时或矛盾结果，系统会保留待确认记录。

发出签到请求前，本机会先保存待确认记录。中断、超时或回执不明确时，重新打开应用仍可用「核实状态」只读查询。若旧流水无法核实原身份、账户凭据已经更换、站点未提供可用状态或仍无法确认，请到站点人工核对。本机不会在当天自动补发该笔请求，也无法保证远端只执行一次。 同一业务日优先显示完成，再显示待确认。其他结果以最新一次为准。新流水写入后，旧请求返回也不会覆盖它。

仓库根目录运行 `cargo test --locked -p ccr-checkin execution_tests -- --skip export_bindings` 可复查两个实例共用临时库、重启恢复、跨日和合成站点重置。回环服务断言同一日成功只提交一次，预查期间停用、改身份或移除密钥后提交零次。下方 GPUI 测试中的 `unresolved_attempt_is_consistent_across_accounts_summary_and_records` 对照账户、汇总和流水。证据限于隔离夹具和测试窗口，未访问真实账户或站点。

### 批量签到任务（#369）

从账户行、勾选栏或页头发起签到。页头始终覆盖全部启用账户，搜索不会缩小范围。确认前可以翻页核对账户、站点和目标数量，每批最多 1,000 项。确认后最多同时处理三个站点，同一来源的账户依次执行。若排队时账户或站点已变更，请重新核对后再操作。

任务面板可收起。本次运行中离页再回，仍能查看最近一批的进度和结果。若下一批未通过复核，面板保留上次结果。使用 Tab 移动到「收起任务」「展开任务」或「停止后续任务」，按 Enter 操作。停止后，已获提交许可的请求仍等待实际结果。未获许可的签到和未发出的后续余额查询停止。成功、已签到、停用、待确认、失败与未执行分别计数。

签到成功或发现已签到后会查询余额，过去 30 秒内已刷新则沿用该样本。仅核实待确认记录时只查签到状态。若余额查询被拒绝或站点返回的用户 ID 与签到时不符，面板单独标明余额刷新失败，保留原余额和签到结果。

在 `ccr-desktop` 下运行 `python scripts/desktop.py cargo test --locked --lib checkin_batch -- --skip export_bindings`。隔离夹具核对多站并发、排队停用、停止时的预查与在途提交、待确认流水和余额失败后的奖励。GPUI 测试窗口覆盖键盘操作、重入、1,000 项分页和超限提示。真实站点和 Windows 原生窗口未验。

### 签到工作台的本地提供商夹具

在仓库根运行 `python ccr-desktop/scripts/checkin_fixture.py`，保持该终端开启。它在本次检出的
`outputs/desktop/checkin-*` 新建一份合成配置，绑定 `127.0.0.1` 的空闲端口，并打印第二个终端
的 `just gpui-dev` 命令和导入文件绝对路径。从侧栏进入「签到管理」→「导入导出」，粘贴
`accounts.json` 的绝对路径，预览再确认。首次导入在该目录生成签到库和设备密钥。每次重启
脚本都会生成独立的库目录和端口，可从头复测。Ctrl+C 停止测试服务。

复测首次开户时，从「签到总览」打开「自定义提供商」再取消，或从「导入配置」预览夹具文件再取消，两者都保留无库状态。也可搜索内置目录、叠加能力筛选并清除；目录标明的是声明，不代表站点经过实测。点击「添加」才保存站点并重读，随后打开该站点的账户表单。取消开户不会删除已添加的站点。已有站点可直接选择并开户，旧记录匹配目录不会回填标识。测试只使用本次夹具数据。

开户前，请核对提供商名称旁的协议、主机和端口。目录会区分地址不符和多个本机记录指向同一站点两种情况。点击「查看提供商」可核对本机记录。内置和自定义入口都检查完整基础地址，同一主机的不同部署路径可以分别添加。若旧配置的请求路径会把凭据发往其他主机，请先修正路径。

从「添加账户」选择站点。从目录或已配置的提供商进入时会带入该站点。选择「使用 Cookie」，填写账户名称和 Session 值，需要时填写 API 用户标识。高级输入接受由字符串键值对组成的 Cookie JSON。切换站点或认证方式会清空凭据和 API 用户标识。添加期间会暂时锁定目录筛选。取消开户后焦点回到原按钮，从首次开户详情返回时焦点落在新账户上。

「测试身份」只向选定站点读取用户信息。核对地址和遮蔽后的用户标识，再点「保存账户」。可返回修改并重新测试，或选择「跳过测试」，按「尚未验证」保存。重新读取站点期间或读取失败时不能保存。若站点已变更，请重新选站。身份结果仅适用于本次开户草稿，不能证明签到可用。

站点限流或暂时不可用时，请稍后重试身份测试。若站点返回的用户标识或业务状态互相冲突，应用不会将身份标记为已验证。

保存会加密 Cookie。要立即签到，请在新账户详情点「首次签到」，核对账户和站点后单独确认。开户回执和最近结果中的「已签到」只说明请求时的状态。若当日结果仍待确认，可在账户详情点「核实状态」。确认后只读取站点状态，不重复提交签到。若仍无法判断，请到站点核实。签到失败时账户仍在，无需重复开户。站点未启用或不支持签到时不提供首次签到入口。

首次签到在提交前被拦截或停止时，开户回执和任务面板都会显示「未执行」。账户仍已保存，不会新增签到流水。

[开户测试](src/features/checkin/enrollment_tests.rs) 通过本地回环覆盖只读身份核对、限流、临时故障、认证失败、超时、迟到响应、测试期间站点删除和重读改址。即使响应标记成功，外层或内层消息明确拒绝访问时仍无法通过身份测试。首次签到成功与失败均收到一次预查、一次提交，分别写入一条结果。预查已签时没有提交，最近结果也不宣称今日已签。

回环站点在首次提交后返回待确认时，应用自动补查一次。再点「核实状态」并确认，只多一次 GET，没有第二次 POST。站点确认同一账户当天已签到时，应用更新原记录并撤下核实提示，开户回执仍说明首次请求时未能确认。若站点仍未确认，则保留原待确认记录。两种情况下记录 ID 和时间均不变。

测试还覆盖从默认总览进入账户页后开户和取消。[目录测试](src/features/checkin/catalog_tests.rs) 核对切换站点清空凭据、取消、跳过和重复确认。以上使用无头窗口和隔离数据库，未验证真实站点、原生窗口或系统输入法。

### 用户令牌与人工验证（#362）

请先核对自定义站点确实部署了 New API `v1.0.0-rc.52`，且你信任显示的 HTTPS 域名和端口。选择「使用 New API 用户令牌」，填写站点签发的 `nap_` 用户令牌和数字用户 ID。模型调用密钥不适用。只支持标准根地址、标准路径和认证头，允许关闭签到。目录、其他版本和自定义路径没有本票的协议依据。CCR 不代发令牌，也不执行 OAuth。

[官方管理认证说明](https://docs.newapi.pro/zh/docs/api/management/auth) 与 [个人设置](https://docs.newapi.pro/zh/docs/guide/feature-guide/user/personal-setting) 说明用户身份和凭据来源。具体版本以 [令牌定义](https://github.com/QuantumNous/new-api/blob/04dfcbb7128982d78b63a2ecb15f6d20c7305f44/model/user_access_token.go#L17)、[签发代码](https://github.com/QuantumNous/new-api/blob/04dfcbb7128982d78b63a2ecb15f6d20c7305f44/controller/access_token.go#L154-L159)、[鉴权](https://github.com/QuantumNous/new-api/blob/04dfcbb7128982d78b63a2ecb15f6d20c7305f44/middleware/auth.go#L206-L273)、[路由](https://github.com/QuantumNous/new-api/blob/04dfcbb7128982d78b63a2ecb15f6d20c7305f44/router/api-router.go#L94-L146) 和 [权限映射](https://github.com/QuantumNous/new-api/blob/04dfcbb7128982d78b63a2ecb15f6d20c7305f44/middleware/access_token_routes.go#L66-L104) 为准。请求使用 `Authorization: Bearer` 和 `New-Api-User`，不附带 Cookie，不跟随重定向。

| 操作 | 路由与权限 | 确认证据 |
| --- | --- | --- |
| 身份核对、余额 | `GET /api/user/self` · `profile:read` | 成功且返回 ID 一致，余额另需 [quota 与 used_quota](https://github.com/QuantumNous/new-api/blob/04dfcbb7128982d78b63a2ecb15f6d20c7305f44/controller/user.go#L467-L515)，保留原始额度单位 |
| 查询签到 | `GET /api/user/checkin` · `wallet:read` | 身份通过，功能已启用，返回 [stats.checked_in_today](https://github.com/QuantumNous/new-api/blob/04dfcbb7128982d78b63a2ecb15f6d20c7305f44/model/checkin.go#L175) 布尔值 |
| 提交签到 | `POST /api/user/checkin` · `wallet:write` | 当天未签并通过防重检查，响应成功且有 [checkin_date 与 quota_awarded](https://github.com/QuantumNous/new-api/blob/04dfcbb7128982d78b63a2ecb15f6d20c7305f44/controller/checkin.go#L43-L62)。读权限不能证明有写权限 |

编辑时留空保留令牌。替换会先联网核对原用户，再核验完整备份并保存。本机移除会停用账户，旧备份仍包含密文。请另到站点撤销远程权限。站点改址或关联变化后，原令牌无法继续使用。配置导出不包含令牌账户，旧格式导入也不能覆盖它们。

站点明确返回 [权限不足](https://github.com/QuantumNous/new-api/blob/04dfcbb7128982d78b63a2ecb15f6d20c7305f44/middleware/auth.go#L289-L312) 时，按提示核对相应操作的权限。令牌过期时再替换凭据。提交回执的用户或日期不符、成功与拒绝信息冲突时，保留待确认并只读核实。总览和月历按 `quota · 站点来源` 显示原始余额和明确奖励。同一来源可汇总，不同站点分别统计，改址后不把旧值计入新站点。

遇到站点安全挑战时，在账户详情或开户失败提示中点「人工验证」。核对域名后主动打开系统浏览器，完成后在 10 分钟内点「返回复查身份」。打开浏览器不代表已通过。复查仅检查当前凭据，无法证明可提交签到。浏览器会话不会复制回应用。验证仍未通过时可再次打开站点、更新凭据或直接在站点处理。原有 WAF 管理和连接诊断继续可用。

[协议测试](../crates/ccr-checkin/src/services/checkin_service/execution_tests.rs) 在回环地址区分三项权限，核对请求头、错配身份、跨域重定向、重复提交拦截、密钥和混合账户备份恢复。[额度测试](../crates/ccr-checkin/tests/overview.rs) 检查同源汇总、换址和跨站隔离。[无头窗口](src/features/checkin/enrollment_tests.rs) 用浏览器替身验证取消、唤起失败、十分钟超时、仍需验证、凭据过期、复查、迟到响应和返回焦点。未使用真实账户、真实站点、系统浏览器或原生窗口。

在「提供商」查看站点地址、关联账户数、启停、验证缓存和本次运行的连接结果。展开能力说明，分别核对签到、余额、身份、人工验证和 CDK。选择关联账户可测试连接，兑换需要单独确认。保存和浏览都不会试发请求。没有可用兑换码或已经领取奖励时，保留原有兑换测试结论。保存 CDK 凭据需要原设备密钥，同时会加密本账户原有的独立奖励服务凭据。测试结论随本地配置版本变化或重启失效，远端静默升级后需重新测试。

「自定义提供商」默认使用 New API 兼容的 Cookie 协议。「仅余额」关闭签到，「未知协议」仅保存站点，选择兼容模板后才可开户。基础地址使用 HTTPS，本机回环测试可用 HTTP。展开高级设置调整以 `/` 开头的路径。认证头和前缀只保存配置，请勿填入密钥。已有账户时可改名和启停。若需更换地址或路径，请新建站点并单独开户。删除前需移除关联账户，确认后同时清除该站点的验证缓存。

在 `ccr-desktop` 下运行 `python scripts/desktop.py cargo test --locked --lib checkin -- --skip export_bindings` 可复查 #359 的无库浏览、首次写入失败与重试、旧记录地址冲突、并发改址和重复添加、键盘添加与返回、账户归属、三主题及 960×640 大字号布局。使用 GPUI 测试窗口、临时 SQLite 和回环服务，未覆盖真实站点、Windows 原生像素或 IME。

已有账户时，侧栏「签到管理」默认进入「签到总览」。摘要和月历按本机日期统计当前可签到的账户，排除账户或站点停用、缺失站点及不支持签到的账户。无目标显示 0/0。总览和账户页分别列出待签到、待确认、失败与跳过的数量。较新的跳过记录不会遮住待确认状态。待处理列表和最近记录会区分临时失败与普通失败。最近记录里的「当日已签」指该条记录的日期。成功及今日已签每个账户每天只计一次，奖励只计成功记录中首笔能核实数值和单位的金额。余额差和重复已签均不计。历史读取失败时，进度和奖励显示不可用，仍可查看余额。

账户页和总览均以读取时刻为准，忽略未来采样。总览的当前余额只纳入最近 24 小时的最新采样，过期读数仍可在账户页按时间核对。单位未知的读数不参与汇总，时间异常的账户不影响其他账户和签到流水。趋势按日展示近 30 天各账户当天末次采样，末次金额损坏时保留缺口。月历还可查看本月从 1 日起的明细，可逐月回看并返回本月。

筛选和查看详情不会触发站点请求。重新读取时，若所选站点或账户已被替换，总览会提示重新选择或清除筛选，之后再展示相关数据和修复入口。

用 `cargo test --locked -p ccr-checkin --test overview -- --skip export_bindings` 复核跨日、多币种、重复签到、孤立样本、异常读数和历史读取失败。在 `ccr-desktop` 下运行 `python scripts/desktop.py cargo test --locked --lib overview_tests -- --skip export_bindings` 可核对 GPUI 无头夹具中的筛选、奖励范围、月历明细、重名账户定位、修复入口和全局确认范围。#366 暂无真实站点、Windows 原生窗口或缩放主题矩阵验收。

在「管理验证 Cookie」选择站点并填写界面列出的验证字段。不要粘贴登录会话。Cloudflare 的 `cf_clearance` 与目录指定的 WAF 字段分开存储。缓存未过期仅表示仍在有效期内。选择关联账户后可校验站点是否接受这些凭据。清除操作同时移除该站点两类缓存。站点启停会影响所有关联账户，确认前请核对数量和地址。若保存时关联数量已变化，请刷新后重新确认。

需要独立奖励服务的兑换会在确认时显示目标网址。仅支持直接领取奖励的站点不显示兑换码输入框。若未确认兑换结果，请先核对账户，以免重复提交。

同一命令可复查 #360 的核心流程。`provider_editor_applies_templates_and_restores_the_selected_row` 验证地址规范化、模板切换和受保护删除。`provider_actions_disclose_impact_and_direct_reward_destination` 验证启停影响和外部服务确认。`provider_detail_reads_cf_cache_for_its_own_provider` 验证所选站点的缓存与人工校验入口。仓库根目录运行 `cargo test -p ccr-checkin -p ccr-db -- --skip export_bindings` 可复查共享协议、数据库和回环传输。回环服务模拟重定向，第二个监听端断言没有请求。该证据不涵盖原生系统材质、真实凭据或实际兑换。

- 进入「账户管理」并清空筛选，先从 Ready 行刷新余额，再立即从页头刷新余额。Ready 的近期刷新应跳过，
  Today 有实测值，Expired 失败；Disabled 没有进入该批。再次手动刷新 Ready 会多一条 GET。
- 搜索 Ready 后点「一键签到」，确认仍列出四个启用账户和各自的提供商。确认后切到其他页面再返回，
  核对 Ready 成功、Today 今日已签到、Expired 凭据错误、Paused provider 因提供商停用而跳过。
  若 Ready 和 Today 的余额都在 30 秒内刷新过，本批分别记录 2、1、1、0 次请求。缺少近期采样时，Ready 和 Today 各多一次余额 GET。Expired 预查收到 401 后停止。需要观察忙碌状态时，用 `--delay-ms 1000` 启动脚本。
- 清除搜索，选择 Disabled 与 Expired，确认「签到所选」只含两者。Disabled 跳过且没有请求。
  从 Expired 的结果项编辑凭据，取消或保存后回到该项。提供商始终对这个合成 ID 返回 401。
- 进入、重读、筛选与取消确认不会在服务端增加请求。余额按保存的币种、时间和账户重读；
  每轮请求编号会打印在服务终端，失败后已有快照及上次成功时间保留。

开发入口需要 Cargo feature `native-checkin-fixture`、开关 `--fixture-checkin-loopback`、
同目录的 `profiles.toml` 与 `config.toml`，以及内容为 `ccr-gpui-checkin-fixture-v1`
（UTF-8，无换行）的 `.ccr-gpui-checkin-fixture`。目录须在当前编译检出的实际
`outputs/desktop/` 下。脚本与启动参数均使用绝对路径。只有显式准入的自定义数值
loopback 提供商可以发送请求，客户端关闭代理和重定向。普通 fixture 与 Benchmark 禁止提供商请求。
默认构建不识别此专用开关。

### 同步工作台的本地 WebDAV 夹具

从普通合成 catalog 创建独立副本，使同一目录内有 `config.toml`、`profiles.db` 和
`.ccr-gpui-sync-fixture`。该目录须位于当前 checkout 的 `outputs/desktop/` 下，
标记内容为 `ccr-gpui-sync-fixture-v1`（UTF-8，无换行）。将测试服务绑定到数值
loopback 地址，并将该地址写入 fixture 的规范文件 `sync_folders.toml`。

```text
just gpui-dev --fixture-sync-loopback --fixture-profiles <fixture>/profiles.toml --fixture-registry <fixture>/config.toml
```

该选项只在启用了 `native-sync-fixture` 的开发构建中可用，`just gpui-dev` 会按参数选择构建。
它使用现有测试用 WebDAV 客户端，拒绝外部地址，禁用代理和重定向，保持普通演示及 SSH
的网络准入规则。空配置首次保存仍遵循正式 HTTPS 校验。需要检查 loopback 时，从应用外
写入合成设置后用「重读」载入，再显式测试连接。记录服务器请求数以检查进入、重读和保存
不触发连接。


指令文件入口已接入四个平台的固定用户文件，使用原始修订令牌保存、冲突保留草稿、离页清空临时明文。MCP 管理支持 Claude 用户/项目、Codex 和 Antigravity 的新增、编辑和删除，保存固定来源与原始版本，省略的凭据不被覆盖。OpenCode MCP 使用平台源文件编辑器；旧 Claude settings MCP 只读。

同步工作台先显示当前执行环境及 WebDAV 状态。本地重读和资产盘点与显式远端探测独立。五项配置资产可按单项或全部选择方向，核对目标与后果后再确认。敏感新写入使用 v2，只有显式允许且实际下载时才可导入明文 v1。普通文件夹按所选或全部已启用项独立传输。最近操作按执行环境恢复，显示逐项结果和可读取的备份。[同步 Windows 原生验收](../.trellis/research/archive/2026-11/gpui-sync-234/native.md)

从侧栏进入「签到管理」，页头标出「本机签到」。即使在状态栏选中 SSH 主机，签到仍使用本机保存的提供商、签到账户和记录。已有账户时，按币种查看余额、总额度和已消耗，搜索账户或提供商，再选择单个、勾选的或全部启用账户执行作业。离页后可返回逐项结果，从凭据错误项进入对应账户。账户详情还提供连接诊断、适用的 CDK、月历与趋势，「提供商」保留手工 WAF 管理与校验。内嵌浏览器 WAF 登录仍受 WebView 依赖限制。主工作台支持手动开户，签到 OAuth 待提供商公开协议核实。[Windows 原生验收](../.trellis/research/archive/2026-11/gpui-checkin-245/native.md) · [OAuth #251](https://github.com/bahayonghang/ccr/issues/251)

SSH 同步读取该主机的 `~/.ccr/sync_folders.toml`，四个固定文件资产（Claude settings / CLAUDE.md、Codex config / AGENTS.md）通过私有暂存复用 `ccr-sync` 的 HTTPS、冲突和加密协议，再以 SFTP 版本比较、备份、原子替换写回该主机。普通文件夹限定在捕获的远程 HOME 内：portable 路径、最多 128 节点/12 层、每文件 2MiB/总计 16MiB。多文件发布保留已写文件的远端备份，失败会报告部分完成；不承诺跨文件事务。远端 `ccr-platforms` 以及包含 SQLite 数据库或 sidecar 的文件夹明确拒绝，缺少远端数据库事务 owner 时不覆盖活跃 `profiles.db`。SSH 下解绑 WebDAV/清理旧凭据尚不可用；新建纯空目标目录不支持。空来源目录可上传。以上限制不改变本地同步能力。

SSH 用量显式调用该主机已安装的 `llmusage --home <远程HOME>/.llmusage sync --json-events`，缺 CLI 不运行本机工具。报告通过远端 Python3 标准 `sqlite3` 的只读 backup API 捕获 `~/.llmusage/llmusage.db`（包括已提交 WAL），经 SFTP 下载到按 host ID 隔离的本机私有临时缓存，再由 `ccr-usage` 只读投影。需要远端 Python3 带 sqlite3，根目录与源文件不得为符号链接。快照上限 64MiB，backup helper 最多 10 秒，下载绝对期限 10 分钟；取消后只等在途 SFTP 5 秒，无法证明清理时撤销原会话并报告失败。成功或失败都尝试精确清理远端快照，清理失败不发布缓存，可能需要在主机上手动清理残留 `.ccr-snapshot-*` 目录。本机临时缓存随请求释放。原配置与 Agent 会话预算不变。

已发出的私有 backup helper 在原 10 秒期限内结束，以便取得精确清理路径；页面离开取消后不再下载或发布缓存，清理完成再确认取消，不因正常导航撤销共享 SSH 连接。尚未开始时取消不执行 helper。

用量 schema 最低 10，提供商能力最低 14，兼容满足能力表的未来增量 schema；CCR 不迁移该数据库、不链接上游 llmusage Rust crate。NDJSON 使用原协议解析器与单行/尾部预算；`finished` 只是暂态，必须等远端 exec 和双流终态。远端执行取消或断线不能证明子进程树退出时报告 cleanup failure，不提前释放导入准入。未知用量与会话计数不显示为零，也不使用本机归档/Observer 填补。真实 SSH、系统凭据库交互、远端 Python/llmusage 版本、服务端原子 rename 与跨平台行为仍需真机验证。

命令工作台在一页内整合「目录 / 收藏 / 最近」命令列表、分词参数编排与按通道分组的运行账本，收敛为「运行 / 取消 + 命令帮助」入口并支持自动恢复观察与观察失败重试；安装入口复用现有领域服务。fixture 模式只运行标明的合成子进程，默认拒绝同步、签到与 SSH 的真实网络。上述源码与 fixture 验证不能替代真实 sidecar、外部服务或原生操作验收。[命令工作台 Windows 原生验收](../.trellis/research/archive/2026-11/gpui-command-239/native.md)

## 显式成对性能数据源

生成的 paired seed 使用单独的 `--benchmark-fixture-root <absolute-pair>/<S0|S1|S2>/gpui`，
与 `--probe`、旧 fixture 参数及三个 insights 参数互斥。该参数只加载已经生成的种子，
不会创建数据。旧 Fixture 的目录布局和合成子进程合同保持独立。

启动在创建窗口之前由有界 worker 验证 marker、成对 manifest、来源身份、目录边界和
四个数据库的 artifact hash，再冻结统一的 home/CCR/主库/归档/用量/锁/偏好根。
窗口标题包含 `Fixture benchmark-s0/s1/s2`。合法的本地配置操作仍可写入该根；
数据库输入一旦被操作改变，下次启动会拒绝原始 seed 身份，需恢复原始试验输入。
此模式拒绝 CLI 导入/命令执行、安装、OAuth、quota、SSH 和外部同步/签到请求。

manifest 的 UTC `as_of` 与时区通过共享 `ReportClock` 接入两端默认首页、用量预设、
Observer、最近 24 小时及滚动热图。显式自选日期/时区保留原值；正常 Local 和旧 Fixture
沿用既有时钟。Tauri 在共用窗口 builder 中仅给 Benchmark 注入只读报告上下文，
没有改写全局 Date、系统时间或真实 elapsed/timeout 时钟。

两端显式 Benchmark 启动复用 `ccr-app::benchmark::Seed`，同样遍历目录并完整 hash
四个数据库；非空 WAL/journal 拒绝加载，需先恢复静态原始输入。这些校验成本包含在
真实启动内，不从呈现时间中扣除。相同校验策略和 headless 数据读回不代表真实呈现或
预算已达标；两端目前仍为 `not_comparable`。
S2 的持续流量仅有 `not_emitted` 描述，尚无运行时 emitter；没有合格性能样本。
无窗口领域加载测试不代表原生呈现或真实 first-present 已通过。

## 核心键盘与命令记录

- F6 顺序切换侧栏、主区、状态区（命令页宽窗覆盖命令列表与工作列）；Shift+F6 反向切换。侧栏上下键选择焦点，Enter/Space 激活。Tab/Shift+Tab 保留 Kit 原生遍历。
- 配置列表上下键选行，Enter 打开详情，Escape 或“返回配置列表”返回并保留稳定配置名称。文本输入焦点下不拦截编辑方向键。
- 离开配置或命令记录页面会取消对应读取订阅，过期结果不能覆盖新页面。收藏写任务由应用持有，离开页面不会伪造取消或停止已开始的持久化。
- 命令编排参数按空格分词并支持双引号，仅提交给后端白名单校验，不经 shell 解析或执行；在编排区一键收藏当前命令与分词参数，新建收藏不写入最近执行历史。最近记录静止存储只保留命令名与结果，不保存位置参数。
- Fixture 的命令记录写入 registry 同级 `ui-state.db`，迁移只使用同级空 `ui-state-migration-home/`；生产通过既有数据库 pool owner，不能用 CCR_ROOT 假定隔离此数据库。

按钮保留 Kit 自身语义节点/动作，应用在同一节点补 disabled/busy 标记；禁用文字仍使用可读的语义色。只对实际可编辑输入使用原编辑器，未复制或改写 IME。Kit observation snapshot 在 synthetic callback 前采样，public debug tree 不导出 disabled/busy，均不能代替原生 UIA/screen-reader 状态验证。

资源页提供 Claude 文件与 settings 集合管理、Codex 本地与来源 agents，以及填充指令草稿的模板。MCP 支持单项预设和兼容源复制，秘密保留在后端会话中。窗口偏好在同一窗口恢复、观察并于关闭前保存；系统直接退出的限制见上文。

OpenCode 与 Antigravity 资源使用原有全局/项目目录；插件/扩展只提供既有只读清单。Usage 页可直接进入预算与定价，无须先建立用量数据库。签到导入预检当前密钥与原版本，配置导出不等于包含历史和额外账户设置的全库备份。

侧栏和平台 tab 共用同一用量报表。默认统计报告时区的今天和此前 29 个日历日，可选择时间、时区、来源、模型、提供商与项目。平台 tab 固定本平台。概览显示 llmusage 的 USD 估算、Token、请求与有请求的天数，并在相同条件下对比紧邻的等长上一周期。含今天的区间注明今日尚未结束。全历史、上期无记录、读取失败、基数为零或费用估算覆盖不完整时显示原因。日期或高级条件应用后才改变报告。同步用量单独选择导入范围，提供进度和取消，离页后仍由应用持有。

用量概览默认在全部来源下显示来源排行，在单一来源下显示模型排行。明细提供完整排行和独立滚动 366 天的活动热力图。记录沿用报表筛选，可分页、核对定价细节并返回表格。切换筛选或执行环境时从第一页读取。

Claude 观测与订阅设置使用独立 CCR 主库，打开页面不建库，首次明确保存可初始化，订阅设置不依赖用量数据库。Sessions 提供 Codex Markdown 导出预览、复制、克隆和可恢复回收；回收使用 CLI 的 `ccr codex sessions restore` 恢复机制。

平台页补充认证关闭、Codex 账户重命名/API key/导入、模型供应商库、模型目录与配额查询。Grok 关闭认证保留原服务的轮换凭据保存语义；配额查询可能刷新凭据并保存观测结果，离页不冒充取消。同步页可解绑 WebDAV、批量传输已启用文件夹并分别显示结果和下载备份；保护备份可能仍保存旧凭据。本轮 Windows 原生覆盖见[配置方案与账户验收记录](../.trellis/research/archive/2026-11/gpui-profiles-auth-220/native.md)。真实 OAuth 服务、生产配额与 WebDAV 传输未在本轮验证。
