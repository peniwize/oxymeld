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

use crate::ui::bufferselectors::{
    encoding_label, language_label, EncodingSelector, SourceLangSelector,
};
use glib::subclass::Signal;
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, pango};
use oxymeld_core::i18n::tr;
use sourceview4::{Encoding, Language};
use std::cell::{Cell, OnceCell, RefCell};
use std::sync::OnceLock;

const BUTTON_STYLE: &[u8] = b"
    * {
      padding: 1px 8px 2px 4px;
      border: 0;
      outline-width: 0;
    }
    ";

mod button_imp {
    use super::*;

    #[derive(Default)]
    pub struct MeldStatusMenuButton {
        pub label: OnceCell<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldStatusMenuButton {
        const NAME: &'static str = "MeldStatusMenuButton";
        type Type = super::MeldStatusMenuButton;
        type ParentType = gtk::MenuButton;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
        }
    }

    impl ObjectImpl for MeldStatusMenuButton {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            let provider = gtk::CssProvider::new();
            if let Err(error) = provider.load_from_data(BUTTON_STYLE) {
                glib::g_critical!("oxymeld", "Invalid style: {error}");
            }
            let context = obj.style_context();
            context.add_provider(&provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            context.add_class("flat");

            let label = gtk::Label::new(None);
            label.set_single_line_mode(true);
            label.set_halign(gtk::Align::Start);
            label.set_valign(gtk::Align::Baseline);
            label.set_xalign(1.0);
            label.set_ellipsize(pango::EllipsizeMode::End);
            let arrow =
                gtk::Image::from_icon_name(Some("pan-down-symbolic"), gtk::IconSize::SmallToolbar);
            arrow.set_valign(gtk::Align::Baseline);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 3);
            content.add(&label);
            content.add(&arrow);
            content.show_all();
            if let Some(old) = obj.child() {
                obj.remove(&old);
            }
            obj.add(&content);
            let _ = self.label.set(label);
        }
    }

    impl WidgetImpl for MeldStatusMenuButton {}
    impl ContainerImpl for MeldStatusMenuButton {}
    impl BinImpl for MeldStatusMenuButton {}
    impl ButtonImpl for MeldStatusMenuButton {}
    impl ToggleButtonImpl for MeldStatusMenuButton {}
    impl MenuButtonImpl for MeldStatusMenuButton {}
}

glib::wrapper! {
    /// A small button with an arrow
    pub struct MeldStatusMenuButton(ObjectSubclass<button_imp::MeldStatusMenuButton>)
        @extends gtk::MenuButton, gtk::ToggleButton, gtk::Button, gtk::Bin, gtk::Container,
            gtk::Widget,
        @implements gtk::Actionable, gtk::Buildable;
}

impl MeldStatusMenuButton {
    fn with_popover(popover: &gtk::Popover) -> Self {
        let button: Self = glib::Object::new();
        popover.set_position(gtk::PositionType::Top);
        button.set_popover(Some(popover));
        button.show();
        button
    }

    fn label_widget(&self) -> &gtk::Label {
        self.imp().label.get().expect("set by the constructor")
    }

