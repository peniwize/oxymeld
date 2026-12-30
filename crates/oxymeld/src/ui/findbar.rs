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

use crate::template::{self, child, TemplateCallbacks};
use glib::subclass::{InitializingObject, Signal};
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, CompositeTemplate};
use sourceview4::prelude::*;
use sourceview4::{SearchContext, SearchSettings};
use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

thread_local!(
    /// The last text that was searched for in any comparison
    static LAST_SEARCH: RefCell<Option<String>> = const { RefCell::new(None) }
);

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate, Properties)]
    #[properties(wrapper_type = super::FindBar)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/findbar.ui")]
    pub struct FindBar {
        #[template_child]
        pub find_entry: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub replace_entry: TemplateChild<gtk::Entry>,
        #[template_child]
        wrap_box: TemplateChild<gtk::Box>,
        #[property(get, set)]
        replace_mode: Cell<bool>,
        settings: SearchSettings,
        view: RefCell<Option<gtk::TextView>>,
        context: RefCell<Option<SearchContext>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FindBar {
        const NAME: &'static str = "FindBar";
        type Type = super::FindBar;
        type ParentType = gtk::Grid;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            class.set_css_name("meld-find-bar");
            template::bind::<Self>(class);
            let names =
                ["match_case", "whole_word", "regex", "replace_all_button", "replace_button"];
            template::bind_children::<Self>(class, names.map(String::from));
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for FindBar {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                // Bound to keys in the style sheet
                vec![Signal::builder("activate-secondary")
                    .run_first()
                    .action()
                    .class_handler(|_, args| {
                        let bar = args[0].get::<super::FindBar>().ok()?;
                        template::guard(|| bar.imp().find_text(1, true));
                        None
                    })
                    .build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            for (button, property) in [
                ("match_case", "case-sensitive"),
                ("whole_word", "at-word-boundaries"),
                ("regex", "regex-enabled"),
            ] {
                let button: gtk::ToggleButton = child(&*obj, button);
                button.bind_property("active", &self.settings, property).build();
            }
            self.find_entry.bind_property("text", &self.settings, "search-text").build();
            self.settings.set_wrap_around(true);

            let widgets = ["replace_all_button", "replace_button"].map(|n| child(&*obj, n));
            for widget in widgets.iter().chain([self.replace_entry.upcast_ref()]) {
                obj.bind_property::<gtk::Widget>("replace-mode", widget, "visible").build();
            }
            obj.bind_property("replace-mode", &*obj, "row-spacing")
                .transform_to(|_, replace: bool| Some(if replace { 6 } else { 0 }))
                .build();
        }
    }

    impl WidgetImpl for FindBar {}
    impl ContainerImpl for FindBar {}
    crate::subclassable!(FindBar: gtk::Grid);

    impl FindBar {
        pub fn close(&self) {
            self.set_text_view(None);
            self.wrap_box.set_visible(false);
            self.obj().hide();
        }

        pub fn set_text_view(&self, view: Option<&gtk::TextView>) {
            let is_same = self.view.borrow().as_ref() == view;
            if is_same && self.context.borrow().is_some() {
                // A new context would search the whole text again.
                return;
            }
            self.view.replace(view.cloned());
            let buffer = view.and_then(|v| v.buffer()).and_downcast::<sourceview4::Buffer>();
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
            let style = self.find_entry.style_context();
            if has_text && context.occurrences_count() == 0 {
                style.add_class("error");
            } else {
                style.remove_class("error");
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
            let buffer = view.buffer()?;
            let context = self.context.borrow().clone()?;
            Some((view, buffer, context))
        }

        fn scroll_to_cursor(view: &gtk::TextView, buffer: &gtk::TextBuffer) {
            if let Some(cursor) = buffer.get_insert() {
                view.scroll_to_mark(&cursor, 0.25, true, 0.5, 0.5);
            }
        }

        /// Select the next match that starts `start_offset` characters after the cursor, or the
        /// one before it.  Returns whether there is one.
        pub fn find_text(&self, start_offset: i32, backwards: bool) -> bool {
            let Some((view, buffer, context)) = self.target() else { return false };
            let Some(cursor) = buffer.get_insert() else { return false };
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
            if let Some(bound) = buffer.selection_bound() {
                buffer.move_mark(&bound, &end);
            }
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
            let Some(cursor) = buffer.get_insert() else { return };
            let saved = buffer.create_mark(None, &buffer.iter_at_mark(&cursor), true);
            if let Err(error) = context.replace_all(&self.replace_entry.text()) {
                glib::g_warning!("oxymeld", "Cannot replace: {error}");
            }
            if let Some(saved) = saved.filter(|m| !m.is_deleted()) {
                buffer.place_cursor(&buffer.iter_at_mark(&saved));
                buffer.delete_mark(&saved);
                Self::scroll_to_cursor(&view, &buffer);
            }
        }
    }

    impl TemplateCallbacks for FindBar {
        fn callback(&self, handler: &str, _: &[glib::Value]) -> Option<glib::Value> {
            match handler {
                "on_find_next_button_clicked" => drop(self.find_text(1, false)),
                "on_find_previous_button_clicked" => drop(self.find_text(1, true)),
                "on_replace_button_clicked" => self.replace(),
                "on_replace_all_button_clicked" => self.replace_all(),
                "on_toggle_replace_button_clicked" => {
                    self.obj().set_replace_mode(!self.replace_mode.get());
                }
                "on_find_entry_changed" => {
                    LAST_SEARCH.set(Some(self.find_entry.text().into()));
                    self.find_text(0, false);
                }
                "on_stop_search" => self.close(),
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }
}

glib::wrapper! {
    pub struct FindBar(ObjectSubclass<imp::FindBar>)
        @extends gtk::Grid, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Orientable;
}

impl Default for FindBar {
    fn default() -> Self {
        glib::Object::new()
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
        self.show();
        self.imp().find_entry.grab_focus();
    }

    pub fn start_find_next(&self, view: Option<&gtk::TextView>, backwards: bool) {
        self.set_text_view(view);
        self.imp().find_text(1, backwards);
    }
}
