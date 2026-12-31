// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/meldwindow.py` of Meld 3.24.1.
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

//! The main window; a port of `meld/meldwindow.py`.

use crate::dirdiff::DirDiff;
use crate::filediff::{FileComparisonMode, FileDiff};
use crate::imagediff::{files_are_images, ImageDiff};
use crate::melddoc::{
    CloseResult, ComparisonState, DiffRequest, DocWindow, MeldDoc, MeldDocExt, Meta,
};
use crate::menuhelpers::{menu, replace_menu_section};
use crate::misc::{guard, spawn};
use crate::newdifftab::NewDiffTab;
use crate::recent::{recent_comparisons, RecentType};
use crate::settings::{meld_settings, settings};
use crate::ui::gtkutil::accept_files;
use crate::ui::recentselector::recent_popover;
use crate::vcview::VcView;
use crate::windowstate;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::task::{Scheduler, Step};
use std::cell::{Cell, OnceCell, RefCell};

mod imp {
    use super::*;

    pub struct Widgets {
        pub folder_filter_button: gtk::MenuButton,
        pub text_filter_button: gtk::MenuButton,
        pub vc_filter_button: gtk::MenuButton,
        gear_menu_button: gtk::MenuButton,
        pub conflict_buttons: gtk::Box,
        spinner: gtk::Spinner,
        view_toolbar: adw::Bin,
        title: adw::WindowTitle,
        pub tabs: adw::TabView,
    }

    pub struct MeldWindow {
        widgets: OnceCell<Widgets>,
        /// The page that is shown
        current: RefCell<Option<MeldDoc>>,
        /// The page that can be closed without asking it
        closed: RefCell<Option<MeldDoc>>,
        /// The page whose menu is shown
        menu_page: RefCell<Option<adw::TabPage>>,
        /// Whether the user is being asked about the tabs, because the window is to be closed
        is_closing: Cell<bool>,
        /// Close the window when the tabs that are being saved are done.
        should_close: Cell<bool>,
        idle: RefCell<Option<(glib::SourceId, glib::Priority)>>,
        pub scheduler: Scheduler,
        settings_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    }

