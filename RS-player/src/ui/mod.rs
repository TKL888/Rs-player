//! GPUI presentation helpers: theme, geometry, custom canvas primitives.
//!
//! Rendering is kept immediate (pure functions of app state): GPUI only
//! repaints when the app calls `cx.notify()`, and video frames are handed to
//! the GPU through `window.paint_image` with zero intermediate copies.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    canvas, div, fill, point, px, quad, rgb, size, App, BorderStyle, Bounds, ClickEvent, Corners,
    DispatchPhase, FontWeight, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, RenderImage, SharedString, Styled, WeakEntity, Window,
};

mod view;

use crate::app::RsApp;
use crate::config::ZoomMode;

// ------------------------------------------------------------------ theme
pub const BG: u32 = 0x12141a;
pub const PANEL: u32 = 0x1b1f27;
pub const PANEL_HI: u32 = 0x232834;
pub const BORDER: u32 = 0x2d3442;
pub const TEXT: u32 = 0xe6e9ef;
pub const MUTED: u32 = 0x8c95a6;
pub const ACCENT: u32 = 0x4aa8ff;
pub const ACCENT_DIM: u32 = 0x2f6fb0;
pub const DANGER: u32 = 0xff6b6b;
pub const TRACK: u32 = 0x303747;
pub const STAGE: u32 = 0x08090c;

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn rgba(hex: u32, a: f32) -> Hsla {
    rgb(hex).alpha(a).into()
}

// --------------------------------------------------------------- text/time
pub fn format_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "--:--".to_string();
    }
    let t = secs as u64;
    let (h, m, s) = (t / 3600, (t % 3600) / 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Compact byte size for playlist hints.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i + 1 < UNITS.len() {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.1} {}", UNITS[i])
}

// --------------------------------------------------------------- geometry
/// Place an image of `fw × fh` inside the stage area according to `mode`.
/// Returns `(x, y, w, h)` relative to `(ax, ay)`.
pub fn fit_rect(
    ax: f32,
    ay: f32,
    aw: f32,
    ah: f32,
    fw: f32,
    fh: f32,
    mode: ZoomMode,
) -> (f32, f32, f32, f32) {
    if fw <= 0.0 || fh <= 0.0 || aw <= 0.0 || ah <= 0.0 {
        return (ax, ay, aw.max(0.0), ah.max(0.0));
    }
    match mode {
        ZoomMode::Stretch => (ax, ay, aw, ah),
        ZoomMode::Fit => {
            let s = (aw / fw).min(ah / fh);
            let (w, h) = (fw * s, fh * s);
            (ax + (aw - w) * 0.5, ay + (ah - h) * 0.5, w, h)
        }
        ZoomMode::Crop => {
            let s = (aw / fw).max(ah / fh);
            let (w, h) = (fw * s, fh * s);
            (ax + (aw - w) * 0.5, ay + (ah - h) * 0.5, w, h)
        }
        ZoomMode::Original => {
            let w = fw.min(aw);
            let h = fh.min(ah);
            (ax + (aw - w) * 0.5, ay + (ah - h) * 0.5, w, h)
        }
    }
}

// ----------------------------------------------------------- custom bars
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarKind {
    Seek,
    Volume,
    Eq(usize),
    Brightness,
    Contrast,
    Saturation,
    Sharpen,
    Grayscale,
    Gamma,
    FontScale,
    SubtitleDelay,
}

