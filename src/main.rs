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
mod json;
mod lyrics;
mod models;
mod spotify;
mod ui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Potify")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native("Potify", options, Box::new(|cc| Ok(Box::new(ui::app::PotifyApp::new(cc)))))
}
