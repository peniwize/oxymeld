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

//! Subclassing of GTK classes, as far as the support of the bindings is not sufficient.

use gtk::glib::subclass::prelude::*;
use gtk::prelude::*;

/// Allow a type to derive from classes whose bindings lack subclassing support.
///
/// List the parent class and its ancestors up to, but not including, the first one that the
/// bindings support.  Virtual functions of the listed classes are not wrapped: replace them in
/// `ObjectSubclass::class_init`.
///
/// This is sound because class and instance structures of the listed classes come from the
/// `-sys` crates, i.e. the sizes GObject needs are right, and no function pointer is changed.
#[macro_export]
macro_rules! subclassable {
    ($imp:ty: $($class:ty),+ $(,)?) => {
        $(unsafe impl gtk::glib::subclass::types::IsSubclassable<$imp> for $class {})+
    };
}

/// Restore the inherited way in which the children of a container are matched by style sheets.
///
/// Call this in `class_init` of every container.  The bindings always replace the virtual
/// function `get_path_for_child`, if only by one that calls the original.  But GTK looks at the
/// function: if it is not its own, then the children are matched by that path, in which the
/// internal nodes of widgets (such as the tabs of a notebook) are missing.
pub fn keep_style_path<T: ObjectSubclass>(class: &mut T::Class)
where
    T::Type: IsA<gtk::Container>,
{
    let class = class as *mut T::Class as *mut gtk::ffi::GtkContainerClass;
    unsafe {
        let parent = T::type_data().as_ref().parent_class() as *mut gtk::ffi::GtkContainerClass;
        (*class).get_path_for_child = (*parent).get_path_for_child;
    }
}
