//! The single native semantic token mapping from DESIGN.md.
pub mod accent;
pub mod catalog_badge;
pub mod dark_mode;
pub mod platform_card;
use crate::material::MaterialPlan;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global, Hsla, Pixels, Window, px, rgb};

pub const WINDOW_WIDTH: f32 = 1280.;
pub const WINDOW_HEIGHT: f32 = 800.;
pub const MIN_WIDTH: f32 = 960.;
pub const MIN_HEIGHT: f32 = 640.;
pub const CONTENT_PADDING: f32 = 24.;
pub const NARROW_CONTENT_PADDING: f32 = 16.;
pub const SECTION_GAP: f32 = 16.;
pub const BODY_SIZE: f32 = 14.;
pub const TITLE_SIZE: f32 = 20.;
pub const DISPLAY_SIZE: f32 = 24.;
pub const ROW_HEIGHT: f32 = 36.;
pub const META_SIZE: f32 = 12.;
pub const CONTROL_GAP: f32 = 8.;
/// Vertical rhythm within a message, between messages and before a new prompt.
pub const TRANSCRIPT_DETAIL_GAP: f32 = 4.;
pub const TRANSCRIPT_MESSAGE_GAP: f32 = 12.;
pub const TRANSCRIPT_TURN_GAP: f32 = 24.;
pub const SELECTION_RADIUS: f32 = 4.;
pub const INPUT_RADIUS: f32 = 8.;
pub const PANEL_RADIUS: f32 = 12.;
/// Translucent `card-bg` cards: Settings cards and Overview panels.
pub const CARD_RADIUS: f32 = 8.;
pub const PILL_RADIUS: f32 = 9999.;
/// 分段胶囊容器角：32px 选项 + 3px 内边距 + 1px 亮边的一半，换行时与内侧 pill 同心。
pub const CAPSULE_RADIUS: f32 = 20.;
pub const CAPSULE_PADDING: f32 = 3.;
pub const SIDEBAR_WIDTH: f32 = 216.;
pub const NARROW_SIDEBAR: f32 = 184.;
pub const NARROW_WIDTH: f32 = 1040.;
pub const SPLIT_WIDTH: f32 = 1200.;
/// 列表/详情并排时的最小宽度（DESIGN.md Layout：列表 ≥360、详情 ≥320）。
pub const LIST_MIN_WIDTH: f32 = 360.;
pub const DETAIL_MIN_WIDTH: f32 = 320.;
pub const NAV_ICON_SIZE: f32 = 16.;
pub const NAV_ROW_GAP: f32 = 4.;
/// Gap between a sidebar group heading and the last row of the previous group.
pub const NAV_GROUP_GAP: f32 = 24.;
pub const NAV_ROW_HEIGHT: f32 = 32.;
pub const NAV_PADDING: f32 = 12.;
pub const NAV_BRAND_HEIGHT: f32 = 40.;
pub const SECTION_TITLE_SIZE: f32 = 16.;
pub const DATE_COLUMN_WIDTH: f32 = 96.;
pub const DAILY_VALUE_WIDTH: f32 = 112.;
/// Usage page readings: recorded cost is the primary reading, other counts are secondary.
pub const KPI_PRIMARY_SIZE: f32 = 32.;
pub const KPI_SIZE: f32 = 24.;
/// The four Overview readings share one size.
pub const OVERVIEW_KPI_SIZE: f32 = 28.;
pub const CHART_BAR_RADIUS: f32 = 2.;
/// 图表系列相对平台身份色的饱和度系数；身份色相不变，只降低饱和度。
pub const CHART_SERIES_SATURATION: f32 = 0.72;
/// 非交互状态标签高度；4px 角矩形，与 pill 形状的筛选 chip 区分可点与不可点。
pub const TAG_HEIGHT: f32 = 22.;
pub const FILTER_CHIP_HEIGHT: f32 = 28.;
pub const DOT_SIZE: f32 = 8.;
pub const SEARCH_WIDTH: f32 = 300.;
pub const EMPTY_ICON_SIZE: f32 = 24.;
/// 两行列表行定高：Agent sessions 60px；MCP Manager / 命令工作台 56px。
pub const TWO_LINE_ROW_HEIGHT: f32 = 60.;
pub const MCP_ROW_HEIGHT: f32 = 56.;
pub const COMMAND_ROW_HEIGHT: f32 = 56.;
/// 热力图格子随主列宽度取值的上下界（窄于下界时在面板内横向滚动）。
pub const HEATMAP_CELL_MIN: f32 = 8.;
pub const HEATMAP_CELL_MAX: f32 = 14.;
pub const HEATMAP_GAP: f32 = 2.;
/// 星期标签列：12px 文字约 24px 宽，另留 4px 与网格的间距。
pub const HEATMAP_LABEL_WIDTH: f32 = 28.;
pub const DISTRIBUTION_HEIGHT: f32 = 160.;
/// 排行行高：8 行时与分布面板大致等高，不用列表页的 36px。
pub const OVERVIEW_LEADER_ROW_HEIGHT: f32 = 28.;
/// Settings left navigation rail width in wide viewports (`232px`).
pub const SETTINGS_NAV_WIDTH: f32 = 232.;
/// Settings collapsed icon-only rail width in narrow viewports (`56px`).
pub const SETTINGS_NAV_COLLAPSED_WIDTH: f32 = 56.;
/// Settings split-pane width threshold (`<= 760px` collapses rail to icon strip).
pub const SETTINGS_NARROW_THRESHOLD: f32 = 760.;
/// Maximum readable width of the right-hand Settings card canvas (`980px`).
pub const SETTINGS_CONTENT_MAX_WIDTH: f32 = 980.;

/// One process-local directory shared by the default resolver and both pickers.
pub struct FontCatalog(pub Vec<String>);
impl gpui_kit::Global for FontCatalog {}

pub fn font_catalog(cx: &mut App) -> &[String] {
    if cx.try_global::<FontCatalog>().is_none() {
        // GPUI 已按名字排序去重；过滤不改变顺序，两个选择器直接借用此目录。
        let mut names = cx.text_system().all_font_names();
        names.retain(|name| {
            !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
        });
        cx.set_global(FontCatalog(names));
    }
    &cx.global::<FontCatalog>().0
}

/// Text roles use the current UI baseline; geometry remains independently owned.
pub fn text_size(base: f32) -> gpui_kit::Rems {
    gpui_kit::rems(base / BODY_SIZE)
}

/// Virtual rows must admit the independently sized code/path line as well.
pub fn data_row_height(base: f32, cx: &App) -> Pixels {
    let theme = Theme::global(cx);
    px(base
        * (f32::from(theme.font_size) / BODY_SIZE).max(f32::from(theme.mono_font_size) / META_SIZE))
}

pub fn apply_typography(value: &crate::runtime::preferences::TypographyPreferences, cx: &mut App) {
    font_catalog(cx);
    let names = &cx.global::<FontCatalog>().0;
    let available = |name: &Option<String>| {
        name.as_ref()
            .filter(|name| names.binary_search(name).is_ok())
            .cloned()
            .map(gpui_kit::SharedString::from)
    };
    let ui = available(&value.ui_font).unwrap_or_else(|| native_font(cx));
    let mono = available(&value.mono_font).unwrap_or_else(|| {
        [
            "Consolas",
            "Menlo",
            "DejaVu Sans Mono",
            "Liberation Mono",
            "Cascadia Mono",
        ]
        .into_iter()
        .find(|candidate| {
            names
                .binary_search_by(|name| name.as_str().cmp(candidate))
                .is_ok()
        })
        .map(gpui_kit::SharedString::from)
        .unwrap_or_else(|| Theme::global(cx).mono_font_family.clone())
    });
    Theme::update(cx, |theme| {
        theme.font_family = ui;
        theme.mono_font_family = mono;
        theme.font_size = px(f32::from(value.ui_size));
        theme.mono_font_size = px(f32::from(value.mono_size));
    });
    log_font_diagnostics(cx);
}

/// Choose an installed sans family, rather than trusting the virtual system
/// alias (which can resolve to a serif on Windows). No font file is bundled.
fn native_font(cx: &App) -> gpui_kit::SharedString {
    let names = &cx.global::<FontCatalog>().0;
    #[cfg(target_os = "windows")]
    let candidates = [
        "Segoe UI Variable Text",
        "Segoe UI Variable",
        "Segoe UI",
        "Microsoft YaHei UI",
        "Arial",
    ];
    #[cfg(target_os = "macos")]
    let candidates = [
        ".AppleSystemUIFont",
        "Helvetica Neue",
        "PingFang SC",
        "Arial",
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let candidates = ["Noto Sans", "DejaVu Sans", "Liberation Sans", "Arial"];
    candidates
        .into_iter()
        .find(|candidate| {
            if names
                .binary_search_by(|name| name.as_str().cmp(candidate))
                .is_err()
            {
                return false;
            }
            // 校验 DirectWrite / 平台排版器不会静默替换成衬线或无关字体族。
            let probe = gpui_kit::font(*candidate);
            let id = cx.text_system().resolve_font(&probe);
            cx.text_system()
                .get_font_for_id(id)
                .is_none_or(|face| face.family.eq_ignore_ascii_case(candidate))
        })
        .or_else(|| {
            candidates.into_iter().find(|candidate| {
                names
                    .binary_search_by(|name| name.as_str().cmp(candidate))
                    .is_ok()
            })
        })
        .map(gpui_kit::SharedString::from)
        .unwrap_or_else(|| Theme::global(cx).font_family.clone())
}

pub fn body_font(cx: &App) -> gpui_kit::Font {
    let mut font = gpui_kit::font(Theme::global(cx).font_family.clone());
    font.fallbacks = Some(gpui_kit::FontFallbacks::from_fonts(vec![
        "Microsoft YaHei UI".into(),
        "PingFang SC".into(),
        "Noto Sans CJK SC".into(),
    ]));
    font
}

/// A colour plus its alpha; a translucent layer role keeps both together so a
/// fill and its alpha cannot drift apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    pub rgb: u32,
    pub alpha: f32,
}

impl Tint {
    pub const fn new(rgb: u32, alpha: f32) -> Self {
        Self { rgb, alpha }
    }

    pub const fn solid(rgb: u32) -> Self {
        Self::new(rgb, 1.)
    }

    pub fn color(self) -> Hsla {
        Hsla::from(rgb(self.rgb)).opacity(self.alpha)
    }

    pub fn is_opaque(self) -> bool {
        self.alpha >= 1.
    }

    /// Pre-composite this tint onto an opaque parent; the result is opaque.
    pub fn over(self, parent: Tint) -> Tint {
        Tint::solid(over(parent.rgb, self.rgb, self.alpha.clamp(0., 1.)))
    }
}

/// Fluent neutral layer roles of one token chain (DESIGN.md Colors).
///
/// [`Layers::mica`] is the translucent reference chain painted over the Mica
/// window material; [`Layers::opaque`] pre-composites every translucent layer
/// onto its parent so each role has `alpha == 1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layers {
    pub window_bg: Tint,
    pub sheet: Tint,
    pub layer_strong: Tint,
    pub well: Tint,
    pub card_bg: Tint,
    pub card_hover: Tint,
    pub control_face: Tint,
    pub hover: Tint,
    pub nav_selection: Tint,
    pub press: Tint,
    pub flyout: Tint,
    pub tip: Tint,
    pub sheet_solid: Tint,
    pub scrim: Tint,
    pub dialog_surface: Tint,
    pub sheet_edge: Tint,
    pub divider: Tint,
    pub stroke_strong: Tint,
    pub control_edge: Tint,
}

