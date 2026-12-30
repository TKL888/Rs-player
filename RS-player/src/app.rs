//! Application state: the glue between the GPUI interface, the decode engine
//! and the audio device.
//!
//! Everything that is not drawing lives here; the GPUI render code in
//! [`crate::ui`] is a pure function of this state. Hotkeys, menus and buttons
//! all converge on [`RsApp::perform`], so there is a single implementation of
//! every user-visible action.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, FocusHandle, KeyDownEvent, RenderImage, Task, Window};
use image::{Frame, RgbaImage};

use crate::audio::{AudioControl, AudioSink};
use crate::config::{resolve_threads, LoopMode, Settings, ZoomMode};
use crate::formats;
use crate::history::History;
use crate::hotkeys::{Action, Key, KeyCombo};
use crate::media::{
    set_hw_preference, spawn, Command, EngineConfig, Event, MediaInfo, PlayerHandle, PlayerState,
    Shared,
};
use crate::playlist::Playlist;
use crate::screenshot;
use crate::subtitle::{self, Track};
use crate::ui::{self, BarKind};
use crate::video::FilterChain;

/// One decoded frame waiting for its turn on screen.
pub(crate) struct Pending {
    pub(crate) pts_us: i64,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialogMode {
    OpenMedia,
    AddFiles,
    AddFolder,
    OpenSubtitle,
    SavePlaylist,
}

pub(crate) struct DialogEntry {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    pub(crate) size: u64,
}

pub(crate) struct DialogState {
    pub(crate) mode: DialogMode,
    pub(crate) cwd: PathBuf,
    pub(crate) entries: Vec<DialogEntry>,
    pub(crate) selected: Option<usize>,
    pub(crate) input: String,
    pub(crate) error: Option<String>,
}

pub(crate) struct OsdState {
    pub(crate) text: Option<String>,
    pub(crate) until: Instant,
}

impl OsdState {
    fn new() -> Self {
        Self {
            text: None,
            until: Instant::now(),
        }
    }
    pub(crate) fn active(&self) -> bool {
        self.text.is_some() && Instant::now() < self.until
    }
    pub(crate) fn show(&mut self, text: impl Into<String>) {
        self.text = Some(text.into());
        self.until = Instant::now() + Duration::from_millis(1600);
    }
    fn clear(&mut self) {
        self.text = None;
    }
}

pub struct RsApp {
    // ---- persisted
    pub(crate) settings: Settings,
    pub(crate) playlist: Playlist,
    pub(crate) history: History,

    // ---- playback
    pub(crate) player: Option<PlayerHandle>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) _audio_sink: Option<AudioSink>,
    pub(crate) audio_control: Option<AudioControl>,
    pub(crate) audio_note: String,
    pub(crate) info: Option<MediaInfo>,
    pub(crate) hw_active: bool,
    pub(crate) hw_label: String,

    // ---- picture
    /// Current frame ready for the GPU (BGRA bytes, owned by GPUI).
    pub(crate) frame: Option<(Arc<RenderImage>, usize, usize)>,
    /// Frames whose GPU atlas entry must be released in the next render.
    pub(crate) images_to_drop: Vec<Arc<RenderImage>>,
    pub(crate) queue: VecDeque<Pending>,
    pub(crate) filters: FilterChain,
    pub(crate) dropped_frames: u64,

    // ---- subtitles
    pub(crate) tracks: Vec<Track>,
    pub(crate) sub_index: Option<usize>,

    // ---- transient UI state
    pub(crate) osd: OsdState,
    pub(crate) dialog: Option<DialogState>,
    pub(crate) show_settings: bool,
    pub(crate) show_hotkeys: bool,
    pub(crate) show_about: bool,
    pub(crate) capture_hotkey: Option<Action>,
    pub(crate) active_bar: Option<BarKind>,
    pub(crate) dragging_seek: Option<f32>,
    /// Single click on the stage is deferred briefly so a double click can be
    /// recognised without first firing the single-click action.
    pending_stage_click: Option<Task<()>>,
    stage_click_generation: u64,
    pub(crate) fullscreen: bool,
    pub(crate) error: Option<String>,
    pub(crate) focus_handle: FocusHandle,

    // ---- window sync (applied in Render where a Window is available)
    pub(crate) title_cache: String,
    pub(crate) fullscreen_synced: bool,

    // ---- bookkeeping
    pub(crate) pending_resume: Option<f64>,
    pub(crate) last_autosave: Instant,
    last_notify: Instant,
    pub(crate) startup_file: Option<PathBuf>,
    pub(crate) file_rx: Option<Receiver<PathBuf>>,
}

