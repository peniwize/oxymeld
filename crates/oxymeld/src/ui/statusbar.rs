// SPDX-FileCopyrightText: 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2008 Jesse van den Kieboom
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/statusbar.py` of Meld 3.24.1.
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

//! The bar below a text pane; a port of `meld/ui/statusbar.py`.

use crate::misc::guard;
use crate::ui::bufferselectors::{
    encoding_chooser, encoding_label, language_chooser, language_label,
};
use glib::subclass::Signal;
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, pango};
use oxymeld_core::i18n::tr;
use sourceview5::{Encoding, Language};
use std::cell::{Cell, OnceCell, RefCell};
use std::sync::OnceLock;

/// A small button.  It has no arrow, because three panes leave little room.
fn menu_button(popover: &impl IsA<gtk::Popover>) -> (gtk::MenuButton, gtk::Label) {
    let label = gtk::Label::builder()
        .single_line_mode(true)
        .xalign(1.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    popover.set_position(gtk::PositionType::Top);
    let button = gtk::MenuButton::builder()
        .focus_on_click(false)
        .child(&label)
        .popover(popover)
        .direction(gtk::ArrowType::Up)
        .has_frame(false)
        .build();
    (button, label)
}

/// A short text for line and column, which are counted from 0
fn cursor_label((line, column): (i32, i32)) -> String {
    tr("Ln {line}, Col {column}").replacen("{line}", &(line + 1).to_string(), 1).replacen(
        "{column}",
        &(column + 1).to_string(),
        1,
    )
}

mod imp {
    use super::*;

    #[derive(Default, Properties)]
    #[properties(wrapper_type = super::MeldStatusBar)]
    pub struct MeldStatusBar {
        /// Line and column, starting from 0
        pub cursor_position: Cell<Option<(i32, i32)>>,
        #[property(get, set, nullable)]
        source_encoding: RefCell<Option<Encoding>>,
        #[property(get, set, nullable)]
        source_language: RefCell<Option<Language>>,
        pub line_button: OnceCell<(gtk::MenuButton, gtk::Label)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldStatusBar {
        const NAME: &'static str = "MeldStatusBar";
        type Type = super::MeldStatusBar;
        type ParentType = gtk::Box;
    }

    #[glib::derived_properties]
    impl ObjectImpl for MeldStatusBar {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("go-to-line")
                        .run_first()
                        .param_types([i32::static_type()])
                        .build(),
                    Signal::builder("encoding-changed")
                        .run_first()
                        .param_types([Encoding::static_type()])
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.source_encoding.replace(Some(Encoding::utf8()));
            let obj = self.obj();
            obj.add_css_class("meld-status-bar");
            obj.set_spacing(3);
            obj.append(&gtk::Box::builder().hexpand(true).build());
            obj.append(&display_menu());
            obj.append(&self.encoding_selector());
            obj.append(&self.highlighting_selector());
            let line_button = self.line_display();
            obj.append(&line_button.0);
            let _ = self.line_button.set(line_button);
        }
    }

    impl WidgetImpl for MeldStatusBar {}
    impl BoxImpl for MeldStatusBar {}

    /// Settings of the views, such as text wrapping
    fn display_menu() -> gtk::MenuButton {
        let menu = gio::Menu::new();
        for (label, action) in [
            (tr("Show line numbers"), "view-local.show-line-numbers"),
            (tr("Show whitespace"), "view-local.draw-spaces-bool"),
            (tr("Highlight current line"), "view-local.highlight-current-line-local"),
            (tr("Text wrapping"), "view-local.wrap-mode-bool"),
        ] {
            menu.append(Some(&label), Some(action));
        }
        let (button, label) = menu_button(&gtk::PopoverMenu::from_model(Some(&menu)));
        // TRANSLATORS: This is the status bar label for a group of settings,
        // such as text wrapping, show line numbers, whitespace, etc.
        label.set_text(&tr("Display"));
        button
    }

    impl MeldStatusBar {
        fn line_display(&self) -> (gtk::MenuButton, gtk::Label) {
            let entry = gtk::Entry::builder()
                .tooltip_text(tr("Line you want to move the cursor to"))
                .primary_icon_name("go-jump-symbolic")
                .primary_icon_activatable(false)
                .input_purpose(gtk::InputPurpose::Digits)
                .build();
            let popover = gtk::Popover::builder().child(&entry).build();

            let weak = self.obj().downgrade();
            // Lines are counted from 1 for the user, and from 0 in the program.
            let go_to_line = move |entry: &gtk::Entry| {
                let line = entry.text().trim().parse::<i32>().ok();
                if let (Some(obj), Some(line)) = (weak.upgrade(), line) {
                    obj.emit_by_name::<()>("go-to-line", &[&(line - 1).max(0)]);
                }
            };
            let weak = (self.obj().downgrade(), entry.downgrade());
            popover.connect_show(move |_| {
                let (Some(obj), Some(entry)) = (weak.0.upgrade(), weak.1.upgrade()) else { return };
                if let Some((line, _)) = obj.imp().cursor_position.get() {
                    entry.set_text(&(line + 1).to_string());
                }
                entry.grab_focus();
            });
            // GtkEntry passes changes on to the widget inside of it.
            if let Some(text) = entry.delegate() {
                text.connect_insert_text(|text, new, _| {
                    if !new.chars().all(char::is_numeric) {
                        text.stop_signal_emission_by_name("insert-text");
                    }
                });
            }
            let go = go_to_line.clone();
            entry.connect_changed(move |entry| {
                guard(|| go(entry));
            });
            let weak = popover.downgrade();
            entry.connect_activate(move |entry| {
                guard(|| go_to_line(entry));
                if let Some(popover) = weak.upgrade() {
                    popover.popdown();
                }
            });

            let (button, label) = menu_button(&popover);
            // A fixed width, so that other widgets do not move with the cursor.
            let width = cursor_label((1000, 100)).chars().count() as i32 - 2;
            label.set_width_chars(width);
            (button, label)
        }

        fn encoding_selector(&self) -> gtk::MenuButton {
            let obj = self.obj();
            let weak = (obj.downgrade(), obj.downgrade());
            let popover = encoding_chooser(
                move || weak.0.upgrade()?.source_encoding(),
                move |encoding| {
                    if let Some(obj) = weak.1.upgrade() {
                        obj.emit_by_name::<()>("encoding-changed", &[&encoding]);
                    }
                },
            );
            let (button, label) = menu_button(&popover);
            label.set_text(&encoding_label(self.source_encoding.borrow().as_ref()));
            obj.connect_source_encoding_notify(move |obj| {
                label.set_text(&encoding_label(obj.source_encoding().as_ref()));
            });
            button
        }

        fn highlighting_selector(&self) -> gtk::MenuButton {
            let obj = self.obj();
            let weak = (obj.downgrade(), obj.downgrade());
            let popover = language_chooser(
                move || weak.0.upgrade()?.source_language(),
                move |language| {
                    // Unlike the other values, this one is bound in both directions.
                    if let Some(obj) = weak.1.upgrade() {
                        obj.set_source_language(language);
                    }
                },
            );
            let (button, label) = menu_button(&popover);
            label.set_text(&language_label(self.source_language.borrow().as_ref()));
            obj.connect_source_language_notify(move |obj| {
                label.set_text(&language_label(obj.source_language().as_ref()));
            });
            button
        }
    }
}

glib::wrapper! {
    pub struct MeldStatusBar(ObjectSubclass<imp::MeldStatusBar>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl Default for MeldStatusBar {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl MeldStatusBar {
    pub fn set_cursor_position(&self, line: i32, column: i32) {
        self.imp().cursor_position.set(Some((line, column)));
        if let Some((_, label)) = self.imp().line_button.get() {
            label.set_text(&cursor_label((line, column)));
        }
    }

    /// Let the user enter a line number.
    pub fn start_go_to_line(&self) {
        if let Some((button, _)) = self.imp().line_button.get() {
            button.popup();
        }
    }

    pub fn connect_go_to_line(&self, f: impl Fn(i32) + 'static) {
        self.connect_local("go-to-line", false, move |args| {
            f(args[1].get().ok()?);
            None
        });
    }

    pub fn connect_encoding_changed(&self, f: impl Fn(Option<Encoding>) + 'static) {
        self.connect_local("encoding-changed", false, move |args| {
            f(args[1].get().ok()?);
            None
        });
    }
}
