// SPDX-FileCopyrightText: 2016 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/windowstate.py` of Meld 3.24.1.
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

//! Saves and restores the size of the window; a port of `meld/windowstate.py`.

use crate::settings::load_schema;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, OnceCell};

const WINDOW_STATE_SCHEMA: &str = "io.github.peniwize.Oxymeld.WindowState";

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::SavedWindowState)]
    pub struct SavedWindowState {
        #[property(get, set, minimum = -1, default = -1)]
        width: Cell<i32>,
        #[property(get, set, minimum = -1, default = -1)]
        height: Cell<i32>,
        #[property(get, set)]
        is_maximized: Cell<bool>,
        #[property(get, set)]
        is_fullscreen: Cell<bool>,
        pub settings: OnceCell<gio::Settings>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SavedWindowState {
        const NAME: &'static str = "SavedWindowState";
        type Type = super::SavedWindowState;
    }

    #[glib::derived_properties]
    impl ObjectImpl for SavedWindowState {}
}

glib::wrapper! {
    pub struct SavedWindowState(ObjectSubclass<imp::SavedWindowState>);
}

impl Default for SavedWindowState {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl SavedWindowState {
    pub fn bind(&self, window: &impl IsA<gtk::Window>) {
        let window = window.as_ref();
        self.set_width(-1);
        self.set_height(-1);
        window.connect_size_allocate(glib::clone!(@weak self as this => move |window, _| {
            if this.is_maximized() || this.is_fullscreen() {
                return;
            }
            let (width, height) = window.size();
            if width != this.width() {
                this.set_width(width);
            }
            if height != this.height() {
                this.set_height(height);
            }
        }));
        for property in ["is-maximized", "is-fullscreened"] {
            let update = glib::clone!(@weak self as this => move |window: &gtk::Window, _: &_| {
                if window.is_maximized() != this.is_maximized() {
                    this.set_is_maximized(window.is_maximized());
                }
                let state = window.window().map(|w| w.state());
                let full = state.is_some_and(|s| s.contains(gdk::WindowState::FULLSCREEN));
                if full != this.is_fullscreen() {
                    this.set_is_fullscreen(full);
                }
            });
            window.connect_notify_local(Some(property), update);
        }
        if let Some(settings) = load_schema(WINDOW_STATE_SCHEMA) {
            // Do not read the settings again after this.
            let flags = gio::SettingsBindFlags::DEFAULT | gio::SettingsBindFlags::GET_NO_CHANGES;
            for key in ["width", "height", "is-maximized"] {
                settings.bind(key, self, key).flags(flags).build();
            }
            let _ = self.imp().settings.set(settings);
        }
        window.set_default_size(self.width(), self.height());
        if self.is_maximized() {
            window.maximize();
        }
    }
}
