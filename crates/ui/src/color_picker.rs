use gpui::{
    App, Bounds, Context, DispatchPhase, Entity, EventEmitter, FocusHandle, Focusable, Hitbox,
    HitboxBehavior, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Render, Rgba, Subscription, Window, canvas, div, fill, linear_color_stop,
    linear_gradient, point, prelude::*, px, size,
};

use crate::{ActiveTheme, InputField, TextInput, TextInputEvent};

const SQUARE_HEIGHT: Pixels = px(150.);
const BAR_HEIGHT: Pixels = px(12.);
const KNOB: Pixels = px(12.);

/// A color as hue, saturation and value, each from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub hue: f32,
    pub saturation: f32,
    pub value: f32,
}

impl Hsv {
    pub fn from_rgba(color: Rgba) -> Self {
        let max = color.r.max(color.g).max(color.b);
        let min = color.r.min(color.g).min(color.b);
        let delta = max - min;
        let hue = if delta == 0. {
            0.
        } else if max == color.r {
            ((color.g - color.b) / delta).rem_euclid(6.) / 6.
        } else if max == color.g {
            ((color.b - color.r) / delta + 2.) / 6.
        } else {
            ((color.r - color.g) / delta + 4.) / 6.
        };
        Self {
            hue,
            saturation: if max == 0. { 0. } else { delta / max },
            value: max,
        }
    }

    pub fn to_rgba(self) -> Rgba {
        let sector = (self.hue.rem_euclid(1.) * 6.).min(5.999_999);
        let chroma = self.value * self.saturation;
        let second = chroma * (1. - (sector % 2. - 1.).abs());
        let (r, g, b) = match sector as u32 {
            0 => (chroma, second, 0.),
            1 => (second, chroma, 0.),
            2 => (0., chroma, second),
            3 => (0., second, chroma),
            4 => (second, 0., chroma),
            _ => (chroma, 0., second),
        };
        let lift = self.value - chroma;
        Rgba {
            r: r + lift,
            g: g + lift,
            b: b + lift,
            a: 1.,
        }
    }
}

/// `color` written as `#RRGGBB`.
pub fn hex(color: Rgba) -> String {
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(color.r),
        channel(color.g),
        channel(color.b)
    )
}

