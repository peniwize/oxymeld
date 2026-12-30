// SPDX-FileCopyrightText: 2002-2009 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2012-2014 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/findbar.py` of Meld 3.24.1.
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

//! The bar to search and replace text; a port of `meld/ui/findbar.py`.

use crate::misc::guard;
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, Orientation};
use oxymeld_core::i18n::tr;
use sourceview5::prelude::*;
use sourceview5::{SearchContext, SearchSettings};
use std::cell::{Cell, RefCell};

thread_local!(
    /// The last text that was searched for in any comparison
    static LAST_SEARCH: RefCell<Option<String>> = const { RefCell::new(None) }
);

mod imp {
    use super::*;

    #[derive(Properties)]
    #[properties(wrapper_type = super::FindBar)]
    pub struct FindBar {
        pub find_entry: gtk::SearchEntry,
        pub replace_entry: gtk::Entry,
        wrap_box: gtk::Box,
        #[property(get, set)]
        replace_mode: Cell<bool>,
        settings: SearchSettings,
        view: RefCell<Option<gtk::TextView>>,
        context: RefCell<Option<SearchContext>>,
    }

    impl Default for FindBar {
        fn default() -> Self {
            FindBar {
                find_entry: gtk::SearchEntry::builder()
                    .placeholder_text(tr("Find"))
                    .width_chars(32)
                    .build(),
                replace_entry: gtk::Entry::builder()
                    .placeholder_text(tr("Replace"))
                    .width_chars(32)
                    .primary_icon_name("edit-find-replace-symbolic")
                    .primary_icon_activatable(false)
                    .build(),
                wrap_box: gtk::Box::builder().spacing(6).visible(false).build(),
                replace_mode: Cell::default(),
                settings: SearchSettings::new(),
                view: RefCell::default(),
                context: RefCell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FindBar {
        const NAME: &'static str = "FindBar";
        type Type = super::FindBar;
        type ParentType = gtk::Grid;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("meld-find-bar");
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for FindBar {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_column_spacing(6);
            let connect = |button: &gtk::Button, f: fn(&Self)| {
                let weak = obj.downgrade();
                button.connect_clicked(move |_| {
                    if let Some(obj) = weak.upgrade() {
                        guard(|| f(obj.imp()));
                    }
                });
            };
            let icon_button = |icon: &str, tooltip: &str, f: fn(&Self)| {
                let button = gtk::Button::from_icon_name(icon);
                button.set_tooltip_text(Some(tooltip));
                connect(&button, f);
                button
            };
            let text_button = |label: &str, f: fn(&Self)| {
                let button = gtk::Button::with_mnemonic(label);
                button.set_focus_on_click(false);
                connect(&button, f);
                button
            };

            let steps = gtk::Box::builder().homogeneous(true).css_classes(["linked"]).build();
            steps.append(&icon_button("go-up-symbolic", &tr("Previous Result"), |bar| {
                bar.find_text(1, true);
            }));
            steps.append(&icon_button("go-down-symbolic", &tr("Next Result"), |bar| {
                bar.find_text(1, false);
            }));
            let tooltip = tr("Switch between Find and Find-and-Replace");
            let toggle = icon_button("edit-find-replace-symbolic", &tooltip, |bar| {
                bar.obj().set_replace_mode(!bar.replace_mode.get());
            });
            let options = gtk::Box::new(Orientation::Horizontal, 6);
            for (label, property) in [
                (tr("_Match case"), "case-sensitive"),
                (tr("Who_le word"), "at-word-boundaries"),
                (tr("Regular e_xpression"), "regex-enabled"),
            ] {
                let button = gtk::CheckButton::with_mnemonic(&label);
                button.set_focus_on_click(false);
                button.bind_property("active", &self.settings, property).build();
                options.append(&button);
            }
            self.wrap_box.append(&gtk::Image::from_icon_name("view-wrapped-symbolic"));
            self.wrap_box.append(&gtk::Label::new(Some(&tr("Wrapped"))));
            let replace = text_button(&tr("_Replace"), Self::replace);
            let replace_all = text_button(&tr("Replace _All"), Self::replace_all);
            obj.attach(&self.find_entry, 0, 0, 1, 1);
            obj.attach(&steps, 1, 0, 1, 1);
            obj.attach(&toggle, 2, 0, 1, 1);
            obj.attach(&options, 3, 0, 1, 1);
            obj.attach(&self.wrap_box, 4, 0, 1, 1);
            obj.attach(&self.replace_entry, 0, 1, 1, 1);
            obj.attach(&replace, 1, 1, 1, 1);
            obj.attach(&replace_all, 2, 1, 1, 1);

            self.find_entry.bind_property("text", &self.settings, "search-text").build();
            self.settings.set_wrap_around(true);
            let replace_widgets: [&gtk::Widget; 3] =
                [self.replace_entry.upcast_ref(), replace.upcast_ref(), replace_all.upcast_ref()];
            for widget in replace_widgets {
                obj.bind_property("replace-mode", widget, "visible").sync_create().build();
            }
            obj.bind_property("replace-mode", &*obj, "row-spacing")
                .transform_to(|_, replace: bool| Some(if replace { 6 } else { 0 }))
                .build();
            self.connect_entries();
        }
    }

    impl WidgetImpl for FindBar {}
    impl GridImpl for FindBar {}

    impl FindBar {
        fn connect_entries(&self) {
            let obj = self.obj();
            let with_bar = |f: fn(&Self)| {
                let weak = obj.downgrade();
                move || {
                    if let Some(obj) = weak.upgrade() {
                        guard(|| f(obj.imp()));
                    }
                }
            };
            let next = with_bar(|bar| {
                bar.find_text(1, false);
            });
            self.find_entry.connect_activate(move |_| next());
            let changed = with_bar(|bar| {
                LAST_SEARCH.set(Some(bar.find_entry.text().into()));
                bar.find_text(0, false);
            });
            self.find_entry.connect_search_changed(move |_| changed());
            let close = with_bar(Self::close);
            self.find_entry.connect_stop_search(move |_| close());
            let replace = with_bar(Self::replace);
            self.replace_entry.connect_activate(move |_| replace());

            // Shift+Return searches backwards.
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let previous = with_bar(|bar| {
                bar.find_text(1, true);
            });
            keys.connect_key_pressed(move |_, key, _, state| {
                let modifiers = state & gtk::accelerator_get_default_mod_mask();
                let is_return = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
                if !is_return || modifiers != gdk::ModifierType::SHIFT_MASK {
                    return glib::Propagation::Proceed;
                }
                previous();
                glib::Propagation::Stop
            });
            obj.add_controller(keys);
        }

        pub fn close(&self) {
            // Otherwise GTK would look for another widget, and find one in the header bar.
            let has_focus = self.obj().focus_child().is_some();
            if let Some(view) = self.view.borrow().clone().filter(|_| has_focus) {
                view.grab_focus();
            }
            self.set_text_view(None);
            self.wrap_box.set_visible(false);
            self.obj().set_visible(false);
        }

        pub fn set_text_view(&self, view: Option<&gtk::TextView>) {
            let is_same = self.view.borrow().as_ref() == view;
            if is_same && self.context.borrow().is_some() {
                // A new context would search the whole text again.
                return;
            }
            self.view.replace(view.cloned());
            let buffer = view.map(|v| v.buffer()).and_downcast::<sourceview5::Buffer>();
            let context = buffer.map(|b| SearchContext::new(&b, Some(&self.settings)));
            if let Some(context) = &context {
                context.set_highlight(true);
                let weak = self.obj().downgrade();
                context.connect_occurrences_count_notify(move |context| {
                    if let Some(obj) = weak.upgrade() {
                        obj.imp().update_match_state(context);
                    }
                });
            }
            self.context.replace(context);
        }

        fn update_match_state(&self, context: &SearchContext) {
            // A count of -1 means that the search is still running.
            let has_text = self.settings.search_text().is_some_and(|t| !t.is_empty());
            if has_text && context.occurrences_count() == 0 {
                self.find_entry.add_css_class("error");
            } else {
                self.find_entry.remove_css_class("error");
            }
        }

        pub fn set_last_search(&self, text: Option<&str>) {
            match text.filter(|t| !t.is_empty()) {
                Some(text) => {
                    self.find_entry.set_text(text);
                    LAST_SEARCH.set(Some(text.to_owned()));
                }
                None => {
                    let last = LAST_SEARCH.with_borrow(Clone::clone);
                    if let Some(last) = last.filter(|t| !t.is_empty()) {
                        self.find_entry.set_text(&last);
                    }
                }
            }
        }

        fn target(&self) -> Option<(gtk::TextView, gtk::TextBuffer, SearchContext)> {
            let view = self.view.borrow().clone()?;
            let buffer = view.buffer();
            let context = self.context.borrow().clone()?;
            Some((view, buffer, context))
        }

        fn scroll_to_cursor(view: &gtk::TextView, buffer: &gtk::TextBuffer) {
            view.scroll_to_mark(&buffer.get_insert(), 0.25, true, 0.5, 0.5);
        }

        /// Select the next match that starts `start_offset` characters after the cursor, or the
        /// one before it.  Returns whether there is one.
        pub fn find_text(&self, start_offset: i32, backwards: bool) -> bool {
            let Some((view, buffer, context)) = self.target() else { return false };
            let cursor = buffer.get_insert();
            let mut place = buffer.iter_at_mark(&cursor);
            self.wrap_box.set_visible(false);
            let found = if backwards {
                context.backward(&place)
            } else {
                place.forward_chars(start_offset);
                context.forward(&place)
            };
            let Some((start, end, has_wrapped)) = found else {
                buffer.place_cursor(&buffer.iter_at_mark(&cursor));
                return false;
            };
            self.wrap_box.set_visible(has_wrapped);
            buffer.place_cursor(&start);
            buffer.move_mark(&buffer.selection_bound(), &end);
            Self::scroll_to_cursor(&view, &buffer);
            true
        }

        fn replace(&self) {
            let Some((_, buffer, context)) = self.target() else { return };
            let old = buffer.selection_bounds();
            let is_found = self.find_text(0, false);
            let new = buffer.selection_bounds();
            // Only a match that was selected already is replaced.
            if let (true, true, Some((mut start, mut end))) = (is_found, old == new, new) {
                let text = self.replace_entry.text();
                if let Err(error) = context.replace(&mut start, &mut end, &text) {
                    glib::g_warning!("oxymeld", "Cannot replace: {error}");
                }
                self.find_text(0, false);
            }
        }

        fn replace_all(&self) {
            let Some((view, buffer, context)) = self.target() else { return };
            let cursor = buffer.iter_at_mark(&buffer.get_insert());
            let saved = buffer.create_mark(None, &cursor, true);
            if let Err(error) = context.replace_all(&self.replace_entry.text()) {
                glib::g_warning!("oxymeld", "Cannot replace: {error}");
            }
            if !saved.is_deleted() {
                buffer.place_cursor(&buffer.iter_at_mark(&saved));
                buffer.delete_mark(&saved);
                Self::scroll_to_cursor(&view, &buffer);
            }
        }
    }
}

glib::wrapper! {
    pub struct FindBar(ObjectSubclass<imp::FindBar>)
        @extends gtk::Grid, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl Default for FindBar {
    /// A bar that is hidden until a search is started.
    fn default() -> Self {
        glib::Object::builder().property("visible", false).build()
    }
}

impl FindBar {
    pub fn close(&self) {
        self.imp().close();
    }

    pub fn set_text_view(&self, view: Option<&gtk::TextView>) {
        self.imp().set_text_view(view);
    }

    pub fn start_find(&self, view: Option<&gtk::TextView>, replace: bool, text: Option<&str>) {
        self.set_replace_mode(replace);
        self.set_text_view(view);
        self.imp().set_last_search(text);
        self.set_visible(true);
        self.imp().find_entry.grab_focus();
    }

    pub fn start_find_next(&self, view: Option<&gtk::TextView>, backwards: bool) {
        self.set_text_view(view);
        self.imp().find_text(1, backwards);
    }
}
