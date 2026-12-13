#![allow(clippy::type_complexity)]

mod allocator;
mod assets;
mod images;
mod markdown;
mod state;
mod theme;
mod ui;

use crate::allocator::configure_allocator;
use crate::theme::{DEFAULT_MONO_FAMILIES, DEFAULT_SANS_FAMILIES};
use crate::ui::app::{IrisChatApp, apply_demo_scene, apply_demo_settings_scene};
use clap::Parser;
use irischat_core::backend::{BackendEvent, UiCommand, spawn_backend};
use irischat_core::cli::{self, Cli};
use irischat_core::config::{APP_ID, AppConfig, normalize_base_url};
use rune::AppSpec;
use std::io::Write;
use tracing::{error, info};

fn main() {
    configure_allocator();

    let raw_args: Vec<String> = std::env::args().collect();
    let is_rune_tooling = raw_args.iter().skip(1).any(|a| {
        matches!(
            a.as_str(),
            "--snap"
                | "--scene"
                | "--tree"
                | "--size"
                | "--script"
                | "--list-scenes"
                | "--list-windows"
                | "--window"
        )
    });

    let mut url_override: Option<String> = None;
    if !is_rune_tooling {
        let mut parsed = Cli::parse();
        if let Some(command) = parsed.command.take() {
            if let Err(err) = cli::run(parsed, command) {
                eprintln!("오류: {err:#}");
                std::process::exit(1);
            }
            return;
        }
        url_override = parsed
            .url
            .as_deref()
            .map(normalize_base_url)
            .filter(|u| !u.is_empty());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("irischat=info,warn")),
        )
        .init();

    install_panic_hook();

    let mut config = AppConfig::load();
    if let Some(url) = url_override {
        config.iris_url = url;
    }

    info!(
        "Starting IrisChat Rune v{} (iris_url={:?})",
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

    if !is_rune_tooling {
        spawn_backend(&rt, &config, cmd_rx, event_tx);
    }

    let rt_handle = rt.handle().clone();
    // Keep Tokio runtime alive for the entire lifetime of the Rune app loop.
    let _rt_guard = rt;

    let mut spec = AppSpec::without_init("IrisChat", (1140.0, 780.0), IrisChatApp::view);
    spec.min_size = Some((340.0, 460.0));
    spec.families = (DEFAULT_SANS_FAMILIES, DEFAULT_MONO_FAMILIES);
    spec.setup = Some(IrisChatApp::setup);
    spec.poll = Some(IrisChatApp::poll);
    spec.scenes = &[
        ("demo", apply_demo_scene),
        ("demo-settings", apply_demo_settings_scene),
    ];

    let mut app = spec
        .with_init(move || IrisChatApp::new(config, cmd_tx, event_rx, rt_handle))
        .app_id(APP_ID)
        .on_key_capture(IrisChatApp::on_key_capture)
        .on_window_event(IrisChatApp::on_window_event);

    if !is_rune_tooling {
        // Prevent Rune's internal arg parser from tripping on irischat's `--url` flag.
        app = app.args(raw_args.into_iter().take(1));
    }

    app.run();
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
