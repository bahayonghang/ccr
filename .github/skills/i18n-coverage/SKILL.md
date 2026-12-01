---
name: i18n-coverage
description: "Verify leaf-key parity between ccr-ui/src/i18n/locales/en-US.ts and zh-CN.ts via bun run check:i18n and fill missing keys with context-grounded copy. Invoke explicitly with /i18n-coverage."
disable-model-invocation: true
---

# i18n Coverage

核对并补齐 `ccr-ui/src/i18n/locales/en-US.ts` 与 `zh-CN.ts` 的叶子 key 集合一致性（由 `ccr-ui/scripts/check-i18n.mjs` 校验）。

## 流程

1. **运行检测**：在 `ccr-ui/` 下执行 `bun run check:i18n`。若已一致且无缺失/未使用报错，直接结束。
2. **定位上下文**：检索缺失 key 在 `ccr-ui/src/` 中的实际 `t(...)` 调用点，确认所在组件与交互语义后再拟文案，不要仅凭 key 名盲译。
3. **补齐文案**：按现有嵌套命名空间补齐对应 locale 文件：
   - 匹配周围 `zh-CN.ts` / `en-US.ts` 的术语（保留 MCP / Tauri / WAF 等专有名词）、标点与简洁产品语气，不留 `TODO` 占位或机翻腔。
   - **叶子总数门禁注意**：`ccr-ui/scripts/check-i18n.mjs` 维护了 `EXPECTED_LEAF_COUNT` 基线；若本次改动是有意新增/删减双语 key 导致总数变化，同步更新该计数基线，不要为了绕过检查删减其他校验逻辑。
4. **复检与确认**：
   ```bash
   cd ccr-ui && bun run check:i18n && bun run type-check
   ```
   完成后列出新增/补齐的 key 与建议文案表供用户快速审阅。

## 范围边界

- 不新增 en-US / zh-CN 以外的语种；不顺手重构业务组件。