/// A draggable horizontal bar (seek / volume / EQ / filter sliders).
///
/// Painting and hit-testing use the exact pixel bounds GPUI laid the canvas
/// out at, so clicks map to the right value at any window size or DPI.
pub fn drag_bar(
    weak: WeakEntity<RsApp>,
    kind: BarKind,
    frac: f32,
    value_text: Option<String>,
) -> impl IntoElement {
    let frac = frac.clamp(0.0, 1.0);
    let text = value_text.map(SharedString::from);
    let weak_paint = weak.clone();
    let bar = canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let left = bounds.origin.x.as_f32() + 6.0;
            let right = bounds.origin.x.as_f32() + bounds.size.width.as_f32() - 6.0;
            let track_w = (right - left).max(1.0);
            let cy = bounds.origin.y.as_f32() + bounds.size.height.as_f32() * 0.5;

            let track = Bounds::new(point(px(left), px(cy - 2.0)), size(px(track_w), px(4.0)));
            window.paint_quad(fill(track, rgba(TRACK, 1.0)));

            let fill_w = track_w * frac;
            if fill_w > 0.5 {
                let filled = Bounds::new(point(px(left), px(cy - 2.0)), size(px(fill_w), px(4.0)));
                window.paint_quad(fill(filled, c(ACCENT)));
            }
            let knob_x = left + fill_w;
            let knob = Bounds::new(
                point(px(knob_x - 6.0), px(cy - 6.0)),
                size(px(12.0), px(12.0)),
            );
            window.paint_quad(quad(
                knob,
                px(6.0),
                c(ACCENT),
                px(0.0),
                rgb(BORDER),
                BorderStyle::Solid,
            ));

            let bounds_copy = bounds;
            let w1 = weak_paint.clone();
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                    return;
                }
                let inside = ev.position.x.as_f32() >= bounds_copy.origin.x.as_f32()
                    && ev.position.x.as_f32()
                        <= bounds_copy.origin.x.as_f32() + bounds_copy.size.width.as_f32()
                    && ev.position.y.as_f32() >= bounds_copy.origin.y.as_f32()
                    && ev.position.y.as_f32()
                        <= bounds_copy.origin.y.as_f32() + bounds_copy.size.height.as_f32();
                if !inside {
                    return;
                }
                let f = ((ev.position.x.as_f32() - left) / track_w).clamp(0.0, 1.0);
                let _ = w1.update(cx, |app, cx| {
                    app.bar_start(kind);
                    app.bar_set(kind, f);
                    cx.notify();
                });
            });

            let w2 = weak_paint.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, _phase, _window, cx| {
                if ev.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let f = ((ev.position.x.as_f32() - left) / track_w).clamp(0.0, 1.0);
                let _ = w2.update(cx, |app, cx| {
                    if app.bar_active() == Some(kind) {
                        app.bar_set(kind, f);
                        cx.notify();
                    }
                });
            });

            let w3 = weak_paint;
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let _ = w3.update(cx, |app, cx| {
                    if app.bar_active() == Some(kind) {
                        app.bar_end(kind);
                        cx.notify();
                    }
                });
            });
        },
    )
    .w_full()
    .h(px(22.0));

    if let Some(text) = text {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .child(div().flex_1().min_w_0().child(bar))
            .child(
                div()
                    .w(px(58.0))
                    .text_size(px(11.0))
                    .text_color(c(MUTED))
                    .child(text),
            )
            .into_any_element()
    } else {
        bar.into_any_element()
    }
}

// ------------------------------------------------------------ video stage
/// Paints the decoded frame with letterboxing/cropping for the active zoom.
pub fn video_canvas(
    image: Option<(Arc<RenderImage>, usize, usize)>,
    zoom: ZoomMode,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            window.paint_quad(fill(bounds, c(STAGE)));
            let Some((img, vw, vh)) = image else {
                return;
            };
            let (x, y, w, h) = fit_rect(
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
                vw as f32,
                vh as f32,
                zoom,
            );
            let dest = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
            if let Err(e) = window.paint_image(bounds, dest, Corners::default(), img, 0, false) {
                log::warn!("paint frame: {e:?}");
            }
        },
    )
    .size_full()
}

// ----------------------------------------------------------- small widgets
pub fn label(text: impl Into<SharedString>, size_px: f32, color: u32) -> impl IntoElement {
    div()
        .text_size(px(size_px))
        .text_color(c(color))
        .child(text.into())
}

pub fn dim_label(text: impl Into<SharedString>) -> impl IntoElement {
    label(text, 11.0, MUTED)
}

pub fn section_title(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_size(px(13.0))
        .font_weight(FontWeight::BOLD)
        .text_color(c(TEXT))
        .child(text.into())
}

pub fn divider() -> impl IntoElement {
    div().h(px(1.0)).w_full().bg(c(BORDER))
}

// --------------------------------------------------------------- buttons
pub fn button(
    id: &'static str,
    text: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .px_3()
        .h(px(28.0))
        .rounded_md()
        .bg(c(if primary { ACCENT } else { PANEL_HI }))
        .text_color(c(if primary { 0xf7f9fc } else { TEXT }))
        .text_size(px(12.5))
        .hover(|s| s.bg(c(if primary { ACCENT_DIM } else { 0x2c3341 })))
        .cursor_pointer()
        .on_click(on_click)
        .child(text.into())
}

pub fn toggle_button(
    id: &'static str,
    text: impl Into<SharedString>,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .px_3()
        .h(px(26.0))
        .rounded_md()
        .bg(c(if on { ACCENT_DIM } else { PANEL_HI }))
        .text_color(c(if on { 0xf7f9fc } else { TEXT }))
        .text_size(px(12.0))
        .hover(|s| s.opacity(0.85))
        .cursor_pointer()
        .on_click(on_click)
        .child(text.into())
}

pub fn small_button(
    id: &'static str,
    text: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .px_2()
        .h(px(22.0))
        .rounded_sm()
        .bg(c(PANEL_HI))
        .text_color(c(TEXT))
        .text_size(px(11.0))
        .hover(|s| s.bg(c(0x2c3341)))
        .cursor_pointer()
        .on_click(on_click)
        .child(text.into())
}

