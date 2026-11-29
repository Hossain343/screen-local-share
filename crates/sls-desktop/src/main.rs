#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use sls_ui::ScreenLocalShareApp;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1024.0, 680.0])
            .with_min_inner_size([640.0, 440.0])
            .with_title("Screen Local Share — LAN Window Sharing & Remote Control"),
        ..Default::default()
    };

    eframe::run_native(
        "Screen Local Share",
        native_options,
        Box::new(|_cc| Ok(Box::new(ScreenLocalShareApp::new(None)))),
    )
}
