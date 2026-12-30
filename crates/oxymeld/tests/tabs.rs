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

//! Tests the document interface, the notebook and the saved window state.

mod common;

use gtk::glib::translate::ToGlibPtrMut;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use oxymeld::melddoc::{ComparisonState, DocBase, DocImpl, DocWindow, MeldDoc, MeldDocExt};
use oxymeld::ui::notebook::MeldNotebook;
use oxymeld::ui::notebooklabel::NotebookLabel;
use oxymeld::windowstate::SavedWindowState;
use std::cell::RefCell;
use std::rc::Rc;

mod doc {
    use super::*;

    #[derive(Default)]
    pub struct Doc {
        pub base: DocBase,
        pub log: RefCell<Vec<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Doc {
        const NAME: &'static str = "TestDoc";
        type Type = super::Doc;
        type ParentType = gtk::Box;
        type Interfaces = (MeldDoc,);

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("meld-file-diff");
        }
    }
    impl ObjectImpl for Doc {}
    impl WidgetImpl for Doc {}
    impl ContainerImpl for Doc {}
    impl BoxImpl for Doc {}

    impl DocImpl for Doc {
        fn base(&self) -> Option<&DocBase> {
            Some(&self.base)
        }
        fn next_diff(&self, direction: gdk::ScrollDirection) {
            self.log.borrow_mut().push(format!("{direction:?}"));
        }
        fn filter_visibility(&self) -> (bool, bool, bool) {
            (true, false, true)
        }
    }
}

glib::wrapper! {
    pub struct Doc(ObjectSubclass<doc::Doc>)
        @extends gtk::Box, gtk::Container, gtk::Widget,
        @implements MeldDoc;
}

struct Window(gtk::Window, RefCell<Vec<String>>);

impl DocWindow for Window {
    fn widget(&self) -> gtk::Widget {
        self.0.clone().upcast()
    }
    fn set_filter_visibility(&self, text: bool, folder: bool, vc: bool) {
        self.1.borrow_mut().push(format!("{text} {folder} {vc}"));
    }
    fn set_conflict_visibility(&self, visible: bool) {
        self.1.borrow_mut().push(format!("{visible}"));
    }
}

fn run_events() {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(200);
    while std::time::Instant::now() < end {
        gtk::main_iteration_do(false);
    }
}

/// Activate the key binding of a widget, as pressing the key would do.
fn press(
    widget: &impl IsA<gtk::Widget>,
    key: gdk::keys::Key,
    modifiers: gdk::ModifierType,
) -> bool {
    let widget = widget.as_ref();
    let keymap = gdk::Keymap::for_display(&widget.display()).unwrap();
    let code = keymap.entries_for_keyval(*key)[0].keycode();
    let mut event = gdk::Event::new(gdk::EventType::KeyPress);
    unsafe {
        let raw: *mut gdk::ffi::GdkEvent = event.to_glib_none_mut().0;
        (*raw).key.window = glib::translate::IntoGlibPtr::into_glib_ptr(widget.window().unwrap());
        (*raw).key.keyval = *key;
        (*raw).key.hardware_keycode = code as u16;
        (*raw).key.state = glib::translate::IntoGlib::into_glib(modifiers);
    }
    unsafe {
        let raw: *mut gdk::ffi::GdkEvent = event.to_glib_none_mut().0;
        gtk::ffi::gtk_bindings_activate_event(widget.as_ptr() as *mut _, raw as *mut _) != 0
    }
}

