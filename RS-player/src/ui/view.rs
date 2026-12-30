//! GPUI rendering: pure functions of `RsApp` state.
//!
//! The whole window is one root view. Repaints happen only when the app calls
//! `cx.notify()` (playback ticks, input events, or engine events), and the
//! video frame goes straight from the decoder's BGRA buffer to
//! `Window::paint_image`.

use gpui::prelude::*;
use gpui::{
    div, px, rgb, AnyElement, Context, FontWeight, IntoElement, MouseButton, Render, SharedString,
    Styled, WeakEntity, Window,
};

use crate::app::{DialogMode, DialogState, RsApp};
use crate::config::EQ_BANDS;
use crate::hotkeys::{Action, HotkeyMap};
use crate::ui::{
    self, button, c, dim_label, divider, drag_bar, label, section_title, small_button,
    toggle_button, BarKind, ACCENT, ACCENT_DIM, BG, BORDER, DANGER, MUTED, PANEL, PANEL_HI, TEXT,
};

impl Render for RsApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_window(window);
        let viewport = window.viewport_size();
        let vw = viewport.width.as_f32();
        let vh = viewport.height.as_f32();

        let show_bars = !self.fullscreen;
        let menu_h = if show_bars { 34.0 } else { 0.0 };
        let ctrl_h = if show_bars { 78.0 } else { 0.0 };
        let show_playlist = show_bars && self.settings.show_playlist;
        let pl_w = if show_playlist { 280.0 } else { 0.0 };
        let stage_w = (vw - pl_w).max(120.0);
        let stage_h = (vh - menu_h - ctrl_h).max(120.0);

        let top = if show_bars {
            Some(top_bar(self, cx))
        } else {
            None
        };
        let stage = stage_view(self, cx, stage_w, stage_h);
        let playlist = if show_playlist {
            Some(playlist_panel(self, cx))
        } else {
            None
        };
        let controls = if show_bars {
            Some(control_bar(self, cx))
        } else {
            None
        };
        let osd = if self.osd.active() {
            Some(osd_overlay(self))
        } else {
            None
        };
        let settings = if self.show_settings {
            Some(settings_panel(self, cx))
        } else {
            None
        };
        let hotkeys = if self.show_hotkeys {
            Some(hotkeys_panel(self, cx))
        } else {
            None
        };
        let about = if self.show_about {
            Some(about_panel(cx))
        } else {
            None
        };
        let dialog = if self.dialog.is_some() {
            Some(dialog_panel(self, cx))
        } else {
            None
        };
        let error = if self.error.is_some() {
            Some(error_panel(self, cx))
        } else {
            None
        };

        let mut root = div()
            .id("root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(c(BG))
            .text_color(c(TEXT))
            .font_family("Noto Sans CJK SC")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(RsApp::on_key_down))
            .on_drop(cx.listener(RsApp::on_paths_dropped));

        if let Some(el) = top {
            root = root.child(el);
        }
        let mut middle = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(stage);
        if let Some(el) = playlist {
            middle = middle.child(el);
        }
        root = root.child(middle);
        if let Some(el) = controls {
            root = root.child(el);
        }
        if let Some(el) = osd {
            root = root.child(el);
        }
        if let Some(el) = settings {
            root = root.child(el);
        }
        if let Some(el) = hotkeys {
            root = root.child(el);
        }
        if let Some(el) = about {
            root = root.child(el);
        }
        if let Some(el) = dialog {
            root = root.child(el);
        }
        if let Some(el) = error {
            root = root.child(el);
        }
        root
    }
}