/// Effective colour scheme (Light, Dark, or OLED pure black).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
    Oled,
}

impl ColorScheme {
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::Oled)
    }

    pub const fn is_oled(self) -> bool {
        matches!(self, Self::Oled)
    }

    pub const fn theme_mode(self) -> ThemeMode {
        if self.is_dark() {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        }
    }
}

const LIGHT_WINDOW_BG: u32 = 0xf3f3f3;
/// 侧栏次要文字；见 [`sidebar_muted`]。
const LIGHT_SIDEBAR_MUTED: u32 = 0x525252;
const DARK_WINDOW_BG: u32 = 0x202020;
const OLED_WINDOW_BG: u32 = 0x000000;

impl Layers {
    /// Translucent reference chain: `window-bg → sheet → layer-strong / well /
    /// control-face / hover / press`, with translucent modal `scrim` +
    /// `dialog_surface` and always-opaque `flyout`, `tip`, `sheet_solid`.
    pub fn mica(mode: ThemeMode) -> Self {
        if mode.is_dark() {
            Self {
                window_bg: Tint::solid(DARK_WINDOW_BG),
                sheet: Tint::new(0xffffff, 0.035),
                layer_strong: Tint::new(0xffffff, 0.06),
                well: Tint::new(0xffffff, 0.045),
                card_bg: Tint::new(0xffffff, 0.0512),
                card_hover: Tint::new(0xffffff, 0.0837),
                control_face: Tint::new(0xffffff, 0.06),
                hover: Tint::new(0xffffff, 0.06),
                nav_selection: Tint::new(0xffffff, 0.075),
                press: Tint::new(0xffffff, 0.09),
                flyout: Tint::solid(0x2c2c2c),
                tip: Tint::solid(0x2c2c2c),
                sheet_solid: Tint::solid(0x2b2b2b),
                scrim: Tint::new(0x000000, 0.44),
                dialog_surface: Tint::new(0x242424, 0.92),
                sheet_edge: Tint::new(0xffffff, 0.08),
                divider: Tint::new(0xffffff, 0.0837),
                stroke_strong: Tint::new(0xffffff, 0.14),
                // Fluent ControlStrongStroke。
                control_edge: Tint::new(0xffffff, 0.5442),
            }
        } else {
            Self {
                window_bg: Tint::solid(LIGHT_WINDOW_BG),
                sheet: Tint::new(0xffffff, 0.50),
                layer_strong: Tint::new(0xffffff, 0.78),
                well: Tint::new(0x000000, 0.04),
                card_bg: Tint::new(0xffffff, 0.70),
                card_hover: Tint::new(0xffffff, 0.85),
                control_face: Tint::new(0xffffff, 0.70),
                hover: Tint::new(0x000000, 0.04),
                nav_selection: Tint::new(0x000000, 0.042),
                press: Tint::new(0x000000, 0.06),
                flyout: Tint::solid(0xfcfcfc),
                tip: Tint::solid(0xfcfcfc),
                sheet_solid: Tint::solid(0xffffff),
                scrim: Tint::new(0x000000, 0.22),
                dialog_surface: Tint::new(0xffffff, 0.94),
                sheet_edge: Tint::new(0x000000, 0.08),
                divider: Tint::new(0x000000, 0.08),
                stroke_strong: Tint::new(0x000000, 0.14),
                control_edge: Tint::new(0x000000, 0.4458),
            }
        }
    }

    /// OLED pure-black chain: `#000000` ground with stepped neutral surfaces,
    /// every role strictly `alpha == 1.0`.
    pub const fn oled() -> Self {
        Self {
            window_bg: Tint::solid(OLED_WINDOW_BG),
            sheet: Tint::solid(0x0b0b0b),
            layer_strong: Tint::solid(0x121212),
            well: Tint::solid(0x121212),
            card_bg: Tint::solid(0x161616),
            card_hover: Tint::solid(0x1e1e1e),
            control_face: Tint::solid(0x161616),
            hover: Tint::solid(0x1e1e1e),
            nav_selection: Tint::solid(0x1f1f1f),
            press: Tint::solid(0x262626),
            flyout: Tint::solid(0x1a1a1a),
            tip: Tint::solid(0x1a1a1a),
            sheet_solid: Tint::solid(0x0f0f0f),
            scrim: Tint::solid(0x000000),
            dialog_surface: Tint::solid(0x1a1a1a),
            sheet_edge: Tint::solid(0x262626),
            divider: Tint::solid(0x1f1f1f),
            stroke_strong: Tint::solid(0x333333),
            control_edge: Tint::solid(0x8a8a8a),
        }
    }

    /// The same chain with every translucent layer pre-composited onto its
    /// parent: `window-bg ← sheet ← {layer-strong, well, card-bg, card-hover,
    /// control-face, hover, nav-selection, press, sheet-edge, divider,
    /// stroke-strong}`, `control-face ← control-edge`, `window-bg ← scrim`, and
    /// opaque `flyout` for `dialog-surface`.
    pub fn opaque(self) -> Self {
        let window_bg = Tint::solid(self.window_bg.rgb);
        let sheet = self.sheet.over(window_bg);
        let control_face = self.control_face.over(sheet);
        let flyout = self.flyout.over(sheet);
        Self {
            window_bg,
            sheet,
            layer_strong: self.layer_strong.over(sheet),
            well: self.well.over(sheet),
            card_bg: self.card_bg.over(sheet),
            card_hover: self.card_hover.over(sheet),
            control_face,
            hover: self.hover.over(sheet),
            nav_selection: self.nav_selection.over(sheet),
            press: self.press.over(sheet),
            flyout,
            tip: self.tip.over(sheet),
            sheet_solid: self.sheet_solid.over(sheet),
            scrim: self.scrim.over(window_bg),
            dialog_surface: flyout,
            sheet_edge: self.sheet_edge.over(sheet),
            divider: self.divider.over(sheet),
            stroke_strong: self.stroke_strong.over(sheet),
            control_edge: self.control_edge.over(control_face),
        }
    }

    /// The token chain a window with this colour scheme and material plan paints.
    pub fn for_scheme(scheme: ColorScheme, plan: MaterialPlan) -> Self {
        if scheme.is_oled() {
            Self::oled()
        } else {
            Self::for_plan(scheme.theme_mode(), plan)
        }
    }

    /// The token chain a window with this material plan paints.
    pub fn for_plan(mode: ThemeMode, plan: MaterialPlan) -> Self {
        if plan.uses_translucent_tokens() {
            Self::mica(mode)
        } else {
            Self::mica(mode).opaque()
        }
    }

    /// Every role, for whole-chain checks.
    pub fn roles(&self) -> [(&'static str, Tint); 19] {
        [
            ("window-bg", self.window_bg),
            ("sheet", self.sheet),
            ("layer-strong", self.layer_strong),
            ("well", self.well),
            ("card-bg", self.card_bg),
            ("card-hover", self.card_hover),
            ("control-face", self.control_face),
            ("hover", self.hover),
            ("nav-selection", self.nav_selection),
            ("press", self.press),
            ("flyout", self.flyout),
            ("tip", self.tip),
            ("sheet-solid", self.sheet_solid),
            ("scrim", self.scrim),
            ("dialog-surface", self.dialog_surface),
            ("sheet-edge", self.sheet_edge),
            ("divider", self.divider),
            ("stroke-strong", self.stroke_strong),
            ("control-edge", self.control_edge),
        ]
    }
}

/// The plan of the installed token chain: the material module's installed
/// plan, which is its single owner. Opaque until a material is installed.
pub fn installed_plan(cx: &App) -> MaterialPlan {
    crate::material::plan(cx)
}

/// Process-level theme state tracking the active colour scheme (including OLED)
/// and guarded accent resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThemeState {
    scheme: ColorScheme,
    accent_preset: AccentPreset,
    accent_follow_os: bool,
    accent: accent::AccentResolution,
}

impl Global for ThemeState {}