impl RsApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut settings = Settings::load();
        settings.sanitize();
        set_hw_preference(settings.hw_decode);

        let history = History::load();
        let playlist = Playlist::new();
        let shared = Arc::new(Shared::new());
        shared
            .volume
            .store(settings.volume.to_bits(), Ordering::Relaxed);
        shared.muted.store(settings.muted, Ordering::Relaxed);
        shared
            .speed
            .store(settings.speed.to_bits(), Ordering::Relaxed);

        let (audio_sink, audio_handle, audio_note) =
            match AudioSink::open(settings.output_sample_rate, 2000, shared.audio_clock()) {
                Ok((sink, handle)) => {
                    let note = format!(
                        "{} @ {} Hz / {} ch",
                        sink.device_name, sink.rate, sink.control.channels
                    );
                    log::info!("音频输出: {note}");
                    (Some(sink), Some(handle), note)
                }
                Err(e) => {
                    log::warn!("音频输出不可用: {e:#}（仅视频播放）");
                    (None, None, format!("不可用：{e}"))
                }
            };

        let output_rate = audio_handle.as_ref().map(|h| h.rate()).unwrap_or(48_000);
        let cfg = EngineConfig {
            audio: audio_handle,
            output_rate,
            decoder_threads: resolve_threads(settings.decoder_threads),
        };
        let player = spawn(cfg, shared.clone());

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let fullscreen = settings.fullscreen && !cfg!(debug_assertions);

        let mut app = Self {
            info: None,
            hw_active: false,
            hw_label: if settings.hw_decode {
                "硬件解码（待打开文件）".to_string()
            } else {
                "软件解码".to_string()
            },
            audio_control: audio_sink.as_ref().map(|s| s.control.clone()),
            audio_note,
            _audio_sink: audio_sink,
            player: Some(player),
            shared,
            frame: None,
            images_to_drop: Vec::new(),
            queue: VecDeque::new(),
            filters: FilterChain::new(),
            dropped_frames: 0,
            tracks: Vec::new(),
            sub_index: None,
            osd: OsdState::new(),
            dialog: None,
            show_settings: false,
            show_hotkeys: false,
            show_about: false,
            capture_hotkey: None,
            active_bar: None,
            dragging_seek: None,
            pending_stage_click: None,
            stage_click_generation: 0,
            fullscreen,
            error: None,
            focus_handle,
            title_cache: String::new(),
            fullscreen_synced: false,
            pending_resume: None,
            last_autosave: Instant::now(),
            last_notify: Instant::now(),
            startup_file: None,
            file_rx: None,
            playlist,
            history,
            settings,
        };
        app.apply_eq();
        app.apply_mute();
        app.start_ticks(cx);
        app
    }

    /// Background timer: polls engine events/frames and repaints only while
    /// something is moving. Paused/idle windows drop to 12.5 Hz polling and do
    /// not request repaints at all unless state changed.
    fn start_ticks(&mut self, cx: &mut Context<Self>) {
        // A light poll (8 ms while playing, 80 ms while idle) keeps video
        // frames presented close to their PTS without busy-spinning. Repaints
        // are requested only when state changed or ~60 Hz for the progress bar,
        // so an idle player does not repaint at all.
        let shared = self.shared.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let playing = shared.state() == PlayerState::Playing;
                let wait = if playing {
                    Duration::from_millis(8)
                } else {
                    Duration::from_millis(80)
                };
                cx.background_executor().timer(wait).await;
                let res = this.update(cx, |app, cx| {
                    let changed = app.tick();
                    let now = Instant::now();
                    let notify = changed
                        || app.osd.active()
                        || app.dialog.is_some()
                        || (app.is_playing()
                            && now.duration_since(app.last_notify)
                                >= Duration::from_millis(16));
                    if notify {
                        app.last_notify = now;
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    // ---------------------------------------------------------------- queries

    pub fn queue_startup_file(&mut self, path: PathBuf) {
        self.startup_file = Some(path);
    }

    pub fn set_file_receiver(&mut self, rx: Receiver<PathBuf>) {
        self.file_rx = Some(rx);
    }

    pub fn position_secs(&self) -> f64 {
        self.shared.position_secs()
    }

    pub fn display_position_secs(&self) -> f64 {
        let dur = self.duration_secs();
        match self.dragging_seek {
            Some(f) => dur * f as f64,
            None => self.position_secs(),
        }
    }

    pub fn duration_secs(&self) -> f64 {
        let d = self.shared.duration_secs();
        if d > 0.0 {
            d
        } else {
            self.info.as_ref().map(|i| i.duration_secs).unwrap_or(0.0)
        }
    }

    pub fn buffered_secs(&self) -> f64 {
        self.shared.buffer_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    pub fn is_playing(&self) -> bool {
        self.shared.state() == PlayerState::Playing
    }

    pub fn has_media(&self) -> bool {
        self.info.is_some()
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.sub_index.and_then(|i| self.tracks.get(i))
    }

    pub fn title_text(&self) -> String {
        if let Some(info) = &self.info {
            if !info.title.is_empty() {
                return info.title.clone();
            }
            if let Some(name) = Path::new(&info.path).file_name() {
                return name.to_string_lossy().to_string();
            }
        }
        "未打开文件".to_string()
    }

    pub fn info_summary(&self) -> String {
        match &self.info {
            Some(i) => {
                let mut parts = Vec::new();
                if i.has_video {
                    parts.push(format!("{}×{} {}", i.width, i.height, i.video_codec));
                    if i.fps > 0.5 {
                        parts.push(format!("{:.0} fps", i.fps));
                    }
                }
                if i.has_audio {
                    parts.push(format!(
                        "{} {}ch {}Hz",
                        i.audio_codec, i.audio_channels, i.audio_rate
                    ));
                }
                if parts.is_empty() {
                    "无流信息".to_string()
                } else {
                    parts.join(" · ")
                }
            }
            None => String::new(),
        }
    }

    // --------------------------------------------------------------- messages

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.osd.show(msg);
    }

    // ---------------------------------------------------------------- ticking

    /// Poll the engine once. Returns true when UI state changed.
    pub(crate) fn tick(&mut self) -> bool {
        let mut changed = false;

        // Files handed over by a second launch.
        let mut incoming = Vec::new();
        if let Some(rx) = &self.file_rx {
            while let Ok(path) = rx.try_recv() {
                incoming.push(path);
            }
        }
        for path in incoming {
            self.open_path(path);
            changed = true;
        }
        if let Some(path) = self.startup_file.take() {
            self.open_path(path);
            changed = true;
        }

        // Engine events (processed one at a time; no per-tick Vec allocation).
        while let Some(event) = self.player.as_ref().and_then(|p| p.events.try_recv().ok()) {
            changed = true;
            match event {
                Event::Opened(info) => self.on_opened(info),
                Event::Ended => self.on_ended(),
                Event::Error(msg) => {
                    log::warn!("播放错误: {msg}");
                    self.error = Some(msg.clone());
                    self.toast(msg);
                }
                Event::HwStatus(on, label) => {
                    self.hw_active = on;
                    self.hw_label = label;
                }
                Event::FrameDropped => self.dropped_frames += 1,
            }
        }

        // Decoded frames from the engine.
        if let Some(player) = self.player.as_ref() {
            let pool = player.pool.clone();
            while let Some(f) = player.try_frame() {
                self.queue.push_back(Pending {
                    pts_us: f.pts_us,
                    width: f.width,
                    height: f.height,
                    data: f.data,
                });
                changed = true;
            }
            while self.queue.len() > 6 {
                if let Some(old) = self.queue.pop_front() {
                    pool.release(old.data);
                    self.shared.dropped.fetch_add(1, Ordering::Relaxed);
                }
                changed = true;
            }
        }

        if self.present() {
            changed = true;
        }

        if self.osd.text.is_some() && !self.osd.active() {
            self.osd.clear();
            changed = true;
        }

        if self.last_autosave.elapsed() >= Duration::from_secs(10) {
            self.last_autosave = Instant::now();
            self.save_state();
        }
        changed
    }

    /// Pick the newest frame whose timestamp is due and hand it to the GPU.
    fn present(&mut self) -> bool {
        let pos = self.shared.position_us.load(Ordering::Relaxed);
        let tolerance = 6_000;
        // Present the oldest due frame, not merely the newest one: when the UI
        // briefly runs behind, consecutive frames are shown on consecutive
        // paints instead of silently skipping the intermediate picture.
        let Some(front) = self.queue.front() else {
            return false;
        };
        if front.pts_us > pos + tolerance {
            return false;
        }
        let Some(f) = self.queue.pop_front() else {
            return false;
        };
        if pos - f.pts_us > 50_000 {
            self.shared.late_frames.fetch_add(1, Ordering::Relaxed);
        }
        let (w, h) = (f.width, f.height);
        let needed = w * h * 4;
        if w == 0 || h == 0 || f.data.len() < needed {
            self.recycle(f.data);
            return false;
        }
        let mut data = f.data;
        // Frames are BGRA already; run the optional filters in place.
        self.filters
            .apply(&self.settings.filters, &mut data, w, h);
        let Some(image) = RgbaImage::from_raw(w as u32, h as u32, data) else {
            return false;
        };
        let render = Arc::new(RenderImage::new(vec![Frame::new(image)]));
        if let Some((old, _, _)) = self.frame.take() {
            self.images_to_drop.push(old);
        }
        self.frame = Some((render, w, h));
        true
    }

    fn recycle(&self, buf: Vec<u8>) {
        if let Some(p) = self.player.as_ref() {
            p.pool.release(buf);
        }
    }

    fn on_opened(&mut self, info: MediaInfo) {
        let path = PathBuf::from(&info.path);
        self.playlist.set_duration(&path, info.duration_secs);
        self.history.record(&path, 0.0, info.duration_secs);
        if let Some(pos) = self.pending_resume.take() {
            if pos > 1.0 && (info.duration_secs <= 0.0 || pos < info.duration_secs - 1.0) {
                self.seek_to(pos);
                self.toast(format!("从 {} 继续播放", ui::format_time(pos)));
            }
        }
        self.info = Some(info);
    }

    fn on_ended(&mut self) {
        if let Some(info) = self.info.as_ref() {
            self.history.clear_position(Path::new(&info.path));
        }
        if self.settings.auto_play_next {
            if let Some(next) = self.playlist.next_after_end(self.settings.loop_mode) {
                self.start_item(next);
                return;
            }
        }
        self.toast("播放结束");
    }

    pub fn save_state(&mut self) {
        if let Some(info) = self.info.as_ref() {
            let pos = self.position_secs();
            self.history
                .touch(Path::new(&info.path), pos, info.duration_secs);
        }
        self.settings.save();
        self.history.save();
    }

    // --------------------------------------------------------------- commands

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if !self.has_media() {
            self.open_dialog(DialogMode::OpenMedia);
            cx.notify();
            return;
        }
        if let Some(p) = &self.player {
            p.send(Command::TogglePause);
        }
        let label = if self.is_playing() { "暂停" } else { "播放" };
        self.toast(label);
    }

    pub fn stop(&mut self) {
        if let Some(p) = &self.player {
            p.send(Command::Stop);
        }
        self.queue.clear();
        self.clear_frame();
        self.toast("停止");
    }

    fn clear_frame(&mut self) {
        if let Some((old, _, _)) = self.frame.take() {
            self.images_to_drop.push(old);
        }
    }

    pub fn seek_to(&mut self, secs: f64) {
        let dur = self.duration_secs();
        let target = if dur > 0.0 {
            secs.clamp(0.0, dur)
        } else {
            secs.max(0.0)
        };
        if let Some(p) = &self.player {
            p.send(Command::Seek((target * 1e6) as i64));
        }
        self.shared
            .position_us
            .store((target * 1e6) as i64, Ordering::Relaxed);
        self.queue.clear();
    }

    pub fn seek_rel(&mut self, delta: f64) {
        let target = (self.position_secs() + delta).max(0.0);
        self.seek_to(target);
    }

    pub fn set_volume(&mut self, v: f32) {
        let v = v.clamp(0.0, 1.0);
        self.settings.volume = v;
        self.shared.volume.store(v.to_bits(), Ordering::Relaxed);
        if let Some(c) = &self.audio_control {
            c.set_volume(v);
        }
    }

    pub fn nudge_volume(&mut self, delta: f32) {
        let v = (self.settings.volume + delta).clamp(0.0, 1.0);
        self.set_volume(v);
        self.toast(format!("音量 {:.0}%", v * 100.0));
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.settings.muted = !self.settings.muted;
        self.apply_mute();
        cx.notify();
    }

    pub fn apply_mute(&mut self) {
        let m = self.settings.muted;
        self.shared.muted.store(m, Ordering::Relaxed);
        if let Some(c) = &self.audio_control {
            c.set_mute(m);
        }
        if m {
            self.toast("静音");
        } else {
            self.toast(format!("音量 {:.0}%", self.settings.volume * 100.0));
        }
    }

    pub fn set_speed(&mut self, s: f32) {
        let s = s.clamp(0.25, 4.0);
        self.settings.speed = s;
        self.shared.speed.store(s.to_bits(), Ordering::Relaxed);
        if let Some(p) = &self.player {
            p.send(Command::SetSpeed(s));
        }
        self.toast(format!("倍速 {s:.2}x"));
    }

    pub fn nudge_speed(&mut self, dir: f32) {
        let presets = [0.25f32, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];
        let cur = self.settings.speed;
        let idx = presets
            .iter()
            .position(|p| (p - cur).abs() < 0.01)
            .unwrap_or(3);
        let next = if dir > 0.0 {
            (idx + 1).min(presets.len() - 1)
        } else {
            idx.saturating_sub(1)
        };
        self.set_speed(presets[next]);
    }

    pub fn apply_eq(&mut self) {
        if let Some(c) = &self.audio_control {
            c.set_eq(self.settings.eq_enabled, self.settings.eq_gains);
        }
    }

    pub fn apply_subtitle_visibility(&mut self) {
        if self.settings.subtitle_visible && self.sub_index.is_none() && !self.tracks.is_empty() {
            self.sub_index = Some(0);
        }
    }

    pub fn set_hw(&mut self, on: bool) {
        self.settings.hw_decode = on;
        set_hw_preference(on);
        self.hw_label = if on {
            "硬件解码（切换中）".to_string()
        } else {
            "软件解码".to_string()
        };
        if let Some(p) = &self.player {
            p.send(Command::SetHwDecode(on));
        }
        self.toast(if on {
            "硬件解码：开"
        } else {
            "硬件解码：关"
        });
    }

    pub fn toggle_fullscreen(&mut self, window: &mut Window) {
        self.fullscreen = !self.fullscreen;
        self.settings.fullscreen = self.fullscreen;
        window.toggle_fullscreen();
    }

    pub fn cycle_zoom(&mut self) {
        self.settings.zoom = self.settings.zoom.next();
        self.toast(format!("缩放：{}", self.settings.zoom.label()));
    }

    pub fn screenshot(&mut self) {
        let result = match self.frame.as_ref() {
            Some((img, w, h)) => {
                let bytes = img.as_bytes(0).unwrap_or(&[]);
                screenshot::save_png(
                    bytes,
                    *w,
                    *h,
                    self.settings.screenshot_dir.as_deref(),
                )
            }
            None => {
                self.toast("当前没有画面可截取");
                return;
            }
        };
        match result {
            Ok(path) => self.toast(format!("截图已保存：{}", path.display())),
            Err(e) => self.toast(format!("截图失败：{e:#}")),
        }
    }

    // ---- subtitles ---------------------------------------------------

    pub fn select_subtitle(&mut self, index: Option<usize>) {
        self.sub_index = index.filter(|i| *i < self.tracks.len());
        self.settings.subtitle_visible = self.sub_index.is_some();
    }

    pub fn cycle_subtitle(&mut self) {
        if self.tracks.is_empty() {
            self.open_dialog(DialogMode::OpenSubtitle);
            return;
        }
        let next = match self.sub_index {
            Some(i) => (i + 1) % (self.tracks.len() + 1),
            None => 0,
        };
        if next == self.tracks.len() {
            self.sub_index = None;
            self.settings.subtitle_visible = false;
            self.toast("字幕：关闭");
        } else {
            self.sub_index = Some(next);
            self.settings.subtitle_visible = true;
            let name = self.tracks[next].display_name();
            self.toast(format!("字幕：{name}"));
        }
    }

    pub fn clear_subtitles(&mut self) {
        self.tracks.clear();
        self.sub_index = None;
    }

    pub fn nudge_subtitle_delay(&mut self, delta_ms: i32) {
        self.settings.subtitle_delay_ms =
            (self.settings.subtitle_delay_ms + delta_ms).clamp(-60_000, 60_000);
        let v = self.settings.subtitle_delay_ms;
        self.toast(format!("字幕延迟 {:+.1}s", v as f32 / 1000.0));
    }

    pub fn add_subtitle_file(&mut self, path: PathBuf) {
        match Track::load(&path) {
            Ok(track) => {
                let name = track.display_name();
                self.tracks.push(track);
                self.sub_index = Some(self.tracks.len() - 1);
                self.settings.subtitle_visible = true;
                self.toast(format!("已加载字幕：{name}"));
            }
            Err(e) => self.toast(format!("字幕加载失败：{e}")),
        }
    }

    // ---- opening media ------------------------------------------------

    pub fn open_path(&mut self, path: PathBuf) {
        if formats::is_playlist(&path) {
            match self.playlist.load_m3u(&path) {
                Ok(n) => {
                    self.toast(format!("已导入播放列表，共 {n} 项"));
                    if self.playlist.current.is_none() && !self.playlist.is_empty() {
                        self.play_index(0);
                    }
                }
                Err(e) => self.toast(format!("导入失败：{e:#}")),
            }
            return;
        }
        if formats::is_subtitle(&path) {
            self.add_subtitle_file(path);
            return;
        }
        if !formats::is_media(&path) {
            self.toast(format!("不支持的文件类型：{}", path.display()));
            return;
        }
        let idx = match self.playlist.items.iter().position(|i| i.path == path) {
            Some(i) => i,
            None => {
                self.playlist.add_files(vec![path.clone()]);
                self.playlist.items.len().saturating_sub(1)
            }
        };
        self.playlist.current = Some(idx);
        self.start_item(path);
    }

    pub fn start_item(&mut self, path: PathBuf) {
        log::info!("打开: {}", path.display());
        self.osd.clear();
        self.queue.clear();
        self.clear_frame();
        self.tracks.clear();
        self.sub_index = None;
        self.error = None;

        if self.settings.auto_load_subtitles {
            let found = subtitle::discover(&path, self.settings.scan_folder_subtitles);
            for p in found.into_iter().take(6) {
                match Track::load(&p) {
                    Ok(t) => self.tracks.push(t),
                    Err(e) => log::warn!("跳过字幕 {}: {e}", p.display()),
                }
            }
            self.sub_index = if self.tracks.is_empty() {
                None
            } else {
                Some(0)
            };
            if !self.tracks.is_empty() {
                self.toast(format!("自动加载 {} 个字幕轨道", self.tracks.len()));
            }
        }

        self.pending_resume = if self.settings.resume_on_open {
            self.history.position_for(&path)
        } else {
            None
        };
        if let Some(dir) = path.parent() {
            self.settings.note_recent_dir(dir);
        }
        if let Some(p) = &self.player {
            p.send(Command::Open(path));
        }
    }

    pub fn play_index(&mut self, idx: usize) {
        if let Some(path) = self.playlist.select(idx) {
            self.start_item(path);
        }
    }

    pub fn next_track(&mut self) {
        if let Some(path) = self.playlist.step(1) {
            self.start_item(path);
        }
    }

    pub fn prev_track(&mut self) {
        if let Some(path) = self.playlist.step(-1) {
            self.start_item(path);
        }
    }

    // ---- dialogs ------------------------------------------------------

    pub fn open_dialog(&mut self, mode: DialogMode) {
        let start = self
            .playlist
            .current_path()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| self.settings.recent_dirs.first().cloned())
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let mut dialog = DialogState {
            mode,
            cwd: start,
            entries: Vec::new(),
            selected: None,
            input: String::new(),
            error: None,
        };
        reload_dialog(&mut dialog);
        if mode == DialogMode::SavePlaylist {
            dialog.input = "rs-player-playlist.m3u".to_string();
        }
        self.dialog = Some(dialog);
    }

    fn accept_dialog_path(&mut self, path: PathBuf, mode: DialogMode) -> bool {
        match mode {
            DialogMode::OpenMedia => {
                self.dialog = None;
                self.open_path(path);
            }
            DialogMode::AddFiles => {
                self.dialog = None;
                let n = self.playlist.add_files(vec![path]);
                self.toast(format!("已添加 {n} 项"));
            }
            DialogMode::OpenSubtitle => {
                self.dialog = None;
                self.add_subtitle_file(path);
            }
            DialogMode::AddFolder => {
                let dir = if path.is_dir() {
                    path
                } else {
                    path.parent().map(Path::to_path_buf).unwrap_or_default()
                };
                let n = self.playlist.add_folder(&dir);
                self.dialog = None;
                self.toast(format!("从文件夹添加 {n} 项"));
            }
            DialogMode::SavePlaylist => {
                self.dialog = None;
                match self.playlist.save_m3u(&path) {
                    Ok(()) => self.toast(format!("已保存：{}", path.display())),
                    Err(e) => self.toast(format!("保存失败：{e:#}")),
                }
            }
        }
        true
    }

    pub(crate) fn dialog_confirm(&mut self) {
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        let mode = dialog.mode;
        let text = dialog.input.trim().to_string();
        if !text.is_empty() {
            let mut p = PathBuf::from(&text);
            if !p.is_absolute() {
                p = dialog.cwd.join(p);
            }
            if p.is_dir() {
                dialog.cwd = p;
                dialog.input.clear();
                dialog.selected = None;
                dialog.error = None;
                reload_dialog(dialog);
                return;
            }
            if p.is_file() || mode == DialogMode::SavePlaylist {
                if mode == DialogMode::SavePlaylist && p.extension().is_none() {
                    p.set_extension("m3u");
                }
                self.accept_dialog_path(p, mode);
                return;
            }
            dialog.error = Some(format!("路径不存在：{}", p.display()));
            return;
        }
        if let Some(i) = dialog.selected {
            if let Some(entry) = dialog.entries.get(i) {
                let path = entry.path.clone();
                if entry.is_dir {
                    dialog.cwd = path;
                    dialog.selected = None;
                    dialog.input.clear();
                    dialog.error = None;
                    reload_dialog(dialog);
                } else {
                    self.accept_dialog_path(path, mode);
                }
            }
        }
    }

    pub(crate) fn dialog_navigate(&mut self, dir: PathBuf) {
        if let Some(d) = self.dialog.as_mut() {
            d.cwd = dir;
            d.input.clear();
            d.selected = None;
            d.error = None;
            reload_dialog(d);
        }
    }

    pub(crate) fn dialog_parent(&mut self) {
        let parent = self.dialog.as_ref().and_then(|d| d.cwd.parent().map(Path::to_path_buf));
        if let Some(p) = parent {
            self.dialog_navigate(p);
        }
    }

    pub(crate) fn dialog_home(&mut self) {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            self.dialog_navigate(home);
        }
    }

    pub(crate) fn dialog_select_entry(&mut self, idx: usize) {
        let clicked = self
            .dialog
            .as_ref()
            .and_then(|d| d.entries.get(idx).map(|e| (e.path.clone(), e.is_dir)));
        match clicked {
            Some((path, true)) => self.dialog_navigate(path),
            Some((path, false)) => {
                if let Some(d) = self.dialog.as_mut() {
                    d.selected = Some(idx);
                    d.input = path.display().to_string();
                    d.error = None;
                }
            }
            None => {}
        }
    }

    pub(crate) fn dialog_add_current_folder(&mut self) {
        let Some(dir) = self.dialog.as_ref().map(|d| d.cwd.clone()) else {
            return;
        };
        let n = self.playlist.add_folder(&dir);
        self.dialog = None;
        self.toast(format!("从文件夹添加 {n} 项"));
    }

    fn dialog_key(&mut self, ev: &KeyDownEvent) {
        let ks = &ev.keystroke;
        if ks.key.eq_ignore_ascii_case("escape") {
            self.dialog = None;
            return;
        }
        if ks.key.eq_ignore_ascii_case("enter") {
            self.dialog_confirm();
            return;
        }
        if ks.key.eq_ignore_ascii_case("backspace") {
            if let Some(d) = self.dialog.as_mut() {
                d.input.pop();
                d.selected = None;
                d.error = None;
            }
            return;
        }
        if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
            return;
        }
        let ch = ks
            .key_char
            .clone()
            .or_else(|| if ks.key.chars().count() == 1 { Some(ks.key.clone()) } else { None });
        if let Some(ch) = ch {
            if let Some(d) = self.dialog.as_mut() {
                d.input.push_str(&ch);
                d.selected = None;
                d.error = None;
            }
        }
    }

    // ---- actions ------------------------------------------------------

    pub fn perform(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::PlayPause => self.toggle_play(cx),
            Action::Stop => self.stop(),
            Action::SeekBack5 => self.seek_rel(-10.0),
            Action::SeekForward5 => self.seek_rel(10.0),
            Action::SeekBack30 => self.seek_rel(-30.0),
            Action::SeekForward30 => self.seek_rel(30.0),
            Action::VolumeUp => self.nudge_volume(0.05),
            Action::VolumeDown => self.nudge_volume(-0.05),
            Action::Mute => {
                self.settings.muted = !self.settings.muted;
                self.apply_mute();
            }
            Action::Fullscreen => self.toggle_fullscreen(window),
            Action::OpenFile => self.open_dialog(DialogMode::OpenMedia),
            Action::TogglePlaylist => {
                self.settings.show_playlist = !self.settings.show_playlist;
            }
            Action::Screenshot => self.screenshot(),
            Action::SpeedUp => self.nudge_speed(1.0),
            Action::SpeedDown => self.nudge_speed(-1.0),
            Action::SpeedReset => self.set_speed(1.0),
            Action::NextTrack => self.next_track(),
            Action::PrevTrack => self.prev_track(),
            Action::SubtitleNext => self.cycle_subtitle(),
            Action::SubtitleToggle => {
                self.settings.subtitle_visible = !self.settings.subtitle_visible;
                self.apply_subtitle_visibility();
                let on = self.settings.subtitle_visible;
                self.toast(if on {
                    "字幕：显示"
                } else {
                    "字幕：隐藏"
                });
            }
            Action::SubtitleDelayUp => self.nudge_subtitle_delay(500),
            Action::SubtitleDelayDown => self.nudge_subtitle_delay(-500),
            Action::ZoomCycle => self.cycle_zoom(),
            Action::FrameStep => self.frame_step(),
            Action::ToggleFilters => {
                if self.settings.filters.is_identity() {
                    self.settings.filters.brightness = 1.1;
                    self.toast("滤镜：开");
                } else {
                    self.settings.filters.reset();
                    self.toast("滤镜：关");
                }
            }
            Action::Quit => {
                self.save_state();
                if let Some(mut p) = self.player.take() {
                    p.shutdown();
                }
                cx.quit();
            }
        }
    }

    fn frame_step(&mut self) {
        let fps = self
            .info
            .as_ref()
            .map(|i| i.fps)
            .filter(|f| *f > 1.0)
            .unwrap_or(25.0);
        if self.is_playing() {
            if let Some(p) = &self.player {
                p.send(Command::TogglePause);
            }
        }
        let target = self.position_secs() + 1.0 / fps;
        self.seek_to(target);
        self.toast(format!("逐帧 {}", ui::format_time(target)));
    }

    // ---- dragging bars ------------------------------------------------

    pub fn bar_start(&mut self, kind: BarKind) {
        self.active_bar = Some(kind);
    }

    pub fn bar_active(&self) -> Option<BarKind> {
        self.active_bar
    }

    pub fn bar_set(&mut self, kind: BarKind, frac: f32) {
        let f = frac.clamp(0.0, 1.0);
        match kind {
            BarKind::Seek => self.dragging_seek = Some(f),
            BarKind::Volume => self.set_volume(f),
            BarKind::Eq(i) => {
                if i < 10 {
                    self.settings.eq_gains[i] = -24.0 + 48.0 * f;
                    self.apply_eq();
                }
            }
            BarKind::Brightness => self.settings.filters.brightness = f * 2.0,
            BarKind::Contrast => self.settings.filters.contrast = f * 2.0,
            BarKind::Saturation => self.settings.filters.saturation = f * 2.0,
            BarKind::Sharpen => self.settings.filters.sharpen = f * 2.0,
            BarKind::Grayscale => self.settings.filters.grayscale = f,
            BarKind::Gamma => self.settings.filters.gamma = 0.5 + 1.5 * f,
            BarKind::FontScale => self.settings.subtitle_font_scale = 0.5 + 2.5 * f,
            BarKind::SubtitleDelay => {
                self.settings.subtitle_delay_ms = ((f * 2.0 - 1.0) * 60_000.0) as i32;
            }
        }
    }

    pub fn bar_end(&mut self, kind: BarKind) {
        if kind == BarKind::Seek {
            if let Some(f) = self.dragging_seek.take() {
                let target = self.duration_secs() * f as f64;
                self.seek_to(target);
            }
        }
        if self.active_bar == Some(kind) {
            self.active_bar = None;
        }
    }

    pub fn bar_frac(&self, kind: BarKind) -> f32 {
        match kind {
            BarKind::Seek => {
                if let Some(f) = self.dragging_seek {
                    return f;
                }
                let dur = self.duration_secs();
                if dur > 0.0 {
                    (self.position_secs() / dur).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                }
            }
            BarKind::Volume => self.settings.volume.clamp(0.0, 1.0),
            BarKind::Eq(i) => {
                ((self.settings.eq_gains.get(i).copied().unwrap_or(0.0) + 24.0) / 48.0)
                    .clamp(0.0, 1.0)
            }
            BarKind::Brightness => (self.settings.filters.brightness / 2.0).clamp(0.0, 1.0),
            BarKind::Contrast => (self.settings.filters.contrast / 2.0).clamp(0.0, 1.0),
            BarKind::Saturation => (self.settings.filters.saturation / 2.0).clamp(0.0, 1.0),
            BarKind::Sharpen => (self.settings.filters.sharpen / 2.0).clamp(0.0, 1.0),
            BarKind::Grayscale => self.settings.filters.grayscale.clamp(0.0, 1.0),
            BarKind::Gamma => ((self.settings.filters.gamma - 0.5) / 1.5).clamp(0.0, 1.0),
            BarKind::FontScale => {
                ((self.settings.subtitle_font_scale - 0.5) / 2.5).clamp(0.0, 1.0)
            }
            BarKind::SubtitleDelay => {
                (self.settings.subtitle_delay_ms as f32 / 60_000.0 + 1.0) * 0.5
            }
        }
    }

    // ---- events -------------------------------------------------------

    pub fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if self.dialog.is_some() {
            self.dialog_key(ev);
            cx.notify();
            return;
        }
        if let Some(action) = self.capture_hotkey {
            if ks.key.eq_ignore_ascii_case("escape") {
                self.capture_hotkey = None;
                self.toast("已取消");
                cx.notify();
                return;
            }
            if let Some(k) = Key::from_gpui(&ks.key) {
                let combo = KeyCombo::with_mods(
                    k,
                    ks.modifiers.control,
                    ks.modifiers.alt,
                    ks.modifiers.shift,
                );
                self.settings.hotkeys.set(action, combo);
                self.capture_hotkey = None;
                self.toast(format!("{} → {}", action.label(), combo.display()));
                cx.notify();
            }
            return;
        }
        if ks.key.eq_ignore_ascii_case("escape") {
            if self.show_settings || self.show_hotkeys || self.show_about || self.error.is_some() {
                self.show_settings = false;
                self.show_hotkeys = false;
                self.show_about = false;
                self.error = None;
                cx.notify();
                return;
            }
            if self.fullscreen {
                self.toggle_fullscreen(window);
                cx.notify();
                return;
            }
        }
        if let Some(key) = Key::from_gpui(&ks.key) {
            if let Some(action) = self.settings.hotkeys.resolve(
                key,
                ks.modifiers.control,
                ks.modifiers.alt,
                ks.modifiers.shift,
            ) {
                self.perform(action, window, cx);
                cx.notify();
            }
        }
    }

    pub fn on_paths_dropped(
        &mut self,
        paths: &gpui::ExternalPaths,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut added = 0usize;
        let mut first = None;
        for path in paths.paths() {
            let path = path.clone();
            if formats::is_subtitle(&path) {
                self.add_subtitle_file(path);
            } else if formats::is_playlist(&path) {
                if let Ok(n) = self.playlist.load_m3u(&path) {
                    added += n;
                }
            } else if formats::is_media(&path) {
                if first.is_none() {
                    first = Some(path.clone());
                }
                if self.playlist.add_files(vec![path]) > 0 {
                    added += 1;
                }
            }
        }
        if let Some(path) = first {
            // Dropping a media file always starts it immediately, even while
            // another video is playing; extra files stay in the playlist.
            self.playlist.current = self
                .playlist
                .items
                .iter()
                .position(|i| i.path == path)
                .or(self.playlist.current);
            self.start_item(path);
        } else if added > 0 {
            self.toast(format!("已添加 {added} 项到播放列表"));
        }
        cx.notify();
    }

    pub fn on_stage_click(
        &mut self,
        ev: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clicks = match ev {
            gpui::ClickEvent::Mouse(m) => m.down.click_count,
            gpui::ClickEvent::Touch(t) => t.tap_count,
            gpui::ClickEvent::Keyboard(_) => 1,
        };
        if clicks == 2 {
            // Cancel the deferred single click and toggle fullscreen only.
            self.pending_stage_click = None;
            self.stage_click_generation = self.stage_click_generation.wrapping_add(1);
            self.toggle_fullscreen(window);
            cx.notify();
            return;
        }
        if clicks > 2 {
            // Part of the same rapid click burst: do not act again.
            return;
        }
        // Wait out the double-click interval before treating it as a single
        // click (play/pause, or opening a file when nothing is loaded).
        let generation = self.stage_click_generation.wrapping_add(1);
        self.stage_click_generation = generation;
        self.pending_stage_click = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.stage_click_generation != generation {
                    return;
                }
                app.toggle_play(cx);
                cx.notify();
            });
        }));
    }

    pub fn sync_window(&mut self, window: &mut Window) {
        for img in self.images_to_drop.drain(..) {
            let _ = window.drop_image(img);
        }
        if !self.fullscreen_synced {
            self.fullscreen_synced = true;
            if self.fullscreen && !window.is_fullscreen() {
                window.toggle_fullscreen();
            }
        }
        let title = format!("{} — RS-player", self.title_text());
        if title != self.title_cache {
            self.title_cache = title.clone();
            window.set_window_title(&title);
        }
    }
}