// ------------------------------------------------------------------ top bar
fn top_bar(app: &RsApp, cx: &mut Context<RsApp>) -> AnyElement {
    div()
        .h(px(34.0))
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .bg(c(PANEL))
        .border_b_1()
        .border_color(c(BORDER))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::BOLD)
                .text_color(c(ACCENT))
                .child("RS-player"),
        )
        .when(app.is_playing(), |d| {
            d.child(dim_label(format!(
                "{}  ·  缓冲 {:.1}s",
                app.title_text(),
                app.buffered_secs()
            )))
        })
        .child(div().flex_1())
        .child(button(
            "m_open",
            "打开",
            false,
            cx.listener(|this, _, _, cx| {
                this.open_dialog(DialogMode::OpenMedia);
                cx.notify();
            }),
        ))
        .child(toggle_button(
            "m_playlist",
            "播放列表",
            app.settings.show_playlist,
            cx.listener(|this, _, _, cx| {
                this.settings.show_playlist = !this.settings.show_playlist;
                cx.notify();
            }),
        ))
        .child(toggle_button(
            "m_settings",
            "设置",
            app.show_settings,
            cx.listener(|this, _, _, cx| this.toggle_settings(cx)),
        ))
        .child(toggle_button(
            "m_hotkeys",
            "快捷键",
            app.show_hotkeys,
            cx.listener(|this, _, _, cx| this.toggle_hotkeys(cx)),
        ))
        .child(toggle_button(
            "m_about",
            "关于",
            app.show_about,
            cx.listener(|this, _, _, cx| this.toggle_about(cx)),
        ))
        .child(div().w(px(1.0)).h(px(18.0)).bg(c(BORDER)))
        .child(small_button(
            "m_shot",
            "截图",
            cx.listener(|this, _, _, cx| {
                this.screenshot();
                cx.notify();
            }),
        ))
        .child(toggle_button(
            "m_filter",
            "滤镜",
            !app.settings.filters.is_identity(),
            cx.listener(|this, _, _, cx| {
                this.perform_filters(cx);
            }),
        ))
        .child(small_button(
            "m_zoom",
            app.settings.zoom.label(),
            cx.listener(|this, _, _, cx| {
                this.cycle_zoom();
                cx.notify();
            }),
        ))
        .child(small_button(
            "m_fs",
            if app.fullscreen { "退出全屏" } else { "全屏" },
            cx.listener(|this, _, window, cx| {
                this.toggle_fullscreen(window);
                cx.notify();
            }),
        ))
        .child(small_button(
            "m_quit",
            "退出",
            cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                this.perform(Action::Quit, window, cx);
            }),
        ))
        .into_any_element()
}

// -------------------------------------------------------------------- stage
fn stage_view(app: &RsApp, cx: &mut Context<RsApp>, stage_w: f32, stage_h: f32) -> AnyElement {
    let image = app.frame.as_ref().map(|(img, w, h)| (img.clone(), *w, *h));
    let zoom = app.settings.zoom;
    let frame_dims = app.frame.as_ref().map(|(_, w, h)| (*w as f32, *h as f32));
    let has_media = app.has_media();

    let mut stage = div()
        .id("stage")
        .relative()
        .w(px(stage_w))
        .h(px(stage_h))
        .min_w_0()
        .overflow_hidden()
        .on_click(cx.listener(RsApp::on_stage_click))
        .child(div().size_full().child(ui::video_canvas(image, zoom)));

    if !has_media {
        stage = stage.child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(label("RS-player", 26.0, 0xd8dde8))
                .child(dim_label("把视频 / 音频 / 字幕 / 播放列表拖到窗口，或按 Ctrl+O 打开")),
        );
    } else if app.frame.is_none() && !app.info.as_ref().map(|i| i.has_video).unwrap_or(false) {
        let title = app.title_text();
        let summary = app.info_summary();
        let mut bars = div()
            .flex()
            .flex_row()
            .items_end()
            .gap_1()
            .h(px(54.0));
        for i in 0..24u32 {
            let h = 8.0 + (((i * 37) % 23) as f32) * 1.8;
            bars = bars.child(div().w(px(7.0)).h(px(h)).rounded_sm().bg(c(ACCENT_DIM)));
        }
        stage = stage.child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(label(title, 20.0, TEXT))
                .child(bars)
                .child(dim_label(summary)),
        );
    }

    // Subtitles: positioned over the actual video rect (honouring zoom/fit).
    if app.settings.subtitle_visible {
        if let Some(track) = app.current_track() {
            let ms = (app.display_position_secs() * 1000.0) as i64
                - app.settings.subtitle_delay_ms as i64;
            if let Some(cue) = track.active_at(ms) {
                if let Some((fw, fh)) = frame_dims.or_else(|| {
                    app.info.as_ref().map(|i| (i.width as f32, i.height as f32))
                }) {
                    let (dx, dy, dw, dh) =
                        ui::fit_rect(0.0, 0.0, stage_w, stage_h, fw, fh, zoom);
                    let h = cue.align.h_fraction();
                    let v = cue.align.v_fraction();
                    let (justify, items) = match (h, v) {
                        (0.0, 0.0) => ("start", "start"),
                        (0.5, 0.0) => ("start", "center"),
                        (1.0, 0.0) => ("start", "end"),
                        (0.0, 0.5) => ("center", "start"),
                        (0.5, 0.5) => ("center", "center"),
                        (1.0, 0.5) => ("center", "end"),
                        (0.0, _) => ("end", "start"),
                        (0.5, _) => ("end", "center"),
                        _ => ("end", "end"),
                    };
                    let size = (dh * 0.05).clamp(14.0, 54.0) * app.settings.subtitle_font_scale;
                    let color = match cue.color {
                        Some([r, g, b]) => rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32),
                        None => rgb(0xffffff),
                    };
                    let mut box_el = div()
                        .absolute()
                        .left(px(dx))
                        .top(px(dy))
                        .w(px(dw))
                        .h(px(dh))
                        .flex()
                        .flex_col()
                        .p_4();
                    box_el = match justify {
                        "start" => box_el.justify_start(),
                        "center" => box_el.justify_center(),
                        _ => box_el.justify_end(),
                    };
                    box_el = match items {
                        "start" => box_el.items_start(),
                        "center" => box_el.items_center(),
                        _ => box_el.items_end(),
                    };
                    let mut text = div()
                        .text_size(px(size))
                        .text_color(color)
                        .text_center()
                        .rounded_sm()
                        .px_2()
                        .py_1()
                        .bg(rgb(0x000000).alpha(0.45))
                        .child(SharedString::from(cue.text.clone()));
                    if cue.bold {
                        text = text.font_weight(FontWeight::BOLD);
                    }
                    stage = stage.child(box_el.child(text));
                }
            }
        }
    }
    stage.into_any_element()
}