    impl Default for MeldWindow {
        fn default() -> Self {
            MeldWindow {
                widgets: Default::default(),
                current: Default::default(),
                closed: Default::default(),
                menu_page: Default::default(),
                is_closing: Default::default(),
                should_close: Default::default(),
                idle: Default::default(),
                scheduler: Scheduler::lifo(),
                settings_handlers: Default::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldWindow {
        const NAME: &'static str = "MeldWindow";
        type Type = super::MeldWindow;
        type ParentType = adw::ApplicationWindow;
    }

    fn header_button(icon: &str, action: &str, tooltip: &str) -> gtk::Button {
        gtk::Button::builder()
            .icon_name(icon)
            .action_name(action)
            .tooltip_text(tooltip)
            .focus_on_click(false)
            .build()
    }

    fn linked(widgets: [&gtk::Widget; 2]) -> gtk::Box {
        let linked = gtk::Box::builder().homogeneous(true).css_classes(["linked"]).build();
        widgets.iter().for_each(|w| linked.append(*w));
        linked
    }

    fn filter_button(label: &str) -> gtk::MenuButton {
        gtk::MenuButton::builder().focus_on_click(false).label(label).visible(false).build()
    }

    impl ObjectImpl for MeldWindow {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_title(Some(&tr("Oxymeld")));
            obj.set_size_request(-1, 400);
            let _ = self.widgets.set(self.create_widgets());
            self.add_actions();
            self.connect_tabs();
            let weak = obj.downgrade();
            accept_files(&*obj, move |files| {
                let Some(window) = weak.upgrade() else { return };
                let files: Vec<_> = files.into_iter().map(Some).collect();
                if let Err(error) = window.open_paths(&files, false, false, false) {
                    glib::g_warning!("oxymeld", "Cannot open dropped files: {error}");
                }
            });
            windowstate::bind(&*obj);
            self.keep_focus_after_menus();
            let weak = obj.downgrade();
            self.scheduler.connect_runnable(move |_| {
                if let Some(window) = weak.upgrade() {
                    window.imp().on_scheduler_runnable();
                }
            });
        }

        fn dispose(&self) {
            for handler in self.settings_handlers.take() {
                meld_settings().disconnect(handler);
            }
            if let Some((idle, _)) = self.idle.take() {
                idle.remove();
            }
            self.scheduler.close();
        }
    }

    impl WidgetImpl for MeldWindow {
        fn realize(&self) {
            self.parent_realize();
            guard(|| self.set_up_menus());
        }
    }

    impl WindowImpl for MeldWindow {
        fn close_request(&self) -> glib::Propagation {
            if !self.obj().has_pages() {
                return self.parent_close_request();
            }
            let window = self.obj().clone();
            spawn(async move {
                window.close_all().await;
            });
            glib::Propagation::Stop
        }
    }

    impl ApplicationWindowImpl for MeldWindow {}
    impl AdwApplicationWindowImpl for MeldWindow {}

    impl MeldWindow {
        pub fn widgets(&self) -> &Widgets {
            self.widgets.get().expect("set by the constructor")
        }

        fn create_widgets(&self) -> Widgets {
            let obj = self.obj();
            let weak = obj.downgrade();
            let recent = gtk::MenuButton::builder()
                .focus_on_click(false)
                .icon_name("document-open-recent-symbolic")
                .tooltip_text(tr("Open a recent comparison"))
                .popover(&recent_popover(move |uri| {
                    let result = weak.upgrade().map(|window| window.append_recent(uri));
                    if let Some(Err(error)) = result {
                        glib::g_critical!("oxymeld", "Error opening recent file {uri}: {error}");
                    }
                }))
                .build();
            let new_tab =
                header_button("tab-new-symbolic", "win.new-tab", &tr("Start a new comparison"));
            let changes = [
                ("go-up-symbolic", "view.previous-change", tr("Go to the previous change")),
                ("go-down-symbolic", "view.next-change", tr("Go to the next change")),
            ]
            .map(|(icon, action, tooltip)| header_button(icon, action, &tooltip));
            let conflicts = [
                (
                    "go-top-symbolic",
                    "view.file-previous-conflict",
                    tr("Go to the previous conflict"),
                ),
                ("go-bottom-symbolic", "view.file-next-conflict", tr("Go to the next conflict")),
            ]
            .map(|(icon, action, tooltip)| header_button(icon, action, &tooltip));
            let widgets = Widgets {
                folder_filter_button: filter_button(&tr("File Filters")),
                text_filter_button: filter_button(&tr("Text Filters")),
                vc_filter_button: filter_button(&tr("Version Filters")),
                gear_menu_button: gtk::MenuButton::builder()
                    .focus_on_click(false)
                    .icon_name("open-menu-symbolic")
                    .tooltip_text(tr("Open menu"))
                    .build(),
                conflict_buttons: linked([conflicts[0].upcast_ref(), conflicts[1].upcast_ref()]),
                spinner: gtk::Spinner::builder().visible(false).build(),
                view_toolbar: adw::Bin::new(),
                title: adw::WindowTitle::new(&tr("Oxymeld"), ""),
                tabs: adw::TabView::new(),
            };
            widgets.conflict_buttons.set_visible(false);
            // Without those that would replace keys of the text views
            use adw::TabViewShortcuts as Keys;
            widgets.tabs.set_shortcuts(
                Keys::CONTROL_TAB
                    | Keys::CONTROL_SHIFT_TAB
                    | Keys::CONTROL_PAGE_UP
                    | Keys::CONTROL_PAGE_DOWN
                    | Keys::CONTROL_SHIFT_PAGE_UP
                    | Keys::CONTROL_SHIFT_PAGE_DOWN
                    | Keys::ALT_DIGITS
                    | Keys::ALT_ZERO,
            );

            let header = adw::HeaderBar::builder().title_widget(&widgets.title).build();
            header.pack_start(&linked([new_tab.upcast_ref(), recent.upcast_ref()]));
            header.pack_start(&linked([changes[0].upcast_ref(), changes[1].upcast_ref()]));
            header.pack_start(&widgets.conflict_buttons);
            header.pack_start(&widgets.view_toolbar);
            header.pack_end(&widgets.gear_menu_button);
            header.pack_end(&widgets.vc_filter_button);
            header.pack_end(&widgets.folder_filter_button);
            header.pack_end(&widgets.text_filter_button);
            header.pack_end(&widgets.spinner);
            let content = adw::ToolbarView::builder().content(&widgets.tabs).build();
            content.set_top_bar_style(adw::ToolbarStyle::Raised);
            content.add_top_bar(&header);
            content.add_top_bar(&adw::TabBar::builder().view(&widgets.tabs).build());
            obj.set_content(Some(&content));
            widgets
        }

        /// GTK gives the focus to the button of a menu that has been closed.  Give it back to what
        /// had it before, usually a text, unless the menu was opened with the keyboard from there.
        fn keep_focus_after_menus(&self) {
            let last = glib::WeakRef::<gtk::Widget>::new();
            let is_in_menu = Cell::new(false);
            self.obj().connect_focus_widget_notify(move |window| {
                let Some(focus) = gtk::prelude::GtkWindowExt::focus(window) else { return };
                let is_inside = |kind| focus.type_() == kind || focus.ancestor(kind).is_some();
                if is_inside(gtk::Popover::static_type()) {
                    is_in_menu.set(true);
                } else if is_in_menu.replace(false) && is_inside(gtk::MenuButton::static_type()) {
                    if let Some(last) = last.upgrade().filter(|w| *w != focus && w.is_mapped()) {
                        last.grab_focus();
                    }
                } else {
                    last.set(Some(&focus));
                }
            });
        }

        fn connect_tabs(&self) {
            let obj = self.obj();
            let tabs = &self.widgets().tabs;
            let weak = obj.downgrade();
            tabs.connect_selected_page_notify(move |tabs| {
                if let Some(obj) = weak.upgrade() {
                    let page = tabs.selected_page().and_then(|p| p.child().dynamic_cast().ok());
                    guard(|| obj.imp().on_switch_page(page));
                }
            });
            let weak = obj.downgrade();
            tabs.connect_close_page(move |tabs, page| {
                let doc = page.child().dynamic_cast::<MeldDoc>().ok();
                let Some(obj) = weak.upgrade() else { return glib::Propagation::Proceed };
                let is_closed = obj.imp().closed.borrow().as_ref() == doc.as_ref();
                tabs.close_page_finish(page, is_closed);
                if let Some(doc) = doc.filter(|_| !is_closed) {
                    // The tab is removed when the document says that it is closed.
                    super::close_doc(&doc);
                }
                glib::Propagation::Stop
            });
            tabs.set_menu_model(Some(&menu(&[
                (tr("Move tab left"), "win.move-tab-left"),
                (tr("Move tab right"), "win.move-tab-right"),
                (tr("Close Tab"), "win.close-tab"),
            ])));
            let weak = obj.downgrade();
            tabs.connect_setup_menu(move |tabs, page| {
                let Some(obj) = weak.upgrade() else { return };
                // The page is None after the menu has been closed, when its action is still to come.
                if let Some(page) = page {
                    let position = tabs.page_position(page);
                    for (name, enabled) in [
                        ("move-tab-left", position > 0),
                        ("move-tab-right", position + 1 < tabs.n_pages()),
                    ] {
                        if let Some(action) = obj.imp().action(name) {
                            action.set_enabled(enabled);
                        }
                    }
                    obj.imp().menu_page.replace(Some(page.clone()));
                }
            });
        }

        fn menu_page(&self) -> Option<adw::TabPage> {
            let page = self.menu_page.take();
            page.or_else(|| self.widgets().tabs.selected_page())
        }

        fn add_actions(&self) {
            let obj = self.obj();
            let add = |name: &str, f: fn(&super::MeldWindow)| {
                let action = gio::SimpleAction::new(name, None);
                let weak = obj.downgrade();
                action.connect_activate(move |_, _| {
                    if let Some(window) = weak.upgrade() {
                        guard(|| f(&window));
                    }
                });
                obj.add_action(&action);
                action
            };
            add("close", |window| {
                if let Some(doc) = window.current_page() {
                    super::close_doc(&doc);
                }
            });
            add("close-tab", |window| {
                if let Some(page) = window.imp().menu_page() {
                    window.imp().widgets().tabs.close_page(&page);
                }
            });
            add("move-tab-left", |window| {
                if let Some(page) = window.imp().menu_page() {
                    window.imp().widgets().tabs.reorder_backward(&page);
                }
            });
            add("move-tab-right", |window| {
                if let Some(page) = window.imp().menu_page() {
                    window.imp().widgets().tabs.reorder_forward(&page);
                }
            });
            add("new-tab", |window| {
                window.append_new_comparison();
            });
            let stop = add("stop", |window| {
                if let Some(doc) = window.current_page() {
                    doc.action_stop();
                }
            });
            stop.set_enabled(false);
            add("gear-menu", |window| window.imp().widgets().gear_menu_button.popup());
            add("filter-menu", |window| {
                let w = window.imp().widgets();
                let buttons = [&w.text_filter_button, &w.folder_filter_button, &w.vc_filter_button];
                if let Some(button) = buttons.iter().find(|b| b.is_visible()) {
                    button.popup();
                }
            });

            let fullscreen =
                gio::SimpleAction::new_stateful("fullscreen", None, &false.to_variant());
            let weak = obj.downgrade();
            fullscreen.connect_change_state(move |_, state| {
                if let (Some(window), Some(state)) = (weak.upgrade(), state) {
                    window.set_fullscreened(state.get() == Some(true));
                }
            });
            obj.add_action(&fullscreen);
            obj.connect_fullscreened_notify(move |window| {
                fullscreen.set_state(&window.is_fullscreen().to_variant());
            });
        }

        fn action(&self, name: &str) -> Option<gio::SimpleAction> {
            self.obj().lookup_action(name).and_downcast()
        }

        fn set_up_menus(&self) {
            let Some(app) = self.obj().application() else { return };
            let widgets = self.widgets();
            for (id, button) in [
                ("gear-menu", &widgets.gear_menu_button),
                ("text-filter-menu", &widgets.text_filter_button),
                ("folder-status-filter-menu", &widgets.folder_filter_button),
                ("vc-status-filter-menu", &widgets.vc_filter_button),
            ] {
                button.set_menu_model(app.menu_by_id(id).as_ref());
            }
            self.update_filters("text-filters");
            self.update_filters("filename-filters");
            if self.settings_handlers.borrow().is_empty() {
                let handlers = [
                    ("text-filters-changed", "text-filters"),
                    ("file-filters-changed", "filename-filters"),
                ]
                .map(|(signal, key)| {
                    let weak = self.obj().downgrade();
                    meld_settings().connect_local(signal, false, move |_| {
                        weak.upgrade()?.imp().update_filters(key);
                        None
                    })
                });
                self.settings_handlers.borrow_mut().extend(handlers);
            }
        }

        /// Show the filters that the user has defined in the menu.
        fn update_filters(&self, key: &str) {
            let (menu, action, label) = match key {
                "text-filters" => ("text-filter-menu", "text-custom-filter", None),
                _ => ("folder-status-filter-menu", "folder-custom-filter", Some(tr("Filename"))),
            };
            let items = gio::Menu::new();
            let filters = settings().value(key).get::<Vec<(String, bool, String)>>();
            for (i, (name, _, _)) in filters.unwrap_or_default().iter().enumerate() {
                items.append(Some(name), Some(&format!("view.{action}-{i}")));
            }
            let section = gio::MenuItem::new_section(label.as_deref(), &items);
            section.set_attribute_value("id", Some(&"custom-filter-section".to_variant()));
            if let Some(menu) = self.obj().application().and_then(|a| a.menu_by_id(menu)) {
                replace_menu_section(&menu, &section);
            }
        }

        fn on_scheduler_runnable(&self) {
            if self.idle.borrow().is_some() {
                self.start_idle();
                return;
            }
            // The spinner would cause a lot of traffic with X11 forwarding.
            let has = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
            if !(has("DISPLAY") && has("SSH_CONNECTION")) {
                self.widgets().spinner.set_visible(true);
                self.widgets().spinner.start();
            }
            if let Some(stop) = self.action("stop") {
                stop.set_enabled(true);
            }
            self.start_idle();
        }

        /// Run the tasks when nothing with a higher priority is to be done.
        fn start_idle(&self) {
            // Below events and drawing, but above measuring lines (GTK_TEXT_VIEW_PRIORITY_VALIDATE)
            let urgent: glib::Priority = unsafe { glib::translate::from_glib(122) };
            let is_urgent = |doc: &MeldDoc| {
                let doc = doc.implementation();
                doc.is_urgent() && doc.base().is_some_and(|b| b.scheduler.tasks_pending())
            };
            let is_urgent = self.obj().pages().iter().any(is_urgent);
            let priority = if is_urgent { urgent } else { glib::Priority::DEFAULT_IDLE };
            if self.idle.borrow().as_ref().is_some_and(|(_, current)| *current == priority) {
                return;
            }
            let weak = self.obj().downgrade();
            let source = glib::idle_add_local_full(priority, move || match weak.upgrade() {
                Some(window) => window.imp().on_idle(),
                None => glib::ControlFlow::Break,
            });
            if let Some((old, _)) = self.idle.replace(Some((source, priority))) {
                old.remove();
            }
        }

        fn on_idle(&self) -> glib::ControlFlow {
            if let Step::Status(text) = self.scheduler.iteration() {
                self.widgets().spinner.set_tooltip_text(Some(&text));
            }
            if self.scheduler.tasks_pending() {
                self.start_idle();
                return glib::ControlFlow::Continue;
            }
            let spinner = &self.widgets().spinner;
            spinner.stop();
            spinner.set_visible(false);
            spinner.set_tooltip_text(None);
            self.idle.replace(None);
            // When the window is being closed, the actions may be gone already.
            if let Some(stop) = self.action("stop") {
                stop.set_enabled(false);
            }
            glib::ControlFlow::Break
        }

        /// Ask all tabs to close.  Returns whether they have done so.
        pub async fn close_pages(&self) -> bool {
            // From right to left, so that a version control tab at the far left, which has opened
            // the others, is closed last.
            let mut results = Vec::new();
            for page in self.obj().pages().iter().rev() {
                self.obj().show_page(page);
                results.push(page.implementation().on_delete_event().await);
            }
            let cancelled = results.contains(&CloseResult::Cancelled);
            let saving = results.contains(&CloseResult::Saving);
            // If tabs are only being saved, the window is closed when that is done.
            self.should_close.set(saving && !cancelled && self.obj().has_pages());
            !self.obj().has_pages()
        }

        pub async fn close_all(&self) -> bool {
            if self.is_closing.replace(true) {
                return false;
            }
            let is_closed = self.close_pages().await;
            self.is_closing.set(false);
            is_closed
        }

        /// `new` is None if the last page has been removed.
        fn on_switch_page(&self, new: Option<MeldDoc>) {
            let obj = self.obj();
            let old = self.current.replace(new.clone());
            if old == new {
                return;
            }
            if let Some(old) = old {
                old.container_switch_out(&*obj);
            }
            if let Some(close) = self.action("close") {
                close.set_enabled(new.is_some());
            }
            if let Some(base) = new.as_ref().and_then(|d| d.implementation().base()) {
                self.scheduler.add_scheduler_task(&base.scheduler);
            }
            let toolbar = new.as_ref().and_then(|d| d.implementation().toolbar_actions());
            self.widgets().view_toolbar.set_child(toolbar.as_ref());
            self.update_title();
            if let Some(new) = new {
                new.container_switch_in(&*obj);
            }
        }

        fn update_title(&self) {
            let widgets = self.widgets();
            let page = widgets.tabs.selected_page().map(|p| p.title()).filter(|t| !t.is_empty());
            let title = page.map_or_else(|| tr("Oxymeld"), String::from);
            widgets.title.set_title(&title);
            self.obj().set_title(Some(&title));
        }

        pub fn set_page_label(&self, doc: &MeldDoc, text: &str, tooltip: Option<&str>) {
            let page = self.widgets().tabs.page(doc);
            page.set_title(text);
            page.set_tooltip(&glib::markup_escape_text(tooltip.unwrap_or(text)));
            self.update_title();
        }

        fn page_removed(&self, page: &MeldDoc) {
            let obj = self.obj();
            if !obj.pages().contains(page) {
                return;
            }
            if let Some(base) = page.implementation().base() {
                self.scheduler.remove_scheduler(&base.scheduler);
            }
            let tabs = &self.widgets().tabs;
            self.closed.replace(Some(page.clone()));
            tabs.close_page(&tabs.page(page));
            self.closed.take();
            if !obj.has_pages() {
                self.on_switch_page(None);
                if self.should_close.get() {
                    obj.destroy();
                }
            }
        }

        pub fn append_page(&self, page: &MeldDoc) {
            let obj = self.obj();
            // Only switch to the new page from a page that opens others, or to choose files.
            // Otherwise opening several comparisons would show one after the other.
            let is_shown = page.is::<NewDiffTab>()
                || obj.current_page().is_some_and(|c| c.is::<DirDiff>() || c.is::<VcView>());
            let tab = self.widgets().tabs.append(page);
            if is_shown {
                self.widgets().tabs.set_selected_page(&tab);
            }
            if let Some(base) = page.implementation().base() {
                self.scheduler.add_scheduler(&base.scheduler);
            }
            let weak = obj.downgrade();
            page.connect_local("label-changed", false, move |args| {
                let window = weak.upgrade()?;
                let page = args[0].get::<MeldDoc>().ok()?;
                let text = args[1].get::<Option<String>>().ok()?.unwrap_or_default();
                let tooltip = args[2].get::<Option<String>>().ok()?;
                window.imp().set_page_label(&page, &text, tooltip.as_deref());
                None
            });
            let weak = obj.downgrade();
            page.connect_local("file-changed", false, move |args| {
                let source = args[0].get::<MeldDoc>().ok()?;
                let path = args[1].get::<String>().ok()?;
                for page in weak.upgrade()?.pages().iter().filter(|p| **p != source) {
                    page.implementation().on_file_changed(&path);
                }
                None
            });
            let weak = obj.downgrade();
            page.connect_local("tab-state-changed", false, move |args| {
                // Do not close the window if one of the tabs has not been closed.
                if args[1].get::<i32>().ok()? == ComparisonState::Closing as i32 {
                    weak.upgrade()?.imp().should_close.set(false);
                }
                None
            });
            let weak = obj.downgrade();
            page.connect_local("close", false, move |args| {
                weak.upgrade()?.imp().page_removed(&args[0].get().ok()?);
                None
            });
            obj.connect_create_diff(page);
        }
    }
}

glib::wrapper! {
    pub struct MeldWindow(ObjectSubclass<imp::MeldWindow>)
        @extends adw::ApplicationWindow, gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
            gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl Default for MeldWindow {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// Close a tab, after asking the user if necessary.
fn close_doc(doc: &MeldDoc) {
    let doc = doc.clone();
    spawn(async move {
        doc.implementation().on_delete_event().await;
    });
}

impl DocWindow for MeldWindow {
    fn widget(&self) -> gtk::Widget {
        self.clone().upcast()
    }

    fn set_filter_visibility(&self, text: bool, folder: bool, vc: bool) {
        self.imp().widgets().text_filter_button.set_visible(text);
        self.imp().widgets().folder_filter_button.set_visible(folder);
        self.imp().widgets().vc_filter_button.set_visible(vc);
    }

    fn set_conflict_visibility(&self, visible: bool) {
        self.imp().widgets().conflict_buttons.set_visible(visible);
    }
}

impl MeldWindow {
    pub fn has_pages(&self) -> bool {
        self.imp().widgets().tabs.n_pages() > 0
    }

    /// The pages from left to right
    pub fn pages(&self) -> Vec<MeldDoc> {
        let tabs = &self.imp().widgets().tabs;
        (0..tabs.n_pages()).filter_map(|i| tabs.nth_page(i).child().dynamic_cast().ok()).collect()
    }

    pub fn current_page(&self) -> Option<MeldDoc> {
        self.imp().widgets().tabs.selected_page()?.child().dynamic_cast().ok()
    }

    pub fn show_page(&self, page: &impl IsA<gtk::Widget>) {
        let tabs = &self.imp().widgets().tabs;
        tabs.set_selected_page(&tabs.page(page));
    }

    /// Close the window as the user would.  Returns whether it has been closed.
    pub async fn close_all(&self) -> bool {
        let is_closed = self.imp().close_all().await;
        if is_closed {
            self.destroy();
        }
        is_closed
    }

    fn connect_create_diff(&self, doc: &impl IsA<MeldDoc>) {
        let weak = self.downgrade();
        doc.connect_local("create-diff", false, move |args| {
            let request = args[1].get::<glib::BoxedAnyObject>().ok()?;
            let request = request.try_borrow::<DiffRequest>().ok()?;
            let options = &request.options;
            let result = weak.upgrade()?.append_diff(
                &request.files,
                options.auto_compare,
                options.auto_merge,
                options.merge_output.as_ref(),
                options.meta.clone(),
            );
            if let Err(error) = result {
                glib::g_critical!("oxymeld", "Cannot open comparison: {error}");
            }
            None
        });
    }

    pub fn append_new_comparison(&self) -> NewDiffTab {
        let tab = NewDiffTab::new(self);
        self.imp().append_page(tab.upcast_ref());
        self.imp().set_page_label(tab.upcast_ref(), &tr("New comparison"), None);
        let weak = self.downgrade();
        tab.connect_local("diff-created", false, move |args| {
            close_doc(&args[0].get::<MeldDoc>().ok()?);
            weak.upgrade()?.show_page(&args[1].get::<MeldDoc>().ok()?);
            None
        });
        tab
    }

    pub fn append_dirdiff(&self, folders: &[Option<gio::File>], auto_compare: bool) -> DirDiff {
        let doc = DirDiff::new(folders.len());
        self.imp().append_page(doc.upcast_ref());
        let empty = || gio::File::for_path("");
        let folders: Vec<_> = folders.iter().map(|f| f.clone().unwrap_or_else(empty)).collect();
        doc.set_folders(&folders);
        if auto_compare {
            self.add_auto_compare(&doc, DirDiff::auto_compare);
        }
        doc
    }

    fn add_auto_compare<T: IsA<MeldDoc>>(&self, doc: &T, f: fn(&T)) {
        if let Some(base) = doc.implementation().base() {
            let weak = doc.downgrade();
            base.scheduler.add_once(move || {
                if let Some(doc) = weak.upgrade() {
                    f(&doc);
                }
            });
        }
    }

    pub fn append_filediff(
        &self,
        files: &[Option<gio::File>],
        encodings: &[Option<sourceview5::Encoding>],
        merge_output: Option<&gio::File>,
        meta: Option<Meta>,
    ) -> MeldDoc {
        if files_are_images(files) {
            let doc = ImageDiff::new(files.len());
            self.imp().append_page(doc.upcast_ref());
            doc.set_files(files);
            return doc.upcast();
        }
        let doc = FileDiff::new(files.len(), FileComparisonMode::Compare);
        self.imp().append_page(doc.upcast_ref());
        doc.set_files(files, encodings);
        if let Some(output) = merge_output {
            doc.set_merge_output_file(output);
        }
        if let Some(meta) = meta {
            doc.set_meta(meta);
        }
        doc.upcast()
    }

    pub fn append_filemerge(
        &self,
        files: &[Option<gio::File>],
        merge_output: Option<&gio::File>,
    ) -> Result<FileDiff, String> {
        if files.len() != 3 {
            let names: Vec<_> =
                files.iter().flatten().map(|f| format!("'{}'", f.parse_name())).collect();
            let message = tr("Need three files to auto-merge, got: %r");
            return Err(message.replacen("%r", &format!("[{}]", names.join(", ")), 1));
        }
        let doc = FileDiff::new(3, FileComparisonMode::AutoMerge);
        self.imp().append_page(doc.upcast_ref());
        doc.set_files(files, &[]);
        if let Some(output) = merge_output {
            doc.set_merge_output_file(output);
        }
        Ok(doc)
    }

    pub fn append_diff(
        &self,
        files: &[Option<gio::File>],
        auto_compare: bool,
        auto_merge: bool,
        merge_output: Option<&gio::File>,
        meta: Option<Meta>,
    ) -> Result<MeldDoc, String> {
        let directories = files.iter().flatten().filter(|f| is_directory(f)).count();
        if directories == 0 {
            if auto_merge {
                return Ok(self.append_filemerge(files, merge_output)?.upcast());
            }
            return Ok(self.append_filediff(files, &[], merge_output, meta));
        }
        if directories < files.iter().flatten().count() {
            return Err(tr("Cannot compare a mixture of files and directories"));
        }
        Ok(self.append_dirdiff(files, auto_compare).upcast())
    }

    pub fn append_vcview(&self, location: Option<&gio::File>, auto_compare: bool) -> VcView {
        let doc = VcView::new();
        self.imp().append_page(doc.upcast_ref());
        if let Some(location) = location {
            doc.set_location(location.path().as_deref());
        }
        if auto_compare {
            self.add_auto_compare(&doc, VcView::auto_compare);
        }
        doc
    }

    /// Open a stored comparison.
    pub fn append_recent(&self, uri: &str) -> Result<MeldDoc, String> {
        let (kind, files) = recent_comparisons().read(uri)?;
        let files: Vec<_> = files.into_iter().map(Some).collect();
        let tab = match kind {
            RecentType::File => self.append_filediff(&files, &[], None, None),
            RecentType::Folder => self.append_dirdiff(&files, false).upcast(),
            RecentType::Merge => self.append_filemerge(&files, None)?.upcast(),
            RecentType::VersionControl => self.append_vcview(files[0].as_ref(), false).upcast(),
        };
        self.show_page(&tab);
        recent_comparisons().add(tab.implementation());
        Ok(tab)
    }

    /// Compare a file with its version in the repository, without a tab for the repository.
    fn open_single_file(&self, file: &gio::File) -> Result<(), String> {
        let Some(path) = file.path() else { return Ok(()) };
        let doc = VcView::new();
        self.connect_create_diff(&doc);
        doc.compare_single_file(&path)
    }

    pub fn open_paths(
        &self,
        files: &[Option<gio::File>],
        auto_compare: bool,
        auto_merge: bool,
        focus: bool,
    ) -> Result<Option<MeldDoc>, String> {
        let tab = match files {
            [file] => {
                let file = file.as_ref().filter(|f| f.query_exists(gio::Cancellable::NONE));
                let file = file.ok_or_else(|| tr("Cannot compare a non-existent file"))?;
                if !is_directory(file) {
                    self.open_single_file(file)?;
                    return Ok(None);
                }
                self.append_vcview(Some(file), auto_compare).upcast()
            }
            [_, _] | [_, _, _] => self.append_diff(files, auto_compare, auto_merge, None, None)?,
            _ => return Ok(None),
        };
        recent_comparisons().add(tab.implementation());
        if focus {
            self.show_page(&tab);
        }
        Ok(Some(tab))
    }

    /// Open what the desktop asks for: saved comparisons, or files or folders to compare.
    pub fn open_files(&self, files: &[gio::File]) -> Result<(), String> {
        let is_saved = |f: &&gio::File| {
            f.basename().is_some_and(|n| n.extension() == Some("meldcmp".as_ref()))
        };
        let (saved, others): (Vec<_>, Vec<_>) = files.iter().partition(is_saved);
        let pages = self.pages();
        let mut result = Ok(());
        for file in saved {
            if self.append_recent(&file.uri()).is_err() {
                result = Err(tr("Error reading saved comparison file"));
            }
        }
        if !others.is_empty() {
            let others: Vec<_> = others.into_iter().cloned().map(Some).collect();
            result = result.and(self.open_paths(&others, false, false, true).map(|_| ()));
        }
        // The page to choose files, with which the program starts, is not needed then.
        if let ([page], true) = (&pages[..], self.pages().len() > 1) {
            if page.is::<NewDiffTab>() {
                close_doc(page);
            }
        }
        result
    }
}

pub fn is_directory(file: &gio::File) -> bool {
    let flags = gio::FileQueryInfoFlags::NONE;
    file.query_file_type(flags, gio::Cancellable::NONE) == gio::FileType::Directory
}
