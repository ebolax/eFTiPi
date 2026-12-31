//! eFTiPi – a fast, native SFTP, FTP(S), WebDAV and S3 client.

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
compile_error!("eFTiPi requires macOS on Apple Silicon (aarch64-apple-darwin).");

mod app;
mod compare;
mod config;
mod format;
mod icons;
mod import;
mod local;
mod native_menu;
mod pane;
mod prompt;
mod secrets;
mod session;
mod site_manager;
mod theme;
mod transfers;

use std::fs::{self, File};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use config::Paths;
use tracing::{error, info, warn};
use tracing_subscriber::{EnvFilter, fmt, prelude::*};

fn main() -> anyhow::Result<()> {
    let paths = Paths::detect();
    init_logging(paths.as_ref());
    info!(version = env!("CARGO_PKG_VERSION"), "starting eFTiPi");
    let started = Arc::new(AtomicBool::new(false));
    let result = run(eframe::Renderer::Wgpu, paths.clone(), &started).or_else(|e| {
        if started.load(Ordering::SeqCst) {
            return Err(e);
        }
        warn!("wgpu renderer failed ({e}), falling back to OpenGL");
        run(eframe::Renderer::Glow, paths.clone(), &started)
    });
    if let Err(e) = &result {
        report_error(&format!("eFTiPi could not open its window: {e}"));
    }
    result.map_err(|e| anyhow::anyhow!("{e}"))
}

fn report_error(text: &str) {
    error!("{text}");
    eprintln!("eftipi: {text}");
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("eFTiPi")
        .set_description(text)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

fn run(
    renderer: eframe::Renderer,
    paths: Option<Paths>,
    started: &Arc<AtomicBool>,
) -> eframe::Result {
    let started = started.clone();
    let options = eframe::NativeOptions {
        renderer,
        viewport: egui::ViewportBuilder::default()
            .with_title("eFTiPi")
            .with_app_id("eftipi")
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([760.0, 480.0])
            .with_drag_and_drop(true)
            // An empty icon tells eframe to preserve the native bundle icon.
            .with_icon(egui::IconData::default()),
        persistence_path: paths.as_ref().map(|p| p.data_dir.join("ui.ron")),
        ..Default::default()
    };
    eframe::run_native(
        "eftipi",
        options,
        Box::new(move |cc| {
            set_unbundled_icon();
            native_menu::install(&cc.egui_ctx);
            started.store(true, Ordering::SeqCst);
            Ok(Box::new(app::App::new(cc, paths)))
        }),
    )
}

const APP_ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.png"));

fn set_unbundled_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::{NSBundle, NSData};

    if NSBundle::mainBundle().bundleIdentifier().is_some() {
        return;
    }
    let mtm = MainThreadMarker::new().expect("the UI runs on the main thread");
    let icon = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(APP_ICON))
        .expect("valid app icon");
    // SAFETY: AppKit receives a non-null, owned image on the main thread.
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&icon)) };
}

/// Logs to stderr and to `<data dir>/logs/eftipi.log`. `RUST_LOG`
/// overrides the filter.
fn init_logging(paths: Option<&Paths>) {
    let filter = || {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| {
            EnvFilter::new("info,wgpu=warn,naga=warn,eframe=warn,russh=warn,russh_sftp=warn")
        })
    };
    let file = paths.and_then(|p| {
        let dir = p.log_dir();
        fs::create_dir_all(&dir).ok()?;
        File::create(dir.join("eftipi.log")).ok()
    });
    let file_layer = file.map(|f| {
        fmt::layer()
            .with_ansi(false)
            .with_writer(Mutex::new(f))
            .with_filter(filter())
    });
    tracing_subscriber::registry()
        .with(
            fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(filter()),
        )
        .with(file_layer)
        .init();
}

#[test]
fn app_icon_has_transparent_rounded_edges() {
    let icon = eframe::icon_data::from_png_bytes(APP_ICON).unwrap();
    assert_eq!((icon.width, icon.height), (1024, 1024));
    let alpha = |x: usize, y: usize| icon.rgba[4 * (y * 1024 + x) + 3];
    assert_eq!(alpha(512, 0), 0);
    assert_eq!(alpha(110, 110), 0);
    assert!(alpha(512, 512) > 0);
}
