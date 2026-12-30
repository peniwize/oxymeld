// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.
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

//! A popover with a list in which the user can search.

use crate::misc::guard;
use glib::BoxedAnyObject;
use gtk::prelude::*;
use gtk::{gio, glib, pango, FilterChange, Orientation};
use std::rc::Rc;

/// Something that can be chosen, with the text that is shown for it
struct Choice<T> {
    label: String,
    value: T,
}

fn with_choice<T: 'static, R>(item: &glib::Object, f: impl FnOnce(&Choice<T>) -> R) -> Option<R> {
    let item = item.downcast_ref::<BoxedAnyObject>()?;
    let choice = item.try_borrow::<Choice<T>>().ok()?;
    Some(f(&choice))
}

fn label_factory<T: 'static>() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_child(Some(
                &gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::Middle).build(),
            ));
        }
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let label = item.child().and_downcast::<gtk::Label>();
        if let (Some(label), Some(object)) = (label, item.item()) {
            with_choice::<T, _>(&object, |choice| {
                label.set_text(&choice.label);
                label.set_tooltip_text(Some(&choice.label));
            });
        }
    });
    factory
}

/// A popover with a list, in which the user can search.
///
/// `choices` is called each time that it is opened.  `is_current` tells which value is selected when it is opened, and `chosen` gets the one that the
/// user has chosen.
pub fn chooser<T: Clone + 'static>(
    placeholder: &str,
    choices: impl Fn() -> Vec<(String, T)> + 'static,
    is_current: impl Fn(&T) -> bool + 'static,
    chosen: impl Fn(T) + 'static,
) -> gtk::Popover {
    let store = gio::ListStore::new::<BoxedAnyObject>();
    let entry = gtk::SearchEntry::builder().placeholder_text(placeholder).build();
    let weak = entry.downgrade();
    let filter = gtk::CustomFilter::new(move |item| {
        let text = weak.upgrade().map(|e| e.text().to_lowercase()).unwrap_or_default();
        with_choice::<T, _>(item, |c| c.label.to_lowercase().contains(&text)).unwrap_or(false)
    });
    let model = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
    let selection = gtk::SingleSelection::new(Some(model));
    let view = gtk::ListView::new(Some(selection.clone()), Some(label_factory::<T>()));
    view.set_single_click_activate(true);
    view.add_css_class("navigation-sidebar");
    let scrolled = gtk::ScrolledWindow::builder().child(&view).vexpand(true).build();
    let content = gtk::Box::new(Orientation::Vertical, 6);
    content.set_size_request(300, 400);
    content.append(&entry);
    content.append(&scrolled);
    let popover = gtk::Popover::builder().child(&content).build();

    let weak = popover.downgrade();
    let choose = Rc::new(move |item: Option<glib::Object>| {
        let value = item.and_then(|item| with_choice::<T, _>(&item, |c| c.value.clone()));
        if let (Some(value), Some(popover)) = (value, weak.upgrade()) {
            popover.popdown();
            guard(|| chosen(value));
        }
    });
    let activate = choose.clone();
    view.connect_activate(move |view, position| {
        activate(view.model().and_then(|m| m.item(position)));
    });
    let selected = selection.clone();
    entry.connect_activate(move |_| choose(selected.selected_item()));
    // The entry does not leave the Escape key to the popover.
    let weak = popover.downgrade();
    entry.connect_stop_search(move |_| {
        if let Some(popover) = weak.upgrade() {
            popover.popdown();
        }
    });
    let (weak, selected) = (view.downgrade(), selection.clone());
    entry.connect_search_changed(move |_| {
        filter.changed(FilterChange::Different);
        if let Some(view) = weak.upgrade().filter(|_| selected.n_items() > 0) {
            view.scroll_to(0, gtk::ListScrollFlags::SELECT, None);
        }
    });
    let weak = (entry.downgrade(), view.downgrade());
    popover.connect_show(move |_| {
        let (Some(entry), Some(view)) = (weak.0.upgrade(), weak.1.upgrade()) else { return };
        let choices = choices().into_iter();
        let objects: Vec<_> =
            choices.map(|(label, value)| BoxedAnyObject::new(Choice { label, value })).collect();
        store.splice(0, store.n_items(), &objects);
        entry.set_text("");
        let is_wanted = |&i: &u32| {
            let item = selection.item(i);
            item.and_then(|o| with_choice::<T, _>(&o, |c| is_current(&c.value))).unwrap_or(false)
        };
        if let Some(position) = (0..selection.n_items()).find(is_wanted) {
            view.scroll_to(position, gtk::ListScrollFlags::SELECT, None);
        }
        entry.grab_focus();
    });
    popover
}
