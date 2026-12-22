// Potify Desktop — a desktop Spotify client in Rust.
//
// Copyright (C) Potify contributors.
// Based on Potify (https://github.com/amorish/Potify), itself a fork of Revera, Orpheon and
// Myspoti (https://github.com/kota-zo/myspoti). The player bridge (assets/player-bridge.js) and the
// GraphQL operation table (assets/gql-ops.json) are Myspoti's; the Rust code ports its Kotlin.
//
// This program is free software: you can redistribute it and/or modify it under the terms of the
// GNU General Public License as published by the Free Software Foundation, version 3.
// This program is distributed WITHOUT ANY WARRANTY; see the LICENSE file for details.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod bridge;
mod canvas;
#[cfg(windows)]
mod canvas_mf;
mod cdp;
mod covers;
mod icon;
mod json;
mod log;
mod lyrics;
mod models;
mod settings;
mod shuffle;
mod single;
mod spotify;
mod stats;
mod translate;
mod update;
#[cfg(windows)]
mod thumbbar;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod audioname;
#[cfg(windows)]
mod keys;
#[cfg(windows)]
mod memtrim;
#[cfg(windows)]
mod webhost;
#[cfg(windows)]
mod winhide;
mod ui;

fn main() -> eframe::Result<()> {
    // Potify started again to hold the Web Player (see webhost.rs).
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some(webhost::ARG) {
            let port = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(9222);
            let profile = args.get(3).map(std::path::PathBuf::from).unwrap_or_else(|| cdp::data_dir().join("webview2-profile"));
            webhost::run(port, profile);
            return Ok(());
        }
    }
    // After an update: the old MoodWave quits first (only one may run).
    update::after_launch(&std::env::args().collect::<Vec<_>>());
    if !single::first() {
        return Ok(());
    }
    log::init();
    // The player takes the longest to start: before the window, not after it.
    let early = ui::app::Early::start();
    let bridge = early.bridge();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("MoodWave")
            .with_inner_size([1180.0, 700.0])
            .with_min_inner_size([860.0, 540.0])
            .with_icon(std::sync::Arc::new(eframe::egui::IconData { rgba: icon::rgba(64), width: 64, height: 64 })),
        ..Default::default()
    };
    let ran = eframe::run_native("MoodWave", options, Box::new(|cc| Ok(Box::new(ui::app::PotifyApp::new(cc, early)))));
    // No window could be opened: the player does not stay behind.
    if ran.is_err() {
        bridge.shutdown();
    }
    ran
}
