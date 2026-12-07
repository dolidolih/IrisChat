#![allow(clippy::type_complexity)]

mod allocator;
mod assets;
mod images;
mod markdown;
mod state;
mod theme;
mod ui;

use crate::allocator::configure_allocator;
use crate::assets::AppAssets;
use crate::ui::app::{IrisChatApp, register_keybindings};
use clap::Parser;
use gpui_kit::{
    AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use irischat_core::backend::{BackendEvent, UiCommand, spawn_backend};
use irischat_core::cli::{self, Cli};
use irischat_core::config::{AppConfig, normalize_base_url};
use std::io::Write;
use tracing::{error, info};

fn main() {
    configure_allocator();

    let mut parsed = Cli::parse();
    if let Some(command) = parsed.command.take() {
        if let Err(err) = cli::run(parsed, command) {
            eprintln!("오류: {err:#}");
            std::process::exit(1);
        }
        return;
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("irischat=info,warn")),
        )
        .init();

    install_panic_hook();

    let mut config = AppConfig::load();
    if let Some(url_override) = parsed
        .url
        .as_deref()
        .map(normalize_base_url)
        .filter(|u| !u.is_empty())
    {
        config.iris_url = url_override;
    }

    info!(
        "Starting IrisChat GPUI v{} (iris_url={:?})",
        env!("CARGO_PKG_VERSION"),
        config.iris_url
    );

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        .enable_all()
        .build()
        .expect("Failed to initialize Tokio runtime");

    let (cmd_tx, cmd_rx) = async_channel::unbounded::<UiCommand>();
    let (event_tx, event_rx) = async_channel::unbounded::<BackendEvent>();

    spawn_backend(&rt, &config, cmd_rx, event_tx);

    // Keep Tokio runtime alive for the entire lifetime of the GPUI app loop
    let _rt_guard = rt;

    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            register_keybindings(cx);

            let bounds = Bounds::centered(None, size(px(1140.), px(780.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("IrisChat".into()),
                    ..Default::default()
                }),
                app_id: Some(irischat_core::config::APP_ID.to_string()),
                window_min_size: Some(size(px(340.), px(460.))),
                ..Default::default()
            };

            let cfg = config.clone();
            let tx = cmd_tx.clone();
            let rx = event_rx.clone();

            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| IrisChatApp::new(cfg, tx, rx, window, cx))
            })
            .detach_and_log_err(cx);

            cx.activate(true);
        });
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let crash_path = AppConfig::cache_dir().join("crash.log");
        if let Some(parent) = crash_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_path)
        {
            let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            let _ = writeln!(file, "[{now}] PANIC: {info}");
        }
        error!("IrisChat panic logged to {:?}: {info}", crash_path);
        default_hook(info);
    }));
}
