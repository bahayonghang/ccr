---
name: version-bump-flow
description: "Bump and synchronize CCR workspace version across crates, ccr-desktop, ccr-ui, src-tauri, and ccr-vscode via just version-sync, CHANGELOG update, and release checks."
---

# Version Bump Flow

根 `Cargo.toml` 的 `[workspace.package].version` 是单一版本真相源；实际同步落点（含 workspace crates、`ccr-desktop/Cargo.toml`、`ccr-ui/package.json`、`ccr-ui/src-tauri/`、`ccr-ui/src/config/appMeta.ts`、`ccr-ui/README.md`、`ccr-vscode/package.json`）以 `scripts/version/version-sync.{sh,ps1}` 为准。

## 流程

1. **确定 semver**：patch（兼容修复）、minor（向后兼容新功能）、major（破坏性变更）。
2. **只改源头**：仅修改根 `Cargo.toml` 的 `[workspace.package].version`，不要手工分散修改下游清单。
3. **传播与校验**：
   ```bash
   just version-sync
   just version-check
   ```
   - `just version-sync` 是修改型修复命令，跑完检查 `git diff`。
   - 若 `version-check` 报新模块漏同步，补齐 `scripts/version/version-sync.{sh,ps1}` 覆盖列表，不要只改单个下游文件。
4. **更新 `CHANGELOG.md`**：按文件现有格式追加 `## [X.Y.Z] - YYYY-MM-DD` 段落（`Added`/`Changed`/`Fixed`/`Breaking`）。
5. **本地验收**：发版前运行 `just ci`（轻量预检可先跑 `just lint-strict && just test && just frontend-check`）。
6. **提交与打 tag（推送前必须获用户明确批准）**：
   - 仅显式暂存本次版本与变更日志涉及的文件（禁止无脑 `git add -A` 混入无关改动），提交信息形如 `chore(release): 🔖 vX.Y.Z`。
   - 确认远端无同名 tag 且 CI 通过、并获得用户明确确认后，再执行 `git tag vX.Y.Z` 与推送；禁止 `--amend` 已发布提交或在推出 tag 后回改对应 CHANGELOG 段。
