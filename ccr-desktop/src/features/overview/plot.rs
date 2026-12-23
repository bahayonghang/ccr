//! Daily request plot: scale labels, stacked bars and date labels, all laid out
//! from the size the plot is actually given.
//!
//! 调用方只决定宽高（[`plot`] 填满父元素）；[`PlotLayout`] 是柱子、刻度、日期与悬停命中共用的
//! 唯一几何来源，改变尺寸不会让它们彼此错位。
use super::{daily::PlotModel, hover_tooltip::HoverTooltipController};
use crate::theme;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    AnyElement, App, AvailableSpace, BorderStyle, Bounds, Corners, Edges, InteractiveElement,
    IntoElement, ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled,
    TextRun, Window, canvas, div, fill, point, px, quad, size, transparent_black,
};
use std::{ops::Range, rc::Rc, sync::Arc};

const MAX_BAR_WIDTH: f32 = 48.;
const MAX_BAR_GAP: f32 = 3.;
/// 段间露出的阅读面，以及每段至少可见的墨色。
const SEGMENT_GAP: f32 = 1.;
const MIN_SEGMENT: f32 = 2.;
/// 有记录的一天至少画出 1px，避免看起来像 0。
const MIN_BAR: f32 = 1.;
const MAX_DATE_LABELS: usize = 7;
const LABEL_GAP: f32 = 8.;

/// Splits a bar of `height` among `values`, bottom to top. Segments that would
/// fall below the visible minimum are raised at the expense of the larger ones,
/// so segments and gaps always add up to `height`. When the bar cannot hold every
/// segment, the smallest ones stay undrawn and are returned as zero.
fn segment_heights(values: &[i64], height: f32) -> Vec<f32> {
    let mut drawn: Vec<usize> = (0..values.len()).filter(|i| values[*i] > 0).collect();
    let needed =
        |count: usize| count as f32 * MIN_SEGMENT + count.saturating_sub(1) as f32 * SEGMENT_GAP;
    while drawn.len() > 1 && needed(drawn.len()) > height {
        let smallest = (0..drawn.len()).min_by_key(|i| values[drawn[*i]]);
        drawn.remove(smallest.unwrap_or(0));
    }
    let mut heights = vec![0.; values.len()];
    let mut ink = height - drawn.len().saturating_sub(1) as f32 * SEGMENT_GAP;
    // 从小到大分配：抬到下限的段占用的高度，从其余更大的段里按比例扣除。
    let mut remaining: f64 = drawn.iter().map(|i| values[*i] as f64).sum();
    let only = drawn.len() == 1;
    drawn.sort_by_key(|i| values[*i]);
    for index in drawn {
        let value = values[index] as f64;
        let share = (value / remaining * f64::from(ink)) as f32;
        let segment = if only { ink } else { share.max(MIN_SEGMENT) };
        heights[index] = segment;
        ink -= segment;
        remaining -= value;
    }
    heights
}

/// 至多 `limit` 个日期标签，取等宽分桶的中点。
fn date_indexes(count: usize, labels: usize) -> impl Iterator<Item = usize> {
    (0..labels).map(move |i| (2 * i + 1) * count / (2 * labels))
}

struct Segment {
    series: usize,
    bounds: Bounds<Pixels>,
}

struct Column {
    x: Pixels,
    segments: Range<usize>,
}

/// Every position of one painted plot.
pub(super) struct PlotLayout {
    model: Arc<PlotModel>,
    bounds: Bounds<Pixels>,
    /// 柱子可用的区域：左缘是刻度栏，上缘是最高刻度，下缘是零线。
    area: Bounds<Pixels>,
    slot: f32,
    bar_width: f32,
    columns: Vec<Column>,
    /// 按日期、再自下而上排列。
    segments: Vec<Segment>,
    line_height: f32,
    scale_width: f32,
    date_width: f32,
    dates: Vec<usize>,
}

