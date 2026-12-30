// SPDX-FileCopyrightText: 2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/settings.py` of Meld 3.24.1.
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

//! Access to the stored settings; a port of `meld/settings.py`.

use crate::{conf, style};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, pango};
use pyre::filters::{FilterEntry, FilterType};
use std::cell::{OnceCell, RefCell};

mod imp {
    use super::*;
    use glib::subclass::Signal;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct MeldSettings {
        pub font: RefCell<pango::FontDescription>,
        pub style_scheme: RefCell<Option<sourceview5::StyleScheme>>,
        pub file_filters: RefCell<Vec<FilterEntry>>,
        pub text_filters: RefCell<Vec<FilterEntry>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldSettings {
        const NAME: &'static str = "MeldSettings";
        type Type = super::MeldSettings;
    }

    impl ObjectImpl for MeldSettings {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                let string = [String::static_type()];
                vec![
                    Signal::builder("file-filters-changed").run_first().build(),
                    Signal::builder("text-filters-changed").run_first().build(),
                    Signal::builder("changed").run_first().param_types(string).build(),
                ]
            })
        }
    }
}

glib::wrapper! {
    /// Settings that cannot simply be bound to a property.
    pub struct MeldSettings(ObjectSubclass<imp::MeldSettings>);
}

struct Global {
    settings: gio::Settings,
    interface: Option<gio::Settings>,
    meld: MeldSettings,
}

thread_local!(static GLOBAL: OnceCell<Global> = const { OnceCell::new() });

/// The stored settings.  Panics before [`create_settings`].
pub fn settings() -> gio::Settings {
    GLOBAL.with(|g| g.get().expect("settings have been created").settings.clone())
}

pub fn meld_settings() -> MeldSettings {
    GLOBAL.with(|g| g.get().expect("settings have been created").meld.clone())
}

impl MeldSettings {
    pub fn font(&self) -> pango::FontDescription {
        self.imp().font.borrow().clone()
    }

    /// The style scheme chosen by the user, if it exists.
    pub fn style_scheme(&self) -> Option<sourceview5::StyleScheme> {
        self.imp().style_scheme.borrow().clone()
    }

    /// The name filters for folder comparisons
    pub fn file_filters(&self) -> Vec<FilterEntry> {
        self.imp().file_filters.borrow().clone()
    }

    pub fn text_filters(&self) -> Vec<FilterEntry> {
        self.imp().text_filters.borrow().clone()
    }

    /// Call `f` with "font" or "style-scheme" when that has changed.
    pub fn connect_changed(&self, f: impl Fn(&Self, &str) + 'static) -> glib::SignalHandlerId {
        self.connect_local("changed", false, move |args| {
            let this = args[0].get::<Self>().ok()?;
            f(&this, args[1].get().ok()?);
            None
        })
    }

    fn update(&self, settings: &gio::Settings, interface: Option<&gio::Settings>, key: &str) {
        match key {
            "filename-filters" => {
                self.imp().file_filters.replace(read_filters(settings, key, FilterType::Shell));
                self.emit_by_name::<()>("file-filters-changed", &[]);
            }
            "text-filters" => {
                self.imp().text_filters.replace(read_filters(settings, key, FilterType::Regex));
                self.emit_by_name::<()>("text-filters-changed", &[]);
            }
            "use-system-font" | "custom-font" => {
                let font = if !settings.boolean("use-system-font") {
                    settings.string("custom-font")
                } else if let Some(interface) = interface {
                    interface.string("monospace-font-name")
                } else {
                    oxymeld_core::platform::MONOSPACE_FONT.into()
                };
                let font = pango::FontDescription::from_string(&font);
                style::set_editor_font(&font);
                self.imp().font.replace(font);
                self.emit_by_name::<()>("changed", &[&"font"]);
            }
            "prefer-dark-theme" => {
                let scheme = if settings.boolean(key) {
                    adw::ColorScheme::ForceDark
                } else {
                    adw::ColorScheme::Default
                };
                // This reports a change if there is one, see `create_settings`.
                adw::StyleManager::default().set_color_scheme(scheme);
            }
            "style-scheme" => {
                let scheme = style::find_scheme(&settings.string(key));
                style::set_base_style_scheme(scheme.as_ref());
                self.imp().style_scheme.replace(scheme);
                self.emit_by_name::<()>("changed", &[&"style-scheme"]);
            }
            _ => {}
        }
    }
}

fn read_filters(settings: &gio::Settings, key: &str, kind: FilterType) -> Vec<FilterEntry> {
    let filters = settings.get::<Vec<(String, bool, String)>>(key);
    let new = |(name, active, filter): &(String, bool, String)| {
        FilterEntry::new_from_gsetting((name, *active, filter), kind)
    };
    filters.iter().map(new).collect()
}

