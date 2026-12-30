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

//! GTK functions that the bindings lack.

use glib::translate::*;
use gtk::prelude::*;
use gtk::{gio, glib, pango};

/// Deprecated in GTK, but it is what Meld uses.
pub fn override_font(widget: &impl IsA<gtk::Widget>, font: &pango::FontDescription) {
    unsafe {
        gtk::ffi::gtk_widget_override_font(widget.as_ref().to_glib_none().0, font.to_glib_none().0);
    }
}

/// Attach a menu to a widget, whose actions it then uses.
pub fn attach_menu(menu: &gtk::Menu, widget: &impl IsA<gtk::Widget>) {
    unsafe {
        gtk::ffi::gtk_menu_attach_to_widget(
            menu.to_glib_none().0,
            widget.as_ref().to_glib_none().0,
            None,
        );
    }
}

/// Let the desktop open a URI.
pub fn show_uri(uri: &str) -> Result<(), glib::Error> {
    unsafe {
        let mut error = std::ptr::null_mut();
        let screen = gtk::gdk::Screen::default();
        let time = gtk::current_event_time();
        gtk::ffi::gtk_show_uri(screen.to_glib_none().0, uri.to_glib_none().0, time, &mut error);
        if error.is_null() {
            Ok(())
        } else {
            Err(from_glib_full(error))
        }
    }
}

/// Let a clipboard manager keep the contents of the clipboard when the program ends.
pub fn keep_clipboard(clipboard: &gtk::Clipboard) {
    unsafe {
        gtk::ffi::gtk_clipboard_set_can_store(clipboard.to_glib_none().0, std::ptr::null(), 0);
    }
}

/// Draw with this colour from now on.
pub fn set_source(context: &gtk::cairo::Context, colour: Option<&gtk::gdk::RGBA>) {
    let c = colour.copied().unwrap_or(gtk::gdk::RGBA::BLACK);
    context.set_source_rgba(c.red(), c.green(), c.blue(), c.alpha());
}

/// Deprecated in GTK, but it is what Meld uses.
pub fn background_color(context: &gtk::StyleContext, state: gtk::StateFlags) -> gtk::gdk::RGBA {
    unsafe {
        let mut colour = std::mem::zeroed::<gtk::gdk::ffi::GdkRGBA>();
        gtk::ffi::gtk_style_context_get_background_color(
            context.to_glib_none().0,
            state.into_glib(),
            &mut colour,
        );
        gtk::gdk::RGBA::new(colour.red, colour.green, colour.blue, colour.alpha)
    }
}

/// The place in the text nearest to a point.  Unlike the function of the bindings, this one gives
/// a result also where there is no text.
pub fn iter_at_location(view: &impl IsA<gtk::TextView>, x: i32, y: i32) -> gtk::TextIter {
    unsafe {
        let mut iter = gtk::TextIter::uninitialized();
        let view = view.as_ref().to_glib_none().0;
        gtk::ffi::gtk_text_view_get_iter_at_location(view, iter.to_glib_none_mut().0, x, y);
        iter
    }
}

/// The style of a flat button, to draw one without having a widget.
///
/// Like `get_style(None, 'button.flat.image-button')`, which uses only the first class.
pub fn button_style() -> gtk::StyleContext {
    let path = gtk::WidgetPath::new();
    path.append_type(glib::Type::UNIT);
    path.iter_set_object_name(-1, Some("button"));
    path.iter_add_class(-1, "flat");
    let context = gtk::StyleContext::new();
    context.set_path(&path);
    context.set_state(path.iter_get_state(-1));
    context
}

glib::wrapper! {
    /// A deprecated container that the bindings leave out.
    pub struct Alignment(Object<gtk::ffi::GtkAlignment, gtk::ffi::GtkAlignmentClass>)
        @extends gtk::Bin, gtk::Container, gtk::Widget,
        @implements gtk::Buildable;

    match fn {
        type_ => || gtk::ffi::gtk_alignment_get_type(),
    }
}

/// Whether GtkTextView has measured all lines.
///
/// It does that when idle, from the first to the last one, and at once where the user looks.  Until
/// then lines have no height.  There is no function to ask for this, so a few unmeasured lines among
/// very many may be missed.
pub fn is_text_measured(view: &impl IsA<gtk::TextView>) -> bool {
    const SAMPLES: i64 = 64;
    let view = view.upcast_ref::<gtk::TextView>();
    let Some(buffer) = view.buffer() else { return true };
    let (end, height) = view.line_yrange(&buffer.end_iter());
    let last = i64::from(buffer.line_count()) - 1;
    let line_height = |line: i64| i64::from(view.line_yrange(&buffer.iter_at_line(line as i32)).1);
    height > 0
        // No line is lower than an empty one, and hardly any is lower than the last one.
        && i64::from(end) >= last * i64::from(height).min(line_height(0))
        // Wrapped lines could make up for unmeasured ones.
        && (1..SAMPLES).all(|i| line_height(last * i / SAMPLES) > 0)
}

/// An action that shows and switches a boolean property, like `GPropertyAction`, which however
/// owns the object: together with an object that owns its actions, neither would ever be freed.
pub fn property_action(
    object: &impl IsA<glib::Object>,
    property: &'static str,
) -> gio::SimpleAction {
    let object: &glib::Object = object.upcast_ref();
    let state = object.property::<bool>(property);
    let action = gio::SimpleAction::new_stateful(property, None, &state.to_variant());
    let weak = object.downgrade();
    // Without a handler for "activate", that asks for the opposite state.
    action.connect_change_state(move |_, state| {
        if let (Some(object), Some(state)) = (weak.upgrade(), state.and_then(|s| s.get::<bool>())) {
            object.set_property(property, state);
        }
    });
    let weak = action.downgrade();
    object.connect_notify_local(Some(property), move |object, _| {
        if let Some(action) = weak.upgrade() {
            action.set_state(&object.property::<bool>(property).to_variant());
        }
    });
    action
}
