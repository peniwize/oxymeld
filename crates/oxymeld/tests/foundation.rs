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

//! Checks the parts of the design that rely on undocumented or unusual use of GTK.

mod common;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{cairo, gdk, glib};
use oxymeld::template::{self, TemplateCallbacks};
use oxymeld::ui::notebooklabel::NotebookLabel;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

mod view {
    use super::*;
    use glib::translate::*;

    #[derive(Default)]
    pub struct View {
        pub layers: Cell<u32>,
        pub pasted: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for View {
        const NAME: &'static str = "TestView";
        type Type = super::View;
        type ParentType = sourceview4::View;

        fn class_init(class: &mut Self::Class) {
            let class = class as *mut _ as *mut gtk::ffi::GtkTextViewClass;
            unsafe {
                (*class).draw_layer = Some(draw_layer);
                (*class).paste_clipboard = Some(paste_clipboard);
            }
        }
    }

    unsafe extern "C" fn draw_layer(
        view: *mut gtk::ffi::GtkTextView,
        layer: gtk::ffi::GtkTextViewLayer,
        context: *mut cairo::ffi::cairo_t,
    ) {
        let this = &*(view as *mut <View as ObjectSubclass>::Instance);
        this.imp().layers.set(this.imp().layers.get() + 1);
        let parent = View::type_data().as_ref().parent_class() as *mut gtk::ffi::GtkTextViewClass;
        if let Some(f) = (*parent).draw_layer {
            f(view, layer, context);
        }
    }

    unsafe extern "C" fn paste_clipboard(view: *mut gtk::ffi::GtkTextView) {
        let view: gtk::TextView = from_glib_none(view);
        let imp = view.downcast_ref::<super::View>().unwrap().imp();
        imp.pasted.set(imp.pasted.get() + 1);
    }

    impl ObjectImpl for View {}
    impl WidgetImpl for View {}
    impl ContainerImpl for View {}
    oxymeld::subclassable!(View: sourceview4::View, gtk::TextView);
}

glib::wrapper! {
    pub struct View(ObjectSubclass<view::View>)
        @extends sourceview4::View, gtk::TextView, gtk::Container, gtk::Widget;
}

mod templated {
    use super::*;

    #[derive(Default, gtk::CompositeTemplate)]
    #[template(file = "templated.ui")]
    pub struct Templated {
        #[template_child]
        pub button: TemplateChild<gtk::Button>,
        pub log: RefCell<Vec<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Templated {
        const NAME: &'static str = "TestTemplated";
        type Type = super::Templated;
        type ParentType = gtk::Box;
        fn class_init(class: &mut Self::Class) {
            template::bind::<Self>(class);
        }
        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }
    impl ObjectImpl for Templated {}
    impl WidgetImpl for Templated {}
    impl ContainerImpl for Templated {}
    impl BoxImpl for Templated {}
    impl TemplateCallbacks for Templated {
        fn callback(&self, handler: &str, _args: &[glib::Value]) -> Option<glib::Value> {
            self.log.borrow_mut().push(handler.to_owned());
            assert_ne!(handler, "panic", "expected by this test");
            (handler == "focus").then(|| true.to_value())
        }
    }
}

glib::wrapper! {
    pub struct Templated(ObjectSubclass<templated::Templated>)
        @extends gtk::Box, gtk::Container, gtk::Widget;
}

fn run_events() {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(300);
    while std::time::Instant::now() < end {
        gtk::main_iteration_do(false);
    }
}

fn main() {
    common::init();
    oxymeld::register_resources().unwrap();

    // Instances get their own signals, whichever is created first.
    let (a, b): (Templated, Templated) = (glib::Object::new(), glib::Object::new());
    b.imp().button.emit_clicked();
    assert!(a.imp().log.borrow().is_empty());
    assert_eq!(*b.imp().log.borrow(), ["before", "panic", "after"]);
    b.imp().button.set_label("x");
    assert_eq!(b.imp().log.borrow().last().unwrap(), "label");
    assert!(a.emit_by_name::<bool>("focus", &[&gtk::DirectionType::Down]));
    // The handlers do not keep the widget alive.
    let weak = a.downgrade();
    drop(a);
    assert!(weak.upgrade().is_none());

    let closed = Rc::new(Cell::new(0));
    let count = closed.clone();
    let label = NotebookLabel::new("one", move || count.set(count.get() + 1));
    label.set_label_text("two");
    assert_eq!(label.imp().label.text(), "two");
    assert_eq!(label.tooltip_text().unwrap(), "two");
    let row = label.child().unwrap().downcast::<gtk::Box>().unwrap();
    let button = row.children().into_iter().find_map(|c| c.downcast::<gtk::Button>().ok());
    button.unwrap().emit_clicked();
    assert_eq!(closed.get(), 1);
    for (button, expected) in [(1, 1), (2, 2)] {
        let mut event = gdk::Event::new(gdk::EventType::ButtonPress);
        unsafe {
            let raw: *mut gdk::ffi::GdkEvent =
                glib::translate::ToGlibPtrMut::to_glib_none_mut(&mut event).0;
            (*raw).button.button = button;
        }
        assert!(!label.emit_by_name::<bool>("button-press-event", &[&event]));
        assert_eq!(closed.get(), expected);
    }

    let view: View = glib::Object::new();
    view.buffer().unwrap().set_text("one\ntwo\n");
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.add(&view);
    window.show_all();
    run_events();
    assert!(view.imp().layers.get() >= 2, "draw_layer was not called");
    view.emit_by_name::<()>("paste-clipboard", &[]);
    assert_eq!(view.imp().pasted.get(), 1);
    println!("foundation: ok");
}
