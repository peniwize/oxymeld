// SPDX-FileCopyrightText: 2002-2009 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2011, 2013, 2018 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/listwidget.py` of Meld 3.24.1.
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

//! Simple lists that the user can edit; a port of `meld/ui/listwidget.py`.

use crate::misc::guard;
use crate::settings::settings;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, Orientation};
use oxymeld_core::i18n::tr;
use std::cell::{OnceCell, RefCell};

struct Row {
    widget: gtk::ListBoxRow,
    up: gtk::Button,
    down: gtk::Button,
    /// What is stored for the row
    value: Box<dyn Fn() -> glib::Variant>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SettingsList {
        pub key: OnceCell<&'static str>,
        pub list: gtk::ListBox,
        pub(super) rows: RefCell<Vec<Row>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SettingsList {
        const NAME: &'static str = "SettingsList";
        type Type = super::SettingsList;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for SettingsList {
        fn constructed(&self) {
            self.parent_constructed();
            self.list.set_selection_mode(gtk::SelectionMode::None);
            self.list.add_css_class("boxed-list");
            self.obj().set_child(Some(&self.list));
            self.obj().set_visible(false);
            self.accept_rows();
        }
    }

    impl WidgetImpl for SettingsList {}
    impl BinImpl for SettingsList {}

    impl SettingsList {
        fn position(&self, row: &gtk::ListBoxRow) -> Option<usize> {
            self.rows.borrow().iter().position(|r| r.widget == *row)
        }

        /// Let the user move a row to the place of another one with the mouse.
        fn accept_rows(&self) {
            let target =
                gtk::DropTarget::new(gtk::ListBoxRow::static_type(), gdk::DragAction::MOVE);
            let list = self.list.downgrade();
            target.connect_motion(move |_, _, y| {
                if let Some(list) = list.upgrade() {
                    match list.row_at_y(y as i32) {
                        Some(row) => list.drag_highlight_row(&row),
                        None => list.drag_unhighlight_row(),
                    }
                }
                gdk::DragAction::MOVE
            });
            let list = self.list.downgrade();
            target.connect_leave(move |_| {
                if let Some(list) = list.upgrade() {
                    list.drag_unhighlight_row();
                }
            });
            let weak = self.obj().downgrade();
            target.connect_drop(move |_, value, _, y| {
                let Some(obj) = weak.upgrade() else { return false };
                let imp = obj.imp();
                imp.list.drag_unhighlight_row();
                let from = value.get().ok().and_then(|row| imp.position(&row));
                let to = imp.list.row_at_y(y as i32).and_then(|row| imp.position(&row));
                // The row can be one of another list.
                let (Some(from), Some(to)) = (from, to) else { return false };
                guard(|| imp.move_row(from, to));
                true
            });
            self.list.add_controller(target);
        }

        pub fn move_row(&self, from: usize, to: usize) {
            if from == to {
                return;
            }
            let row = self.rows.borrow_mut().remove(from);
            self.list.remove(&row.widget);
            self.list.insert(&row.widget, to as i32);
            self.rows.borrow_mut().insert(to, row);
            self.changed();
        }

        fn move_by_button(&self, row: &gtk::ListBoxRow, button: &gtk::Button, offset: isize) {
            let Some(from) = self.position(row) else { return };
            let to = from.saturating_add_signed(offset);
            if to < self.rows.borrow().len() {
                self.move_row(from, to);
            }
            // The row has lost the focus.
            let buttons = {
                let rows = self.rows.borrow();
                rows.get(to).map(|r| [button.clone(), r.up.clone(), r.down.clone()])
            };
            let button = buttons.into_iter().flatten().find(|b| b.is_sensitive());
            if let Some(button) = button {
                button.grab_focus();
            }
        }

        fn remove(&self, row: &gtk::ListBoxRow) {
            let Some(position) = self.position(row) else { return };
            let next = {
                let mut rows = self.rows.borrow_mut();
                rows.remove(position);
                rows.get(position).or(rows.last()).map(|r| r.widget.clone())
            };
            self.list.remove(row);
            if let Some(next) = next {
                next.child_focus(gtk::DirectionType::TabForward);
            }
            self.changed();
        }

        pub fn update_buttons(&self) {
            let rows = self.rows.borrow();
            for (i, row) in rows.iter().enumerate() {
                row.up.set_sensitive(i > 0);
                row.down.set_sensitive(i + 1 < rows.len());
            }
            self.obj().set_visible(!rows.is_empty());
        }

        fn changed(&self) {
            self.update_buttons();
            self.obj().store();
        }

        pub fn row_button(
            &self,
            row: &gtk::ListBoxRow,
            icon: &str,
            tooltip: &str,
            clicked: fn(&Self, &gtk::ListBoxRow, &gtk::Button),
        ) -> gtk::Button {
            let button = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tooltip)
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let weak = (self.obj().downgrade(), row.downgrade());
            button.connect_clicked(move |button| {
                if let (Some(obj), Some(row)) = (weak.0.upgrade(), weak.1.upgrade()) {
                    guard(|| clicked(obj.imp(), &row, button));
                }
            });
            button
        }

        pub fn handle(&self, row: &gtk::ListBoxRow) -> gtk::Image {
            let handle = gtk::Image::from_icon_name("list-drag-handle-symbolic");
            handle.add_css_class("dim-label");
            handle.set_cursor_from_name(Some("grab"));
            let source = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
            let weak = row.downgrade();
            source.connect_prepare(move |source, x, y| {
                let row = weak.upgrade()?;
                let place = source
                    .widget()?
                    .compute_point(&row, &gtk::graphene::Point::new(x as f32, y as f32))?;
                let picture = gtk::WidgetPaintable::new(Some(&row));
                source.set_icon(Some(&picture), place.x() as i32, place.y() as i32);
                Some(gdk::ContentProvider::for_value(&row.to_value()))
            });
            handle.add_controller(source);
            handle
        }

        pub fn add(&self, content: &gtk::Widget, value: Box<dyn Fn() -> glib::Variant>) {
            let widget = gtk::ListBoxRow::builder().activatable(false).focusable(false).build();
            let up =
                self.row_button(&widget, "go-up-symbolic", &tr("Move item up"), |imp, row, b| {
                    imp.move_by_button(row, b, -1);
                });
            let down = self.row_button(
                &widget,
                "go-down-symbolic",
                &tr("Move item down"),
                |imp, row, b| {
                    imp.move_by_button(row, b, 1);
                },
            );
            let child = gtk::Box::builder()
                .orientation(Orientation::Horizontal)
                .spacing(6)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(12)
                .margin_end(6)
                .build();
            child.append(&self.handle(&widget));
            child.append(content);
            child.append(&up);
            child.append(&down);
            widget.set_child(Some(&child));
            self.list.append(&widget);
            self.rows.borrow_mut().push(Row { widget, up, down, value });
            self.update_buttons();
        }

        /// Let the user remove the last row.
        pub fn add_remove_button(&self, tooltip: &str) {
            let row = self.rows.borrow().last().map(|r| r.widget.clone());
            let Some(row) = row else { return };
            let button = self.row_button(&row, "user-trash-symbolic", tooltip, |imp, row, _| {
                imp.remove(row);
            });
            if let Some(child) = row.child().and_downcast::<gtk::Box>() {
                child.append(&button);
            }
        }
    }
}

glib::wrapper! {
    /// A list whose rows the user can move, and the setting that contains it.
    pub struct SettingsList(ObjectSubclass<imp::SettingsList>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl SettingsList {
    pub fn new(key: &'static str) -> Self {
        let list: Self = glib::Object::new();
        let _ = list.imp().key.set(key);
        list
    }

    /// Add a row at the end.  `value` tells what to store for it.  `remove` is the tooltip of the
    /// button to remove it, if there is to be one.
    pub fn push(
        &self,
        content: &impl IsA<gtk::Widget>,
        value: impl Fn() -> glib::Variant + 'static,
        remove: Option<&str>,
    ) {
        self.imp().add(content.upcast_ref(), Box::new(value));
        if let Some(tooltip) = remove {
            self.imp().add_remove_button(tooltip);
        }
    }

    /// Change the setting to what the list shows.
    pub fn store(&self) {
        let Some(key) = self.imp().key.get() else { return };
        let old = settings().value(key);
        let rows: Vec<_> = self.imp().rows.borrow().iter().map(|row| (row.value)()).collect();
        let new = glib::Variant::array_from_iter_with_type(old.type_().element(), rows);
        if new != old {
            if let Err(error) = settings().set_value(key, &new) {
                glib::g_warning!("oxymeld", "Cannot change the setting {key}: {error}");
            }
        }
    }
}