fn main() {
    common::init();
    oxymeld::register_resources().unwrap();
    let provider = gtk::CssProvider::new();
    provider.load_from_resource("/io/github/peniwize/Oxymeld/meld.css");
    gtk::StyleContext::add_provider_for_screen(
        &gdk::Screen::default().unwrap(),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let notebook: MeldNotebook = glib::Object::new();
    let titles = Rc::new(RefCell::new(Vec::new()));
    let log = titles.clone();
    notebook.connect_local("page-label-changed", false, move |args| {
        log.borrow_mut().push(args[1].get::<String>().unwrap());
        None
    });
    let docs: Vec<Doc> = (0..3).map(|_| glib::Object::new()).collect();
    for (i, doc) in docs.iter().enumerate() {
        doc.show();
        notebook.append_page(doc, Some(&NotebookLabel::new("", || {})));
        assert_eq!(notebook.shows_tabs(), i > 0);
        doc.emit_label_changed(&format!("doc {i}"), (i == 1).then_some("tip"));
    }
    // Only the current page determines the title of the window.
    assert_eq!(*titles.borrow(), ["doc 0"]);
    let label = notebook.tab_label(&docs[1]).and_downcast::<NotebookLabel>().unwrap();
    assert_eq!(
        (label.label_text(), label.tooltip_text().unwrap().to_string()),
        ("doc 1".into(), "tip".into())
    );

    let window = Window(gtk::Window::new(gtk::WindowType::Toplevel), RefCell::default());
    window.0.add(&notebook);
    window.0.show_all();
    run_events();

    let alt = gdk::ModifierType::MOD1_MASK;
    assert!(press(&notebook, gdk::keys::constants::_3, alt));
    assert_eq!(notebook.current_page(), Some(2));
    let order = || -> Vec<_> { docs.iter().map(|d| notebook.page_num(d).unwrap()).collect() };
    let popup = notebook.action_group("popup").unwrap();
    for (action, expected) in [
        ("tabmoveleft", [0, 2, 1]),
        ("tabmoveleft", [1, 2, 0]),
        ("tabmoveleft", [1, 2, 0]),
        ("tabmoveright", [0, 2, 1]),
        ("tabmoveright", [0, 1, 2]),
        ("tabmoveright", [0, 1, 2]),
    ] {
        popup.activate_action(action, None);
        assert_eq!(order(), expected, "{action}");
    }

    // Through the interface, as the main window does it
    let doc = notebook.nth_page(Some(2)).and_downcast::<MeldDoc>().unwrap();
    assert!(press(&docs[2], gdk::keys::constants::Down, alt));
    assert!(press(&docs[2], gdk::keys::constants::Up, alt));
    assert_eq!(*docs[2].imp().log.borrow(), ["Down", "Up"]);
    doc.container_switch_in(&window);
    assert_eq!(*window.1.borrow(), ["true false true", "false"]);
    let action = gio::SimpleAction::new_stateful("x", None, &false.to_variant());
    docs[2].imp().base.view_action_group.add_action(&action);
    assert!(window.0.action_group("view").is_some());
    docs[2].imp().base.set_action_state("x", true);
    assert_eq!(docs[2].imp().base.action_state("x"), Some(true));
    doc.container_switch_out(&window);
    assert!(window.0.action_group("view").is_none());

    let states = Rc::new(RefCell::new(Vec::new()));
    let log = states.clone();
    doc.connect_local("tab-state-changed", false, move |args| {
        log.borrow_mut().push((args[1].get::<i32>().unwrap(), args[2].get::<i32>().unwrap()));
        None
    });
    doc.set_state(ComparisonState::Closing);
    doc.set_state(ComparisonState::Closing);
    doc.set_state(ComparisonState::Normal);
    assert_eq!(*states.borrow(), [(0, 1), (1, 0)]);
    docs[2].imp().base.scheduler.add_once(|| unreachable!());
    doc.action_stop();
    assert!(!docs[2].imp().base.scheduler.tasks_pending());

    for doc in &docs {
        notebook.remove_page(notebook.page_num(doc));
        doc.emit_label_changed("removed", None);
    }
    assert!(!notebook.shows_tabs());
    assert!(!titles.borrow().iter().any(|t| t == "removed"));

    // The size of a window is that of the one before.
    let first = gtk::Window::new(gtk::WindowType::Toplevel);
    let state = SavedWindowState::default();
    state.bind(&first);
    first.show_all();
    first.resize(431, 287);
    run_events();
    assert_eq!((state.width(), state.height()), (431, 287));
    let second = gtk::Window::new(gtk::WindowType::Toplevel);
    let state = SavedWindowState::default();
    state.bind(&second);
    assert_eq!(second.default_size(), (431, 287));
    println!("tabs: ok");
}