// ----------------------------------------------------------------- playlist
fn playlist_panel(app: &RsApp, cx: &mut Context<RsApp>) -> AnyElement {
    let mut list = div()
        .id("playlist_scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_2()
        .flex()
        .flex_col()
        .gap_1();
    for (i, item) in app.playlist.items.iter().enumerate() {
        let selected = app.playlist.current == Some(i);
        let missing = item.missing;
        let title = item.title.clone();
        let dur = item
            .duration
            .map(ui::format_time)
            .unwrap_or_default();
        let row = div()
            .id(("pl_item", i))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(c(if selected { PANEL_HI } else { PANEL }))
            .hover(|s| s.bg(c(PANEL_HI)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.play_index(i);
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(c(if missing { DANGER } else { TEXT }))
                            .truncate()
                            .child(SharedString::from(title)),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(c(MUTED))
                            .child(SharedString::from(if missing {
                                "文件不存在".to_string()
                            } else {
                                dur
                            })),
                    ),
            )
            .child(
                div()
                    .id(("pl_remove", i))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(20.0))
                    .h(px(20.0))
                    .rounded_sm()
                    .text_size(px(12.0))
                    .text_color(c(MUTED))
                    .hover(|s| s.bg(c(BORDER)).text_color(c(TEXT)))
                    .cursor_pointer()
                    .child("×")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.playlist.remove(i);
                        cx.notify();
                    })),
            );
        list = list.child(row);
    }
    if app.playlist.items.is_empty() {
        list = list.child(
            div()
                .p_4()
                .text_size(px(12.0))
                .text_color(c(MUTED))
                .child("播放列表为空。点击“打开”或拖入文件。"),
        );
    }

    div()
        .w(px(280.0))
        .h_full()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(c(PANEL))
        .border_l_1()
        .border_color(c(BORDER))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .h(px(36.0))
                .border_b_1()
                .border_color(c(BORDER))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::BOLD)
                        .child(format!("播放列表（{}）", app.playlist.len())),
                )
                .child(div().flex_1())
                .child(small_button(
                    "pl_add",
                    "添加",
                    cx.listener(|this, _, _, cx| {
                        this.open_dialog(DialogMode::AddFiles);
                        cx.notify();
                    }),
                ))
                .child(small_button(
                    "pl_clear",
                    "清空",
                    cx.listener(|this, _, _, cx| {
                        this.playlist.clear();
                        cx.notify();
                    }),
                )),
        )
        .child(list)
        .into_any_element()
}