impl PlotLayout {
    pub(super) fn new(
        model: Arc<PlotModel>,
        bounds: Bounds<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Self {
        let font_size = theme::text_size(theme::META_SIZE).to_pixels(window.rem_size());
        let mut font = theme::body_font(cx);
        font.features = theme::tabular_figures();
        let width = |text: &SharedString| {
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color: transparent_black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(text.clone(), font_size, &[run], None);
            f32::from(line.width).ceil()
        };
        let widest = |labels: &mut dyn Iterator<Item = &SharedString>| {
            labels.map(width).fold(0_f32, f32::max)
        };
        let line_height = (f32::from(font_size) * 1.5).ceil();
        let scale_width = widest(&mut model.scale.ticks.iter().map(|(_, label)| label));
        let count = model.days.len();
        let label_limit = if count <= MAX_DATE_LABELS { count } else { 6 };
        let date_width =
            widest(&mut date_indexes(count, label_limit).map(|day| &model.days[day].label));

        // 刻度标签以刻度线为中心，上方留半行；零线下方依次是半行、间隔和日期。
        let left = scale_width + LABEL_GAP;
        let top = line_height / 2.;
        let foot = line_height * 1.5;
        let area = Bounds::new(
            point(bounds.left() + px(left), bounds.top() + px(top)),
            size(
                (bounds.size.width - px(left)).max(px(0.)),
                (bounds.size.height - px(top + foot)).max(px(0.)),
            ),
        );
        let slot = f32::from(area.size.width) / count.max(1) as f32;
        let bar_width = (slot - (slot * 0.3).min(MAX_BAR_GAP)).min(MAX_BAR_WIDTH);
        let mut layout = Self {
            bounds,
            area,
            slot,
            bar_width,
            columns: Vec::with_capacity(count),
            segments: Vec::new(),
            line_height,
            scale_width,
            date_width,
            dates: Vec::new(),
            model,
        };
        layout.dates = layout.fitting_dates(label_limit);
        layout.stack();
        layout
    }

    fn center(&self, day: usize) -> f32 {
        self.slot * (day as f32 + 0.5)
    }

    /// 能互不重叠地放进绘图区的最多日期。
    fn fitting_dates(&self, limit: usize) -> Vec<usize> {
        let (count, width) = (self.model.days.len(), self.date_width);
        let fits = |days: &[usize]| {
            let inside = |day: usize| {
                self.center(day) >= width / 2.
                    && self.center(day) + width / 2. <= f32::from(self.area.size.width)
            };
            days.iter().all(|day| inside(*day))
                && days
                    .windows(2)
                    .all(|pair| self.center(pair[1]) - self.center(pair[0]) >= width + LABEL_GAP)
        };
        (1..=limit)
            .rev()
            .map(|labels| date_indexes(count, labels).collect::<Vec<_>>())
            .find(|days| fits(days))
            .unwrap_or_default()
    }

    /// 先按刻度定出整柱高度，再在其中分配各段与间隔。
    fn stack(&mut self) {
        let model = Arc::clone(&self.model);
        let height = f32::from(self.area.size.height);
        for (index, day) in model.days.iter().enumerate() {
            let x = self.area.left() + px(self.center(index) - self.bar_width / 2.);
            let first = self.segments.len();
            if day.total > 0 && height > 0. {
                let share = day.total as f64 / model.scale.top as f64;
                let bar = ((share * f64::from(height)) as f32).max(MIN_BAR);
                let values: Vec<i64> = model.series.iter().map(|s| s.daily[index]).collect();
                let mut bottom = self.area.bottom();
                for (series, segment) in segment_heights(&values, bar).into_iter().enumerate() {
                    if segment <= 0. {
                        continue;
                    }
                    let top = bottom - px(segment);
                    self.segments.push(Segment {
                        series,
                        bounds: Bounds::new(point(x, top), size(px(self.bar_width), px(segment))),
                    });
                    bottom = top - px(SEGMENT_GAP);
                }
            }
            self.columns.push(Column {
                x,
                segments: first..self.segments.len(),
            });
        }
    }

    fn tick_y(&self, value: i64) -> Pixels {
        let share = value as f64 / self.model.scale.top as f64;
        self.area.bottom() - px((share * f64::from(f32::from(self.area.size.height))) as f32)
    }

    /// The segment under the pointer, or the whole day anywhere else in its slot.
    pub(super) fn hit(&self, position: Point<Pixels>) -> Option<(u64, SharedString)> {
        if self.columns.is_empty() || !self.area.contains(&position) {
            return None;
        }
        let day = (f32::from(position.x - self.area.left()) / self.slot) as usize;
        let day = day.min(self.columns.len() - 1);
        let segment = self.segments[self.columns[day].segments.clone()]
            .iter()
            .find(|segment| segment.bounds.contains(&position));
        let key = (day as u64) << 8;
        let model = &self.model.days[day];
        Some(match segment {
            Some(segment) => (
                key | (segment.series as u64 + 1),
                model.segments[segment.series].clone(),
            ),
            None => (key, model.detail.clone()),
        })
    }

    /// 刻度数字与日期；间距不够一行高时只保留放得下的刻度数字，刻度线照画。
    #[inline(never)]
    fn labels(&self, cx: &App) -> AnyElement {
        let line = px(self.line_height);
        let origin = self.bounds.origin;
        let mut root = div()
            .relative()
            .w(self.bounds.size.width)
            .h(self.bounds.size.height)
            .text_size(theme::text_size(theme::META_SIZE))
            .line_height(line)
            .font_features(theme::tabular_figures())
            .text_color(cx.theme().muted_foreground);
        let mut below: Option<Pixels> = None;
        for (value, label) in &self.model.scale.ticks {
            let y = self.tick_y(*value);
            if below.is_some_and(|below| below - y < line) {
                continue;
            }
            below = Some(y);
            root = root.child(
                div()
                    .id(SharedString::from(format!("overview-chart-scale-{value}")))
                    .test_support()
                    .aria_label(label.clone())
                    .absolute()
                    .left(px(0.))
                    .top(y - line / 2. - origin.y)
                    .w(px(self.scale_width))
                    .h(line)
                    .text_right()
                    .whitespace_nowrap()
                    .child(label.clone()),
            );
        }
        let mut axis = div()
            .id("overview-chart-axis")
            .test_support()
            .absolute()
            .left(self.area.left() - origin.x)
            .bottom(px(0.))
            .w(self.area.size.width)
            .h(line);
        for day in &self.dates {
            let label = &self.model.days[*day].label;
            axis = axis.child(
                div()
                    .id(SharedString::from(format!("overview-chart-date-{label}")))
                    .test_support()
                    .aria_label(label.clone())
                    .absolute()
                    .left(px(self.center(*day) - self.date_width / 2.))
                    .top(px(0.))
                    .w(px(self.date_width))
                    .h(line)
                    .text_center()
                    .whitespace_nowrap()
                    .child(label.clone()),
            );
        }
        root.child(axis).into_any_element()
    }

    #[inline(never)]
    fn paint(&self, window: &mut Window, cx: &App) {
        let clip = window.content_mask().bounds;
        if !self.bounds.intersects(&clip) {
            return;
        }
        let (mode, border) = (cx.theme().mode, cx.theme().border);
        for (value, _) in &self.model.scale.ticks {
            let line = Bounds::new(
                point(self.area.left(), self.tick_y(*value)),
                size(self.area.size.width, px(1.)),
            );
            if line.intersects(&clip) {
                window.paint_quad(fill(line, border));
            }
        }
        if self.bar_width <= 0. {
            return;
        }
        for column in &self.columns {
            if column.segments.is_empty() {
                // 没有记录的日子在零线上方画一段虚线。
                let dash = Bounds::new(
                    point(column.x, self.area.bottom() - px(1.)),
                    size(px(self.bar_width), px(1.)),
                );
                if dash.intersects(&clip) {
                    window.paint_quad(quad(
                        dash,
                        Corners::default(),
                        transparent_black(),
                        Edges {
                            bottom: px(1.),
                            ..Edges::default()
                        },
                        border,
                        BorderStyle::Dashed,
                    ));
                }
                continue;
            }
            let last = column.segments.end - 1;
            for index in column.segments.clone() {
                let segment = &self.segments[index];
                if !segment.bounds.intersects(&clip) {
                    continue;
                }
                let source = &self.model.series[segment.series].source;
                // 仅最上段做小圆角。
                let radius = px(if index == last {
                    theme::CHART_BAR_RADIUS
                } else {
                    0.
                });
                window.paint_quad(quad(
                    segment.bounds,
                    Corners {
                        top_left: radius,
                        top_right: radius,
                        ..Corners::default()
                    },
                    theme::chart_series(source, mode),
                    Edges::default(),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
        }
    }
}

/// The plot fills its parent; the caller only decides the parent's size.
pub(super) fn plot(model: &Arc<PlotModel>, tooltip: &HoverTooltipController) -> impl IntoElement {
    let model = Arc::clone(model);
    let prepaint_tooltip = tooltip.clone();
    let paint_tooltip = tooltip.clone();
    canvas(
        move |bounds, window, cx| {
            let layout = Rc::new(PlotLayout::new(model, bounds, window, cx));
            let mut labels = layout.labels(cx);
            labels.prepaint_as_root(
                bounds.origin,
                bounds.size.map(AvailableSpace::Definite),
                window,
                cx,
            );
            (layout, labels, prepaint_tooltip.prepaint(bounds, window))
        },
        move |bounds, (layout, mut labels, (hitbox, visible)), window, cx| {
            let hit = Rc::clone(&layout);
            paint_tooltip.register_listeners(
                bounds,
                visible,
                hitbox,
                Rc::new(move |_, position| hit.hit(position)),
                window,
            );
            layout.paint(window, cx);
            labels.paint(window, cx);
        },
    )
    .size_full()
}
