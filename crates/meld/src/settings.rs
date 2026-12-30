//! Access to the stored settings; a port of `meld/settings.py`.

use crate::{conf, style};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, pango};
use pyre::filters::{FilterEntry, FilterType};
use sourceview4::prelude::*;
use std::cell::{OnceCell, RefCell};

mod imp {
    use super::*;
    use glib::subclass::Signal;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct MeldSettings {
        pub font: RefCell<pango::FontDescription>,
        pub style_scheme: RefCell<Option<sourceview4::StyleScheme>>,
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
    pub fn style_scheme(&self) -> Option<sourceview4::StyleScheme> {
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
                    "monospace".into()
                };
                self.imp().font.replace(pango::FontDescription::from_string(&font));
                self.emit_by_name::<()>("changed", &[&"font"]);
            }
            "style-scheme" | "prefer-dark-theme" => {
                let scheme = sourceview4::StyleSchemeManager::default()
                    .and_then(|m| m.scheme(&settings.string("style-scheme")));
                style::set_base_style_scheme(
                    scheme.as_ref(),
                    settings.boolean("prefer-dark-theme"),
                );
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
    let schema = if conf::is_uninstalled() { own().or_else(installed) } else { installed().or_else(own) };
    Some(gio::Settings::new_full(&schema?, None::<&gio::SettingsBackend>, None))
}

/// Load the settings; to be called once, after GTK has been initialised.
pub fn create_settings() -> Result<(), String> {
    let id = conf::SETTINGS_SCHEMA_ID;
    let settings = load_schema(id).ok_or_else(|| format!("Settings schema {id} is not installed"))?;
    // Only used for the default font; can be missing.
    let interface = gio::SettingsSchemaSource::default()
        .and_then(|s| s.lookup("org.gnome.desktop.interface", false))
        .map(|s| gio::Settings::new_full(&s, None::<&gio::SettingsBackend>, None));
    let meld: MeldSettings = glib::Object::new();
    for key in ["filename-filters", "text-filters", "use-system-font", "style-scheme"] {
        meld.update(&settings, interface.as_ref(), key);
    }
    settings.connect_changed(None, |settings, key| {
        GLOBAL.with(|g| {
            if let Some(g) = g.get() {
                g.meld.update(settings, g.interface.as_ref(), key);
            }
        });
    });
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

fn bind(
    object: &impl IsA<glib::Object>,
    bindings: &[(&str, &str)],
    flags: gio::SettingsBindFlags,
) {
    let settings = settings();
    for (key, property) in bindings {
        settings
            .bind(key, object, property)
            .flags(flags | gio::SettingsBindFlags::NO_SENSITIVITY)
            .build();
    }
}
