# GPUI 侧栏平台标志：来源与使用条件核查

工单 #420（父 Spec #408）。核查日期：2026-12-23。

问题：侧栏能不能把五个平台的 Lucide 图标换成各平台的单色标志？

## 结论

**五个平台都不采用标志，继续使用现有 Lucide 图标。** 仓库没有新增第三方标志文件，因此也没有新增许可或商标文件。

CCR 的用法是把标志当作 16px 图标列的一部分：默认染成中性色，悬停或选中时染成 CCR 自定的平台色。五家的公开条件没有一家明确允许这种用法：

| 平台 | 官方来源 | 与本用法有关的条件 | 结论 |
| --- | --- | --- | --- |
| Claude Code | Anthropic 商标指南（2024-08-01 生效） | 只能用于事先批准的材料；不允许改颜色 | 不采用：没有取得批准，且染色被禁止 |
| Codex | OpenAI 品牌页 | 只能按其使用条款或另行取得的许可使用；不允许改动，包括使用未经批准的颜色 | 不采用：染色被禁止，页面也没有写明可以用作第三方应用的导航图标 |
| Grok | xAI 品牌指南（页面拒绝自动读取，未读到正文） | 检索摘录显示服务条款要求先取得许可，企业条款要求逐次书面批准 | 不采用：没有取得许可，具体规则未核实 |
| Antigravity | Google Antigravity 新闻素材页 | 提供官方单色 SVG，但页面正文没有使用条件；Google 服务条款要求按品牌许可页办理，且不得改动标志 | 不采用：条件不明确 |
| OpenCode | OpenCode 品牌页 | 不允许换色；标志最小 16 × 20px；新闻页只写明可用于撰写相关报道，且须保持原样 | 不采用：染色被禁止，16px 方格也低于最小尺寸 |

## 逐项记录

### Claude Code

- 来源：<https://assets.claude.com/f7874b435aabdaee5f836e888b4439b9b56a934b.pdf>（已读全文，共 2 页）。
- 标志、名称和其他品牌元素都算商标。使用前要取得批准，批准可以随时撤回；颜色、字体、比例都不能改。
- 已有商业关系的一方可以写信到指南中的邮箱申请；指南没有给第三方开源工具列出例外。
- Agent SDK 文档的品牌一节另外要求集成方保留自己的品牌，不使用模仿 Claude Code 的视觉元素：<https://code.claude.com/docs/en/agent-sdk/overview>。
- 官方仓库 `anthropics/claude-code` 的 `LICENSE.md` 保留所有权利，不能作为取用图形的依据。

### Codex

- 来源：<https://openai.com/brand/>（经网页提取工具读取）。
- 页面列出了 Codex 产品标志，要求按使用条款或另行取得的许可使用，并且只能用在与 OpenAI 服务直接相关的地方。
- 页面禁止改动标志，也禁止使用未经批准的颜色、纹理和效果；没有提到单色版本或 16px 图标用法。
- 对插件，页面建议用文字而不是标志说明与 ChatGPT 的关系。CCR 保留平台名称文字，符合这个方向。
- `openai/codex` 使用 Apache-2.0，其第 6 条明确不授予商标使用权。

### Grok

- 品牌指南地址：<https://x.ai/legal/brand-guidelines>。核查时该页和两份服务条款都对自动读取返回 HTTP 403，没有改用其他方式绕过，因此**正文未核实**。
- 限定 `x.ai` 域名的检索摘录显示：企业条款 <https://x.ai/legal/terms-of-service-enterprise> 要求对标志的每次使用取得书面批准（邮件即可）；消费者条款 <https://x.ai/legal/terms-of-service> 同样要求先取得许可，并指向品牌指南。以上只是摘录，不是全文。
- `xai-org/grok-build` 使用 Apache-2.0，其第 6 条同样不授予商标使用权。

### Antigravity

- 来源：<https://antigravity.google/press/>。页面提供全彩、单色和反白三种图标的 SVG。
- 页面正文没有使用条件；<https://antigravity.google/terms/> 也没有提到标志，只引用 Google 服务条款。
- Google 服务条款 <https://policies.google.com/terms>（2026-07-30 生效）不允许改动其品牌标志，并要求按 Google 品牌许可页办理。
- 品牌许可页会跳转到 `partnermarketinghub.withgoogle.com`，核查时连接失败，**正文未核实**；检索摘录显示产品图标要走审批，且只能使用 Google 批准的图形。
- 有官方单色文件不等于允许按 CCR 平台色染色，也不等于允许随第三方应用分发。

### OpenCode

- 来源：<https://opencode.ai/brand>、<https://opencode.ai/press>（经网页提取工具读取）。
- 名称和标志是 Anomaly 的商标。品牌页只给出浅色、深色两套灰阶，禁止换成新颜色，也禁止只用一种亮色。
- 标志是 4:5 的竖长图形，最小 16 × 20px，并且只能按 4 × 5px 的步长缩放；放进 16px 方格会低于下限，或者破坏像素对齐。
- `anomalyco/opencode` 使用 MIT，该许可没有提到商标；标志以品牌页的规则为准。

## 第三方图标集

- `simple-icons` 以 CC0-1.0 发布，但它的 [DISCLAIMER](https://github.com/simple-icons/simple-icons/blob/develop/DISCLAIMER.md) 说明并非每个图标都适用 CC0，并要求使用者自行取得品牌方许可。
- `lobehub/lobe-icons` 以 MIT 发布。

这些许可只涉及图标集自己发布的图形文件，**不授予商标使用权**，不能代替上表的品牌条件。所以没有从这些图标集取用标志，也没有自行仿制。

现有图标来自 Lucide（ISC，部分图标来自 Feather，MIT），经已锁定的 `gpui-kit-assets` 嵌入；它们是通用图形，不是任何平台的标志。

## 什么时候重新核查

出现下面任一情况时，只需重新核查对应的平台：

- 品牌方书面同意 CCR 在侧栏中使用标志，并同意按 CCR 的中性色和平台色染色。
- 品牌方公开条件改为允许第三方应用用单色标志指代其产品，并写明允许的颜色和最小尺寸。
- 能读到 xAI 品牌指南或 Google 品牌许可页的正文，且条件明确允许这种用法。

采用时，从官方来源取得 SVG，检查其中没有脚本和外部引用，通过 `ccr-desktop/src/assets.rs` 的 `AppAssets` 嵌入，并按对方要求附上许可或商标说明。`ccr-desktop/src/shell/platform_icon_tests.rs` 会检查五个目的地都能读到 SVG，并按当前主题重新计算对比度。
