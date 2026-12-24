//! Page geometry of the Overview: tier, column widths and height bounds.
//!
//! 档位、列宽和高度上下限只在这里决定，只读窗口宽度，可以脱离窗口测试。标题、图例和说明行的
//! 实际高度随界面字号、语言和换行变化，所以剩余高度不在这里预估，由布局引擎在同一帧里按这些
//! 上下限分配：平台行均分列表高度，列表更高时绘图区补齐，宽屏的绘图区吸收页面余高。
use super::model::HEAT_WEEKS;
use crate::theme;
use gpui_kit::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    Length, Pixels, Size, Style, Window, px, relative,
};

/// 内容宽上限；更宽时居中。
pub(super) const CONTENT_MAX_WIDTH: f32 = 2000.;
/// 内容宽达到此值时进入宽屏档。
const WIDE_CONTENT_WIDTH: f32 = 1600.;
pub(super) const KPI_COLUMN_WIDTH: f32 = 248.;
const DOUBLE_PLATFORMS_WIDTH: f32 = 396.;
const WIDE_PLATFORMS_WIDTH: f32 = 480.;
const WIDE_ACTIVITY_WIDTH: f32 = 910.;

/// 绘图区高度含上方半行、日期行与刻度。
const PLOT: HeightRange = HeightRange::fixed(232.);
const WIDE_PLOT: HeightRange = HeightRange {
    min: 320.,
    max: 560.,
};
/// 平台行高含 1px 分隔线。
const STACKED_ROW: HeightRange = HeightRange::fixed(46.);
const SHARED_ROW: HeightRange = HeightRange {
    min: 40.,
    max: 140.,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tier {
    /// 所有面板依次向下，指标 2×2。
    Single,
    /// 指标一行四格，图表与平台对比并排，活动整行，分布与排行平分。
    Double,
    /// 指标竖排、图表、平台对比一行；活动、分布、排行一行。
    Wide,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct HeightRange {
    pub(super) min: f32,
    pub(super) max: f32,
}

impl HeightRange {
    const fn fixed(height: f32) -> Self {
        Self {
            min: height,
            max: height,
        }
    }
}

/// Page layout numbers derived from the viewport width. Pure, so tests can assert
/// the formula itself instead of a rendered side effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Geometry {
    pub(super) tier: Tier,
    pub(super) padding: f32,
    pub(super) content_w: f32,
    pub(super) platforms_w: f32,
    pub(super) activity_w: f32,
    pub(super) plot: HeightRange,
    pub(super) platform_row: HeightRange,
}

impl Geometry {
    pub(super) fn new(viewport: Size<Pixels>) -> Self {
        let padding = theme::content_padding(viewport.width);
        // 侧栏宽度与内容区起始侧细线都取外壳实际使用的主题函数。
        let available = f32::from(viewport.width)
            - theme::sidebar_width(viewport.width)
            - theme::SHEET_EDGE
            - 2. * padding;
        let content_w = available.min(CONTENT_MAX_WIDTH);
        let tier = if viewport.width < px(theme::NARROW_WIDTH) {
            Tier::Single
        } else if content_w < WIDE_CONTENT_WIDTH {
            Tier::Double
        } else {
            Tier::Wide
        };
        let (platforms_w, activity_w, plot, platform_row) = match tier {
            Tier::Single => (content_w, content_w, PLOT, STACKED_ROW),
            Tier::Double => (DOUBLE_PLATFORMS_WIDTH, content_w, PLOT, SHARED_ROW),
            Tier::Wide => (
                WIDE_PLATFORMS_WIDTH,
                WIDE_ACTIVITY_WIDTH,
                WIDE_PLOT,
                SHARED_ROW,
            ),
        };
        Self {
            tier,
            padding,
            content_w,
            platforms_w,
            activity_w,
            plot,
            platform_row,
        }
    }

    /// 活动面板内宽：减去两侧 1px 边框与 16px 内边距。
    fn activity_inner(self) -> f32 {
        self.activity_w - 2. * (1. + theme::SECTION_GAP)
    }

    /// Heat-map cell size: as wide as the panel allows within the cell bounds.
    pub(super) fn heat_cell(self) -> f32 {
        let gaps = (HEAT_WEEKS - 1) as f32 * theme::HEATMAP_GAP;
        ((self.activity_inner() - theme::HEATMAP_LABEL_WIDTH - gaps) / HEAT_WEEKS as f32)
            .floor()
            .clamp(theme::HEATMAP_CELL_MIN, theme::HEATMAP_CELL_MAX)
    }

    pub(super) fn heat_width(self) -> f32 {
        theme::HEATMAP_LABEL_WIDTH
            + HEAT_WEEKS as f32 * self.heat_cell()
            + (HEAT_WEEKS - 1) as f32 * theme::HEATMAP_GAP
    }

    /// 取最小格仍放不下：网格在面板内横向滚动。
    pub(super) fn heat_scrolls(self) -> bool {
        self.heat_width() > self.activity_inner()
    }
}

/// 不绘制内容的高度占位：告诉布局引擎某个区域最少和最多需要多高。
///
/// 弹性项的自动最小尺寸按 min-content 量取，自然尺寸按 max-content 量取。占位对前者报 `min`、
/// 对后者报 `max`，于是包含它的面板行在页面放得下时取较高的自然高度，放不下时逐像素收缩到
/// `min`，中途不需要知道标题、图例等其他内容的高度，也不需要再画一帧。
pub(super) struct HeightSpan(pub(super) HeightRange);

impl Element for HeightSpan {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let HeightRange { min, max } = self.0;
        let style = Style {
            flex_grow: 1.,
            size: Size {
                width: relative(1.).into(),
                height: Length::Auto,
            },
            ..Style::default()
        };
        let layout = window.request_measured_layout(style, move |known, available, _, _| Size {
            width: known.width.unwrap_or_default(),
            height: known.height.unwrap_or(match available.height {
                AvailableSpace::MinContent => px(min),
                AvailableSpace::MaxContent => px(max),
                AvailableSpace::Definite(height) => height.clamp(px(min), px(max)),
            }),
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}