fn current_theme_state(cx: &App) -> ThemeState {
    if let Some(state) = cx.try_global::<ThemeState>() {
        *state
    } else {
        let mode = Theme::global(cx).mode;
        let scheme = if mode.is_dark() {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        let palette = accent::preset_palette(AccentPreset::Default, scheme.is_dark());
        ThemeState {
            scheme,
            accent_preset: AccentPreset::Default,
            accent_follow_os: false,
            accent: accent::AccentResolution {
                palette,
                status: accent::AccentGuardStatus::ActivePreset(AccentPreset::Default),
            },
        }
    }
}

/// Active colour scheme (Light, Dark, or OLED pure black).
pub fn color_scheme(cx: &App) -> ColorScheme {
    current_theme_state(cx).scheme
}

/// Active guarded accent resolution (for settings & diagnostics readouts).
pub fn accent_resolution(cx: &App) -> accent::AccentResolution {
    current_theme_state(cx).accent
}

/// Update the accent preset and follow-OS flag, re-running the contrast guard
/// and reinstalling the theme palette.
pub fn set_accent_preference(preset: AccentPreset, follow_os: bool, cx: &mut App) {
    let mut state = current_theme_state(cx);
    state.accent_preset = preset;
    state.accent_follow_os = follow_os;
    cx.set_global(state);
    apply_palette(cx);
}

/// Re-query the host OS accent color (called on system settings change and
/// window activation when follow-OS is active).
pub fn refresh_os_accent(cx: &mut App) {
    let state = current_theme_state(cx);
    if !state.accent_follow_os {
        return;
    }
    apply_palette(cx);
}

/// The installed token chain in the current colour scheme and material plan.
pub fn layers(cx: &App) -> Layers {
    Layers::for_scheme(color_scheme(cx), installed_plan(cx))
}

/// Opaque inks and the derived opaque reading roles of one theme mode.
#[derive(Clone, Copy)]
pub struct Palette {
    /// The translucent Mica reference chain (`opaque()` derives the other).
    pub layers: Layers,
    /// `sheet-solid`: opaque reading surface (tables, lists, inputs, code, charts).
    pub surface: u32,
    /// `well` pre-composited onto `sheet-solid`: in-panel wells and heat level 0.
    pub neutral: u32,
    pub text: u32,
    pub secondary_text: u32,
    pub muted: u32,
    /// Opaque decorative grey (dashed empty panels, hollow dots); never a control boundary.
    pub subtle: u32,
    /// `control-edge` pre-composited onto `control-face`: opaque control boundary (≥3:1).
    pub control: u32,
    /// Kit paints its outer focus ring at half opacity over the surrounding surface.
    pub focus: u32,
    pub primary: u32,
    pub primary_hover: u32,
    pub primary_active: u32,
    pub on_primary: u32,
    pub output: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub danger_fill: u32,
    pub danger_hover: u32,
    pub danger_active: u32,
    pub on_danger: u32,
    pub info: u32,
}

pub fn palette(mode: ThemeMode) -> Palette {
    let scheme = if mode.is_dark() {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    };
    palette_for(
        scheme,
        accent::preset_palette(AccentPreset::Default, scheme.is_dark()),
    )
}

/// Full palette for `scheme` (Light, Dark, or OLED) paired with `accent`.
pub fn palette_for(scheme: ColorScheme, accent: accent::AccentPalette) -> Palette {
    let layers = match scheme {
        ColorScheme::Oled => Layers::oled(),
        ColorScheme::Dark => Layers::mica(ThemeMode::Dark),
        ColorScheme::Light => Layers::mica(ThemeMode::Light),
    };
    let surface = layers.sheet_solid.rgb;
    let neutral = layers.well.over(layers.sheet_solid).rgb;
    let control = if scheme.is_oled() {
        layers.control_edge.rgb
    } else {
        layers.opaque().control_edge.rgb
    };
    match scheme {
        ColorScheme::Oled => Palette {
            layers,
            surface,
            neutral,
            text: 0xf5f5f5,
            secondary_text: 0xd4d4d4,
            muted: 0xadadad,
            subtle: 0x333333,
            control,
            focus: 0xc2e0ff,
            primary: accent.primary,
            primary_hover: accent.primary_hover,
            primary_active: accent.primary_active,
            on_primary: accent.on_primary,
            output: 0xb9a4f4,
            success: 0x86efac,
            warning: 0xfcd34d,
            danger: 0xfca5a5,
            danger_fill: 0xc81e1e,
            danger_hover: 0xb91c1c,
            danger_active: 0x991b1b,
            on_danger: 0xffffff,
            info: 0x6fd6e6,
        },
        ColorScheme::Dark => Palette {
            layers,
            surface,
            neutral,
            text: 0xffffff,
            secondary_text: 0xd9d9d9,
            muted: 0xb0b0b0,
            subtle: 0x454545,
            control,
            focus: 0xc2e0ff,
            primary: accent.primary,
            primary_hover: accent.primary_hover,
            primary_active: accent.primary_active,
            on_primary: accent.on_primary,
            output: 0xb9a4f4,
            success: 0x86efac,
            warning: 0xfcd34d,
            danger: 0xfca5a5,
            danger_fill: 0xc81e1e,
            danger_hover: 0xb91c1c,
            danger_active: 0x991b1b,
            on_danger: 0xffffff,
            info: 0x6fd6e6,
        },
        ColorScheme::Light => Palette {
            layers,
            surface,
            neutral,
            text: 0x1a1a1a,
            secondary_text: 0x404040,
            muted: 0x5f5f5f,
            subtle: 0xd1d1d1,
            control,
            focus: 0x0a1f3d,
            primary: accent.primary,
            primary_hover: accent.primary_hover,
            primary_active: accent.primary_active,
            on_primary: accent.on_primary,
            output: 0x6d4bd6,
            success: 0x166534,
            warning: 0x92400e,
            danger: 0xb91c1c,
            danger_fill: 0xb91c1c,
            danger_hover: 0x991b1b,
            danger_active: 0x7f1d1d,
            on_danger: 0xffffff,
            info: 0x0e6d7a,
        },
    }
}

/// Decorative separators only (`sheet-edge` of the installed chain); control
/// boundaries use `control-edge`.
pub fn hairline(cx: &App) -> Hsla {
    layers(cx).sheet_edge.color()
}

/// Pre-composited primary-tonal fill ratios over `sheet-solid`, ordered
/// monotonically `hover < pressed < selected` against every capsule host
/// (`window-bg`, `sheet`, `sheet-solid` and `well` on either).
const LIGHT_TAB_HOVER_ALPHA: f32 = 0.11;
const LIGHT_TAB_PRESSED_ALPHA: f32 = 0.125;
const LIGHT_TAB_SELECTED_ALPHA: f32 = 0.14;
const DARK_TAB_HOVER_ALPHA: f32 = 0.08;
const DARK_TAB_PRESSED_ALPHA: f32 = 0.12;
const DARK_TAB_SELECTED_ALPHA: f32 = 0.16;

/// Low-emphasis accent on the solid reading surface, not the selected state.
pub(crate) fn transcript_prompt_fill(cx: &App) -> Hsla {
    tab_colors(cx).hover
}

pub struct TabColors {
    /// Capsule track: the `well` of the installed chain (a tint, not a second material).
    pub background: Hsla,
    /// Solid primary-tonal fills pre-composited over `sheet-solid` (`hover < pressed < selected`),
    /// without drop shadow or border.
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selected: Hsla,
    pub foreground: Hsla,
    pub selected_foreground: Hsla,
}

fn tab_tonal_alphas(mode: ThemeMode) -> [f32; 3] {
    if mode.is_dark() {
        [
            DARK_TAB_HOVER_ALPHA,
            DARK_TAB_PRESSED_ALPHA,
            DARK_TAB_SELECTED_ALPHA,
        ]
    } else {
        [
            LIGHT_TAB_HOVER_ALPHA,
            LIGHT_TAB_PRESSED_ALPHA,
            LIGHT_TAB_SELECTED_ALPHA,
        ]
    }
}

/// `[hover, pressed, selected]`：主色预合成到不透明阅读面 `sheet-solid` 上的实色 tonal 填充。
fn tab_tonal_rgb_for(scheme: ColorScheme, accent: accent::AccentPalette) -> [u32; 3] {
    let p = palette_for(scheme, accent);
    tab_tonal_alphas(scheme.theme_mode()).map(|alpha| over(p.surface, p.primary, alpha))
}

fn tab_tonal_rgb(mode: ThemeMode) -> [u32; 3] {
    let scheme = if mode.is_dark() {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    };
    tab_tonal_rgb_for(
        scheme,
        accent::preset_palette(AccentPreset::Default, mode.is_dark()),
    )
}

pub fn tab_colors(cx: &App) -> TabColors {
    let state = current_theme_state(cx);
    let p = palette_for(state.scheme, state.accent.palette);
    let [hover, pressed, selected] =
        tab_tonal_rgb_for(state.scheme, state.accent.palette).map(|color| Hsla::from(rgb(color)));
    TabColors {
        background: layers(cx).well.color(),
        hover,
        pressed,
        selected,
        foreground: rgb(p.secondary_text).into(),
        selected_foreground: rgb(state.accent.palette.text).into(),
    }
}

/// Solid primary-tonal selection fill pre-composited over `sheet-solid`
/// (no drop shadow, no border).
pub fn tab_selected(mode: ThemeMode) -> u32 {
    tab_tonal_rgb(mode)[2]
}

/// Sidebar row tonal tint ratios directly over the window material (referenced on
/// `window-bg`; a tint, not a second glass layer), ordered `hover < pressed < selected`.
pub const LIGHT_NAV_HOVER_ALPHA: f32 = 0.02;
pub const LIGHT_NAV_PRESSED_ALPHA: f32 = 0.04;
pub const LIGHT_NAV_SELECTED_ALPHA: f32 = 0.06;
pub const DARK_NAV_HOVER_ALPHA: f32 = 0.06;
pub const DARK_NAV_PRESSED_ALPHA: f32 = 0.11;
pub const DARK_NAV_SELECTED_ALPHA: f32 = 0.16;

pub struct NavColors {
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selected: Hsla,
}

pub fn nav_alphas(mode: ThemeMode) -> [f32; 3] {
    if mode.is_dark() {
        [
            DARK_NAV_HOVER_ALPHA,
            DARK_NAV_PRESSED_ALPHA,
            DARK_NAV_SELECTED_ALPHA,
        ]
    } else {
        [
            LIGHT_NAV_HOVER_ALPHA,
            LIGHT_NAV_PRESSED_ALPHA,
            LIGHT_NAV_SELECTED_ALPHA,
        ]
    }
}

/// Navigation row fills of the main sidebar. Translucent chains use the same tints
/// as [`nav_colors`] over the sidebar's ground (the Kit `sidebar` slot: the bare
/// material, or `sheet` over Acrylic and Vibrancy). Opaque chains pre-composite them
/// onto `window-bg`, which the sidebar shows there.
pub fn sidebar_nav_colors(cx: &App) -> NavColors {
    let scheme = color_scheme(cx);
    let translucent = installed_plan(cx).uses_translucent_tokens();
    let l = Layers::for_scheme(scheme, MaterialPlan::Mica);
    let fill = |tint: Tint| {
        if translucent && !scheme.is_oled() {
            tint.color()
        } else {
            tint.over(l.window_bg).color()
        }
    };
    NavColors {
        hover: fill(l.hover),
        pressed: fill(l.press),
        selected: fill(l.nav_selection),
    }
}

/// Neutral Fluent navigation row fills for rows hosted on `sheet` (the Settings
/// rail and session list). Selection uses the neutral `nav_selection` fill paired with
/// the `3px` left accent pill (`shell::nav_indicator`).
pub fn nav_colors(cx: &App) -> NavColors {
    let l = layers(cx);
    NavColors {
        hover: l.hover.color(),
        pressed: l.press.color(),
        selected: l.nav_selection.color(),
    }
}

/// Secondary ink of the main sidebar (group headings, brand context, version and
/// the Settings summary).
pub fn sidebar_muted(cx: &App) -> Hsla {
    // 侧栏直接落在窗口材质上，浅色 Mica Alt 的底色比内容区面层暗，普通 muted 在选区与悬停底上
    // 不足 4.5:1，所以浅色单独加深一档；深色与 OLED 沿用 muted。
    if color_scheme(cx).is_dark() {
        Theme::global(cx).muted_foreground
    } else {
        rgb(LIGHT_SIDEBAR_MUTED).into()
    }
}

/// 系统材质合成后的窗口底色样本（DESIGN.md「系统材质样本」）：亮、暗、彩色。它们是材质输出，
/// 不是壁纸原色；侧栏直接落在上面，内容区与概览卡片再依次叠加 `sheet` 和 `card-bg`。Acrylic 与
/// Vibrancy 没有固定底色，不在其中。
#[cfg(test)]
pub(crate) fn material_samples(mode: ThemeMode) -> [(&'static str, u32); 3] {
    if mode.is_dark() {
        [
            ("bright material", 0x241e20),
            ("dim material", 0x0a0a0a),
            ("tinted material", 0x1d000b),
        ]
    } else {
        [
            ("bright material", 0xf5f2f6),
            ("dim material", 0xdadada),
            ("tinted material", 0xe1d6db),
        ]
    }
}

/// Every source with an identity color, in chart stacking order (bottom to top).
///
/// Series selection, legend, tooltips and the exact-value table all follow this order;
/// `platform_palette_tests` checks that neighboring colors stay distinguishable.
pub const PLATFORM_ORDER: [&str; 7] = [
    "claude",
    "grok",
    "codex",
    "antigravity",
    "opencode",
    "kimi_code",
    "pi",
];

/// Platform identity ink shared by navigation icons, identity dots and usage
/// series. Agents without an approved identity (such as omp) stay muted.
pub fn platform_color(id: &str, mode: ThemeMode) -> Hsla {
    identity_color(id, mode).unwrap_or_else(|| rgb(palette(mode).muted).into())
}

fn identity_color(id: &str, mode: ThemeMode) -> Option<Hsla> {
    let (light, dark) = match id {
        "claude" => (0xa15840, 0xe3987b),
        "codex" => (0x547458, 0x89bd91),
        "grok" => (0x785dc7, 0xdcc6ff),
        "antigravity" | "gemini" => (0x1b3b90, 0x5691ed),
        "opencode" => (0x735f52, 0xc9b6a8),
        // 会话家族 id 是 kimi，用量来源 id 是 kimi_code（平台对比与图表系列）。
        "kimi" | "kimi_code" => (0x6e0d4e, 0xcb6ab4),
        "pi" => (0x504f03, 0xb4a206),
        _ => return None,
    };
    Some(rgb(if mode.is_dark() { dark } else { light }).into())
}

/// Semantic tone of a status tag; colour always accompanies the tag's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Success,
    Warning,
    Danger,
    Info,
}

/// Opaque status-tag colours. Fill and edge are pre-composited over the reading
/// surface, so a tag never adds a translucent layer to the material stack.
#[derive(Clone, Copy)]
pub struct ToneColors {
    pub ink: Hsla,
    pub fill: Hsla,
    pub edge: Hsla,
}

/// Ink, fill and edge of one status tone in this theme mode.
pub fn tone_colors(tone: Tone, mode: ThemeMode) -> ToneColors {
    let [ink, fill, edge] = tone_rgb(tone, mode).map(|color| Hsla::from(rgb(color)));
    ToneColors { ink, fill, edge }
}

/// `[ink, fill, edge]`：fill/edge 是 ink 预合成到 reading 上的不透明色。
fn tone_rgb(tone: Tone, mode: ThemeMode) -> [u32; 3] {
    let p = palette(mode);
    let ink = match tone {
        Tone::Neutral => p.secondary_text,
        Tone::Success => p.success,
        Tone::Warning => p.warning,
        Tone::Danger => p.danger,
        Tone::Info => p.info,
    };
    // 标签不是控件，由文字识别状态；edge 只是同色相的装饰描边（与 hairline 同理），
    // 不适用控件边界 3:1。描边过重会让标签读作可点击的描边按钮，削弱“直角标签不可点、
    // pill 可点”的形状区分。
    let (fill, edge) = if mode.is_dark() {
        (0.18, 0.32)
    } else {
        (0.1, 0.24)
    };
    [ink, over(p.surface, ink, fill), over(p.surface, ink, edge)]
}

/// Activity heat-map cell: level 0 is a quiet neutral cell, levels 1 to 4 step
/// up through the primary ink. Levels above 4 render as 4.
pub fn heat_level(level: u8, mode: ThemeMode) -> Hsla {
    rgb(heat_rgb(level, mode)).into()
}

fn heat_rgb(level: u8, mode: ThemeMode) -> u32 {
    let p = palette(mode);
    match level {
        0 => p.neutral,
        1 => over(p.surface, p.primary, 0.25),
        2 => over(p.surface, p.primary, 0.45),
        3 => over(p.surface, p.primary, 0.7),
        _ => p.primary,
    }
}

/// 在 sRGB 空间把 `ink` 以 `alpha` 叠到不透明 `base` 上（与合成对比度单测同一公式）。
fn over(base: u32, ink: u32, alpha: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |mixed, shift| {
        let channel = |color: u32| ((color >> shift) & 255) as f32;
        let value = channel(base) * (1. - alpha) + channel(ink) * alpha;
        mixed | ((value.round() as u32) << shift)
    })
}

