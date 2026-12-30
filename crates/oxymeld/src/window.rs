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
use crate::melddoc::{ComparisonState, DiffRequest, DocWindow, MeldDoc, MeldDocExt, Meta};
use crate::menuhelpers::replace_menu_section;
use crate::newdifftab::NewDiffTab;
use crate::recent::{recent_comparisons, RecentType};
use crate::settings::{meld_settings, settings};
use crate::template::{self, guard, TemplateCallbacks};
use crate::ui::notebook::MeldNotebook;
use crate::ui::notebooklabel::NotebookLabel;
use crate::ui::recentselector::RecentSelector;
use crate::ui::util::extract_accels_from_menu;
use crate::vcview::VcView;
use crate::windowstate::SavedWindowState;
use glib::subclass::InitializingObject;
use gtk::gio::prelude::FileExt as _;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, CompositeTemplate};
use oxymeld_core::i18n::tr;
use oxymeld_core::task::{Scheduler, Step};
use std::cell::{Cell, RefCell};

mod imp {
    use super::*;

    #[derive(CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/appwindow.ui")]
    pub struct MeldWindow {
        #[template_child]
        pub folder_filter_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub text_filter_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub gear_menu_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub next_conflict_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub notebook: TemplateChild<MeldNotebook>,
        #[template_child]
        pub previous_conflict_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub spinner: TemplateChild<gtk::Spinner>,
        #[template_child]
        pub vc_filter_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub view_toolbar: TemplateChild<gtk::Box>,
        window_state: SavedWindowState,
        /// Close the window when the tabs that are being saved are done.
        should_close: Cell<bool>,
        idle: RefCell<Option<(glib::SourceId, glib::Priority)>>,
        pub scheduler: Scheduler,
        settings_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    }

