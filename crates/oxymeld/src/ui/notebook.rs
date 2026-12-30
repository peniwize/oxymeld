// SPDX-FileCopyrightText: 2015-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/notebook.py` of Meld 3.24.1.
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

//! The tabs; a port of `meld/ui/notebook.py`.

use super::gtkutil::attach_menu;
use super::notebooklabel::NotebookLabel;
use crate::template::guard;
use glib::subclass::Signal;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{OnceCell, RefCell};
use std::sync::OnceLock;

const CSS: &str = r#"
@binding-set TabSwitchBindings {
  bind "<Alt>1" { "tab-switch" (0) };
  bind "<Alt>2" { "tab-switch" (1) };
  bind "<Alt>3" { "tab-switch" (2) };
  bind "<Alt>4" { "tab-switch" (3) };
  bind "<Alt>5" { "tab-switch" (4) };
  bind "<Alt>6" { "tab-switch" (5) };
  bind "<Alt>7" { "tab-switch" (6) };
  bind "<Alt>8" { "tab-switch" (7) };
  bind "<Alt>9" { "tab-switch" (8) };
  bind "<Alt>0" { "tab-switch" (9) };
}
notebook.meld-notebook { -gtk-key-bindings: TabSwitchBindings; }
"#;

const MENU: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<interface>
  <menu id="tab-menu">
    <item>
      <attribute name="label" translatable="yes">Move _Left</attribute>
      <attribute name="action">popup.tabmoveleft</attribute>
    </item>
    <item>
      <attribute name="label" translatable="yes">Move _Right</attribute>
      <attribute name="action">popup.tabmoveright</attribute>
    </item>
    <item>
      <attribute name="label" translatable="yes">_Close</attribute>
      <attribute name="action">win.close</attribute>
    </item>
  </menu>
</interface>"#;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct MeldNotebook {
        pub actions: OnceCell<[gio::SimpleAction; 2]>,
        pub menu: OnceCell<gio::MenuModel>,
        pub label_handlers: RefCell<Vec<(gtk::Widget, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldNotebook {
        const NAME: &'static str = "MeldNotebook";
        type Type = super::MeldNotebook;
        type ParentType = gtk::Notebook;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            let provider = gtk::CssProvider::new();
            if let Err(error) = provider.load_from_data(CSS.as_bytes()) {
                glib::g_critical!("oxymeld", "Style of the notebook: {error}");
            }
            if let Some(screen) = gdk::Screen::default() {
                let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
                gtk::StyleContext::add_provider_for_screen(&screen, &provider, priority);
            }
        }
    }

    impl ObjectImpl for MeldNotebook {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("tab-switch")
                        .run_last()
                        .action()
                        .param_types([i32::static_type()])
                        .class_handler(|_, args| {
                            let notebook = args[0].get::<super::MeldNotebook>().ok()?;
                            notebook.set_current_page(args[1].get::<i32>().ok()?.try_into().ok());
                            None
                        })
                        .build(),
                    Signal::builder("page-label-changed")
                        .param_types([String::static_type()])
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            let group = gio::SimpleActionGroup::new();
            let actions = [("tabmoveleft", -1), ("tabmoveright", 1)].map(|(name, step)| {
                let action = gio::SimpleAction::new(name, None);
                action.connect_activate(glib::clone!(@weak obj => move |_, _| {
                    obj.move_current_page(step);
                }));
                group.add_action(&action);
                action
            });
            let _ = self.actions.set(actions);
            obj.insert_action_group("popup", Some(&group));
            if let Some(menu) = gtk::Builder::from_string(MENU).object("tab-menu") {
                let _ = self.menu.set(menu);
            }
            obj.style_context().add_class("meld-notebook");

            obj.connect_button_press_event(|notebook, event| {
                let opens = event.triggers_context_menu()
                    && event.event_type() == gdk::EventType::ButtonPress;
                if opens {
                    guard(|| notebook.show_popup(Some(event)));
                }
                opens.into()
            });
            obj.connect_popup_menu(|notebook| {
                guard(|| notebook.show_popup(None));
                true
            });
            obj.connect_page_added(|notebook, child, _| {
                let weak = notebook.downgrade();
                let handler = child.connect_local("label-changed", false, move |args| {
                    let page = args[0].get::<gtk::Widget>().ok()?;
                    let text = args[1].get::<Option<String>>().ok()?.unwrap_or_default();
                    let tooltip = args[2].get::<Option<String>>().ok()?;
                    weak.upgrade()?.on_label_changed(&page, &text, tooltip.as_deref());
                    None
                });
                let handlers = &notebook.imp().label_handlers;
                handlers.borrow_mut().push((child.clone(), handler));
                notebook.set_show_tabs(notebook.n_pages() > 1);
            });
            obj.connect_page_removed(|notebook, child, _| {
                let handler = {
                    let mut handlers = notebook.imp().label_handlers.borrow_mut();
                    let index = handlers.iter().position(|(c, _)| c == child);
                    index.map(|i| handlers.swap_remove(i))
                };
                if let Some((child, id)) = handler {
                    child.disconnect(id);
                }
                notebook.set_show_tabs(notebook.n_pages() > 1);
            });
        }
    }

    impl WidgetImpl for MeldNotebook {}
    impl ContainerImpl for MeldNotebook {}
    crate::subclassable!(MeldNotebook: gtk::Notebook);
}

glib::wrapper! {
    pub struct MeldNotebook(ObjectSubclass<imp::MeldNotebook>)
        @extends gtk::Notebook, gtk::Container, gtk::Widget,
        @implements gtk::Buildable;
}

impl MeldNotebook {
    fn move_current_page(&self, step: i32) {
        let Some(page) = self.current_page() else { return };
        let child = self.nth_page(Some(page));
        // Past the last page means to the end.
        self.reorder_child(child.as_ref().unwrap(), Some(page.saturating_add_signed(step)));
    }

    fn show_popup(&self, event: Option<&gdk::EventButton>) {
        let imp = self.imp();
        let (Some(menu), Some([left, right])) = (imp.menu.get(), imp.actions.get()) else { return };
        let page = self.current_page().map_or(-1, |p| p as i32);
        left.set_enabled(page > 0);
        right.set_enabled(page < self.n_pages() as i32 - 1);

        let popup = gtk::Menu::from_model(menu);
        attach_menu(&popup, self);
        popup.show_all();
        let (north_west, south_east) = (gdk::Gravity::NorthWest, gdk::Gravity::SouthEast);
        match event {
            Some(event) => {
                popup.popup_at_pointer(Some(event));
                // As in the original: neither call alone does the right thing on Wayland.
                if let Some(window) = self.window() {
                    if window.type_().name() == "GdkWaylandWindow" {
                        let (x, y) = event.position();
                        let rect = gdk::Rectangle::new(x as i32, y as i32, 0, 0);
                        popup.popup_at_rect(&window, &rect, north_west, south_east, None);
                    }
                }
            }
            None => popup.popup_at_widget(self, north_west, north_west, None),
        }
    }

    pub fn on_label_changed(&self, page: &gtk::Widget, text: &str, tooltip: Option<&str>) {
        if let Some(label) = self.tab_label(page).and_downcast::<NotebookLabel>() {
            label.set_label_text(text);
            label.set_tooltip_text(tooltip);
        }
        // Only update the window title if the current page is active
        if self.current_page() == self.page_num(page) {
            self.emit_by_name::<()>("page-label-changed", &[&text]);
        }
        self.child_set_property(page, "menu-label", &text);
    }
}