/// Chart series ink: the platform identity hue with reduced saturation, shared
/// by bars and legend swatches so the legend always matches the plot. Sources
/// without an identity color, and the merged “other” series, share one neutral.
pub fn chart_series(id: &str, mode: ThemeMode) -> Hsla {
    match identity_color(id, mode) {
        Some(identity) => Hsla {
            s: identity.s * CHART_SERIES_SATURATION,
            ..identity
        },
        // 不用 muted：它与 OpenCode 系列几乎同色，而“其他”可能紧挨在 OpenCode 上方。
        None => rgb(if mode.is_dark() { 0x7d7d7d } else { 0x888888 }).into(),
    }
}

/// OpenType tabular figures on the system UI font (see the task research
/// `numeric-font-probe.md`); fonts without `tnum` keep their default digits.
pub fn tabular_figures() -> gpui_kit::FontFeatures {
    // 渲染路径每帧多处调用：只分配一次，之后仅克隆 Arc。
    static TNUM: std::sync::LazyLock<gpui_kit::FontFeatures> = std::sync::LazyLock::new(|| {
        gpui_kit::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
    });
    TNUM.clone()
}

/// Sidebar width at this viewport width.
pub fn sidebar_width(viewport_width: Pixels) -> f32 {
    if viewport_width < px(NARROW_WIDTH) {
        NARROW_SIDEBAR
    } else {
        SIDEBAR_WIDTH
    }
}

/// Page padding at this viewport width.
pub fn content_padding(viewport_width: Pixels) -> f32 {
    if viewport_width < px(NARROW_WIDTH) {
        NARROW_CONTENT_PADDING
    } else {
        CONTENT_PADDING
    }
}

/// 1px `sheet-edge` on the top of the shell surface and between sidebar and workspace.
pub const SHEET_EDGE: f32 = 1.;

/// Translucent dimming veil behind workspace-scoped setup modals (e.g. check-in
/// provider/account configuration), keeping the underlying page recognizable
/// without altering the opaque full-window `layers.scrim` / `cx.theme().overlay`.
pub fn modal_backdrop(cx: &App) -> Hsla {
    match color_scheme(cx) {
        ColorScheme::Oled => Tint::new(0x000000, 0.65).color(),
        ColorScheme::Dark => Tint::new(0x000000, 0.48).color(),
        ColorScheme::Light => Tint::new(0x000000, 0.28).color(),
    }
}

