// SPDX-FileCopyrightText: 2013 Ignacio Casal Quinteiro
// SPDX-FileCopyrightText: 2015, 2017 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/bufferselectors.py` of Meld 3.24.1.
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

//! Popovers to choose an encoding or a language; a port of `meld/ui/bufferselectors.py`.

use crate::template::{self, child};
use glib::subclass::{InitializingObject, Signal};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, CompositeTemplate};
use oxymeld_core::i18n::tr;
use sourceview4::prelude::*;
use sourceview4::{Encoding, Language};
use std::sync::OnceLock;

/// The columns of the list
const NAME: u32 = 0;
const VALUE: u32 = 1;

pub fn encoding_label(encoding: Option<&Encoding>) -> String {
    let Some(encoding) = encoding else { return String::new() };
    let text = |s: Option<glib::GString>| s.map(String::from).unwrap_or_default();
    tr("{name} ({charset})").replacen("{name}", &text(encoding.name()), 1).replacen(
        "{charset}",
        &text(encoding.charset()),
        1,
    )
}

pub fn language_label(language: Option<&Language>) -> String {
    match language {
        Some(language) => language.name().map(String::from).unwrap_or_default(),
        None => tr("Plain Text"),
    }
}

struct FilteredList {
    entry: gtk::SearchEntry,
    view: gtk::TreeView,
    filter: gtk::TreeModelFilter,
    store: gtk::ListStore,
}

impl FilteredList {
    fn new(widget: &impl IsA<gtk::Widget>) -> Option<Self> {
        let view: gtk::TreeView = child(widget, "treeview");
        let filter: gtk::TreeModelFilter = view.model().and_downcast()?;
        let store = filter.model().and_downcast()?;
        Some(FilteredList { entry: child(widget, "entry"), view, filter, store })
    }

    /// Set up searching, and call `selected` when a row is activated.
    fn connect(&self, selected: impl Fn(&gtk::TreeModel, &gtk::TreeIter) + Clone + 'static) {
        let entry = self.entry.downgrade();
        self.filter.set_visible_func(move |model, row| {
            let text = entry.upgrade().map(|e| e.text().to_lowercase()).unwrap_or_default();
            let name = || model.value(row, NAME as i32).get::<Option<String>>().ok().flatten();
            text.is_empty() || name().is_some_and(|n| n.to_lowercase().contains(&text))
        });
        let (filter, selection) = (self.filter.downgrade(), self.view.selection().downgrade());
        self.entry.connect_changed(move |_| {
            let (Some(filter), Some(selection)) = (filter.upgrade(), selection.upgrade()) else {
                return;
            };
            filter.refilter();
            if let Some(first) = filter.iter_first() {
                selection.select_iter(&first);
            }
        });
        let activate = move |view: &gtk::TreeView| {
            if let Some((model, row)) = view.selection().selected() {
                selected(&model, &row);
            }
        };
        let view = self.view.downgrade();
        self.entry.connect_activate(glib::clone!(@strong activate => move |_| {
            if let Some(view) = view.upgrade() {
                activate(&view);
            }
        }));
        self.view.connect_row_activated(move |view, _, _| activate(view));
    }

    /// Select the rows for which `is_wanted` returns true.
    fn select(&self, is_wanted: impl Fn(&gtk::TreeModel, &gtk::TreeIter) -> bool) {
        self.store.foreach(|model, path, row| {
            if is_wanted(model, row) {
                self.view.selection().select_path(path);
                let column = None::<&gtk::TreeViewColumn>;
                self.view.scroll_to_cell(Some(path), column, true, 0.5, 0.0);
            }
            false
        });
    }
}

macro_rules! selector {
    ($module:ident, $name:ident, $resource:literal, $signal:literal, $value:ty) => {
        mod $module {
            use super::*;

            #[derive(Default, CompositeTemplate)]
            #[template(resource = $resource)]
            pub struct $name;

            #[glib::object_subclass]
            impl ObjectSubclass for $name {
                const NAME: &'static str = stringify!($name);
                type Type = super::$name;
                type ParentType = gtk::Grid;

                fn class_init(class: &mut Self::Class) {
                    crate::subclass::keep_style_path::<Self>(class);
                    Self::bind_template(class);
                    let names = ["entry", "treeview"].map(String::from);
                    template::bind_children::<Self>(class, names);
                }

                fn instance_init(obj: &InitializingObject<Self>) {
                    obj.init_template();
                }
            }

            impl ObjectImpl for $name {
                fn signals() -> &'static [Signal] {
                    static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
                    SIGNALS.get_or_init(|| {
                        let signal = Signal::builder($signal).run_first().action();
                        vec![signal.param_types([<$value>::static_type()]).build()]
                    })
                }

                fn constructed(&self) {
                    self.parent_constructed();
                    let Some(list) = FilteredList::new(&*self.obj()) else { return };
                    super::$name::fill(&list.store);
                    let weak = self.obj().downgrade();
                    list.connect(move |model, row| {
                        let value = model.value(row, VALUE as i32).get::<Option<$value>>();
                        if let (Some(obj), Ok(value)) = (weak.upgrade(), value) {
                            obj.emit_by_name::<()>($signal, &[&value]);
                        }
                    });
                }
            }

            impl WidgetImpl for $name {}
            impl ContainerImpl for $name {}
            $crate::subclassable!($name: gtk::Grid);
        }

        glib::wrapper! {
            pub struct $name(ObjectSubclass<$module::$name>)
                @extends gtk::Grid, gtk::Container, gtk::Widget,
                @implements gtk::Buildable, gtk::Orientable;
        }

        impl $name {
            pub fn connect_selected(&self, f: impl Fn(Option<$value>) + 'static) {
                self.connect_local($signal, false, move |args| {
                    f(args[1].get().ok()?);
                    None
                });
            }
        }
    };
}

selector!(
    encoding_imp,
    EncodingSelector,
    "/io/github/peniwize/Oxymeld/ui/encoding-selector.ui",
    "encoding-selected",
    Encoding
);
selector!(
    language_imp,
    SourceLangSelector,
    "/io/github/peniwize/Oxymeld/ui/language-selector.ui",
    "language-selected",
    Language
);

impl EncodingSelector {
    fn fill(store: &gtk::ListStore) {
        for encoding in Encoding::all() {
            let label = encoding_label(Some(&encoding));
            store.insert_with_values(None, &[(NAME, &label), (VALUE, &encoding)]);
        }
    }

    pub fn select_value(&self, encoding: Option<&Encoding>) {
        let Some(charset) = encoding.map(|e| e.charset()) else { return };
        if let Some(list) = FilteredList::new(self) {
            list.select(|model, row| {
                let value = model.value(row, VALUE as i32).get::<Option<Encoding>>();
                value.is_ok_and(|v| v.is_some_and(|v| v.charset() == charset))
            });
        }
    }
}

impl SourceLangSelector {
    fn fill(store: &gtk::ListStore) {
        store.insert_with_values(None, &[(NAME, &language_label(None))]);
        let Some(manager) = sourceview4::LanguageManager::default() else { return };
        for language in manager.language_ids().iter().filter_map(|id| manager.language(id)) {
            store.insert_with_values(None, &[(NAME, &language.name()), (VALUE, &language)]);
        }
    }

    pub fn select_value(&self, language: Option<&Language>) {
        let Some(id) = language.map(|l| l.id()) else { return };
        if let Some(list) = FilteredList::new(self) {
            list.select(|model, row| {
                let value = model.value(row, VALUE as i32).get::<Option<Language>>();
                value.is_ok_and(|v| v.is_some_and(|v| v.id() == id))
            });
        }
    }
}