    impl Default for MeldWindow {
        fn default() -> Self {
            MeldWindow {
                folder_filter_button: Default::default(),
                text_filter_button: Default::default(),
                gear_menu_button: Default::default(),
                next_conflict_button: Default::default(),
                notebook: Default::default(),
                previous_conflict_button: Default::default(),
                spinner: Default::default(),
                vc_filter_button: Default::default(),
                view_toolbar: Default::default(),
                window_state: Default::default(),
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
        type ParentType = gtk::ApplicationWindow;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            MeldNotebook::ensure_type();
            RecentSelector::ensure_type();
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MeldWindow {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            self.add_actions();
            obj.drag_dest_set(gtk::DestDefaults::ALL, &[], gdk::DragAction::COPY);
            obj.drag_dest_add_uri_targets();
            obj.connect_drag_data_received(|window, _, _, _, data, _, _| {
                let files: Vec<_> =
                    data.uris().iter().map(|u| Some(gio::File::for_uri(u))).collect();
                if !files.is_empty() {
                    guard(|| {
                        if let Err(error) = window.open_paths(&files, false, false, false) {
                            glib::g_warning!("oxymeld", "Cannot open dropped files: {error}");
                        }
                    });
                }
            });
            self.window_state.bind(&*obj);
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
    impl ContainerImpl for MeldWindow {}
    impl BinImpl for MeldWindow {}
    impl WindowImpl for MeldWindow {}
    impl ApplicationWindowImpl for MeldWindow {}

    impl TemplateCallbacks for MeldWindow {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            match handler {
                "on_delete_event" => return Some(self.on_delete_event().to_value()),
                "on_switch_page" => self.on_switch_page(Some(args[2].get().ok()?)),
                "after_switch_page" => {
                    let page = self.notebook.nth_page(Some(args[2].get().ok()?));
                    if let Some(doc) = page.and_downcast::<MeldDoc>() {
                        doc.container_switch_in(&*self.obj());
                    }
                }
                "on_open_recent" => {
                    let uri = args[1].get::<String>().ok()?;
                    if let Err(error) = self.obj().append_recent(&uri) {
                        glib::g_critical!("oxymeld", "Error opening recent file {uri}: {error}");
                    }
                }
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }

    impl MeldWindow {
        fn add_actions(&self) {
            let obj = self.obj();
            let add = |name: &str, f: fn(&super::MeldWindow)| {
                let action = gio::SimpleAction::new(name, None);
                action.connect_activate(glib::clone!(@weak obj => move |_, _| {
                    guard(|| f(&obj));
                }));
                obj.add_action(&action);
                action
            };
            add("close", |window| {
                if let Some(doc) = window.current_page() {
                    doc.implementation().on_delete_event();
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

            let off = false.to_variant();
            let fullscreen = gio::SimpleAction::new_stateful("fullscreen", None, &off);
            fullscreen.connect_change_state(glib::clone!(@weak obj => move |action, state| {
                let Some(state) = state else { return };
                let window_state = obj.window().map(|w| w.state());
                let is_full =
                    window_state.is_some_and(|s| s.contains(gdk::WindowState::FULLSCREEN));
                action.set_state(state);
                if state.get() == Some(true) && !is_full {
                    obj.fullscreen();
                } else if is_full {
                    obj.unfullscreen();
                }
            }));
            obj.add_action(&fullscreen);
            obj.add_action(&gio::SimpleAction::new_stateful("gear-menu", None, &off));
        }

        fn action(&self, name: &str) -> Option<gio::SimpleAction> {
            self.obj().lookup_action(name).and_downcast()
        }

        fn set_up_menus(&self) {
            let Some(app) = self.obj().application() else { return };
            for (id, button) in [
                ("gear-menu", &self.gear_menu_button),
                ("text-filter-menu", &self.text_filter_button),
                ("folder-status-filter-menu", &self.folder_filter_button),
                ("vc-status-filter-menu", &self.vc_filter_button),
            ] {
                if let Some(menu) = app.menu_by_id(id) {
                    button.set_popover(Some(&gtk::Popover::from_model(Some(&**button), &menu)));
                }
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
            if let Some(menu) = app.menu_by_id("gear-menu") {
                extract_accels_from_menu(&menu, &app);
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
                self.spinner.show();
                self.spinner.start();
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
            let is_urgent = |page: &gtk::Widget| {
                let doc = page.dynamic_cast_ref::<MeldDoc>().map(|d| d.implementation());
                doc.filter(|d| d.is_urgent())
                    .and_then(|d| d.base())
                    .is_some_and(|b| b.scheduler.tasks_pending())
            };
            let is_urgent = self.notebook.children().iter().any(is_urgent);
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
                self.spinner.set_tooltip_text(Some(&text));
            }
            if self.scheduler.tasks_pending() {
                self.start_idle();
                return glib::ControlFlow::Continue;
            }
            self.spinner.stop();
            self.spinner.hide();
            self.spinner.set_tooltip_text(Some(""));
            self.idle.replace(None);
            // When the window is being closed, the actions may be gone already.
            if let Some(stop) = self.action("stop") {
                stop.set_enabled(false);
            }
            glib::ControlFlow::Break
        }

        /// Returns whether the window has to stay open.
        fn on_delete_event(&self) -> bool {
            // From right to left, so that a version control tab at the far left, which has opened
            // the others, is closed last.
            let mut responses = Vec::new();
            for page in self.notebook.children().iter().rev() {
                self.notebook.set_current_page(self.notebook.page_num(page));
                if let Some(doc) = page.dynamic_cast_ref::<MeldDoc>() {
                    responses.push(doc.implementation().on_delete_event());
                }
            }
            let cancelled = responses.contains(&gtk::ResponseType::Cancel);
            let saving = responses.contains(&gtk::ResponseType::Apply);
            // If tabs are only being saved, the window is closed when that is done.
            self.should_close.set(saving && !cancelled);
            cancelled || saving || self.obj().has_pages()
        }

        /// `which` is None if the last page has been removed.
        fn on_switch_page(&self, which: Option<u32>) {
            if let Some(old) = self.obj().current_page() {
                old.container_switch_out(&*self.obj());
            }
            let new = which.and_then(|i| self.notebook.nth_page(Some(i)));
            let new = new.and_downcast::<MeldDoc>();
            if let Some(close) = self.action("close") {
                close.set_enabled(new.is_some());
            }
            if let Some(base) = new.as_ref().and_then(|d| d.implementation().base()) {
                self.scheduler.add_scheduler_task(&base.scheduler);
            }
            for child in self.view_toolbar.children() {
                self.view_toolbar.remove(&child);
            }
            if let Some(toolbar) = new.and_then(|d| d.implementation().toolbar_actions()) {
                self.view_toolbar.add(&toolbar);
            }
        }

        pub fn page_removed(&self, page: &MeldDoc) {
            let obj = self.obj();
            if let Some(base) = page.implementation().base() {
                self.scheduler.remove_scheduler(&base.scheduler);
            }
            let number = self.notebook.page_num(page);
            if self.notebook.current_page() == number {
                page.container_switch_out(&*obj);
            }
            self.notebook.remove_page(number);
            // There is no switch-page signal for removing the last page.
            if !obj.has_pages() {
                self.on_switch_page(None);
                if self.should_close.get() {
                    obj.request_close();
                }
            }
        }

        pub fn append_page(&self, page: &MeldDoc) {
            let obj = self.obj();
            let weak = page.downgrade();
            let label = NotebookLabel::new("", move || {
                if let Some(page) = weak.upgrade() {
                    page.implementation().on_delete_event();
                }
            });
            self.notebook.append_page(page, Some(&label));
            self.notebook.child_set_property(page, "tab-expand", &true);

            // Only switch to the new page from a page that opens others, or to choose files.
            // Otherwise opening several comparisons would show one after the other.
            let current = obj.current_page();
            if current.is_some_and(|c| c.is::<DirDiff>() || c.is::<VcView>())
                || page.is::<NewDiffTab>()
            {
                self.notebook.set_current_page(self.notebook.page_num(page));
            }
            if let Some(base) = page.implementation().base() {
                self.scheduler.add_scheduler(&base.scheduler);
            }
            page.connect_local(
                "file-changed",
                false,
                glib::clone!(@weak obj => @default-return None, move |args| {
                    let source = args[0].get::<MeldDoc>().ok()?;
                    let path = args[1].get::<String>().ok()?;
                    for page in obj.imp().notebook.children() {
                        let page = page.downcast::<MeldDoc>().ok().filter(|p| *p != source);
                        if let Some(page) = page {
                            page.implementation().on_file_changed(&path);
                        }
                    }
                    None
                }),
            );
            page.connect_local(
                "tab-state-changed",
                false,
                glib::clone!(@weak obj => @default-return None, move |args| {
                    // Do not close the window if one of the tabs has not been closed.
                    if args[1].get::<i32>().ok()? == ComparisonState::Closing as i32 {
                        obj.imp().should_close.set(false);
                    }
                    None
                }),
            );
            page.connect_local(
                "close",
                false,
                glib::clone!(@weak obj => @default-return None, move |args| {
                    obj.imp().page_removed(&args[0].get().ok()?);
                    None
                }),
            );
            obj.connect_create_diff(page);
            self.notebook.set_tab_reorderable(page, true);
        }
    }
}

glib::wrapper! {
    pub struct MeldWindow(ObjectSubclass<imp::MeldWindow>)
        @extends gtk::ApplicationWindow, gtk::Window, gtk::Bin, gtk::Container, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Buildable;
}

impl Default for MeldWindow {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl DocWindow for MeldWindow {
    fn widget(&self) -> gtk::Widget {
        self.clone().upcast()
    }

    fn set_filter_visibility(&self, text: bool, folder: bool, vc: bool) {
        self.imp().text_filter_button.set_visible(text);
        self.imp().folder_filter_button.set_visible(folder);
        self.imp().vc_filter_button.set_visible(vc);
    }

    fn set_conflict_visibility(&self, visible: bool) {
        self.imp().next_conflict_button.set_visible(visible);
        self.imp().previous_conflict_button.set_visible(visible);
    }
}

impl MeldWindow {
    pub fn has_pages(&self) -> bool {
        self.imp().notebook.n_pages() > 0
    }

    pub fn current_page(&self) -> Option<MeldDoc> {
        let notebook = &self.imp().notebook;
        notebook.nth_page(Some(notebook.current_page()?)).and_downcast()
    }

    pub fn show_page(&self, page: &impl IsA<gtk::Widget>) {
        let notebook = &self.imp().notebook;
        notebook.set_current_page(notebook.page_num(page));
    }

    /// Close the window as the user would.  Returns whether it has been closed.
    pub fn request_close(&self) -> bool {
        let event = gdk::Event::new(gdk::EventType::Delete);
        let closed = !self.emit_by_name::<bool>("delete-event", &[&event]);
        if closed {
            // Nothing uses the window after this, as for one closed by the window manager.
            unsafe { self.destroy() };
        }
        closed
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
        self.imp().notebook.on_label_changed(tab.upcast_ref(), &tr("New comparison"), None);
        let weak = self.downgrade();
        tab.connect_local("diff-created", false, move |args| {
            args[0].get::<MeldDoc>().ok()?.implementation().on_delete_event();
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
        encodings: &[Option<sourceview4::Encoding>],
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
}

pub fn is_directory(file: &gio::File) -> bool {
    let flags = gio::FileQueryInfoFlags::NONE;
    file.query_file_type(flags, gio::Cancellable::NONE) == gio::FileType::Directory
}
