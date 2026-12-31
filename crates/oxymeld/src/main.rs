// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2014 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `bin/meld` of Meld 3.24.1.
//
// This program is free software; you can redistribute it and/or modify it under the terms of the GNU General
// Public License as published by the Free Software Foundation; either version 2 of the License, or (at your
// option) any later version.
//
// This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the
// implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU General Public License
// for more details.
//
// You should have received a copy of the GNU General Public License along with this program.  If not, see
// <https://www.gnu.org/licenses/>.

//! The `oxymeld` command; a port of `bin/meld`.

// Otherwise a console opens together with the window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use gtk::prelude::*;
use gtk::{gio, glib, gsk};
use oxymeld::{app::MeldApp, conf, platform, settings, style, vcview};
use std::process::ExitCode;

fn main() -> ExitCode {
    oxymeld_core::platform::attach_console();
    // Oxymeld sets the directory of git commands itself.  These, set by git for hooks and tools,
    // would interfere.  No other thread is running yet.
    std::env::remove_var("GIT_DIR");
    std::env::remove_var("GIT_WORK_TREE");
    platform::set_up_libraries();
    oxymeld_core::i18n::init(conf::locale_dir());
    set_up_logging();
    if !oxymeld_core::platform::has_display() || adw::init().is_err() {
        eprintln!("Oxymeld requires a display");
        return ExitCode::FAILURE;
    }
    platform::set_up_clipboard();
    if let Err(error) = set_up() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    take_screenshot_if_wanted();
    let app = MeldApp::default();
    let weak = app.downgrade();
    platform::on_interrupt(move || {
        if let Some(app) = weak.upgrade() {
            app.quit();
        }
    });
    let status = platform::run_application(&app);
    vcview::delete_temp_files();
    ExitCode::from(status as u8)
}

fn set_up() -> Result<(), String> {
    oxymeld::register_resources().map_err(|e| e.to_string())?;
    style::add_search_path();
    settings::create_settings()
}

/// Show only serious messages of the libraries, unless asked for more.
fn set_up_logging() {
    if std::env::var_os("G_MESSAGES_DEBUG").is_some() {
        return;
    }
    glib::log_set_writer_func(|level, fields| match level {
        glib::LogLevel::Critical | glib::LogLevel::Error => glib::log_writer_default(level, fields),
        _ => glib::LogWriterOutput::Handled,
    });
}

/// For automatic tests: save a picture of the window after some time, and exit.
fn take_screenshot_if_wanted() {
    let Some(path) = std::env::var_os("MELD_SCREENSHOT_AND_EXIT").filter(|p| !p.is_empty()) else {
        return;
    };
    let timeout = std::env::var("MELD_SCREENSHOT_TIMEOUT_MS").ok().and_then(|t| t.parse().ok());
    let timeout = std::time::Duration::from_millis(timeout.unwrap_or(3000));
    glib::timeout_add_local_once(timeout, move || {
        let app = gio::Application::default().and_downcast::<gtk::Application>();
        let Some(window) = app.and_then(|a| a.windows().into_iter().next()) else { return };
        let picture = gtk::WidgetPaintable::new(Some(&window));
        let snapshot = gtk::Snapshot::new();
        let size = (picture.intrinsic_width(), picture.intrinsic_height());
        picture.snapshot(&snapshot, size.0.into(), size.1.into());
        let saved = snapshot.to_node().zip(window.renderer()).is_some_and(|(node, renderer)| {
            let renderer: gsk::Renderer = renderer;
            renderer.render_texture(node, None).save_to_png(&path).is_ok()
        });
        if saved {
            let path = std::path::Path::new(&path).display();
            eprintln!("Screenshot saved to {path}. Exiting.");
        }
        std::process::exit(i32::from(!saved));
    });
}
