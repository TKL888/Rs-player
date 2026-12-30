//! RS-player — a native Linux local audio/video player written in Rust.
//!
//! Layout of the crate:
//!
//! * [`media`]  — libav demuxing, decoding, hardware acceleration, decode thread
//! * [`audio`]  — cpal output, 10-band EQ, pitch-preserving time stretch
//! * [`subtitle`] — SRT / ASS parsing and track discovery
//! * [`video`]  — CPU colour filter chain
//! * [`ui`]     — GPUI (wgpu) interface: transport bar, playlist, settings, overlays
//! * [`app`]    — state and the glue between the three above
//!
//! Command line:
//!
//! ```text
//! RS-player [FILE]            play FILE (or a .m3u playlist) on start
//! RS-player --selftest FILE   decode FILE headlessly and print a report
//! RS-player --version
//! RS-player --help
//! ```

mod app;
mod audio;
mod bench;
mod config;
mod formats;
mod history;
mod hotkeys;
mod instance;
mod media;
mod playlist;
mod screenshot;
mod selftest;
mod subtitle;
mod ui;
mod video;

use std::path::PathBuf;

use gpui::{px, size, AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions};
use gpui_platform::application;

const HELP: &str = "\
RS-player 播放器 — Linux 原生本地音视频播放器

用法:
  RS-player [文件]                启动并播放指定文件（或 .m3u 播放列表）
  RS-player --selftest <文件>     无界面解码自检（用于验证安装）
  RS-player --bench <文件>        无界面解码基准（延迟 / 吞吐 / CPU）
  RS-player --version             显示版本
  RS-player --help                显示本帮助

环境变量:
  RUST_LOG=RS_player=debug        详细日志
  RS_PLAYER_AV1_BACKEND=auto|dav1d|ffmpeg    AV1 解码后端（auto 优先原生 dav1d）
  RS_PLAYER_AV1_DECODER=ffmpeg|dav1d         FFmpeg 后端内部使用哪个 AV1 解码器
  RS_PLAYER_VIDEO_DECODER=<名字>             对所有视频流强制指定 libav 解码器
  XDG_CONFIG_HOME / XDG_DATA_HOME  配置与历史记录位置

快捷键:
  空格 播放/暂停   S 停止   ←/→ 快退/快进 10 秒  Shift+←/→ 30 秒
  上下 音量        M 静音   F 全屏               ] / [ 倍速
  Ctrl+O 打开      L 播放列表   Ctrl+S 截图      V 切换字幕
  C 显示/隐藏字幕  . / , 字幕延迟   Z 缩放       D 逐帧
  E 滤镜开关       Ctrl+Q 退出
";

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut file: Option<PathBuf> = None;
    let mut selftest = false;
    let mut bench = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return;
            }
            "--version" | "-V" => {
                println!("RS-player {}", env!("CARGO_PKG_VERSION"));
                println!("ffmpeg {}", media::ffmpeg_version_string());
                return;
            }
            "--selftest" => selftest = true,
            "--bench" => bench = true,
            other if other.starts_with('-') => {
                eprintln!("未知参数: {other}\n\n{HELP}");
                std::process::exit(2);
            }
            other => file = Some(PathBuf::from(other)),
        }
        i += 1;
    }

    if bench || selftest {
        let code = match file {
            Some(path) if bench => bench::run(&path),
            Some(path) => selftest::run(&path),
            None => {
                eprintln!("--bench / --selftest 需要一个媒体文件路径");
                2
            }
        };
        std::process::exit(code);
    }

    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!(
            "没有检测到图形会话（DISPLAY / WAYLAND_DISPLAY 均未设置）。\n\
             若只想验证解码链路，请使用: RS-player --selftest <文件>"
        );
        std::process::exit(3);
    }

    let settings = config::Settings::load();

    if settings.open_in_same_window {
        if let Some(path) = file.as_deref() {
            if instance::hand_off(path) {
                log::info!("已交给正在运行的窗口: {}", path.display());
                return;
            }
        }
    }

    let (instance_server, instance_rx) = match instance::Server::start() {
        Some((server, rx)) => (Some(server), Some(rx)),
        None => (None, None),
    };

    let win_w = settings.window_size[0].max(640.0);
    let win_h = settings.window_size[1].max(400.0);

    application().run(move |cx: &mut gpui::App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(win_w), px(win_h)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(640.0), px(400.0))),
            app_id: Some("rs-player".to_string()),
            ..Default::default()
        };
        let start_file = file.take();
        let rx = instance_rx;
        cx.open_window(options, move |window, cx| {
            let entity = cx.new(|cx| app::RsApp::new(window, cx));
            entity.update(cx, |app, cx| {
                if let Some(path) = start_file {
                    app.queue_startup_file(path);
                }
                if let Some(rx) = rx {
                    app.set_file_receiver(rx);
                }
                cx.notify();
            });
            entity
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    drop(instance_server);

    std::process::exit(0);
}
