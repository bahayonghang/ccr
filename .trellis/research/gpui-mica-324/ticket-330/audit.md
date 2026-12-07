# #330 弹层源码核查与迁移清单

对应[工单 #330](https://github.com/bahayonghang/ccr/issues/330)（[父规格 #324](https://github.com/bahayonghang/ccr/issues/324)），日期 2026-12-07。引用格式与[升级探针](../upgrade-probe.md)相同：`crate@version/path:line`，指 crates.io 发布包源码。本页只有源码核查与 headless 测试；原生截图与 UI Automation 对比交给串行原生验收，这里不声称已验证。

## 1. Kit 0.12 浮层阴影能否在应用层清除

| 浮层 | 源码 | 应用层能否清除 | 处理 |
| --- | --- | --- | --- |
| `Tooltip` | `gpui-component@0.12.0/src/tooltip.rs:116-131` 写死 `.shadow_md()`，但 `.refine_style(&self.style)` 在其后（:132），`Tooltip` 实现 `Styled`（:93-97） | 能：实例样式覆盖 | 唯一扁平辅助 `ccr-desktop/src/shell/flat_tooltip.rs`：`tip` 填充、1px `sheet-edge`、4px、`shadow_none()` |
| 组件 `.tooltip("…")` 字符串捷径（Button / Toggle） | `button/button.rs:932-950` 在 render 内 `Tooltip::new(...)`；`tooltip_builder` 无公开 setter（:240）；managed tooltip 入场 150ms 整面淡入 `tooltip.rs:245-254` | 不能 | 不用；按钮说明改挂外层包装（`flat_tooltip::button`），按钮节点用同一句文字写 `aria_description`，与 Kit 捷径（:795-796、:875-877）写入的描述一致 |
| `popover_style` | `styled.rs:186-194`：`popover_shadow(popover_ring(cx), 1.)`；描边环为前景色 × `POPOVER_RING_INK`（:36-38），两层墨色阴影（:59-75），无边框 | 不能：在组件内部、无实例样式入口（`select.rs:663` 之后只有 `.child`） | Select / Combobox / PopupMenu / Popover / DatePicker / 编辑器弹层全部不用；菜单与下拉自绘（`ccr-desktop/src/shell/flyout.rs`） |
| 应用内通知 | `notification.rs:434` `toast_shadow(1.)`；出入场 `.opacity(...)` 且阴影随透明度三次方（:502-503、:526-536） | 不能 | 本应用不使用；样式守卫禁止 `push_notification(` |
| 对话框 | `dialog/dialog.rs:383-399` `dialog_shadow`，:959-961 `.opacity(visibility).shadow(dialog_shadow(visibility))`；遮罩 `overlay_color` = `theme.overlay`（:375-381） | 阴影按合同保留；淡入可关 | 默认 `SlideDown` 用固定 `ANIMATION_DURATION` 250ms（:25、:605-615），不受主题动效时长控制；退出确认改 `.entrance(DialogEntrance::None)`（`entrance.rs` 文档：None 单帧开合） |
| 输入框右键菜单 | `input/editor.rs:121-125` 使用 `NativeMenu` | 不适用：操作系统原生菜单 | 无改动 |
| `theme.shadow` | `theme/mod.rs:205`，唯一读取方 `button.rs:709` | 只影响按钮 `shadow_xs` | `theme.rs` `apply_palette` 已设为 `false`（#327） |

## 2. 应用侧浮层清单（迁移前 → 迁移后）

| 位置 | 迁移前 | 迁移后 |
| --- | --- | --- |
| 24 处 `.tooltip(move \|window, cx\| Tooltip::new(..).build(window, cx))`（18 个文件） | Kit Tooltip，`shadow_md` | `.tooltip(crate::shell::flat_tooltip::flat(..))` |
| `features/overview/hover_tooltip.rs`（画布图表 / 热力图容器级 tooltip） | `Tooltip::new(detail)` | `flat_tooltip::view(detail, ..)` |
| 7 处 Kit `Button::tooltip("…")`：签到账户名、配置刷新、会话废纸篓、会话来源错误类别（禁用 chip）、用量时区、MCP 重新读取、MCP 复制到 | 组件内部带阴影 Tooltip + 150ms 淡入 | `flat_tooltip::button(id, button, text)` 外层包装；按钮节点保留 `aria_description` |
| 全局设置 → 外观：界面字体 / 等宽字体（2 个 Kit `Select`，可搜索） | `popover_style` 弹层 | `shell/font_picker.rs` 自绘：触发控件 ComboBox（名称、值、展开状态不变），弹层 Menu / MenuItem，键入筛选 |
| 状态栏执行环境菜单（已是自绘 Menu） | `popover` 填充 + 1px `border`（sheet-edge）+ 8px | `flyout::surface`：`flyout` + 1px `stroke-strong` + 8px + `shadow_none()` |
| 退出确认（`window.open_alert_dialog`） | Kit 对话框，SlideDown 250ms 整面淡入 | 阴影与 scrim 保留，`DialogEntrance::None` |
| 内容区内联确认（`Role::AlertDialog` 的 div，共 18 处） | 不是浮层，无阴影 | 无改动 |
| `.dropdown_menu(` / `PopupMenu` / `Combobox` / Kit 通知 | 未使用 | 由样式守卫禁止 |

规格 E6 统计的“15 处 Select”对应 gpui-kit 0.7.3 时期；升级到 0.12 后（[升级探针](../upgrade-probe.md) §3.6）只剩 `shell/settings.rs` 的一个调用点（2 个实例），本工单全部替换，没有剩余的 Select 库限制。

## 3. 自绘弹层的键盘与焦点（headless 证据）

| 行为 | 测试 |
| --- | --- |
| ↑ ↓ 循环、Home / End、Enter 选择、Space 选择（筛选词为空时）、Escape 关闭 | `shell::flyout::tests::arrows_wrap_home_end_jump_enter_and_space_choose_escape_closes` |
| 触发控件 ComboBox / 名称 / 值 / 展开状态；指针打开为 Menu，选项为 MenuItem；打开后多出不透明 `flyout` 填充与 `stroke-strong` 描边；↓↓↑ 后 Escape 不选择且焦点回触发控件；Space 打开、End + Space 选末项并回焦；↓ 打开、键入 `alpha s`（含空格）只剩一项、Enter 选择并回焦；点外部关闭 | `tests/native_shell.rs::font_flyout_menu_keyboard_filters_chooses_and_returns_focus`（先红：Kit Select 时找不到 `settings-ui-font-menu`） |
| 原有字体流程（键入 `Fixture UI` + Enter，持久化与重启恢复） | `tests/native_shell.rs::font_controls_select_independent_families_and_sizes_and_restore_after_restart`（未改动，仍通过） |
| 执行环境菜单键盘与回焦 | `shell::environment::tests::keyboard_menu_selects_hosts_esc_restores_trigger_and_outside_or_navigation_dismisses`（未改动，仍通过） |
| 扁平 tooltip 样式（浅 / 深：不透明 `tip`、1px `sheet-edge`、4px、`box_shadow = []`） | `shell::flat_tooltip::tests::flat_tooltip_is_opaque_tip_with_sheet_edge_four_px_and_no_shadow` |
| 禁用按钮保留描述、悬停仍显示扁平 tooltip | `shell::flat_tooltip::tests::disabled_button_keeps_its_description_and_shows_the_flat_tooltip_on_hover` |
| 退出对话框首帧即满强度（不透明 flyout 面 + scrim），无整面淡入 | `shell::close_tests::quit_dialog_opens_without_an_opacity_fade_over_the_scrim`（先红：SlideDown 首帧 flyout 面计数 0） |

## 4. 样式守卫

`ccr-desktop/tests/style_guard.rs` 扫描 `src/**/*.rs`，跳过测试文件（`tests.rs`、`*_tests.rs`、`tests/` 目录）、`#[cfg(test)]` 项（单行 `mod x;` 或花括号平衡的块）和 `//` 行注释。失败条件：

1. `Tooltip::new(` 出现在 `src/shell/flat_tooltip.rs` 之外；
2. `.tooltip(` 的实参不以 `flat_tooltip::` 开头（允许 `crate::shell::` 前缀，实参可换行）；
3. 出现 `.dropdown_menu(`、`.context_menu(`、`PopupMenu::`、`Select::new(`、`Combobox::new(`、`push_notification(`；
4. `WindowBackgroundAppearance::` 出现在 `src/material.rs` 与 `src/material/` 之外。

自测 `guard_rules_fire_on_planted_violations_and_skip_test_code` 用合成源码逐条验证规则和测试代码跳过。真实源码上的红绿：迁移前首次运行只剩 `src/shell/settings.rs:425: Select::new(`（tooltip 已迁完），替换字体选择后转绿；另在 `src/shell/status.rs` 临时植入 `Tooltip::new(` 与 `WindowBackgroundAppearance::Opaque` 确认转红，随后删除（命令与输出见工单交接记录）。