// --------------------------------------------------------------- control bar
fn control_bar(app: &RsApp, cx: &mut Context<RsApp>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let dur = app.duration_secs();
    let pos = app.display_position_secs();
    let playing = app.is_playing();
    let muted = app.settings.muted;
    let speed = app.settings.speed;
    let eq_on = app.settings.eq_enabled;
    let filter_on = !app.settings.filters.is_identity();

    div()
        .h(px(78.0))
        .w_full()
        .flex()
        .flex_col()
        .justify_center()
        .gap_1()
        .bg(c(PANEL))
        .border_t_1()
        .border_color(c(BORDER))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .child(
                    div()
                        .w(px(62.0))
                        .text_size(px(12.0))
                        .text_color(c(MUTED))
                        .child(ui::format_time(pos)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(drag_bar(
                            weak.clone(),
                            BarKind::Seek,
                            app.bar_frac(BarKind::Seek),
                            None,
                        )),
                )
                .child(
                    div()
                        .w(px(62.0))
                        .text_size(px(12.0))
                        .text_color(c(MUTED))
                        .text_right()
                        .child(ui::format_time(dur)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .child(button(
                    "c_prev",
                    "上一个",
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.prev_track();
                        cx.notify();
                    }),
                ))
                .child(button(
                    "c_play",
                    if playing { "暂停" } else { "播放" },
                    true,
                    cx.listener(|this, _, _, cx| {
                        this.toggle_play(cx);
                        cx.notify();
                    }),
                ))
                .child(button(
                    "c_stop",
                    "停止",
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.stop();
                        cx.notify();
                    }),
                ))
                .child(button(
                    "c_next",
                    "下一个",
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.next_track();
                        cx.notify();
                    }),
                ))
                .child(div().w(px(1.0)).h(px(18.0)).bg(c(BORDER)))
                .child(small_button(
                    "c_speed",
                    format!("{speed:.2}x"),
                    cx.listener(|this, _, _, cx| {
                        this.nudge_speed(1.0);
                        cx.notify();
                    }),
                ))
                .child(toggle_button(
                    "c_eq",
                    "均衡器",
                    eq_on,
                    cx.listener(|this, _, _, cx| {
                        this.settings.eq_enabled = !this.settings.eq_enabled;
                        this.apply_eq();
                        cx.notify();
                    }),
                ))
                .child(toggle_button(
                    "c_filter",
                    "滤镜",
                    filter_on,
                    cx.listener(|this, _, _, cx| {
                        this.perform_filters(cx);
                    }),
                ))
                .child(toggle_button(
                    "c_sub",
                    "字幕",
                    app.settings.subtitle_visible,
                    cx.listener(|this, _, _, cx| {
                        this.settings.subtitle_visible = !this.settings.subtitle_visible;
                        this.apply_subtitle_visibility();
                        cx.notify();
                    }),
                ))
                .child(small_button(
                    "c_subnext",
                    "字幕轨",
                    cx.listener(|this, _, _, cx| {
                        this.cycle_subtitle();
                        cx.notify();
                    }),
                ))
                .child(div().flex_1())
                .child(toggle_button(
                    "c_mute",
                    if muted { "静音" } else { "声音" },
                    muted,
                    cx.listener(|this, _, _, cx| this.toggle_mute(cx)),
                ))
                .child(
                    div()
                        .w(px(130.0))
                        .child(drag_bar(
                            weak,
                            BarKind::Volume,
                            app.bar_frac(BarKind::Volume),
                            None,
                        )),
                )
                .child(
                    div()
                        .w(px(40.0))
                        .text_size(px(11.0))
                        .text_color(c(MUTED))
                        .child(format!("{:.0}%", app.settings.volume * 100.0)),
                ),
        )
        .into_any_element()
}

impl RsApp {
    pub(crate) fn perform_filters(&mut self, cx: &mut Context<Self>) {
        if self.settings.filters.is_identity() {
            self.settings.filters.brightness = 1.1;
            self.toast("滤镜：开");
        } else {
            self.settings.filters.reset();
            self.toast("滤镜：关");
        }
        cx.notify();
    }
}

// --------------------------------------------------------------------- OSD
fn osd_overlay(app: &RsApp) -> AnyElement {
    let bottom = if app.fullscreen { 40.0 } else { 104.0 };
    div()
        .absolute()
        .left(px(0.0))
        .bottom(px(bottom))
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .bg(rgb(0x000000).alpha(0.78))
                .px_4()
                .py_2()
                .rounded_lg()
                .text_size(px(13.0))
                .text_color(rgb(0xffffff))
                .child(SharedString::from(app.osd.text.clone().unwrap_or_default())),
        )
        .into_any_element()
}

// --------------------------------------------------------- settings panel
fn slider_row(
    weak: &WeakEntity<RsApp>,
    title: &'static str,
    kind: BarKind,
    frac: f32,
    value: String,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(dim_label(title))
        .child(drag_bar(weak.clone(), kind, frac, Some(value)))
        .into_any_element()
}