    fn set_markup(&self, markup: &str) {
        if self.label_widget().text() != markup {
            self.label_widget().set_markup(markup);
        }
    }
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
        pub line_button: OnceCell<MeldStatusMenuButton>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldStatusBar {
        const NAME: &'static str = "MeldStatusBar";
        type Type = super::MeldStatusBar;
        type ParentType = gtk::Statusbar;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
        }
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
            self.source_encoding.replace(Encoding::utf8());
            let obj = self.obj();
            obj.set_margin(0);
            obj.set_spacing(6);
            let Some(area) = obj.message_area().and_downcast::<gtk::Box>() else { return };
            area.set_spacing(6);
            if let Some(label) = area.children().into_iter().next().and_downcast::<gtk::Label>() {
                label.set_ellipsize(pango::EllipsizeMode::None);
                area.remove(&label);
                area.pack_end(&label, false, true, 0);
            }
        }
    }

    impl WidgetImpl for MeldStatusBar {
        fn realize(&self) {
            self.parent_realize();
            if self.line_button.get().is_some() {
                return;
            }
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            self.obj().pack_end(&content, false, true, 0);
            let line_button = self.line_display();
            content.pack_end(&line_button, false, true, 0);
            let _ = self.line_button.set(line_button);
            content.pack_end(&self.highlighting_selector(), false, true, 0);
            content.pack_end(&self.encoding_selector(), false, true, 0);
            content.pack_end(&display_menu(), false, true, 0);
            content.show_all();
            // Of a comparison that was loaded in a hidden tab; the original shows nothing.
            if let Some((line, column)) = self.cursor_position.get() {
                self.obj().set_cursor_position(line, column);
            }
        }
    }

    impl ContainerImpl for MeldStatusBar {}
    impl BoxImpl for MeldStatusBar {}
    crate::subclassable!(MeldStatusBar: gtk::Statusbar);

    /// Settings of the views, such as text wrapping
    fn display_menu() -> MeldStatusMenuButton {
        let builder =
            gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/statusbar-menu.ui");
        let popover = gtk::Popover::new(None::<&gtk::Widget>);
        if let Some(menu) = builder.object::<gio::Menu>("statusbar-menu") {
            popover.bind_model(Some(&menu), Some("view-local"));
        }
        let button = MeldStatusMenuButton::with_popover(&popover);
        // TRANSLATORS: This is the status bar label for a group of settings,
        // such as text wrapping, show line numbers, whitespace, etc.
        button.set_markup(&tr("Display"));
        button
    }

    impl MeldStatusBar {
        fn line_display(&self) -> MeldStatusMenuButton {
            let entry = gtk::Entry::new();
            entry.set_tooltip_text(Some(&tr("Line you want to move the cursor to")));
            let icon = gtk::EntryIconPosition::Primary;
            entry.set_icon_from_icon_name(icon, Some("go-jump-symbolic"));
            entry.set_icon_activatable(icon, false);
            entry.set_input_purpose(gtk::InputPurpose::Digits);

            let grid = gtk::Grid::new();
            grid.set_border_width(6);
            grid.add(&entry);
            grid.show_all();
            let popover = gtk::Popover::new(None::<&gtk::Widget>);
            popover.add(&grid);

            let weak = self.obj().downgrade();
            // Lines are counted from 1 for the user, and from 0 in the program.
            let go_to_line = move |entry: &gtk::Entry| {
                let line = entry.text().trim().parse::<i32>().ok();
                if let (Some(obj), Some(line)) = (weak.upgrade(), line) {
                    obj.emit_by_name::<()>("go-to-line", &[&(line - 1).max(0)]);
                }
            };
            let weak = self.obj().downgrade();
            entry.connect_map(move |entry| {
                let position = weak.upgrade().and_then(|o| o.imp().cursor_position.get());
                if let Some((line, _)) = position {
                    entry.set_text(&(line + 1).to_string());
                }
            });
            entry.connect_insert_text(|entry, text, _| {
                if !text.chars().all(char::is_numeric) {
                    entry.stop_signal_emission_by_name("insert-text");
                }
            });
            entry.connect_changed(glib::clone!(@strong go_to_line => move |e| go_to_line(e)));
            let weak = popover.downgrade();
            entry.connect_activate(move |entry| {
                go_to_line(entry);
                if let Some(popover) = weak.upgrade() {
                    popover.popdown();
                }
            });

            let button = MeldStatusMenuButton::with_popover(&popover);
            // A fixed width, so that other widgets do not move with the cursor.
            let width = cursor_label((1000, 100)).chars().count() as i32 - 2;
            button.label_widget().set_width_chars(width);
            button
        }

        fn encoding_selector(&self) -> MeldStatusMenuButton {
            let selector: EncodingSelector = glib::Object::new();
            let popover = gtk::Popover::new(None::<&gtk::Widget>);
            popover.add(&selector);
            let (obj, pop) = (self.obj().downgrade(), popover.downgrade());
            selector.connect_selected(move |encoding| {
                let (Some(obj), Some(popover)) = (obj.upgrade(), pop.upgrade()) else { return };
                obj.emit_by_name::<()>("encoding-changed", &[&encoding]);
                popover.hide();
            });
            let obj = self.obj().downgrade();
            selector.connect_map(move |selector| {
                let encoding = obj.upgrade().and_then(|o| o.source_encoding());
                selector.select_value(encoding.as_ref());
            });
            let button = MeldStatusMenuButton::with_popover(&popover);
            button.set_markup(&encoding_label(self.source_encoding.borrow().as_ref()));
            let weak = button.downgrade();
            self.obj().connect_source_encoding_notify(move |obj| {
                if let Some(button) = weak.upgrade() {
                    button.set_markup(&encoding_label(obj.source_encoding().as_ref()));
                }
            });
            button
        }

        fn highlighting_selector(&self) -> MeldStatusMenuButton {
            let selector: SourceLangSelector = glib::Object::new();
            let popover = gtk::Popover::new(None::<&gtk::Widget>);
            popover.add(&selector);
            let (obj, pop) = (self.obj().downgrade(), popover.downgrade());
            selector.connect_selected(move |language| {
                let (Some(obj), Some(popover)) = (obj.upgrade(), pop.upgrade()) else { return };
                // Unlike the other values, this one is bound in both directions.
                obj.set_source_language(language);
                popover.hide();
            });
            let obj = self.obj().downgrade();
            selector.connect_map(move |selector| {
                let language = obj.upgrade().and_then(|o| o.source_language());
                selector.select_value(language.as_ref());
            });
            let button = MeldStatusMenuButton::with_popover(&popover);
            button.set_markup(&language_label(self.source_language.borrow().as_ref()));
            let weak = button.downgrade();
            self.obj().connect_source_language_notify(move |obj| {
                if let Some(button) = weak.upgrade() {
                    button.set_markup(&language_label(obj.source_language().as_ref()));
                }
            });
            button
        }
    }
}

/// A short text for line and column, which are counted from 0
fn cursor_label((line, column): (i32, i32)) -> String {
    tr("Ln {line}, Col {column}").replacen("{line}", &(line + 1).to_string(), 1).replacen(
        "{column}",
        &(column + 1).to_string(),
        1,
    )
}

glib::wrapper! {
    pub struct MeldStatusBar(ObjectSubclass<imp::MeldStatusBar>)
        @extends gtk::Statusbar, gtk::Box, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Orientable;
}

impl MeldStatusBar {
    pub fn set_cursor_position(&self, line: i32, column: i32) {
        self.imp().cursor_position.set(Some((line, column)));
        if let Some(button) = self.imp().line_button.get() {
            button.set_markup(&cursor_label((line, column)));
        }
    }

    /// Let the user enter a line number.
    pub fn start_go_to_line(&self) {
        if let Some(button) = self.imp().line_button.get() {
            button.clicked();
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
