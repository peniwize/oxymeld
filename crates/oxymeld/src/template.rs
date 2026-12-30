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

//! Signal handlers named in UI templates.
//!
//! The bindings support composite templates but not their `<signal>` elements.  Here GTK is
//! given a connect function that calls [`TemplateCallbacks::callback`] with the handler's name.

use glib::translate::*;
use glib::{ffi::gpointer, gobject_ffi, Value};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{ffi, glib};
use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};

pub trait TemplateCallbacks: ObjectSubclass
where
    <Self as ObjectSubclass>::Type: IsA<gtk::Widget>,
{
    /// Handle a signal.  `args[0]` is the object that emitted it.
    ///
    /// For signals that have a result, `None` means false (or the type's default), as it does
    /// in Python.
    fn callback(&self, handler: &str, args: &[Value]) -> Option<Value>;
}

/// Use a template from the resources, with its children and signal handlers.
///
/// To be called in `class_init`, in place of `bind_template`.
pub fn bind<T>(class: &mut T::Class)
where
    T: TemplateCallbacks + CompositeTemplate,
    T::Type: IsA<gtk::Widget>,
{
    T::bind_template(class);
    unsafe {
        ffi::gtk_widget_class_set_connect_func(
            class as *mut T::Class as *mut ffi::GtkWidgetClass,
            Some(connect::<T>),
            std::ptr::null_mut(),
            None,
        );
    }
}

/// Make widgets of a template available to [`child`].  To be called in `class_init` after [`bind`].
pub fn bind_children<T>(class: &mut T::Class, names: impl IntoIterator<Item = String>)
where
    T: ObjectSubclass,
    T::Class: WidgetClassSubclassExt,
{
    for name in names {
        class.bind_template_child(&name);
    }
}

/// A widget (or other object) of a template that was named in [`bind_children`].
///
/// Panics if there is none, which can only be a mistake in the program.
pub fn child<C: IsA<glib::Object>>(widget: &impl IsA<gtk::Widget>, name: &str) -> C {
    let object: Option<glib::Object> = unsafe {
        from_glib_none(ffi::gtk_widget_get_template_child(
            widget.as_ref().to_glib_none().0,
            widget.type_().into_glib(),
            name.to_glib_none().0,
        ))
    };
    object.and_downcast().unwrap_or_else(|| panic!("template child {name}"))
}

/// Run a signal handler.  A panic in it is reported by the panic hook and then ignored, like an
/// exception in Python: unwinding into C code would abort the program and lose unsaved work.
pub fn guard<R>(f: impl FnOnce() -> R) -> Option<R> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

unsafe extern "C" fn connect<T>(
    builder: *mut ffi::GtkBuilder,
    object: *mut gobject_ffi::GObject,
    signal: *const c_char,
    handler: *const c_char,
    _connect_object: *mut gobject_ffi::GObject,
    flags: gobject_ffi::GConnectFlags,
    _data: gpointer,
) where
    T: TemplateCallbacks,
    T::Type: IsA<gtk::Widget>,
{
    let handler = CStr::from_ptr(handler).to_string_lossy().into_owned();
    let signal = CStr::from_ptr(signal).to_string_lossy().into_owned();
    // GTK makes the widget that the template belongs to available under the name of its type.
    let name = T::Type::static_type().name();
    let widget = ffi::gtk_builder_get_object(builder, name.to_glib_none().0);
    if widget.is_null() {
        glib::g_critical!("oxymeld", "No {name} to connect {handler} to");
        return;
    }
    // Only borrowed: the widget is being created and its reference is still a floating one.  An
    // owned handle would take that reference, and destroy the widget when it is dropped.
    let widget: Borrowed<glib::Object> = from_glib_borrow(widget);
    let Some(widget) = widget.dynamic_cast_ref::<T::Type>() else {
        glib::g_critical!("oxymeld", "{} is not a {name}", widget.type_());
        return;
    };
    let object: Borrowed<glib::Object> = from_glib_borrow(object);
    let (signal_name, detail) =
        signal.split_once("::").map_or((&*signal, None), |(s, d)| (s, Some(d)));
    let Some(id) = glib::subclass::SignalId::lookup(signal_name, object.type_()) else {
        glib::g_critical!("oxymeld", "{} has no signal {signal}", object.type_());
        return;
    };
    let return_type: glib::Type = id.query().return_type().into();
    let after = flags & gobject_ffi::G_CONNECT_AFTER != 0;
    let widget = widget.downgrade();
    object.connect_local_id(id, detail.map(glib::Quark::from_str), after, move |args| {
        let result =
            widget.upgrade().and_then(|w| guard(|| w.imp().callback(&handler, args)).flatten());
        if return_type == glib::Type::UNIT {
            None
        } else {
            Some(result.unwrap_or_else(|| Value::from_type(return_type)))
        }
    });
}