/// Open the settings of the given schema.
///
/// GLib ends the program if a schema is missing, so look for it first.
pub fn load_schema(id: &str) -> Option<gio::Settings> {
    Some(gio::Settings::new_full(&find_schema(id)?, None::<&gio::SettingsBackend>, None))
}

fn find_schema(id: &str) -> Option<gio::SettingsSchema> {
    let default = gio::SettingsSchemaSource::default();
    let own = || {
        // Needed when the program is installed where GLib does not look for schemas.
        let dir = if conf::is_uninstalled() { "" } else { "../glib-2.0/schemas" };
        let dir = conf::data_dir().join(dir);
        gio::SettingsSchemaSource::from_directory(dir, default.as_ref(), false)
            .ok()?
            .lookup(id, false)
    };
    let installed = || default.as_ref()?.lookup(id, true);
    if conf::is_uninstalled() {
        own().or_else(installed)
    } else {
        installed().or_else(own)
    }
}

/// Take over what the user has changed in Meld, at the first start.  Meld's settings remain.
fn import_from_meld(settings: &gio::Settings) {
    const DONE: &str = "meld-settings-imported";
    if settings.boolean(DONE) {
        return;
    }
    let state = load_schema(&format!("{}.WindowState", conf::SETTINGS_SCHEMA_ID));
    let groups = [
        (Some(settings), "Keys", "/org/gnome/meld/"),
        (state.as_ref(), "WindowStateKeys", "/org/gnome/meld/window-state/"),
    ];
    for (new, keys, path) in groups {
        let schema = find_schema(&format!("{}.{keys}", conf::SETTINGS_SCHEMA_ID));
        let (Some(new), Some(schema)) = (new, schema) else { continue };
        let old = gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, Some(path));
        for key in schema.list_keys() {
            // Only what has been set, and is valid
            if let (Some(value), None) = (old.user_value(&key), new.user_value(&key)) {
                let _ = new.set_value(&key, &value);
            }
        }
    }
    let _ = settings.set_boolean(DONE, true);
}

/// Load the settings; to be called once, after GTK has been initialised.
pub fn create_settings() -> Result<(), String> {
    let id = conf::SETTINGS_SCHEMA_ID;
    let settings =
        load_schema(id).ok_or_else(|| format!("Settings schema {id} is not installed"))?;
    import_from_meld(&settings);
    // Only used for the default font; can be missing.
    let interface = gio::SettingsSchemaSource::default()
        .and_then(|s| s.lookup("org.gnome.desktop.interface", false))
        .map(|s| gio::Settings::new_full(&s, None::<&gio::SettingsBackend>, None));
    let meld: MeldSettings = glib::Object::new();
    let keys = [
        "filename-filters",
        "text-filters",
        "use-system-font",
        "prefer-dark-theme",
        "style-scheme",
    ];
    for key in keys {
        meld.update(&settings, interface.as_ref(), key);
    }
    let update = |settings: &gio::Settings, key: &str| {
        GLOBAL.with(|g| {
            if let Some(g) = g.get() {
                g.meld.update(settings, g.interface.as_ref(), key);
            }
        });
    };
    settings.connect_changed(None, update);
    let own = settings.clone();
    adw::StyleManager::default().connect_dark_notify(move |_| update(&own, "style-scheme"));
    if let Some(interface) = &interface {
        let own = settings.clone();
        interface.connect_changed(Some("monospace-font-name"), move |_, _| {
            update(&own, "use-system-font");
        });
    }
    GLOBAL
        .with(|g| g.set(Global { settings, interface, meld }))
        .map_err(|_| "Settings have already been created".to_owned())
}

/// Bind settings to properties; `(key, property)`.
pub fn bind_settings(object: &impl IsA<glib::Object>, bindings: &[(&str, &str)]) {
    bind(object, bindings, gio::SettingsBindFlags::DEFAULT);
}

/// Like [`bind_settings`], but changes of a property are not stored.
pub fn bind_settings_view(object: &impl IsA<glib::Object>, bindings: &[(&str, &str)]) {
    bind(object, bindings, gio::SettingsBindFlags::GET);
}

fn bind(object: &impl IsA<glib::Object>, bindings: &[(&str, &str)], flags: gio::SettingsBindFlags) {
    let settings = settings();
    for (key, property) in bindings {
        settings
            .bind(key, object, property)
            .flags(flags | gio::SettingsBindFlags::NO_SENSITIVITY)
            .build();
    }
}
