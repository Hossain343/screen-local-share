#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use sls_ui::ScreenLocalShareApp;
use std::fs::{self, OpenOptions};

fn main() -> eframe::Result<()> {
    // Keep diagnostic logs in a local file next to the application.
    fs::create_dir_all("logs").expect("could not create logs directory");
    let log_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open("logs/screen-local-share.log")
        .expect("could not open log file");

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "debug".into()),
        )
        .with_writer(log_file)
        .with_ansi(false)
        .init();

    tracing::info!("Application started");

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1024.0, 680.0])
            .with_min_inner_size([640.0, 440.0])
            .with_title("Screen Local Share — LAN Window Sharing & Remote Control"),
        ..Default::default()
    };

    let result = eframe::run_native(
        "Screen Local Share",
        native_options,
        Box::new(|_cc| Ok(Box::new(ScreenLocalShareApp::new(None)))),
    );

    tracing::info!("Application stopped");
    result
}