fn settings_panel(app: &RsApp, cx: &mut Context<RsApp>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let f = &app.settings.filters;

    let mut body = div()
        .id("settings_scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_3()
        .flex()
        .flex_col()
        .gap_3();

    body = body
        .child(section_title("状态"))
        .child(dim_label(format!("视频：{}", app.hw_label)))
        .child(dim_label(format!("音频：{}", app.audio_note)))
        .child(dim_label(format!(
            "媒体：{} · 丢帧 {}",
            app.info_summary(),
            app.dropped_frames
        )))
        .child(divider());

    body = body
        .child(section_title("画面"))
        .child(slider_row(
            &weak,
            "亮度",
            BarKind::Brightness,
            app.bar_frac(BarKind::Brightness),
            format!("{:.2}", f.brightness),
        ))
        .child(slider_row(
            &weak,
            "对比度",
            BarKind::Contrast,
            app.bar_frac(BarKind::Contrast),
            format!("{:.2}", f.contrast),
        ))
        .child(slider_row(
            &weak,
            "饱和度",
            BarKind::Saturation,
            app.bar_frac(BarKind::Saturation),
            format!("{:.2}", f.saturation),
        ))
        .child(slider_row(
            &weak,
            "锐化",
            BarKind::Sharpen,
            app.bar_frac(BarKind::Sharpen),
            format!("{:.2}", f.sharpen),
        ))
        .child(slider_row(
            &weak,
            "灰度",
            BarKind::Grayscale,
            app.bar_frac(BarKind::Grayscale),
            format!("{:.2}", f.grayscale),
        ))
        .child(slider_row(
            &weak,
            "伽马",
            BarKind::Gamma,
            app.bar_frac(BarKind::Gamma),
            format!("{:.2}", f.gamma),
        ))
        .child(small_button(
            "set_reset_filters",
            "重置画面滤镜",
            cx.listener(|this, _, _, cx| {
                this.settings.filters.reset();
                cx.notify();
            }),
        ))
        .child(divider());

    body = body
        .child(section_title("音频"))
        .child(toggle_button(
            "set_eq",
            if app.settings.eq_enabled { "均衡器：开" } else { "均衡器：关" },
            app.settings.eq_enabled,
            cx.listener(|this, _, _, cx| {
                this.settings.eq_enabled = !this.settings.eq_enabled;
                this.apply_eq();
                cx.notify();
            }),
        ));
    for (i, band) in EQ_BANDS.iter().enumerate() {
        let gain = app.settings.eq_gains[i];
        body = body.child(slider_row(
            &weak,
            match i {
                0 => "31 Hz",
                1 => "62 Hz",
                2 => "125 Hz",
                3 => "250 Hz",
                4 => "500 Hz",
                5 => "1 kHz",
                6 => "2 kHz",
                7 => "4 kHz",
                8 => "8 kHz",
                _ => "16 kHz",
            },
            BarKind::Eq(i),
            app.bar_frac(BarKind::Eq(i)),
            format!("{gain:+.1} dB"),
        ));
        let _ = band;
    }
    body = body.child(divider());

    body = body
        .child(section_title("字幕"))
        .child(toggle_button(
            "set_sub_show",
            if app.settings.subtitle_visible { "显示字幕：开" } else { "显示字幕：关" },
            app.settings.subtitle_visible,
            cx.listener(|this, _, _, cx| {
                this.settings.subtitle_visible = !this.settings.subtitle_visible;
                this.apply_subtitle_visibility();
                cx.notify();
            }),
        ))
        .child(slider_row(
            &weak,
            "字号缩放",
            BarKind::FontScale,
            app.bar_frac(BarKind::FontScale),
            format!("{:.2}x", app.settings.subtitle_font_scale),
        ))
        .child(slider_row(
            &weak,
            "延迟（左早右晚）",
            BarKind::SubtitleDelay,
            app.bar_frac(BarKind::SubtitleDelay),
            format!("{:+.1}s", app.settings.subtitle_delay_ms as f32 / 1000.0),
        ));
    if app.tracks.is_empty() {
        body = body.child(dim_label("未加载字幕轨"));
    } else {
        for (i, t) in app.tracks.iter().enumerate() {
            let active = app.sub_index == Some(i);
            let name = t.display_name();
            body = body.child(toggle_button(
                "set_sub_track",
                format!("{} · {}", if active { "●" } else { "○" }, name),
                active,
                cx.listener(move |this, _, _, cx| {
                    this.select_subtitle(Some(i));
                    cx.notify();
                }),
            ));
        }
        body = body.child(toggle_button(
            "set_sub_off",
            "关闭字幕轨",
            app.sub_index.is_none(),
            cx.listener(|this, _, _, cx| {
                this.select_subtitle(None);
                cx.notify();
            }),
        ));
    }
    body = body
        .child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(small_button(
                    "set_sub_prev",
                    "提前 0.5s",
                    cx.listener(|this, _, _, cx| {
                        this.nudge_subtitle_delay(-500);
                        cx.notify();
                    }),
                ))
                .child(small_button(
                    "set_sub_next",
                    "延后 0.5s",
                    cx.listener(|this, _, _, cx| {
                        this.nudge_subtitle_delay(500);
                        cx.notify();
                    }),
                ))
                .child(small_button(
                    "set_sub_load",
                    "加载字幕…",
                    cx.listener(|this, _, _, cx| {
                        this.open_dialog(DialogMode::OpenSubtitle);
                        cx.notify();
                    }),
                ))
                .child(small_button(
                    "set_sub_clear",
                    "卸载字幕",
                    cx.listener(|this, _, _, cx| {
                        this.clear_subtitles();
                        cx.notify();
                    }),
                )),
        )
        .child(divider());

    body = body
        .child(section_title("播放与常规"))
        .child(toggle_button(
            "set_hw",
            if app.settings.hw_decode { "硬件解码：开" } else { "硬件解码：关" },
            app.settings.hw_decode,
            cx.listener(|this, _, _, cx| {
                let on = !this.settings.hw_decode;
                this.set_hw(on);
                cx.notify();
            }),
        ))
        .child(toggle_button(
            "set_autosub",
            if app.settings.auto_load_subtitles { "自动加载字幕：开" } else { "自动加载字幕：关" },
            app.settings.auto_load_subtitles,
            cx.listener(|this, _, _, cx| {
                this.settings.auto_load_subtitles = !this.settings.auto_load_subtitles;
                cx.notify();
            }),
        ))
        .child(toggle_button(
            "set_scansub",
            if app.settings.scan_folder_subtitles { "扫描同目录字幕：开" } else { "扫描同目录字幕：关" },
            app.settings.scan_folder_subtitles,
            cx.listener(|this, _, _, cx| {
                this.settings.scan_folder_subtitles = !this.settings.scan_folder_subtitles;
                cx.notify();
            }),
        ))
        .child(toggle_button(
            "set_resume",
            if app.settings.resume_on_open { "续播上次位置：开" } else { "续播上次位置：关" },
            app.settings.resume_on_open,
            cx.listener(|this, _, _, cx| {
                this.settings.resume_on_open = !this.settings.resume_on_open;
                cx.notify();
            }),
        ))
        .child(toggle_button(
            "set_autonext",
            if app.settings.auto_play_next { "播放结束自动下一项：开" } else { "播放结束自动下一项：关" },
            app.settings.auto_play_next,
            cx.listener(|this, _, _, cx| {
                this.settings.auto_play_next = !this.settings.auto_play_next;
                cx.notify();
            }),
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .items_center()
                .child(small_button(
                    "set_loop",
                    format!("循环：{}", app.settings.loop_mode.label()),
                    cx.listener(|this, _, _, cx| {
                        let next = this.settings.loop_mode.next();
                        this.set_loop_mode(next);
                        cx.notify();
                    }),
                ))
                .child(small_button(
                    "set_zoom",
                    format!("缩放：{}", app.settings.zoom.label()),
                    cx.listener(|this, _, _, cx| {
                        let next = this.settings.zoom.next();
                        this.set_zoom(next);
                        cx.notify();
                    }),
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .items_center()
                .child(small_button(
                    "set_threads",
                    format!(
                        "解码线程：{}",
                        if app.settings.decoder_threads == 0 {
                            format!("自动({})", crate::config::resolve_threads(0))
                        } else {
                            app.settings.decoder_threads.to_string()
                        }
                    ),
                    cx.listener(|this, _, _, cx| {
                        this.settings.decoder_threads = match this.settings.decoder_threads {
                            0 => 2,
                            2 => 4,
                            4 => 8,
                            _ => 0,
                        };
                        cx.notify();
                    }),
                ))
                .child(small_button(
                    "set_rate",
                    format!("采样率：{}", if app.settings.output_sample_rate == 0 { "跟随设备".to_string() } else { format!("{} Hz", app.settings.output_sample_rate) }),
                    cx.listener(|this, _, _, cx| {
                        this.settings.output_sample_rate = match this.settings.output_sample_rate {
                            0 => 48_000,
                            48_000 => 44_100,
                            _ => 0,
                        };
                        this.toast("输出采样率将在下次启动时生效");
                        cx.notify();
                    }),
                )),
        )
        .child(dim_label("解码线程与采样率在重新打开文件 / 下次启动时生效。"));

    div()
        .absolute()
        .top(px(42.0))
        .right(px(12.0))
        .bottom(px(88.0))
        .w(px(388.0))
        .rounded_lg()
        .bg(c(PANEL))
        .border_1()
        .border_color(c(BORDER))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .px_3()
                .h(px(40.0))
                .border_b_1()
                .border_color(c(BORDER))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::BOLD)
                        .child("设置"),
                )
                .child(div().flex_1())
                .child(small_button(
                    "set_close",
                    "关闭",
                    cx.listener(|this, _, _, cx| {
                        this.save_state();
                        this.show_settings = false;
                        cx.notify();
                    }),
                )),
        )
        .child(body)
        .into_any_element()
}

