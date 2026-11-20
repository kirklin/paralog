use gpui::{Bounds, Hsla, PathBuilder, Pixels, Point, Window, fill, point, px, size};
use vcs::graph::{Element, ElementKind, Row};

/// Horizontal distance between lanes.
pub const LANE_WIDTH: Pixels = px(12.);
/// Space before the first lane.
pub const GRAPH_PADDING: Pixels = px(6.);
const LINE_WIDTH: f32 = 1.5;
const NODE_RADIUS: Pixels = px(3.75);

/// Width of a graph `lanes` columns wide.
pub fn graph_width(lanes: u16) -> Pixels {
    GRAPH_PADDING * 2. + LANE_WIDTH * lanes.max(1) as f32
}

/// How the commit dot of a row is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NodeStyle {
    Plain,
    /// The commit HEAD points at: a ring.
    Head,
}

/// Paints the lanes, edges and commit dot of one row into `bounds`.
pub fn paint_row(
    bounds: Bounds<Pixels>,
    row: Row,
    elements: &[Element],
    node: NodeStyle,
    lane_color: impl Fn(u16) -> Hsla,
    background: Hsla,
    window: &mut Window,
) {
    let x =
        |lane: u16| bounds.origin.x + GRAPH_PADDING + LANE_WIDTH * lane as f32 + LANE_WIDTH / 2.;
    let top = bounds.origin.y;
    let middle = bounds.origin.y + bounds.size.height / 2.;
    let bottom = bounds.origin.y + bounds.size.height;

    for element in elements {
        let color = lane_color(element.color);
        match element.kind {
            ElementKind::Through => stroke_s_curve(
                point(x(element.top), top),
                point(x(element.bottom), bottom),
                color,
                window,
            ),
            ElementKind::IntoNode => stroke_s_curve(
                point(x(element.top), top),
                point(x(row.lane), middle),
                color,
                window,
            ),
            ElementKind::OutOfNode => stroke_s_curve(
                point(x(row.lane), middle),
                point(x(element.bottom), bottom),
                color,
                window,
            ),
            ElementKind::ArrowDown => {
                let tip = point(x(element.top), middle + px(2.));
                stroke_line(point(x(element.top), top), tip, color, window);
                arrow_head(tip, 1., color, window);
            }
            ElementKind::ArrowUp => {
                let tip = point(x(element.bottom), middle - px(2.));
                stroke_line(tip, point(x(element.bottom), bottom), color, window);
                arrow_head(tip, -1., color, window);
            }
        }
    }

    let center = point(x(row.lane), middle);
    let color = lane_color(row.color);
    let outer = NODE_RADIUS + px(1.5);
    window.paint_quad(
        fill(
            Bounds::new(center - point(outer, outer), size(outer * 2., outer * 2.)),
            background,
        )
        .corner_radii(outer),
    );
    window.paint_quad(
        fill(
            Bounds::new(
                center - point(NODE_RADIUS, NODE_RADIUS),
                size(NODE_RADIUS * 2., NODE_RADIUS * 2.),
            ),
            color,
        )
        .corner_radii(NODE_RADIUS),
    );
    if node == NodeStyle::Head {
        let inner = NODE_RADIUS - px(1.75);
        window.paint_quad(
            fill(
                Bounds::new(center - point(inner, inner), size(inner * 2., inner * 2.)),
                background,
            )
            .corner_radii(inner),
        );
    }
}

fn stroke_line(from: Point<Pixels>, to: Point<Pixels>, color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::stroke(px(LINE_WIDTH));
    path.move_to(from);
    path.line_to(to);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// A line from `from` to `to` that leaves and arrives vertically, bending in between.
fn stroke_s_curve(from: Point<Pixels>, to: Point<Pixels>, color: Hsla, window: &mut Window) {
    if (from.x - to.x).abs() < px(0.5) {
        stroke_line(from, to, color, window);
        return;
    }
    let bend = (to.y - from.y) / 2.;
    let mut path = PathBuilder::stroke(px(LINE_WIDTH));
    path.move_to(from);
    path.cubic_bezier_to(to, point(from.x, from.y + bend), point(to.x, to.y - bend));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// A small chevron at `tip`, pointing down for `direction` 1 and up for -1.
fn arrow_head(tip: Point<Pixels>, direction: f32, color: Hsla, window: &mut Window) {
    let wing = px(3.5);
    let mut path = PathBuilder::stroke(px(LINE_WIDTH));
    path.move_to(point(tip.x - wing, tip.y - wing * direction));
    path.line_to(tip);
    path.line_to(point(tip.x + wing, tip.y - wing * direction));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
