# CCR UI - React 19 + Tauri 桌面端

> 面向 AI CLI 进阶用户的 CCR 图形桌面工作台，统一管理配置、运行时监控、WebDAV 同步与用量洞察。当前版本以根目录 [`../Cargo.toml`](../Cargo.toml) 与 [`./package.json`](./package.json) 为准。

## 当前架构与运行时契约

- **主运行形态**：Tauri 2 桌面应用。前端通过 Tauri `invoke()` 与 Rust 命令层交互，直接复用工作区 domain crates（不再包含已移除的 Axum HTTP API / Axios 通信层）。
- **Web 预览模式**：`vite` 开发/预览入口仅用于前端迭代、视觉核查与 smoke test；纯浏览器环境下部分 Tauri 原生 `invoke()` 不可用属于运行时限制。
- **包管理器**：仅维护 Bun（`packageManager: bun@1.4.0`）与 `bun.lock`，不维护 npm lockfile。
- **技术栈**：React 19 + TypeScript 6.0 + Vite 8 + Tailwind CSS 4 + TanStack Query + Zustand + React Router + Tauri 2（Rust Edition 2024，MSRV `>= 1.95`）。
- **视觉真相源**：[`./DESIGN.md`](./DESIGN.md) 定义的 Airy-glass 工作台；禁止新增嵌套玻璃、二次主题提供者或遗留 `guofeng` / `neko` 分支。

## 安装依赖

```bash
cd ccr-ui
bun install --frozen-lockfile
```

## 开发与预览

```bash
# Tauri 桌面应用（需要原生窗口或 Tauri invoke 时）
cd ccr-ui
bun run tauri:dev

# Web 预览（常规前端开发与浏览器视觉检查默认入口）
cd ccr-ui
bun run dev:web -- --host 127.0.0.1 --strictPort
```

浏览器访问 <http://127.0.0.1:5173/>。

## 本地验证与构建

优先从最小范围门禁开始：

```bash
# 前端检查（bun run lint 默认不修改文件，仅有意格式化时使用 bun run lint:fix）
bun run type-check
bun run lint
bun run test

# Tauri Rust 后端检查
bun run tauri:check
bun run tauri:test

# 仓库根目录组合门禁
just version-check
just frontend-check-quick
just ui-check

# 构建产物
bun run build:web      # 前端静态产物
bun run build:desktop  # Tauri 桌面安装包（输出至 src-tauri/target/release/bundle/）
```

## 目录与 API 边界

```text
ccr-ui/
├── src/
│   ├── shell/       # 应用入口外壳、路由与共享 shell store
│   ├── features/    # 各平台与功能域视图（Claude / Codex / Grok / OpenCode / Usage / Sync / Check-in 等）
│   ├── api/         # Tauri 域封装（domains/）、生成客户端（generated/）与冻结兼容门面（tauri.ts）
│   ├── ui/          # 基于 Radix 的共享 UI 原语
│   ├── types/       # 前端类型与 ts-rs 生成的 IPC 绑定（types/generated/）
│   ├── i18n/        # zh-CN / en-US 国际化词条
│   └── styles/      # 语义化设计 token 与基础样式
├── src-tauri/       # Tauri 2 Rust 后端与命令注册表
├── tests/           # Vitest smoke、架构边界与 i18n 测试
└── scripts/         # 前端检查、构建预算与图标脚本
```

- 新增前端后端调用封装必须写入 `src/api/domains/<domain>.ts`（或使用 `src/api/generated/*`），禁止向冻结门面 `src/api/tauri.ts` 追加新命令。
- 用量 SQL 投影由 `../crates/ccr-usage` 独占，`src-tauri/src/llmusage_adapter/` 仅负责已安装 `llmusage` CLI 同步、NDJSON 事件与 DTO/错误映射。

## 相关文档

- 根目录开发规范：[`../AGENTS.md`](../AGENTS.md)
- UI 目录规范：[`./AGENTS.md`](./AGENTS.md)
- 视觉设计规范：[`./DESIGN.md`](./DESIGN.md)
- 工程维护文档：[`./docs/README.md`](./docs/README.md)
- 英文说明：[`./README.md`](./README.md)
- 站点文档：[`../docs/`](../docs/)