// ----------------------------------------------------------- hotkeys / about
fn hotkeys_panel(app: &RsApp, cx: &mut Context<RsApp>) -> AnyElement {
    let mut body = div()
        .id("hotkeys_scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_3()
        .flex()
        .flex_col()
        .gap_1();
    for action in Action::all() {
        let combo = app
            .settings
            .hotkeys
            .combo_for(*action)
            .map(|c| c.display())
            .unwrap_or_else(|| "（未绑定）".to_string());
        let capturing = app.capture_hotkey == Some(*action);
        let text = if capturing {
            format!("按下新按键…  ({})", action.label())
        } else {
            format!("{}    [{}]", action.label(), combo)
        };
        body = body.child(
            div()
                .id(SharedString::from(format!("hk_{}", action.id())))
                .px_2()
                .py_1()
                .rounded_sm()
                .bg(c(if capturing { ACCENT_DIM } else { PANEL }))
                .hover(|s| s.bg(c(PANEL_HI)))
                .cursor_pointer()
                .text_size(px(12.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.capture_hotkey = Some(*action);
                    cx.notify();
                }))
                .child(SharedString::from(text)),
        );
    }
    div()
        .absolute()
        .top(px(60.0))
        .left(px(0.0))
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .w(px(480.0))
                .h(px(520.0))
                .rounded_lg()
                .bg(c(PANEL))
                .border_1()
                .border_color(c(BORDER))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .px_3()
                        .h(px(40.0))
                        .border_b_1()
                        .border_color(c(BORDER))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::BOLD)
                                .child("快捷键（点击一行后按下新按键）"),
                        )
                        .child(div().flex_1())
                        .child(small_button(
                            "hk_reset",
                            "恢复默认",
                            cx.listener(|this, _, _, cx| {
                                this.settings.hotkeys = HotkeyMap::default();
                                this.capture_hotkey = None;
                                cx.notify();
                            }),
                        ))
                        .child(small_button(
                            "hk_close",
                            "关闭",
                            cx.listener(|this, _, _, cx| {
                                this.capture_hotkey = None;
                                this.show_hotkeys = false;
                                cx.notify();
                            }),
                        )),
                )
                .child(body),
        )
        .into_any_element()
}

