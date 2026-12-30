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

//! Small helpers for the use of GTK.

use crate::buffer::BufferPlaces;
use crate::misc::guard;
use gtk::prelude::*;
use gtk::{cairo, gdk, gio, glib, graphene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Let the desktop open a URI.
pub fn show_uri(uri: &str) {
    let uri = uri.to_owned();
    crate::misc::spawn(async move {
        let launcher = gtk::UriLauncher::new(&uri);
        if let Err(error) = launcher.launch_future(crate::misc::active_window().as_ref()).await {
            glib::g_critical!("oxymeld", "Cannot open {uri}: {error}");
        }
    });
}

/// Draw with this colour from now on.
pub fn set_source(context: &cairo::Context, colour: Option<&gdk::RGBA>) {
    let c = colour.copied().unwrap_or(gdk::RGBA::BLACK);
    let [r, g, b, a] = [c.red(), c.green(), c.blue(), c.alpha()].map(f64::from);
    context.set_source_rgba(r, g, b, a);
}

/// Fill a rectangle: x, y, width and height.
pub fn fill_rect(snapshot: &gtk::Snapshot, colour: Option<&gdk::RGBA>, rect: [f32; 4]) {
    if let Some(colour) = colour.filter(|c| !c.is_clear()) {
        let [x, y, width, height] = rect;
        if width > 0.0 && height > 0.0 {
            snapshot.append_color(colour, &graphene::Rect::new(x, y, width, height));
        }
    }
}

/// Show a menu at a place in a widget, which must be able to have other children than its own.
pub fn popup_menu(
    widget: &impl IsA<gtk::Widget>,
    model: &impl IsA<gio::MenuModel>,
    place: (f64, f64),
) {
    let menu = gtk::PopoverMenu::from_model(Some(model));
    menu.set_parent(widget);
    menu.set_has_arrow(false);
    menu.set_halign(gtk::Align::Start);
    menu.set_pointing_to(Some(&gdk::Rectangle::new(place.0 as i32, place.1 as i32, 1, 1)));
    menu.connect_closed(|menu| {
        // The action of the chosen item is run after this.
        let menu = menu.clone();
        glib::idle_add_local_once(move || menu.unparent());
    });
    menu.popup();
}

/// Let the user drop files on a widget, before any of its children gets them, except for those
/// that accept files in the same way.
pub fn accept_files(widget: &impl IsA<gtk::Widget>, dropped: impl Fn(Vec<gio::File>) + 'static) {
    let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    target.set_name(Some(FILE_TARGET));
    target.set_propagation_phase(gtk::PropagationPhase::Capture);
    target.connect_drop(move |target, value, x, y| {
        if let Some((inner, x, y)) = target.widget().and_then(|w| inner_file_target(&w, x, y)) {
            let value = glib::BoxedValue(value.clone());
            return inner.emit_by_name::<bool>("drop", &[&value, &x, &y]);
        }
        let files = value.get::<gdk::FileList>().map(|l| l.files()).unwrap_or_default();
        let has_files = !files.is_empty();
        if has_files {
            guard(|| dropped(files));
        }
        has_files
    });
    widget.add_controller(target);
}

const FILE_TARGET: &str = "meld-files";

/// Where to drop files at a place in a widget, if one of its children accepts them.
///
/// GTK gives them to the outer widget, and only to that one.
fn inner_file_target(widget: &gtk::Widget, x: f64, y: f64) -> Option<(gtk::DropTarget, f64, f64)> {
    let picked = widget.pick(x, y, gtk::PickFlags::DEFAULT)?;
    let mut inner = Some(picked).filter(|w| w != widget);
    while let Some(child) = inner {
        let controllers = child.observe_controllers();
        let targets = controllers.iter::<glib::Object>().flatten();
        let mut targets = targets.filter_map(|c| c.downcast::<gtk::DropTarget>().ok());
        if let Some(target) = targets.find(|t| t.name().as_deref() == Some(FILE_TARGET)) {
            let point = graphene::Point::new(x as f32, y as f32);
            let point = widget.compute_point(&child, &point)?;
            return Some((target, point.x().into(), point.y().into()));
        }
        inner = child.parent().filter(|p| p != widget);
    }
    None
}

/// The place in the text nearest to a point.  Unlike the function of the bindings, this one gives
/// a result also where there is no text.
pub fn iter_at_location(view: &impl IsA<gtk::TextView>, x: i32, y: i32) -> gtk::TextIter {
    use glib::translate::*;
    unsafe {
        let mut iter = gtk::TextIter::uninitialized();
        let view = view.as_ref().to_glib_none().0;
        gtk::ffi::gtk_text_view_get_iter_at_location(view, iter.to_glib_none_mut().0, x, y);
        iter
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
    let buffer = view.buffer();
    let (end, height) = view.line_yrange(&buffer.end_iter());
    let last = i64::from(buffer.line_count()) - 1;
    let line_height = |line: i64| i64::from(view.line_yrange(&buffer.start_of_line(line as i32)).1);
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

/// The window of a widget, with what is connected to it
type Connected = Option<(glib::WeakRef<gtk::Window>, [glib::SignalHandlerId; 2])>;

/// Call a function when a widget gets the focus in an active window, and when it loses it.
///
/// GtkEventControllerFocus does not always tell this: when the focus goes from one widget to
/// another while GTK handles something else, both can be left as if they had it.
pub fn follow_focus(widget: &impl IsA<gtk::Widget>, changed: impl Fn(bool) + 'static) {
    let has_focus = Cell::new(false);
    let weak = widget.upcast_ref::<gtk::Widget>().downgrade();
    let update = Rc::new(move || {
        let Some(widget) = weak.upgrade() else { return };
        let window = widget.root().and_downcast::<gtk::Window>();
        let window = window.filter(|window| window.is_active());
        let focus = window.and_then(|window| RootExt::focus(&window));
        let is_focused = focus.as_ref() == Some(&widget);
        if has_focus.replace(is_focused) != is_focused {
            guard(|| changed(is_focused));
        }
    });
    let connected: RefCell<Connected> = RefCell::default();
    widget.upcast_ref::<gtk::Widget>().connect_root_notify(move |widget| {
        if let Some((window, handlers)) = connected.take() {
            if let Some(window) = window.upgrade() {
                handlers.into_iter().for_each(|handler| window.disconnect(handler));
            }
        }
        if let Some(window) = widget.root().and_downcast::<gtk::Window>() {
            let (first, second) = (update.clone(), update.clone());
            let handlers = [
                window.connect_focus_widget_notify(move |_| first()),
                window.connect_is_active_notify(move |_| second()),
            ];
            connected.replace(Some((window.downgrade(), handlers)));
        }
        update();
    });
}