/// The color `text` names as `#RRGGBB`, `#RGB` or the same without `#`.
pub fn parse_hex(text: &str) -> Option<Rgba> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if !matches!(digits.len(), 3 | 6) {
        return None;
    }
    Rgba::try_from(format!("#{digits}").as_str()).ok()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorPickerEvent {
    /// The user picked another color.
    Changed(Rgba),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Area {
    /// Saturation from left to right, value from top to bottom.
    Square,
    Hue,
}

/// Picks a color from a square of shades of one hue, a bar of hues and a field for its
/// `#RRGGBB` code.
pub struct ColorPicker {
    color: Hsv,
    code: Entity<TextInput>,
    /// The area the pointer was pressed in and still drags.
    dragging: Option<Area>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<ColorPickerEvent> for ColorPicker {}

impl Focusable for ColorPicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ColorPicker {
    pub fn new(color: Rgba, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code = cx.new(|cx| TextInput::new(window, cx).with_text(hex(color)));
        let subscription = cx.subscribe(&code, |this, code, event: &TextInputEvent, cx| {
            if *event != TextInputEvent::Changed {
                return;
            }
            let Some(color) = parse_hex(code.read(cx).text()) else {
                return;
            };
            if hex(this.rgba()) != hex(color) {
                this.color = Hsv::from_rgba(color);
                cx.emit(ColorPickerEvent::Changed(color));
                cx.notify();
            }
        });
        Self {
            color: Hsv::from_rgba(color),
            code,
            dragging: None,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    pub fn rgba(&self) -> Rgba {
        self.color.to_rgba()
    }

    pub fn code(&self) -> &Entity<TextInput> {
        &self.code
    }

    /// Shows `color` without telling anyone, as when the owner picks it.
    pub fn set_rgba(&mut self, color: Rgba, cx: &mut Context<Self>) {
        self.color = Hsv::from_rgba(color);
        self.code
            .update(cx, |code, cx| code.set_text(hex(color), cx));
        cx.notify();
    }

    /// Picks the color at `position` of `area`, which spans `bounds`.
    fn pick_at(
        &mut self,
        area: Area,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let across = ((position.x - bounds.left()) / bounds.size.width).clamp(0., 1.);
        let down = ((position.y - bounds.top()) / bounds.size.height).clamp(0., 1.);
        match area {
            Area::Square => {
                self.color.saturation = across;
                self.color.value = 1. - down;
            }
            Area::Hue => self.color.hue = across.min(0.999_999),
        }
        let color = self.rgba();
        self.code
            .update(cx, |code, cx| code.set_text(hex(color), cx));
        cx.emit(ColorPickerEvent::Changed(color));
        cx.notify();
    }

    fn area(&self, area: Area, height: Pixels, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let entity = cx.entity();
        let color = self.color;
        let ring = cx.theme().popover;
        canvas(
            |bounds: Bounds<Pixels>, window, _| {
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |bounds, hitbox: Hitbox, window, _| {
                paint_area(area, color, ring, bounds, window);
                window.on_mouse_event({
                    let entity = entity.clone();
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble
                            || event.button != MouseButton::Left
                            || !hitbox.is_hovered(window)
                        {
                            return;
                        }
                        cx.stop_propagation();
                        entity.update(cx, |this, cx| {
                            this.dragging = Some(area);
                            this.pick_at(area, bounds, event.position, cx);
                        });
                    }
                });
                window.on_mouse_event({
                    let entity = entity.clone();
                    move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble && entity.read(cx).dragging == Some(area)
                        {
                            entity.update(cx, |this, cx| {
                                this.pick_at(area, bounds, event.position, cx)
                            });
                        }
                    }
                });
                window.on_mouse_event({
                    let entity = entity.clone();
                    move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble
                            && event.button == MouseButton::Left
                            && entity.read(cx).dragging == Some(area)
                        {
                            entity.update(cx, |this, cx| {
                                this.dragging = None;
                                cx.notify();
                            });
                        }
                    }
                });
            },
        )
        .w_full()
        .h(height)
    }
}

/// Paints the square of shades of `color`'s hue, or the bar of hues, with a ring where
/// `color` sits.
fn paint_area(area: Area, color: Hsv, ring: Hsla, bounds: Bounds<Pixels>, window: &mut Window) {
    let radius = px(4.);
    let white = gpui::white();
    let black = gpui::black();
    let knob = match area {
        Area::Square => {
            let pure = Hsv {
                hue: color.hue,
                saturation: 1.,
                value: 1.,
            }
            .to_rgba();
            window.paint_quad(fill(bounds, pure).corner_radii(radius));
            window.paint_quad(
                fill(
                    bounds,
                    linear_gradient(
                        90.,
                        linear_color_stop(white, 0.),
                        linear_color_stop(white.opacity(0.), 1.),
                    ),
                )
                .corner_radii(radius),
            );
            window.paint_quad(
                fill(
                    bounds,
                    linear_gradient(
                        180.,
                        linear_color_stop(black.opacity(0.), 0.),
                        linear_color_stop(black, 1.),
                    ),
                )
                .corner_radii(radius),
            );
            point(
                bounds.left() + bounds.size.width * color.saturation,
                bounds.top() + bounds.size.height * (1. - color.value),
            )
        }
        Area::Hue => {
            let stops = 6;
            let width = bounds.size.width / stops as f32;
            for stop in 0..stops {
                let hue = |at: f32| {
                    Hsv {
                        hue: at / stops as f32,
                        saturation: 1.,
                        value: 1.,
                    }
                    .to_rgba()
                };
                let from = hue(stop as f32);
                let to = hue(stop as f32 + 1.);
                let piece = Bounds::new(
                    point(bounds.left() + width * stop as f32, bounds.top()),
                    size(width + px(0.5), bounds.size.height),
                );
                let mut quad = fill(
                    piece,
                    linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.)),
                );
                if stop == 0 {
                    quad = quad.corner_radii(gpui::Corners {
                        top_left: radius,
                        bottom_left: radius,
                        ..Default::default()
                    });
                } else if stop == stops - 1 {
                    quad = quad.corner_radii(gpui::Corners {
                        top_right: radius,
                        bottom_right: radius,
                        ..Default::default()
                    });
                }
                window.paint_quad(quad);
            }
            point(
                bounds.left() + bounds.size.width * color.hue,
                bounds.center().y,
            )
        }
    };
    let shown = match area {
        Area::Square => color.to_rgba(),
        Area::Hue => Hsv {
            hue: color.hue,
            saturation: 1.,
            value: 1.,
        }
        .to_rgba(),
    };
    let knob_bounds = Bounds::new(
        point(knob.x - KNOB / 2., knob.y - KNOB / 2.),
        size(KNOB, KNOB),
    );
    window.paint_quad(
        fill(knob_bounds, shown)
            .corner_radii(KNOB / 2.)
            .border_widths(px(2.))
            .border_color(ring),
    );
}

impl Render for ColorPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let square = self.area(Area::Square, SQUARE_HEIGHT, cx);
        let hue = self.area(Area::Hue, BAR_HEIGHT, cx);
        div()
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .gap(px(10.))
            .w(px(220.))
            .child(
                div()
                    .debug_selector(|| "color-square".to_owned())
                    .child(square),
            )
            .child(div().debug_selector(|| "color-hue".to_owned()).child(hue))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .size(px(24.))
                            .rounded(theme.radius)
                            .border_1()
                            .border_color(theme.border)
                            .bg(self.rgba()),
                    )
                    .child(div().flex_1().child(InputField::new(&self.code))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_colors_into_hue_saturation_and_value_and_back() {
        for code in [
            "#70AEFF", "#000000", "#FFFFFF", "#CD2054", "#1E9E3C", "#98801F", "#808080",
        ] {
            let color = parse_hex(code).unwrap();
            assert_eq!(hex(Hsv::from_rgba(color).to_rgba()), code);
        }
        let red = Hsv::from_rgba(parse_hex("#FF0000").unwrap());
        assert_eq!((red.hue, red.saturation, red.value), (0., 1., 1.));
        let blue = Hsv::from_rgba(parse_hex("#0000FF").unwrap());
        assert!((blue.hue - 2. / 3.).abs() < 1e-6);
    }

    #[test]
    fn reads_codes_with_or_without_the_hash() {
        assert_eq!(parse_hex("70aeff").map(hex), Some("#70AEFF".to_owned()));
        assert_eq!(parse_hex(" #fff ").map(hex), Some("#FFFFFF".to_owned()));
        assert_eq!(parse_hex("#70AEFF80"), None, "no transparency");
        assert_eq!(parse_hex("#GGGGGG"), None);
        assert_eq!(parse_hex(""), None);
    }
}