fn about_panel(cx: &mut Context<RsApp>) -> AnyElement {
    div()
        .absolute()
        .top(px(70.0))
        .left(px(0.0))
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .w(px(430.0))
                .rounded_lg()
                .bg(c(PANEL))
                .border_1()
                .border_color(c(BORDER))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::BOLD)
                        .child(format!("RS-player 播放器 {}", env!("CARGO_PKG_VERSION"))),
                )
                .child(label(format!("FFmpeg {}", crate::media::ffmpeg_version_string()), 12.0, MUTED))
                .child(label("Rust · GPUI (wgpu) · 本地音视频播放器", 12.0, MUTED))
                .child(divider())
                .child(label(
                    "许可：MIT OR Apache-2.0。界面使用 GPUI 渲染，图标以文字与几何控件绘制，无第三方图片素材。",
                    12.0,
                    TEXT,
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .child(small_button(
                            "about_close",
                            "关闭",
                            cx.listener(|this, _, _, cx| {
                                this.show_about = false;
                                cx.notify();
                            }),
                        )),
                ),
        )
        .into_any_element()
}

fn error_panel(app: &RsApp, cx: &mut Context<RsApp>) -> AnyElement {
    let msg = app.error.clone().unwrap_or_default();
    div()
        .absolute()
        .left(px(0.0))
        .top(px(0.0))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(0x000000).alpha(0.45))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .w(px(460.0))
                .rounded_lg()
                .bg(c(PANEL))
                .border_1()
                .border_color(c(DANGER))
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(c(DANGER))
                        .child("播放错误"),
                )
                .child(label(msg, 12.5, TEXT))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .child(small_button(
                            "err_close",
                            "关闭",
                            cx.listener(|this, _, _, cx| {
                                this.error = None;
                                cx.notify();
                            }),
                        )),
                ),
        )
        .into_any_element()
}

// ------------------------------------------------------------- file dialog
fn dialog_title(mode: DialogMode) -> &'static str {
    match mode {
        DialogMode::OpenMedia => "打开媒体文件",
        DialogMode::AddFiles => "添加文件到播放列表",
        DialogMode::AddFolder => "添加文件夹",
        DialogMode::OpenSubtitle => "加载字幕文件",
        DialogMode::SavePlaylist => "保存播放列表",
    }
}

fn dialog_confirm_label(mode: DialogMode) -> &'static str {
    match mode {
        DialogMode::OpenMedia => "打开",
        DialogMode::AddFiles => "添加",
        DialogMode::AddFolder => "添加当前文件夹",
        DialogMode::OpenSubtitle => "载入字幕",
        DialogMode::SavePlaylist => "保存",
    }
}