/// Subtle two-layer elevation shadow reserved for modal dialog surfaces.
pub fn modal_shadow(cx: &App) -> Vec<gpui_kit::BoxShadow> {
    let (near, far) = if color_scheme(cx).is_dark() {
        (0.36, 0.24)
    } else {
        (0.14, 0.08)
    };
    vec![
        gpui_kit::BoxShadow {
            color: Tint::new(0x000000, near).color(),
            offset: gpui_kit::point(px(0.), px(10.)),
            blur_radius: px(28.),
            spread_radius: px(-4.),
            inset: false,
        },
        gpui_kit::BoxShadow {
            color: Tint::new(0x000000, far).color(),
            offset: gpui_kit::point(px(0.), px(2.)),
            blur_radius: px(8.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// Layered frosted-glass surface roles for modal dialogs (DESIGN.md Elevation & Depth).
///
/// Over translucent material plans (`Mica`, `MicaAlt`, `Acrylic`, `Vibrancy`) the
/// surface uses a high-legibility tinted wash plus a subtle `1px` inner top rim
/// highlight; under opaque plans and OLED pure black every surface flattens to
/// `alpha == 1.0` with no translucent catch-light.
#[derive(Clone, Copy, Debug)]
pub struct DialogVisuals {
    pub surface: Hsla,
    pub border: Hsla,
    pub top_highlight: Option<Hsla>,
    pub icon_fill: Hsla,
    pub icon_border: Hsla,
    pub icon_ink: Hsla,
    pub cancel_bg: Hsla,
    pub cancel_hover: Hsla,
    pub cancel_active: Hsla,
    pub cancel_border: Hsla,
}

/// Canonical secondary cancel-button border rgb values (gated `>= 3.0:1` across
/// every dialog surface host while avoiding stark wireframe glare in dark/OLED).
const fn dialog_cancel_border_rgb(scheme: ColorScheme) -> u32 {
    match scheme {
        ColorScheme::Light => 0x767676,
        ColorScheme::Dark => 0x7a7a7a,
        ColorScheme::Oled => 0x6e6e6e,
    }
}

/// Modal dialog visual tokens for the active color scheme and material plan.
pub fn dialog_visuals(cx: &App) -> DialogVisuals {
    let scheme = color_scheme(cx);
    let plan = installed_plan(cx);
    let l = Layers::for_scheme(scheme, plan);
    let translucent = !scheme.is_oled() && plan.uses_translucent_tokens();
    let mode = scheme.theme_mode();
    let border = if scheme.is_oled() {
        Tint::solid(0x3d3d3d).color()
    } else {
        l.stroke_strong.color()
    };
    let top_highlight = if translucent {
        let alpha = if scheme.is_dark() { 0.14 } else { 0.85 };
        Some(Tint::new(0xffffff, alpha).color())
    } else {
        None
    };
    let (icon_fill, icon_border, icon_ink) = if scheme.is_oled() {
        let base = Tint::solid(l.dialog_surface.rgb);
        let ink = palette_for(
            ColorScheme::Oled,
            accent::preset_palette(AccentPreset::Default, true),
        )
        .danger;
        (
            Tint::new(ink, 0.14).over(base).color(),
            Tint::new(ink, 0.28).over(base).color(),
            Hsla::from(rgb(ink)),
        )
    } else if translucent {
        let ink = palette(mode).danger;
        let (fill_alpha, edge_alpha) = if scheme.is_dark() {
            (0.14, 0.28)
        } else {
            (0.10, 0.22)
        };
        (
            Tint::new(ink, fill_alpha).color(),
            Tint::new(ink, edge_alpha).color(),
            Hsla::from(rgb(ink)),
        )
    } else {
        let tone = tone_colors(Tone::Danger, mode);
        (tone.fill, tone.edge, tone.ink)
    };
    let (cancel_bg, cancel_hover, cancel_active) = match (scheme, translucent) {
        (ColorScheme::Light, true) => (
            Tint::new(0x000000, 0.03).color(),
            Tint::new(0x000000, 0.06).color(),
            Tint::new(0x000000, 0.10).color(),
        ),
        (ColorScheme::Light, false) => (
            Tint::solid(0xf4f4f5).color(),
            Tint::solid(0xe9eaec).color(),
            Tint::solid(0xdfe1e5).color(),
        ),
        (ColorScheme::Dark, true) => (
            Tint::new(0xffffff, 0.06).color(),
            Tint::new(0xffffff, 0.11).color(),
            Tint::new(0xffffff, 0.16).color(),
        ),
        (ColorScheme::Dark, false) => (
            Tint::solid(0x363636).color(),
            Tint::solid(0x404040).color(),
            Tint::solid(0x4a4a4a).color(),
        ),
        (ColorScheme::Oled, _) => (
            Tint::solid(0x242424).color(),
            Tint::solid(0x2e2e2e).color(),
            Tint::solid(0x383838).color(),
        ),
    };
    DialogVisuals {
        surface: l.dialog_surface.color(),
        border,
        top_highlight,
        icon_fill,
        icon_border,
        icon_ink,
        cancel_bg,
        cancel_hover,
        cancel_active,
        cancel_border: Tint::solid(dialog_cancel_border_rgb(scheme)).color(),
    }
}

/// Compact two-layer modal dialog shadow tuned to avoid 8-bit Mach banding
/// over light scrims and avoid bleeding through translucent card fills.
pub fn dialog_shadows(cx: &App) -> Vec<gpui_kit::BoxShadow> {
    let scheme = color_scheme(cx);
    if scheme.is_oled() {
        return Vec::new();
    }
    let (near, far) = if scheme.is_dark() {
        (0.38, 0.22)
    } else {
        (0.16, 0.08)
    };
    let mut shadows = vec![
        gpui_kit::BoxShadow {
            color: Tint::new(0x000000, near).color(),
            offset: gpui_kit::point(px(0.), px(6.)),
            blur_radius: px(14.),
            spread_radius: px(-2.),
            inset: false,
        },
        gpui_kit::BoxShadow {
            color: Tint::new(0x000000, far).color(),
            offset: gpui_kit::point(px(0.), px(1.)),
            blur_radius: px(4.),
            spread_radius: px(0.),
            inset: false,
        },
    ];
    if let Some(highlight) = dialog_visuals(cx).top_highlight {
        // 向下偏移 2px 以避开 1px 外描边，在框内顶部形成柔和微高光。
        shadows.push(gpui_kit::BoxShadow {
            color: highlight,
            offset: gpui_kit::point(px(0.), px(2.)),
            blur_radius: px(0.5),
            spread_radius: px(0.),
            inset: true,
        });
    }
    shadows
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preference {
    #[default]
    System,
    Light,
    Dark,
    /// OLED pure-black dark theme (`theme = "black"`).
    Black,
}

/// Curated accent presets (persisted as `"accent_preset"`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccentPreset {
    #[default]
    Default,
    Terracotta,
    Emerald,
    Violet,
    Rose,
    Graphite,
}

impl AccentPreset {
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Terracotta,
        Self::Emerald,
        Self::Violet,
        Self::Rose,
        Self::Graphite,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Terracotta => "terracotta",
            Self::Emerald => "emerald",
            Self::Violet => "violet",
            Self::Rose => "rose",
            Self::Graphite => "graphite",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "default" => Some(Self::Default),
            "terracotta" => Some(Self::Terracotta),
            "emerald" => Some(Self::Emerald),
            "violet" => Some(Self::Violet),
            "rose" => Some(Self::Rose),
            "graphite" => Some(Self::Graphite),
            _ => None,
        }
    }
}

pub fn init(cx: &mut App) {
    apply_palette(cx);
    log_font_diagnostics(cx);
}

fn log_font_diagnostics(cx: &App) {
    if std::env::var_os("CCR_GPUI_FONT_DIAGNOSTICS").is_some()
        && !cx.global::<FontCatalog>().0.is_empty()
    {
        let font = body_font(cx);
        let resolved = cx
            .text_system()
            .get_font_for_id(cx.text_system().resolve_font(&font));
        if let Some(resolved) = resolved {
            eprintln!(
                "CCR native UI font: requested={}, resolved={}",
                font.family, resolved.family
            );
        }
    }
}

pub fn apply(preference: Preference, window: &mut Window, cx: &mut App) {
    let (scheme, mode) = match preference {
        Preference::System => {
            Theme::sync_system_appearance(Some(window), cx);
            let mode = Theme::global(cx).mode;
            let scheme = if mode.is_dark() {
                ColorScheme::Dark
            } else {
                ColorScheme::Light
            };
            (scheme, mode)
        }
        Preference::Light => (ColorScheme::Light, ThemeMode::Light),
        Preference::Dark => (ColorScheme::Dark, ThemeMode::Dark),
        Preference::Black => (ColorScheme::Oled, ThemeMode::Dark),
    };
    let mut state = current_theme_state(cx);
    state.scheme = scheme;
    cx.set_global(state);
    Theme::change(mode, Some(window), cx);
    // Mode selection reloads Kit's palette. Apply CCR in a separate update,
    // which also synchronizes the Base and Component token owners.
    apply_palette(cx);
    // 无条件写入窗口 DWM 明暗：OLED 纯黑对应 ThemeMode::Dark，四个时机统一写 1。
    dark_mode::sync(dark_mode::Moment::ThemeApplied, window, cx);
}

/// Install the token chain of the material's current plan into the Kit theme
/// (Base and Component stay in sync). The material module calls this after it
/// installs a new plan.
pub fn install_chain(cx: &mut App) {
    apply_palette(cx);
}

/// Kit slot mapping (`DESIGN.md` role → `ThemeColor`):
///
/// | Role | Kit slots |
/// | --- | --- |
/// | `sheet-solid` (always opaque) | `background`, `list`, `table` readers |
/// | `well` | `muted` |
/// | `control-face` | `secondary`, `button`, `button_secondary` |
/// | `hover` / `press` | `*_hover` / `*_active`, `accent`, `list_hover`, `list_active` |
/// | `flyout` | `popover` |
/// | `scrim` | `overlay` |
/// | `sheet-edge` | `border`, `sidebar_border`, `title_bar_border`, `status_bar_border` |
/// | `control-edge` | `input` |
/// | transparent (on the material) | `title_bar`, `status_bar`, `sidebar` |
/// | `sheet` | `sidebar` over Acrylic and Vibrancy only |
fn apply_palette(cx: &mut App) {
    font_catalog(cx);
    let font_family = native_font(cx);
    let plan = installed_plan(cx);
    let mut state = current_theme_state(cx);
    let kit_mode = Theme::global(cx).mode;
    // 若测试直接调用了 Theme::change 切明暗，保持 scheme 与 Kit mode 同步（保留显式 OLED）。
    if !state.scheme.is_oled() {
        state.scheme = if kit_mode.is_dark() {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
    } else if !kit_mode.is_dark() {
        state.scheme = ColorScheme::Light;
    }
    let l = Layers::for_scheme(state.scheme, plan);
    let os_rgb = if state.accent_follow_os {
        accent::current_os_accent(state.scheme.is_dark(), cx)
    } else {
        None
    };
    let resolved = accent::resolve_accent(
        state.accent_preset,
        state.accent_follow_os,
        os_rgb,
        state.scheme,
        &l,
    );
    state.accent = resolved;
    cx.set_global(state);

    let p = palette_for(state.scheme, resolved.palette);
    let tab_sel = tab_tonal_rgb_for(state.scheme, resolved.palette)[2];
    Theme::update(cx, |theme| {
        theme.font_family = font_family;
        theme.font_size = px(BODY_SIZE);
        theme.mono_font_size = px(META_SIZE);
        theme.radius = px(INPUT_RADIUS);
        theme.shadow = false;
        theme.motion.duration_fast = std::time::Duration::ZERO;
        theme.motion.duration_normal = std::time::Duration::ZERO;
        theme.motion.duration_slow = std::time::Duration::ZERO;
        let color = |value| Hsla::from(rgb(value));
        let clear = gpui_kit::transparent_black();
        let c = &mut theme.colors;
        c.background = l.sheet_solid.color();
        c.foreground = color(p.text);
        c.muted = l.well.color();
        c.muted_foreground = color(p.muted);
        c.border = l.sheet_edge.color();
        c.input = l.control_edge.color();
        c.ring = color(p.focus);
        c.caret = color(p.text);
        c.popover = l.flyout.color();
        c.popover_foreground = color(p.text);
        c.overlay = l.scrim.color();
        c.primary = color(p.primary);
        c.primary_foreground = color(p.on_primary);
        c.primary_hover = color(p.primary_hover);
        c.primary_active = color(p.primary_active);
        c.secondary = l.control_face.color();
        c.secondary_foreground = color(p.secondary_text);
        c.secondary_hover = l.hover.color();
        c.secondary_active = l.press.color();
        c.accent = l.hover.color();
        c.accent_foreground = color(p.text);
        // 亮度不受控的材质（Acrylic、Vibrancy）上没有墨水能适配明暗两端，侧栏退回内容区的面层。
        c.sidebar = if plan.has_fixed_luminance() {
            clear
        } else {
            l.sheet.color()
        };
        c.sidebar_foreground = color(p.text);
        c.sidebar_border = l.sheet_edge.color();
        c.sidebar_accent = l.hover.color();
        c.sidebar_accent_foreground = color(p.text);
        c.sidebar_primary = color(p.primary);
        c.sidebar_primary_foreground = color(p.on_primary);
        c.list = l.sheet_solid.color();
        c.list_hover = l.hover.color();
        c.list_active = l.press.color();
        c.list_active_border = color(p.primary);
        c.selection = color(tab_sel);
        c.button = l.control_face.color();
        c.button_foreground = color(p.text);
        c.button_hover = l.hover.color();
        c.button_active = l.press.color();
        c.button_primary = color(p.primary);
        c.button_primary_foreground = color(p.on_primary);
        c.button_primary_hover = color(p.primary_hover);
        c.button_primary_active = color(p.primary_active);
        c.button_secondary = l.control_face.color();
        c.button_secondary_foreground = color(p.text);
        c.button_secondary_hover = l.hover.color();
        c.button_secondary_active = l.press.color();
        c.button_danger = color(p.danger_fill);
        c.button_danger_foreground = color(p.on_danger);
        c.button_danger_hover = color(p.danger_hover);
        c.button_danger_active = color(p.danger_active);
        c.link = color(resolved.palette.text);
        c.link_hover = color(p.primary_hover);
        c.link_active = color(p.primary_active);
        c.danger = color(p.danger);
        c.danger_foreground = color(p.on_danger);
        c.danger_hover = color(p.danger_hover);
        c.danger_active = color(p.danger_active);
        c.success = color(p.success);
        c.warning = color(p.warning);
        c.info = color(p.info);
        c.title_bar = clear;
        c.title_bar_border = l.sheet_edge.color();
        c.status_bar = clear;
        c.status_bar_border = l.sheet_edge.color();
    });
}

#[cfg(test)]
mod platform_palette_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn unavailable_families_keep_independent_sizes_and_code_rows_fit(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            font_catalog(cx);
            let preferences = crate::runtime::preferences::TypographyPreferences {
                ui_font: Some("Fixture uninstalled UI font".into()),
                mono_font: Some("Fixture uninstalled code font".into()),
                ui_size: 12,
                mono_size: 20,
            };
            apply_typography(&preferences, cx);
            assert_ne!(
                Theme::global(cx).font_family.as_ref(),
                "Fixture uninstalled UI font"
            );
            assert_ne!(
                Theme::global(cx).mono_font_family.as_ref(),
                "Fixture uninstalled code font"
            );
            assert_eq!(Theme::global(cx).font_size, px(12.));
            assert_eq!(Theme::global(cx).mono_font_size, px(20.));
            assert_eq!(data_row_height(TWO_LINE_ROW_HEIGHT, cx), px(100.));
            assert_eq!(
                preferences.ui_font.as_deref(),
                Some("Fixture uninstalled UI font")
            );
        });
    }

    type Rgb = [f64; 3];

    fn channels(color: u32) -> Rgb {
        [16, 8, 0].map(|shift| ((color >> shift) & 255) as f64)
    }

    fn luminance(color: Rgb) -> f64 {
        color
            .into_iter()
            .zip([0.2126, 0.7152, 0.0722])
            .map(|(channel, weight)| {
                let channel = channel / 255.;
                weight
                    * if channel <= 0.04045 {
                        channel / 12.92
                    } else {
                        ((channel + 0.055) / 1.055).powf(2.4)
                    }
            })
            .sum()
    }

    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// 在 sRGB 空间把 alpha 前景合成到背景上（与 Tauri CSS 合成一致）。
    fn composite(background: Rgb, (color, alpha): (u32, f32)) -> Rgb {
        let alpha = f64::from(alpha);
        let color = channels(color);
        [0, 1, 2].map(|i| background[i] * (1. - alpha) + color[i] * alpha)
    }

    fn tint(t: Tint) -> (u32, f32) {
        (t.rgb, t.alpha)
    }

    /// 两条链：Mica 参照链（半透明层在测试中按文档顺序合成）与 `opaque()`（已预合成）。
    fn chains(mode: ThemeMode) -> [(&'static str, Layers); 2] {
        [
            ("mica reference", Layers::mica(mode)),
            ("opaque()", Layers::mica(mode).opaque()),
        ]
    }

    /// 一条链上所有承载文字或控件的宿主面：`window-bg → sheet → …` 与
    /// `window-bg → sheet → scrim → flyout / tip`（模态内容），以及阅读面上的井与悬停。
    fn hosts(l: &Layers) -> Vec<(&'static str, Rgb)> {
        let window_bg = composite([0.; 3], tint(l.window_bg));
        let sheet = composite(window_bg, tint(l.sheet));
        let solid = composite(sheet, tint(l.sheet_solid));
        let scrimmed = composite(sheet, tint(l.scrim));
        vec![
            ("window-bg", window_bg),
            ("sheet", sheet),
            ("layer-strong", composite(sheet, tint(l.layer_strong))),
            ("well", composite(sheet, tint(l.well))),
            ("card-bg", composite(sheet, tint(l.card_bg))),
            ("card-hover", composite(sheet, tint(l.card_hover))),
            ("control-face", composite(sheet, tint(l.control_face))),
            ("hover", composite(sheet, tint(l.hover))),
            ("nav-selection", composite(sheet, tint(l.nav_selection))),
            (
                "nav-selection on window-bg",
                composite(window_bg, tint(l.nav_selection)),
            ),
            ("press", composite(sheet, tint(l.press))),
            ("sheet-solid", solid),
            ("well on sheet-solid", composite(solid, tint(l.well))),
            ("hover on sheet-solid", composite(solid, tint(l.hover))),
            ("press on sheet-solid", composite(solid, tint(l.press))),
            ("flyout over scrim", composite(scrimmed, tint(l.flyout))),
            ("tip over scrim", composite(scrimmed, tint(l.tip))),
        ]
    }

    fn host(all: &[(&'static str, Rgb)], name: &str) -> Rgb {
        all.iter()
            .find(|(label, _)| *label == name)
            .map(|h| h.1)
            .unwrap_or_else(|| panic!("missing host {name}"))
    }

    /// 控件所在的宿主：控件边界在这些面上需 ≥3:1。
    fn control_hosts(l: &Layers) -> Vec<Rgb> {
        let all = hosts(l);
        [
            "window-bg",
            "sheet",
            "control-face",
            "sheet-solid",
            "flyout over scrim",
        ]
        .map(|name| host(&all, name))
        .to_vec()
    }

    /// 侧栏行 tonal tint 直接叠在窗口材质（参照 window-bg）上。
    fn nav_fills(mode: ThemeMode, l: &Layers) -> [Rgb; 3] {
        let window_bg = composite([0.; 3], tint(l.window_bg));
        let primary = palette(mode).primary;
        nav_alphas(mode).map(|alpha| composite(window_bg, (primary, alpha)))
    }

    fn assert_min(label: &str, ink: u32, surfaces: &[(&str, Rgb)], minimum: f64) {
        for (name, surface) in surfaces {
            let ratio = contrast(channels(ink), *surface);
            assert!(
                ratio >= minimum,
                "{label}: #{ink:06x} on {name} {surface:?} = {ratio:.3} < {minimum}"
            );
        }
    }

    #[test]
    fn opaque_chain_flattens_every_layer_onto_its_parent() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mica = Layers::mica(mode);
            let opaque = mica.opaque();
            for (role, value) in opaque.roles() {
                assert_eq!(value.alpha, 1., "{mode:?} opaque() {role} must be opaque");
            }
            // 参照值独立来自 DESIGN.md：Fluent 不透明底与合成后的内容区。
            let (window_bg, sheet) = if mode.is_dark() {
                (0x202020, 0x282828)
            } else {
                (0xf3f3f3, 0xf9f9f9)
            };
            assert_eq!(opaque.window_bg.rgb, window_bg);
            assert_eq!(opaque.sheet.rgb, sheet);
            // 每个预合成值与测试内独立的浮点合成相差不超过取整误差。阅读面上的
            // 中性层在 opaque() 中按规范父层 sheet 预合成，故不参与逐一对照。
            for ((role, a), (_, b)) in
                hosts(&mica)
                    .iter()
                    .zip(hosts(&opaque))
                    .filter(|((role, _), _)| {
                        !role.ends_with("on sheet-solid") && !role.ends_with("on window-bg")
                    })
            {
                for channel in 0..3 {
                    assert!(
                        (a[channel] - b[channel]).abs() <= 1.,
                        "{mode:?} {role}: mica {a:?} vs opaque {b:?}"
                    );
                }
            }
            // 半透明链：sheet、中性层及模态遮罩/毛玻璃弹窗面半透明；底、阅读面、弹层菜单与 tooltip 始终不透明。
            for translucent in [
                mica.sheet,
                mica.layer_strong,
                mica.well,
                mica.control_face,
                mica.hover,
                mica.press,
                mica.scrim,
                mica.dialog_surface,
            ] {
                assert!(translucent.alpha < 1., "{mode:?}: {translucent:?}");
            }
            for solid in [mica.window_bg, mica.sheet_solid, mica.flyout, mica.tip] {
                assert!(solid.is_opaque(), "{mode:?}: {solid:?}");
            }
            assert_eq!(Layers::for_plan(mode, MaterialPlan::Mica), mica);
            assert_eq!(Layers::for_plan(mode, MaterialPlan::Opaque), opaque);
        }
    }

    /// 模态遮罩与分层毛玻璃弹窗面在半透明材质下通透可见，在不透明/OLED 链严格
    /// `alpha == 1.0`，并在最差底色（纯黑/纯白与 6 组材质样本）上通过 WCAG AA 门禁。
    #[test]
    fn modal_scrim_dialog_surface_and_danger_button_hold_material_and_contrast_gates() {
        for (scheme, mode, expected_opaque_scrim) in [
            (ColorScheme::Light, ThemeMode::Light, 0xbebebe),
            (ColorScheme::Dark, ThemeMode::Dark, 0x121212),
            (ColorScheme::Oled, ThemeMode::Dark, 0x000000),
        ] {
            let p = palette_for(
                scheme,
                accent::preset_palette(AccentPreset::Default, scheme.is_dark()),
            );
            // 危险红主按钮三态对比度 ≥ 4.5:1。
            for (state, bg) in [
                ("danger_fill", p.danger_fill),
                ("danger_hover", p.danger_hover),
                ("danger_active", p.danger_active),
            ] {
                let ratio = contrast(channels(p.on_danger), channels(bg));
                assert!(
                    ratio >= 4.5,
                    "{scheme:?} {state}: #{:06x} on #{bg:06x} = {ratio:.3} < 4.5",
                    p.on_danger
                );
            }

            for plan in [
                MaterialPlan::Mica,
                MaterialPlan::MicaAlt,
                MaterialPlan::Acrylic,
                MaterialPlan::Vibrancy,
                MaterialPlan::Opaque,
            ] {
                let l = Layers::for_scheme(scheme, plan);
                let expect_translucent = !scheme.is_oled() && plan.uses_translucent_tokens();
                if expect_translucent {
                    assert!(l.scrim.alpha < 1., "{scheme:?} {plan:?} scrim translucent");
                    assert!(
                        l.dialog_surface.alpha < 1.,
                        "{scheme:?} {plan:?} dialog_surface translucent"
                    );
                } else {
                    assert_eq!(l.scrim.alpha, 1., "{scheme:?} {plan:?} scrim opaque");
                    assert_eq!(
                        l.scrim.rgb, expected_opaque_scrim,
                        "{scheme:?} {plan:?} opaque scrim rgb"
                    );
                    assert_eq!(
                        l.dialog_surface.alpha, 1.,
                        "{scheme:?} {plan:?} dialog_surface opaque"
                    );
                    assert_eq!(
                        l.dialog_surface.rgb, l.flyout.rgb,
                        "{scheme:?} {plan:?} opaque dialog falls back to flyout"
                    );
                }

                // 最差底色（纯黑、纯白与全部系统材质样本）经 scrim → dialog_surface 叠加后复查文字、控件边与焦点环。
                let mut backings: Vec<(&str, u32)> = vec![("black", 0x000000), ("white", 0xffffff)];
                for (name, rgb_val) in material_samples(mode) {
                    backings.push((name, rgb_val));
                }
                let dialog_hosts: Vec<(&str, Rgb)> = backings
                    .iter()
                    .map(|(name, bg)| {
                        let base = channels(*bg);
                        let scrimmed = composite(base, tint(l.scrim));
                        let surface = composite(scrimmed, tint(l.dialog_surface));
                        (*name, surface)
                    })
                    .collect();
                for (role, ink) in [
                    ("text", p.text),
                    ("secondary_text", p.secondary_text),
                    ("muted", p.muted),
                    ("danger", p.danger),
                ] {
                    assert_min(
                        &format!("{scheme:?} {plan:?} dialog {role}"),
                        ink,
                        &dialog_hosts,
                        4.5,
                    );
                }
                assert_min(
                    &format!("{scheme:?} {plan:?} dialog focus"),
                    p.focus,
                    &dialog_hosts,
                    3.,
                );
                for (name, host) in &dialog_hosts {
                    let edge = composite(*host, tint(l.control_edge));
                    let ratio = contrast(edge, *host);
                    assert!(
                        ratio >= 3.,
                        "{scheme:?} {plan:?} dialog control-edge on {name}: {ratio:.3} < 3.0"
                    );
                    let cancel_border = channels(dialog_cancel_border_rgb(scheme));
                    let cancel_ratio = contrast(cancel_border, *host);
                    assert!(
                        cancel_ratio >= 3.,
                        "{scheme:?} {plan:?} dialog cancel_border on {name}: {cancel_ratio:.3} < 3.0"
                    );
                }
            }
        }
    }

    #[test]
    fn chart_plot_area_is_opaque_under_both_materials() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for plan in [MaterialPlan::Mica, MaterialPlan::Opaque] {
                let layers = Layers::for_plan(mode, plan);
                assert!(layers.sheet_solid.is_opaque(), "{mode:?} {plan:?}");
                assert_eq!(layers.sheet_solid.rgb, palette(mode).surface);
            }
        }
    }

    #[test]
    fn contrast_across_light_dark_mica_reference_and_opaque_chains() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let p = palette(mode);
            for (chain, layers) in chains(mode) {
                let label = |role: &str| format!("{mode:?} {chain} {role}");
                let surfaces = hosts(&layers);
                let mut reading = surfaces.clone();
                reading.extend(tab_tonal_rgb(mode).map(|fill| ("tonal tab", channels(fill))));
                reading.extend(nav_fills(mode, &layers).map(|fill| ("nav tint", fill)));
                // 正文、次要正文、占位与禁用标签（muted）在全部宿主与 tonal 面上 ≥4.5:1。
                for (role, ink) in [
                    ("text", p.text),
                    ("secondary text", p.secondary_text),
                    ("muted / placeholder / disabled", p.muted),
                ] {
                    assert_min(&label(role), ink, &reading, 4.5);
                }
                // 主色墨水（链接、选中导航、选中 tab）≥4.5:1。
                assert_min(&label("primary ink"), p.primary, &reading, 4.5);
                for ink in [p.primary_hover, p.primary_active] {
                    assert_min(&label("primary state ink"), ink, &surfaces, 4.5);
                }
                // 普通宿主面的输出、状态与 info 文字；提问底色上的截断警告由六组链覆盖。
                for (role, ink) in [
                    ("output", p.output),
                    ("success", p.success),
                    ("warning", p.warning),
                    ("danger", p.danger),
                    ("info", p.info),
                ] {
                    assert_min(&label(role), ink, &surfaces, 4.5);
                }
                // 主操作：对比文字落在三态主色上。
                for action in [p.primary, p.primary_hover, p.primary_active] {
                    let ratio = contrast(channels(p.on_primary), channels(action));
                    assert!(ratio >= 4.5, "{}: {ratio:.3}", label("primary action"));
                }
                // 焦点环（实色路径）在全部宿主与 tonal 面上 ≥3:1。
                assert_min(&label("focus"), p.focus, &reading, 3.);
                // 控件边界：control-edge 合成到控件宿主上 ≥3:1；不透明 border-control 同样。
                for host in control_hosts(&layers) {
                    let edge = composite(host, tint(layers.control_edge));
                    let ratio = contrast(edge, host);
                    assert!(
                        ratio >= 3.,
                        "{}: {ratio:.3} on {host:?}",
                        label("control-edge")
                    );
                    let ratio = contrast(channels(p.control), host);
                    assert!(
                        ratio >= 3.,
                        "{}: {ratio:.3} on {host:?}",
                        label("border-control")
                    );
                }
            }
        }
    }

    /// #409：Mica / Mica Alt 合成后的亮、暗、彩色底色上，按实际绘制顺序叠加后逐层检查：侧栏直接
    /// 落在材质上，页头落在 `sheet`，概览面板落在 `sheet → card-bg`。只检查各层真实出现的墨水。
    #[gpui_kit::test]
    fn sidebar_sheet_and_cards_keep_contrast_over_system_material_samples(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                apply_palette(cx);
                let p = palette(mode);
                let l = Layers::mica(mode);
                let sidebar_muted = gpui_kit::Rgba::from(sidebar_muted(cx));
                let sidebar_muted = [sidebar_muted.r, sidebar_muted.g, sidebar_muted.b]
                    .map(|c| f64::from(c) * 255.);
                let ring = |host: Rgb| contrast(composite(host, (p.focus, 0.5)), host);
                for (sample, color) in material_samples(mode) {
                    let material = channels(color);
                    let sheet = composite(material, tint(l.sheet));
                    let card = composite(sheet, tint(l.card_bg));
                    let label = |what: &str| format!("{mode:?} {sample} {what}");
                    // 侧栏：静止、悬停、按下与选中底。
                    let mut rows = vec![("sidebar", material)];
                    for (name, fill) in [
                        ("sidebar hover", l.hover),
                        ("sidebar press", l.press),
                        ("sidebar selected", l.nav_selection),
                    ] {
                        rows.push((name, composite(material, tint(fill))));
                    }
                    assert_min(&label("name"), p.text, &rows, 4.5);
                    for (name, row) in &rows {
                        let ratio = contrast(sidebar_muted, *row);
                        assert!(ratio >= 4.5, "{}: {ratio:.3}", label(name));
                    }
                    // 侧栏焦点环是整色边框，竖条是主色。
                    assert_min(&label("sidebar focus"), p.focus, &rows, 3.);
                    // 页头与面板文字。
                    let surfaces = [("sheet", sheet), ("card", card)];
                    for (role, ink) in [
                        ("text", p.text),
                        ("secondary", p.secondary_text),
                        ("muted", p.muted),
                        ("output", p.output),
                        ("success", p.success),
                        ("warning", p.warning),
                        ("danger", p.danger),
                        ("info", p.info),
                    ] {
                        assert_min(&label(role), ink, &surfaces, 4.5);
                    }
                    for preset in AccentPreset::ALL {
                        let accent = accent::preset_palette(preset, mode.is_dark());
                        assert_min(&label("accent pill"), accent.primary, &rows, 3.);
                        assert_min(&label("accent text"), accent.text, &surfaces, 4.5);
                    }
                    for (name, host) in surfaces {
                        // 分段胶囊的未选中文字落在 well 上；Kit 焦点环以半透明绘制。
                        let well = composite(host, tint(l.well));
                        assert_min(&label("tab"), p.secondary_text, &[(name, well)], 4.5);
                        assert!(ring(host) >= 3., "{}: ring", label(name));
                        assert!(ring(well) >= 3., "{}: ring on well", label(name));
                        let edge = composite(host, tint(l.control_edge));
                        assert!(contrast(edge, host) >= 3., "{}: edge", label(name));
                    }
                }
            }
        });
    }

    #[test]
    fn tonal_states_deepen_monotonically_over_every_host() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for (chain, layers) in chains(mode) {
                let all = hosts(&layers);
                let check = |what: &str, base: Rgb, states: [Rgb; 3]| {
                    let mut seq = vec![luminance(base)];
                    seq.extend(states.map(luminance));
                    let monotone = seq.windows(2).all(|pair| {
                        if mode.is_dark() {
                            pair[0] < pair[1]
                        } else {
                            pair[0] > pair[1]
                        }
                    });
                    assert!(monotone, "{mode:?} {chain} {what}: {seq:?}");
                    let strengths = states.map(|state| contrast(base, state));
                    assert!(
                        strengths[0] < strengths[1] && strengths[1] < strengths[2],
                        "{mode:?} {chain} {what} strength: {strengths:?}"
                    );
                };
                let tabs = tab_tonal_rgb(mode).map(channels);
                for name in [
                    "window-bg",
                    "sheet",
                    "sheet-solid",
                    "well",
                    "well on sheet-solid",
                ] {
                    check(&format!("tab over {name}"), host(&all, name), tabs);
                }
                check(
                    "sidebar rows",
                    host(&all, "window-bg"),
                    nav_fills(mode, &layers),
                );
            }
        }
    }

    #[gpui_kit::test]
    fn painted_button_focus_ring_contrasts_on_workbench_surfaces(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::button::{Button, ButtonVariants};
        use gpui_kit::test::TestWindowExt;
        use gpui_kit::{AppContext, Context, IntoElement, ParentElement, Render, Styled, div};

        struct FocusButton;
        impl Render for FocusButton {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .p(px(16.))
                    .child(Button::new("focus-probe").ghost().label("Focus"))
            }
        }

        cx.update(gpui_kit::init);
        let (handle, _) = crate::test_window::open(cx, |_, cx| cx.new(|_| FocusButton));
        cx.update_window(handle, |_, window, cx| {
            // Kit 按最后一次输入方式决定是否画环，直接移动焦点不算键盘输入。
            window.press("tab", cx);
            for (preference, mode) in [
                (Preference::Light, ThemeMode::Light),
                (Preference::Dark, ThemeMode::Dark),
            ] {
                apply(preference, window, cx);
                window.render_frame(cx);
                let button = window.find("focus-probe");
                assert_eq!(button.focused(), Some(true));
                let left = f32::from(button.bounds().left()) * window.scale_factor();
                let ring = window
                    .painted_quads()
                    .into_iter()
                    .find(|quad| {
                        quad.border_widths.left.as_f32() > 0. && quad.bounds.left().as_f32() < left
                    })
                    .unwrap_or_else(|| panic!("missing outer focus ring"));
                let mut surfaces: Vec<Rgb> = tab_tonal_rgb(mode).map(channels).to_vec();
                for (_, layers) in chains(mode) {
                    surfaces.extend(hosts(&layers).into_iter().map(|(_, host)| host));
                    surfaces.extend(nav_fills(mode, &layers));
                }
                for color in [ring.border_color, Theme::global(cx).ring] {
                    let ink = gpui_kit::Rgba::from(color);
                    let fg = [ink.r, ink.g, ink.b].map(|c| f64::from(c) * 255.);
                    let alpha = f64::from(ink.a);
                    for surface in &surfaces {
                        let bg = surface.map(f64::round);
                        let pixel =
                            [0, 1, 2].map(|i| (fg[i] * alpha + bg[i] * (1. - alpha)).round());
                        let ratio = contrast(pixel, bg);
                        assert!(
                            ratio >= 3.,
                            "{mode:?}: focus {pixel:?} on {bg:?} = {ratio:.3}:1"
                        );
                    }
                }
            }
        })
        .unwrap_or_else(|e| panic!("focus test window: {e}"));
    }

    #[test]
    fn chart_series_keep_identity_hue_and_graphic_contrast_on_reading_surface() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let reading = channels(palette(mode).surface);
            for id in PLATFORM_ORDER {
                let identity = platform_color(id, mode);
                let series = chart_series(id, mode);
                assert_eq!(series.h, identity.h, "{id} keeps its identity hue");
                assert!(series.s < identity.s, "{id} is desaturated");
                let rgba = gpui_kit::Rgba::from(series);
                let ink = [rgba.r, rgba.g, rgba.b].map(|c| f64::from(c) * 255.);
                // 非文字图形对比度 ≥ 3:1（WCAG 1.4.11）；精确值仍由表格通道提供。
                assert!(contrast(ink, reading) >= 3., "{id} bar on reading surface");
            }
        }
        assert_eq!(
            tabular_figures().tag_value_list(),
            &[("tnum".to_string(), 1)]
        );
    }

    #[test]
    fn status_tones_keep_text_contrast_wherever_a_tag_is_placed() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let p = palette(mode);
            let reading = channels(p.surface);
            for tone in [
                Tone::Neutral,
                Tone::Success,
                Tone::Warning,
                Tone::Danger,
                Tone::Info,
            ] {
                let [ink, fill, edge] = tone_rgb(tone, mode).map(channels);
                let label = format!("{tone:?} in {mode:?}");
                // fill 不透明，标签放在阅读面或纸面上时文字都只落在 fill 上。
                assert!(contrast(ink, fill) >= 4.5, "{label}: ink on fill");
                // 描边是装饰：只要求比 fill 更清楚地勾出形状，不要求控件边界 3:1。
                assert!(
                    contrast(edge, reading) > contrast(fill, reading),
                    "{label}: edge outlines the fill"
                );
                let colors = tone_colors(tone, mode);
                assert_eq!(colors.fill.a, 1., "{label}: fill stays opaque");
                assert_eq!(colors.edge.a, 1., "{label}: edge stays opaque");
            }
        }
    }

    #[test]
    fn platform_card_reading_buttons_and_focus_keep_contrast_on_the_sheet() {
        use ccr_app::runtime::Platform;
        let to_rgb = |color: Hsla| {
            let rgba = gpui_kit::Rgba::from(color);
            [rgba.r, rgba.g, rgba.b].map(|c| f64::from(c) * 255.)
        };
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let p = palette(mode);
            for platform in [
                Platform::Claude,
                Platform::Codex,
                Platform::Grok,
                Platform::Gemini,
                Platform::OpenCode,
            ] {
                let card = platform_card::PlatformCard::new(platform, mode);
                for (_, layers) in chains(mode) {
                    let sheet = host(&hosts(&layers), "sheet");
                    for stop in card.stops() {
                        // 卡面两端色不透明：无论放在哪条链的内容区上，看到的都是同一颜色。
                        assert_eq!(stop.1, 1., "{platform:?}: card face is opaque");
                        let face = composite(sheet, stop);
                        for ink in [to_rgb(card.title), to_rgb(card.secondary), channels(p.text)] {
                            assert!(contrast(ink, face) >= 4.5, "{platform:?}: reading");
                        }
                        assert!(
                            contrast(to_rgb(card.action_edge), face) >= 3.,
                            "{platform:?}: outline"
                        );
                        assert!(
                            contrast(channels(p.focus), face) >= 3.,
                            "{platform:?}: preview focus"
                        );
                    }
                }
                for fill in [card.action, card.hover, card.pressed].map(to_rgb) {
                    assert!(
                        contrast(to_rgb(card.title), fill) >= 4.5,
                        "{platform:?}: action label"
                    );
                    assert!(
                        contrast(to_rgb(card.action_edge), fill) >= 3.,
                        "{platform:?}: action edge"
                    );
                    assert!(
                        contrast(channels(p.focus), fill) >= 3.,
                        "{platform:?}: action focus"
                    );
                }
            }
        }
    }

    #[test]
    fn platform_identities_keep_graphic_contrast_and_omp_stays_muted() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let p = palette(mode);
            let reading = channels(p.surface);
            let muted = Hsla::from(rgb(p.muted));
            for id in [
                "claude",
                "codex",
                "grok",
                "antigravity",
                "gemini",
                "opencode",
                "kimi",
                "kimi_code",
                "pi",
            ] {
                let identity = platform_color(id, mode);
                assert_ne!(identity, muted, "{id} has its own identity");
                let rgba = gpui_kit::Rgba::from(identity);
                let ink = [rgba.r, rgba.g, rgba.b].map(|c| f64::from(c) * 255.);
                assert!(contrast(ink, reading) >= 3., "{id} on reading surface");
            }
            assert_eq!(platform_color("omp", mode), muted);
        }
    }

    #[test]
    fn heat_levels_climb_from_a_quiet_zero_cell_to_a_legible_peak() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let reading = channels(palette(mode).surface);
            let ratios: Vec<f64> = (0..=4)
                .map(|level| contrast(channels(heat_rgb(level, mode)), reading))
                .collect();
            assert!(ratios[0] < ratios[1], "zero cell is quieter: {ratios:?}");
            assert!(
                ratios[1..].windows(2).all(|pair| pair[0] < pair[1]),
                "levels 1 to 4 strictly increase: {ratios:?}"
            );
            assert!(ratios[4] >= 3., "peak is legible: {ratios:?}");
            assert_eq!(heat_rgb(9, mode), heat_rgb(4, mode), "levels clamp at 4");
            for level in 0..=4 {
                assert_eq!(heat_level(level, mode).a, 1., "cells stay opaque");
            }
        }
    }

    #[gpui_kit::test]
    fn installed_chain_drives_kit_slots_capsule_well_and_sidebar_tints(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            assert_eq!(
                installed_plan(cx),
                MaterialPlan::Opaque,
                "default is opaque"
            );
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                for plan in [
                    MaterialPlan::Mica,
                    MaterialPlan::MicaAlt,
                    MaterialPlan::Acrylic,
                    MaterialPlan::Vibrancy,
                    MaterialPlan::Opaque,
                ] {
                    crate::material::install(
                        crate::material::MaterialDecision {
                            tier: crate::material::OsTier::Windows11,
                            plan,
                            reason: if plan.uses_translucent_tokens() {
                                crate::material::MaterialReason::AppOn
                            } else {
                                crate::material::MaterialReason::AppOff
                            },
                            requested: if plan.uses_translucent_tokens() {
                                crate::material::BackdropPreference::Mica
                            } else {
                                crate::material::BackdropPreference::Solid
                            },
                            uses_transparent_root: plan.uses_transparent_root(),
                            uses_translucent_tokens: plan.uses_translucent_tokens(),
                            restore_default_corners: false,
                            clear_dwm_backdrop: false,
                        },
                        crate::material::MaterialRequest::default(),
                        cx,
                    );
                    let expected = Layers::for_plan(mode, plan);
                    let kit = Theme::global(cx).colors;
                    let label = format!("{mode:?} {plan:?}");
                    // 阅读面、弹层在两条链上都不透明；中性层与细线随链切换。
                    assert_eq!(kit.background, expected.sheet_solid.color(), "{label}");
                    assert_eq!(kit.background.a, 1., "{label}");
                    assert_eq!(kit.popover.a, 1., "{label}");
                    assert_eq!(kit.muted, expected.well.color(), "{label}");
                    assert_eq!(kit.border, expected.sheet_edge.color(), "{label}");
                    // 亮度不受控的材质上侧栏退回面层，其余直接露出材质或 window-bg。
                    let sidebar = match plan {
                        MaterialPlan::Acrylic | MaterialPlan::Vibrancy => expected.sheet.color(),
                        _ => gpui_kit::transparent_black(),
                    };
                    assert_eq!(kit.sidebar, sidebar, "{label}: sidebar ground");
                    assert_eq!(kit.input, expected.control_edge.color(), "{label}");
                    assert_eq!(kit.secondary_hover, expected.hover.color(), "{label}");
                    assert!(!Theme::global(cx).shadow, "{label}: no component shadows");
                    let tabs = tab_colors(cx);
                    assert_eq!(tabs.background, expected.well.color(), "{label}");
                    assert_eq!(transcript_prompt_fill(cx), tabs.hover, "{label}: prompt");
                    for fill in [tabs.hover, tabs.pressed, tabs.selected] {
                        assert_eq!(fill.a, 1., "{label}: tonal pills are solid");
                    }
                    assert_eq!(hairline(cx), expected.sheet_edge.color(), "{label}");
                    let nav = nav_colors(cx);
                    let alphas = [nav.hover.a, nav.selected.a, nav.pressed.a];
                    if plan.uses_translucent_tokens() {
                        assert!(
                            alphas[0] < alphas[1] && alphas[1] < alphas[2] && alphas[2] < 1.,
                            "{label}: neutral sidebar fills stay translucent over Mica: {alphas:?}"
                        );
                        assert!(tabs.background.a < 1., "{label}: well is a tint");
                        assert!(
                            kit.overlay.a < 1.,
                            "{label}: modal overlay stays translucent"
                        );
                    } else {
                        assert_eq!(alphas, [1.; 3], "{label}: opaque() chain");
                        assert_eq!(tabs.background.a, 1., "{label}: opaque() chain");
                        for (role, value) in [
                            ("muted", kit.muted),
                            ("border", kit.border),
                            ("input", kit.input),
                            ("secondary", kit.secondary),
                            ("secondary_hover", kit.secondary_hover),
                            ("secondary_active", kit.secondary_active),
                            ("overlay", kit.overlay),
                        ] {
                            assert_eq!(value.a, 1., "{label}: Kit {role}");
                        }
                    }
                }
            }
            for (scheme, expected_alpha) in [
                (ColorScheme::Light, 0.28_f32),
                (ColorScheme::Dark, 0.48_f32),
                (ColorScheme::Oled, 0.65_f32),
            ] {
                let mut state = current_theme_state(cx);
                state.scheme = scheme;
                cx.set_global(state);
                assert!(
                    (modal_backdrop(cx).a - expected_alpha).abs() < 1e-3,
                    "{scheme:?}: modal_backdrop alpha"
                );
                assert_eq!(modal_shadow(cx).len(), 2, "{scheme:?}: modal_shadow layers");
            }
        });
    }

    fn hue_degrees(color: u32) -> f64 {
        let hsla = Hsla::from(rgb(color));
        (f64::from(hsla.h) * 360.).rem_euclid(360.)
    }

    fn hue_distance(a: f64, b: f64) -> f64 {
        let delta = (a - b).abs().rem_euclid(360.);
        delta.min(360. - delta)
    }

    #[test]
    fn primary_stays_blue_neutrals_stay_grey_and_info_separates_from_primary() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let p = palette(mode);
            for (role, color) in [
                ("primary", p.primary),
                ("primary_hover", p.primary_hover),
                ("primary_active", p.primary_active),
            ] {
                let hue = hue_degrees(color);
                assert!(
                    (200.0..=235.0).contains(&hue),
                    "{mode:?} {role} #{color:06x} hue {hue:.1}° escaped blue range 200°..=235°"
                );
            }
            // 中性色是 Fluent 中性灰：窗口、阅读面、弹层与墨水都不带色相。
            let layers = p.layers;
            for (role, color) in [
                ("text", p.text),
                ("secondary_text", p.secondary_text),
                ("muted", p.muted),
                ("subtle", p.subtle),
                ("control", p.control),
                ("neutral", p.neutral),
                ("window-bg", layers.window_bg.rgb),
                ("sheet-solid", layers.sheet_solid.rgb),
                ("flyout", layers.flyout.rgb),
                ("tip", layers.tip.rgb),
            ] {
                let [r, g, b] = channels(color);
                assert!(
                    r == g && g == b,
                    "{mode:?} {role} #{color:06x} is not neutral grey"
                );
            }
            let primary_hue = hue_degrees(p.primary);
            let info_hue = hue_degrees(p.info);
            let info_sep = hue_distance(info_hue, primary_hue);
            assert!(
                info_sep >= 18.0,
                "{mode:?} info #{:06x} ({info_hue:.1}°) too close to primary #{:06x} ({primary_hue:.1}°): {info_sep:.1}° < 18°",
                p.info,
                p.primary
            );
            let success_hue = hue_degrees(p.success);
            let success_sep = hue_distance(info_hue, success_hue);
            assert!(
                success_sep >= 35.0,
                "{mode:?} info #{:06x} ({info_hue:.1}°) drifted toward success #{:06x} ({success_hue:.1}°): {success_sep:.1}° < 35°",
                p.info,
                p.success
            );
        }
    }

    #[test]
    fn six_color_chains_and_six_accent_presets_satisfy_wcag_aa_and_opacity_gates() {
        let six_chains: [(&str, ColorScheme, Layers, bool); 6] = [
            (
                "light-translucent",
                ColorScheme::Light,
                Layers::for_scheme(ColorScheme::Light, MaterialPlan::Mica),
                false,
            ),
            (
                "light-opaque",
                ColorScheme::Light,
                Layers::for_scheme(ColorScheme::Light, MaterialPlan::Opaque),
                true,
            ),
            (
                "dark-translucent",
                ColorScheme::Dark,
                Layers::for_scheme(ColorScheme::Dark, MaterialPlan::Mica),
                false,
            ),
            (
                "dark-opaque",
                ColorScheme::Dark,
                Layers::for_scheme(ColorScheme::Dark, MaterialPlan::Opaque),
                true,
            ),
            (
                "oled-pure-black",
                ColorScheme::Oled,
                Layers::for_scheme(ColorScheme::Oled, MaterialPlan::Opaque),
                true,
            ),
            (
                "dark-solid-instant-mica",
                ColorScheme::Dark,
                Layers::for_scheme(ColorScheme::Dark, MaterialPlan::SolidInstantMica),
                true,
            ),
        ];

        for (chain_name, scheme, layers, must_be_opaque) in six_chains {
            if must_be_opaque {
                for (role, value) in layers.roles() {
                    assert_eq!(value.alpha, 1., "{chain_name} {role} must be opaque");
                }
            }
            if scheme.is_oled() {
                assert_eq!(layers.window_bg.rgb, 0x000000);
            }
            // 图表绘图区在全部六组链上始终不透明。
            assert_eq!(layers.sheet_solid.alpha, 1., "{chain_name} chart plot area");

            let surfaces = hosts(&layers);
            for preset in AccentPreset::ALL {
                let accent = accent::preset_palette(preset, scheme.is_dark());
                let p = palette_for(scheme, accent);
                let label = |role: &str| format!("{chain_name} {preset:?} {role}");
                let mut reading = surfaces.clone();
                let [hover, pressed, selected] = tab_tonal_rgb_for(scheme, accent).map(channels);
                let prompt = ("tab hover / transcript prompt", hover);
                reading.extend([prompt, ("tab pressed", pressed), ("tab selected", selected)]);
                // 正文、次要正文、muted >= 4.5:1。
                for (role, ink) in [
                    ("text", p.text),
                    ("secondary", p.secondary_text),
                    ("muted", p.muted),
                ] {
                    assert_min(&label(role), ink, &reading, 4.5);
                }
                // 归档截断警告直接显示在提问底色上，不带状态标签的填充。
                let [warning, ..] = tone_rgb(Tone::Warning, scheme.theme_mode());
                assert_min(&label("clipped warning"), warning, &[prompt], 4.5);
                // 主色墨水、强调文字、悬停/按下态 >= 4.5:1。
                assert_min(&label("accent primary"), p.primary, &reading, 4.5);
                assert_min(&label("accent text"), accent.text, &reading, 4.5);
                for ink in [p.primary_hover, p.primary_active] {
                    assert_min(&label("accent state"), ink, &surfaces, 4.5);
                }
                // on-accent >= 4.5:1。
                for bg in [p.primary, p.primary_hover, p.primary_active] {
                    let ratio = contrast(channels(p.on_primary), channels(bg));
                    assert!(ratio >= 4.5, "{}: {ratio:.3}", label("on-accent"));
                }
                // 3px 左侧指示条与焦点环 >= 3.0:1。
                assert_min(&label("focus"), p.focus, &reading, 3.0);
                assert_min(
                    &label("3px nav indicator"),
                    p.primary,
                    &[
                        ("window-bg", host(&surfaces, "window-bg")),
                        ("sheet", host(&surfaces, "sheet")),
                        ("nav-selection", host(&surfaces, "nav-selection")),
                        (
                            "nav-selection on window-bg",
                            host(&surfaces, "nav-selection on window-bg"),
                        ),
                    ],
                    3.0,
                );
                // 控件边界 >= 3.0:1。
                for h in control_hosts(&layers) {
                    let edge = composite(h, tint(layers.control_edge));
                    assert!(
                        contrast(edge, h) >= 3.0,
                        "{}: control-edge < 3:1",
                        label("control-edge")
                    );
                }
            }
        }
    }
}
