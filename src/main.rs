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
mod cdp;
mod icon;
mod json;
mod log;
mod lyrics;
mod models;
mod native_player;
mod single;
mod spotify;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod winhide;
mod ui;

use native_player::{NativeBridge, NativePlayerError};

fn main() -> eframe::Result<()> {
    // Potify started again to hold the native player (see native_player integration).
    // No WebView2 or browser process needed anymore.
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        // No player-host argument needed since we're fully native
        // Previously: if args.get(1).map(String::as_str) == Some(webhost::ARG) { ... }
    }

    if !single::first() {
        return Ok(());
    }
    log::init();

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("MoodWave")
            .with_inner_size([1180.0, 700.0])
            .with_min_inner_size([860.0, 540.0])
            .with_icon(std::sync::Arc::new(eframe::egui::IconData { rgba: icon::rgba(64), width: 64, height: 64 })),
        ..Default::default()
    };
    eframe::run_native("MoodWave", options, Box::new(|cc| Ok(Box::new(ui::app::PotifyApp::new(cc)))))
}