fn dialog_body(_app: &RsApp, d: &DialogState, cx: &mut Context<RsApp>) -> AnyElement {
    let mut list = div()
        .id("dialog_scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .border_1()
        .border_color(c(BORDER))
        .rounded_sm()
        .bg(c(0x0f1117))
        .flex()
        .flex_col();
    for (i, e) in d.entries.iter().enumerate() {
        let selected = d.selected == Some(i);
        let prefix = if e.is_dir { "📁 " } else { "    " };
        let suffix = if e.is_dir {
            "/".to_string()
        } else {
            format!("    {}", ui::human_size(e.size))
        };
        let text = format!("{}{}{}", prefix, e.name, suffix);
        list = list.child(
            div()
                .id(("dlg_item", i))
                .px_2()
                .py_1()
                .text_size(px(12.0))
                .bg(c(if selected { ACCENT_DIM } else { 0x0f1117 }))
                .hover(|s| s.bg(c(PANEL_HI)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dialog_select_entry(i);
                    cx.notify();
                }))
                .child(SharedString::from(text)),
        );
    }
    if d.entries.is_empty() {
        list = list.child(
            div()
                .p_3()
                .text_size(px(12.0))
                .text_color(c(MUTED))
                .child("此目录没有可显示的项目"),
        );
    }

    let mut footer = div().flex().flex_row().items_center().gap_2();
    if d.mode == DialogMode::AddFolder {
        footer = footer.child(button(
            "dlg_add_dir",
            "添加当前文件夹",
            true,
            cx.listener(|this, _, _, cx| {
                this.dialog_add_current_folder();
                cx.notify();
            }),
        ));
    } else {
        footer = footer.child(button(
            "dlg_confirm",
            dialog_confirm_label(d.mode),
            true,
            cx.listener(|this, _, _, cx| {
                this.dialog_confirm();
                cx.notify();
            }),
        ));
    }
    footer = footer
        .child(small_button(
            "dlg_mkdir",
            "添加当前文件夹",
            cx.listener(|this, _, _, cx| {
                this.dialog_add_current_folder();
                cx.notify();
            }),
        ))
        .child(div().flex_1())
        .child(button(
            "dlg_cancel",
            "取消",
            false,
            cx.listener(|this, _, _, cx| {
                this.dialog = None;
                cx.notify();
            }),
        ));

    div()
        .flex()
        .flex_col()
        .gap_2()
        .flex_1()
        .min_h_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(label(
                    format!("当前目录：{}", d.cwd.display()),
                    12.0,
                    MUTED,
                ))
                .child(div().flex_1())
                .child(small_button(
                    "dlg_up",
                    "上一级",
                    cx.listener(|this, _, _, cx| {
                        this.dialog_parent();
                        cx.notify();
                    }),
                ))
                .child(small_button(
                    "dlg_home",
                    "主目录",
                    cx.listener(|this, _, _, cx| {
                        this.dialog_home();
                        cx.notify();
                    }),
                )),
        )
        .child(
            div()
                .px_2()
                .py_2()
                .rounded_sm()
                .bg(c(0x0e1015))
                .border_1()
                .border_color(c(BORDER))
                .text_size(px(13.0))
                .text_color(c(if d.input.is_empty() { MUTED } else { TEXT }))
                .child(SharedString::from(if d.input.is_empty() {
                    "输入路径 / 文件名后回车，或点击下方项目…".to_string()
                } else {
                    d.input.clone()
                })),
        )
        .when(d.error.is_some(), |el| {
            el.child(label(
                d.error.clone().unwrap_or_default(),
                12.0,
                DANGER,
            ))
        })
        .child(list)
        .child(footer)
        .into_any_element()
}

fn dialog_panel(app: &RsApp, cx: &mut Context<RsApp>) -> AnyElement {
    let Some(d) = app.dialog.as_ref() else {
        return div().into_any_element();
    };
    div()
        .absolute()
        .left(px(0.0))
        .top(px(0.0))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(0x000000).alpha(0.5))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .w(px(660.0))
                .h(px(560.0))
                .rounded_lg()
                .bg(c(PANEL))
                .border_1()
                .border_color(c(BORDER))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .h(px(42.0))
                        .px_3()
                        .border_b_1()
                        .border_color(c(BORDER))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::BOLD)
                                .child(dialog_title(d.mode)),
                        )
                        .child(div().flex_1())
                        .child(small_button(
                            "dlg_close",
                            "关闭",
                            cx.listener(|this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            }),
                        )),
                )
                .child(div().flex_1().min_h_0().p_3().flex().flex_col().child(dialog_body(app, d, cx))),
        )
        .into_any_element()
}