/// Refresh a dialog's directory listing.
fn reload_dialog(dialog: &mut DialogState) {
    let mut entries = Vec::new();
    match std::fs::read_dir(&dialog.cwd) {
        Ok(rd) => {
            for entry in rd.flatten() {
                let path = entry.path();
                let is_dir = path.is_dir();
                let name = entry.file_name().to_string_lossy().to_string();
                if !is_dir && !formats::is_media(&path) && !formats::is_subtitle(&path) {
                    // Keep playlists visible too.
                    if !formats::is_playlist(&path) {
                        continue;
                    }
                }
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                entries.push(DialogEntry {
                    path,
                    name,
                    is_dir,
                    size,
                });
            }
            entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        Err(e) => {
            dialog.error = Some(format!("无法读取目录: {e}"));
        }
    }
    dialog.entries = entries;
}

/// Toggle helper used by the UI for mutually exclusive overlays.
impl RsApp {
    pub(crate) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.show_settings = !self.show_settings;
        if self.show_settings {
            self.show_about = false;
            self.show_hotkeys = false;
        }
        cx.notify();
    }

    pub(crate) fn toggle_hotkeys(&mut self, cx: &mut Context<Self>) {
        self.show_hotkeys = !self.show_hotkeys;
        if self.show_hotkeys {
            self.show_about = false;
            self.show_settings = false;
        }
        cx.notify();
    }

    pub(crate) fn toggle_about(&mut self, cx: &mut Context<Self>) {
        self.show_about = !self.show_about;
        if self.show_about {
            self.show_settings = false;
            self.show_hotkeys = false;
        }
        cx.notify();
    }

    /// Cycle helper used by the settings panel.
    pub(crate) fn set_loop_mode(&mut self, mode: LoopMode) {
        self.settings.loop_mode = mode;
    }

    pub(crate) fn set_zoom(&mut self, mode: ZoomMode) {
        self.settings.zoom = mode;
    }
}

impl Drop for RsApp {
    fn drop(&mut self) {
        self.save_state();
        if let Some(mut p) = self.player.take() {
            p.shutdown();
        }
    }
}
