// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vcview.py` of Meld 3.24.1.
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

//! The version control view: the changed files of a repository; a port of `meld/vcview.py`.
//!
//! This file has the widget, its actions and the tree.  The rest is in `scan` (asking the version
//! control system what there is, in another thread), `commands` (running commands that change the
//! repository) and `versions` (comparing a file with the one in the repository).
//!
//! The original waits for the version control system while it looks for changes, and the window
//! does not react then.  Here other threads do that; the tasks only wait for them.

mod commands;
#[doc(hidden)]
pub mod scan;
mod versions;

pub use versions::delete_temp_files;

use crate::dirdiff::update::{in_thread, receive, SLICE};
use crate::externalhelpers::open_files_external;
use crate::iohelpers::trash_or_confirm;
use crate::melddoc::{
    CloseFuture, CloseResult, DiffOptions, DocBase, DocImpl, DocWindow, MeldDoc, MeldDocExt,
};
use crate::menuhelpers::menu;
use crate::misc::{ask, guard, question, show_error, spawn, CANCEL};
use crate::recent::{Comparison, RecentType};
use crate::settings::settings;
use crate::tree::{FileStore, Pane, State, TreeRow};
use crate::treeview::{text_column, FileTree, NearChanges, TreeSearch};
use crate::ui::filebutton::MeldFileButton;
use crate::ui::msgarea::MsgAreaController;
use crate::ui::pathlabel::PathLabel;
use crate::ui::vcdialogs::{self, common_folder, describe_commit};
use adw::ResponseAppearance;
use commands::Console;
use glib::{markup_escape_text, WeakRef};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, pango};
use oxymeld_core::i18n::tr;
use oxymeld_core::task::{pause, Step, TaskId};
use oxymeld_vc::ospath::{basename, isdir};
use oxymeld_vc::{Action, Entry, Vc, VcError};
use scan::{Candidate, Candidates, EntryFilter, Folder, Item, Message, Scan, SharedVc};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;
use versions::{get_versions, Order, Versions};

/// What can be shown: names in the settings, actions, and for which entries they are
const STATE_ACTIONS: [(&str, &str, Option<EntryFilter>); 5] = [
    (FLATTEN, "vc-flatten", None),
    ("modified", "vc-status-modified", Some(Entry::is_modified)),
    ("normal", "vc-status-normal", Some(Entry::is_normal)),
    ("unknown", "vc-status-unknown", Some(Entry::is_nonvc)),
    ("ignored", "vc-status-ignored", Some(Entry::is_ignored)),
];
const FLATTEN: &str = "flatten";

/// How many messages of a scan can wait until they are shown.
const MAX_MESSAGES: usize = 64;

type Runner<'a> = oxymeld_vc::Runner<'a>;

/// What the columns after the name show.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum Detail {
    Location,
    Status,
    Extra,
}

/// The widgets of the view.
struct Widgets {
    vcs: gtk::DropDown,
    open_button: MeldFileButton,
    filelabel: PathLabel,
    console_box: gtk::Box,
    console_view: gtk::TextView,
    paned: gtk::Paned,
    tree: FileTree,
    search: TreeSearch,
}

impl Widgets {
    fn new(doc: &VcView) -> Self {
        let button = |icon: &str, action: &str, tooltip: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .action_name(action)
                .tooltip_text(tr(tooltip))
                .build()
        };
        let commit = gtk::Button::builder()
            .label(tr("Commit…"))
            .action_name("view.vc-commit")
            .tooltip_text(tr("Commit changes to version control"))
            .build();
        let linked = |buttons: &[gtk::Button]| {
            let linked = gtk::Box::builder().homogeneous(true).css_classes(["linked"]).build();
            buttons.iter().for_each(|button| linked.append(button));
            linked
        };
        let remote = linked(&[
            button(
                "vc-pull-symbolic",
                "view.vc-update",
                "Pull remote changes to the local repository",
            ),
            button("vc-push-symbolic", "view.vc-push", "Push local changes to remote"),
        ]);
        let local = linked(&[
            button("list-add-symbolic", "view.vc-add", "Add to version control"),
            button("edit-undo-symbolic", "view.vc-unstage", "Remove staged changes"),
            button("list-remove-symbolic", "view.vc-remove", "Remove from version control"),
            button(
                "document-revert-symbolic",
                "view.vc-revert",
                "Revert working copy to original state",
            ),
            button("emblem-ok-symbolic", "view.vc-resolve", "Mark as resolved in version control"),
        ]);
        let start = gtk::Box::builder().spacing(6).build();
        start.append(&commit);
        start.append(&remote);
        start.append(&local);

        let open_button = MeldFileButton::new(true);
        open_button.set_tooltip_text(Some(&tr("Open version controlled folder in this pane")));
        let filelabel = PathLabel::default();
        let center = gtk::Box::builder().css_classes(["linked"]).build();
        center.append(&open_button);
        center.append(&filelabel);
        let vcs = gtk::DropDown::builder()
            .factory(&vcs_factory(pango::EllipsizeMode::End))
            .list_factory(&vcs_factory(pango::EllipsizeMode::None))
            .build();
        let bar = gtk::CenterBox::builder()
            .start_widget(&start)
            .center_widget(&center)
            .end_widget(&vcs)
            .css_classes(["meld-actionbar"])
            .build();

        let tree = FileTree::new(&tr("Name"), 0);
        let details = [Detail::Location, Detail::Status, Detail::Extra];
        for (title, detail) in ["Location", "Status", "Extra"].into_iter().zip(details) {
            let weak = doc.downgrade();
            let column = text_column(&tr(title), 0.0, move |label, row| {
                if let Some(doc) = weak.upgrade() {
                    label.set_markup(&doc.detail(row, detail));
                }
            });
            tree.view().append_column(&column);
        }

        let title = gtk::Label::builder().label(tr("Console output")).xalign(0.0).build();
        title.add_css_class("heading");
        let console_view = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .monospace(true)
            .left_margin(6)
            .right_margin(6)
            .build();
        let console_window =
            gtk::ScrolledWindow::builder().child(&console_view).has_frame(true).vexpand(true);
        let console_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .css_classes(["meld-console"])
            .build();
        console_box.append(&title);
        console_box.append(&console_window.build());
        let paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .start_child(tree.window())
            .end_child(&console_box)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .vexpand(true)
            .build();

        let found = tree.clone();
        let search = TreeSearch::new(move || Some(found.clone()));
        search.capture(tree.view());
        doc.set_orientation(gtk::Orientation::Vertical);
        doc.append(&bar);
        doc.append(&MsgAreaController::default());
        doc.append(&paned);
        doc.append(&search.bar);
        Widgets { vcs, open_button, filelabel, console_box, console_view, paned, tree, search }
    }
}

/// Shows the systems between which the user can choose.
fn vcs_factory(ellipsize: pango::EllipsizeMode) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let label = gtk::Label::builder().xalign(0.0).ellipsize(ellipsize).build();
            label.set_max_width_chars(30);
            item.set_child(Some(&label));
        }
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let (candidate, label) = (item.item(), item.child().and_downcast::<gtk::Label>());
        let candidate = candidate.and_downcast::<glib::BoxedAnyObject>();
        let (Some(candidate), Some(label)) = (candidate, label) else { return };
        let candidate = candidate.borrow::<Candidate>();
        let is_usable = candidate.vc.is_some();
        label.set_text(&candidate.label);
        label.set_sensitive(is_usable);
        item.set_selectable(is_usable);
        item.set_activatable(is_usable);
    });
    factory
}

fn context_menu() -> gio::Menu {
    let sections: [&[(&str, &str)]; 3] = [
        &[("_Compare", "view.compare"), ("Co_mmit…", "view.vc-commit")],
        &[
            ("_Add", "view.vc-add"),
            ("_Unstage", "view.vc-unstage"),
            ("_Remove", "view.vc-remove"),
            ("Re_vert", "view.vc-revert"),
            ("Delete", "view.vc-delete-locally"),
        ],
        &[("Resolve Conflict", "view.vc-resolve")],
    ];
    let model = gio::Menu::new();
    for section in sections {
        let items: Vec<_> = section.iter().map(|(label, action)| (tr(label), *action)).collect();
        model.append_section(None, &menu(&items));
    }
    model
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct VcView {
        pub base: DocBase,
        pub(super) widgets: OnceCell<Widgets>,
        pub(super) store: OnceCell<FileStore>,
        pub(super) console: OnceCell<Console>,
        /// The folder that is shown
        pub(super) location: RefCell<Option<OsString>>,
        /// None until it is known
        pub(super) vc: RefCell<Option<SharedVc>>,
        /// Whether the list of systems is being filled, not used by the user
        pub(super) is_filling_vcs: Cell<bool>,
        /// The tasks that fill the tree
        pub(super) loading: RefCell<Vec<TaskId>>,
        /// Files for which the user has requested a comparison
        pub(super) to_compare: RefCell<VecDeque<PathBuf>>,
        pub(super) is_comparing: Cell<bool>,
        pub(super) is_deleting: Cell<bool>,

        pub(super) near: NearChanges,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for VcView {
        const NAME: &'static str = "VcView";
        type Type = super::VcView;
        type ParentType = gtk::Box;
        type Interfaces = (MeldDoc,);

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("meld-vc-view");
        }
    }

    impl ObjectImpl for VcView {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = &*self.obj();
            let widgets = self.widgets.get_or_init(|| Widgets::new(obj));
            let _ = self.console.set(Console::new(&widgets.console_view));
            self.create_actions();
            self.connect_widgets(widgets);
            let settings = settings();
            settings.bind("vc-console-visible", &widgets.console_box, "visible").build();
            settings.bind("vc-console-pane-position", &widgets.paned, "position").build();
        }

        fn dispose(&self) {
            self.base.scheduler.close();
        }
    }

    impl WidgetImpl for VcView {}
    impl BoxImpl for VcView {}

    impl DocImpl for VcView {
        fn base(&self) -> Option<&DocBase> {
            Some(&self.base)
        }

        fn filter_visibility(&self) -> (bool, bool, bool) {
            (false, false, true)
        }

        fn focus_pane(&self) -> Option<gtk::Widget> {
            Some(self.widgets.get()?.tree.view().clone().upcast())
        }

        fn next_diff(&self, direction: gdk::ScrollDirection) {
            self.obj().next_diff(direction);
        }

        fn comparison(&self) -> Option<Comparison> {
            let location = self.location.borrow();
            let files = location.iter().map(|path| Some(gio::File::for_path(path))).collect();
            Some((RecentType::VersionControl, files))
        }

        fn on_file_changed(&self, path: &str) {
            self.obj().update_file(Path::new(path));
        }

        fn set_labels(&self, labels: &[String]) {
            if let Some(label) = labels.first() {
                self.obj().widgets().filelabel.set_custom_label(Some(label.as_str()));
            }
            self.obj().recompute_label();
        }

        fn on_delete_event(&self) -> CloseFuture {
            // Also ends commands that are still running.
            self.base.scheduler.close();
            self.obj().emit_closed(0);
            Box::pin(async { CloseResult::Closed })
        }

        fn switched_in(&self, _: &dyn DocWindow) {
            // FIXME of the original: this should depend on whether anything is selected
            self.base.set_action_enabled("open-external", true);
            let obj = self.obj().downgrade();
            self.base.scheduler.add_once(move || {
                if let Some(obj) = obj.upgrade() {
                    obj.update_cursor(true);
                }
            });
        }

        fn switched_out(&self, _: &dyn DocWindow) {
            self.base.set_action_enabled("open-external", false);
        }
    }

    impl VcView {
        fn connect_widgets(&self, widgets: &Widgets) {
            let obj = self.obj();
            let store = self.store.get_or_init(|| FileStore::new(1));
            let tree = &widgets.tree;
            tree.set_store(Some(store));
            let weak = obj.downgrade();
            tree.connect_selected(move || {
                if let Some(obj) = weak.upgrade() {
                    obj.update_actions();
                    obj.update_cursor(false);
                }
            });
            let weak = obj.downgrade();
            tree.connect_activated(move |row| {
                if let Some(obj) = weak.upgrade() {
                    obj.on_row_activated(row);
                }
            });
            let weak = obj.downgrade();
            tree.connect_key(move |key, modifiers| match weak.upgrade() {
                Some(obj) => obj.on_key_press(key, modifiers),
                None => glib::Propagation::Proceed,
            });
            tree.set_menu(&context_menu(), || {});

            let weak = obj.downgrade();
            widgets.open_button.connect_file_selected(move |folder| {
                if let Some(obj) = weak.upgrade() {
                    obj.set_location(folder.path().as_deref());
                }
            });
            let weak = obj.downgrade();
            widgets.vcs.connect_selected_notify(move |_| {
                if let Some(obj) = weak.upgrade() {
                    guard(|| obj.on_vc_changed());
                }
            });

            let clear = gio::SimpleAction::new("clear", None);
            let buffer = widgets.console_view.buffer();
            clear.connect_activate(move |_, _| buffer.set_text(""));
            let group = gio::SimpleActionGroup::new();
            group.add_action(&clear);
            widgets.console_view.insert_action_group("console", Some(&group));
            let items = menu(&[(tr("Clear"), "console.clear")]);
            widgets.console_view.set_extra_menu(Some(&items));
        }

        fn create_actions(&self) {
            let obj = self.obj();
            let group = &self.base.view_action_group;
            let console = gio::PropertyAction::new(
                "vc-console-visible",
                // This keeps only the console alive, not the document.
                &obj.widgets().console_box,
                "visible",
            );
            group.add_action(&console);

            let add = |name: &str, f: fn(&super::VcView)| {
                let action = gio::SimpleAction::new(name, None);
                let weak = obj.downgrade();
                action.connect_activate(move |_, _| {
                    if let Some(obj) = weak.upgrade() {
                        guard(|| f(&obj));
                    }
                });
                group.add_action(&action);
            };
            add("compare", |obj| obj.compare(obj.selected_files()));
            add("find", |obj| obj.widgets().search.open());
            add("next-change", |obj| obj.next_diff(gdk::ScrollDirection::Down));
            add("open-external", |obj| {
                let files = obj.selected_files();
                let files: Vec<_> = files.iter().map(gio::File::for_path).collect();
                open_files_external(&files, 0);
            });
            add("previous-change", |obj| obj.next_diff(gdk::ScrollDirection::Up));
            add("refresh", super::VcView::refresh);
            add("vc-add", |obj| obj.run_on_selection(|vc, run, files| vc.add(run, files)));
            add("vc-unstage", |obj| obj.run_on_selection(|vc, run, files| vc.unstage(run, files)));
            add("vc-commit", super::VcView::commit);
            add("vc-delete-locally", |obj| spawn(super::VcView::delete_selected(obj.clone())));
            add("vc-push", |obj| {
                let obj = obj.clone();
                spawn(async move {
                    if vcdialogs::ask_push(&obj).await {
                        obj.run(|vc, runner| vc.push(runner));
                    }
                });
            });
            add("vc-remove", |obj| spawn(super::VcView::remove_selected(obj.clone())));
            add("vc-resolve", |obj| obj.run_on_selection(|vc, run, files| vc.resolve(run, files)));
            add("vc-revert", |obj| obj.run_on_selection(|vc, run, files| vc.revert(run, files)));
            add("vc-update", |obj| obj.run(|vc, runner| vc.update(runner)));

            let add_stateful = |name: &str, state: bool, f: fn(&super::VcView)| {
                let action = gio::SimpleAction::new_stateful(name, None, &state.to_variant());
                let weak = obj.downgrade();
                action.connect_change_state(move |action, state| {
                    let (Some(obj), Some(state)) = (weak.upgrade(), state) else { return };
                    action.set_state(state);
                    guard(|| f(&obj));
                });
                group.add_action(&action);
            };
            add_stateful("vc-filter", false, |_| {});
            let active = settings().strv(STATUS_FILTERS);
            for (name, action, _) in STATE_ACTIONS {
                let is_active = active.iter().any(|a| a == name);
                add_stateful(action, is_active, super::VcView::on_filter_changed);
            }
        }
    }
}

const STATUS_FILTERS: &str = "vc-status-filters";

/// The folder of a file, relative to the one that is shown.  None for files directly in that.
fn folder_below(pane: &Pane, location: &OsStr) -> Option<String> {
    let folder = Path::new(pane.path.as_deref()?).parent()?;
    let relative = folder.strip_prefix(location).ok()?;
    let relative = relative.to_string_lossy().into_owned();
    Some(relative).filter(|folder| !folder.is_empty())
}

glib::wrapper! {
    pub struct VcView(ObjectSubclass<imp::VcView>)
        @extends gtk::Box, gtk::Widget,
        @implements MeldDoc, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl Default for VcView {
    fn default() -> Self {
        Self::new()
    }
}

impl VcView {
    pub fn new() -> Self {
        glib::Object::new()
    }

    #[doc(hidden)]
    pub fn store(&self) -> &FileStore {
        self.imp().store.get().expect("set by the constructor")
    }

    /// The text of a cell, as markup
    #[doc(hidden)]
    pub fn detail(&self, row: &TreeRow, detail: Detail) -> String {
        match detail {
            Detail::Location => {
                let location = self.imp().location.borrow().clone();
                let folder = location.and_then(|location| folder_below(&row.pane(0), &location));
                markup_escape_text(&folder.unwrap_or_default()).into()
            }
            Detail::Status => {
                let state = row.state(0).filter(|_| row.path(0).is_some());
                state.map(State::label).unwrap_or_default()
            }
            Detail::Extra => markup_escape_text(&row.remarks()).into(),
        }
    }

    /// The version control systems, and whether each can be used here
    #[doc(hidden)]
    pub fn systems(&self) -> Vec<(String, bool)> {
        let list = self.widgets().vcs.model();
        let candidates = list.iter().flat_map(|list| list.iter::<glib::BoxedAnyObject>().flatten());
        candidates
            .map(|candidate| {
                let candidate = candidate.borrow::<Candidate>();
                (candidate.label.clone(), candidate.vc.is_some())
            })
            .collect()
    }

    /// Whether files are being deleted
    #[doc(hidden)]
    pub fn is_busy(&self) -> bool {
        self.imp().is_deleting.get()
    }

    fn widgets(&self) -> &Widgets {
        self.imp().widgets.get().expect("set by the constructor")
    }

    #[doc(hidden)]
    pub fn tree(&self) -> &FileTree {
        &self.widgets().tree
    }

    fn vc(&self) -> Option<SharedVc> {
        self.imp().vc.borrow().clone()
    }

    // Loading

    /// Show the state of a folder.  For a file or for what does not exist, that is the nearest
    /// folder above.
    pub fn set_location(&self, location: Option<&Path>) {
        let imp = self.imp();
        let location = location.map(Path::as_os_str).unwrap_or(OsStr::new("."));
        let location = scan::existing_folder(location);
        let is_new = imp.location.borrow().as_ref() != Some(&location);
        if is_new {
            // Also commands that are still running for the old one
            imp.base.scheduler.remove_all_tasks();
            imp.vc.replace(None);
        }
        imp.location.replace(Some(location));
        if is_new {
            // Not only as a task, which can be stopped before it starts.
            self.show_root();
        }
        self.recompute_label();
        self.load(None);
    }

    /// The user has chosen another version control system.
    fn on_vc_changed(&self) {
        let imp = self.imp();
        if imp.is_filling_vcs.get() {
            return;
        }
        let candidate = self.widgets().vcs.selected_item().and_downcast::<glib::BoxedAnyObject>();
        let vc = candidate.and_then(|candidate| candidate.borrow::<Candidate>().vc.clone());
        let Some(vc) = vc else { return };
        imp.base.scheduler.remove_all_tasks();
        imp.vc.replace(Some(vc.clone()));
        self.recompute_label();
        self.load(Some(vc));
    }

    /// Read everything again.
    ///
    /// Commands that are still running are done first.  (The original terminates them, for
    /// example a `push`, or the second one of the two commands to revert modified and deleted
    /// files.)
    fn refresh(&self) {
        let location = self.imp().location.borrow().clone();
        if let Some(location) = location {
            self.set_location(Some(Path::new(&location)));
        }
    }

    /// Fill the tree, using the given system, or else after finding out which ones there are.
    fn load(&self, vc: Option<SharedVc>) {
        for task in self.imp().loading.take() {
            self.imp().base.scheduler.remove_task(task);
        }
        let this = self.downgrade();
        self.add_loading_task(Self::fill_tree(this, vc));
    }

    fn add_loading_task(&self, task: impl std::future::Future<Output = Option<()>> + 'static) {
        let scheduler = &self.imp().base.scheduler;
        let task = scheduler.add_coroutine(async move {
            task.await;
        });
        let after = |f: fn(&Self)| {
            let this = self.downgrade();
            scheduler.add_once(move || {
                if let Some(obj) = this.upgrade() {
                    f(&obj);
                }
            })
        };
        let tasks = [task, after(Self::update_actions), after(|obj| obj.update_cursor(true))];
        self.imp().loading.borrow_mut().extend(tasks);
    }

    async fn fill_tree(this: WeakRef<Self>, vc: Option<SharedVc>) -> Option<()> {
        let location = this.upgrade()?.show_root()?;
        pause(Step::Status(tr("Scanning repository"))).await;
        let vc = match vc {
            Some(vc) => vc,
            None => {
                let preferred = this.upgrade()?.vc().map(|vc| vc.plugin());
                let found = in_thread(move || scan::find_vcs(&location, preferred)).await?;
                this.upgrade()?.show_vcs(found)?
            }
        };
        Self::refresh_states(&this, vc, None).await?;
        let root = this.upgrade()?.store().root()?;
        Self::fill_folder(this, root).await
    }

    /// Start with a tree that has only the root.  Returns its path.
    fn show_root(&self) -> Option<OsString> {
        let imp = self.imp();
        let location = imp.location.borrow().clone()?;
        imp.near.clear();
        self.widgets().filelabel.set_gfile(Some(gio::File::for_path(&location)));
        let root = TreeRow::for_paths(&[&location]);
        root.set_path_state(0, State::Normal, true);
        self.store().set_root(&root);
        self.tree().set_cursor(&root);
        Some(location)
    }

    /// Let the user choose between the systems, and return the active one.
    fn show_vcs(&self, found: Candidates) -> Option<SharedVc> {
        let imp = self.imp();
        let vc = found.list.get(found.active)?.vc.clone();
        imp.vc.replace(vc.clone());
        imp.is_filling_vcs.set(true);
        let mut list = gio::ListStore::new::<glib::BoxedAnyObject>();
        list.extend(found.list.into_iter().map(glib::BoxedAnyObject::new));
        let vcs = &self.widgets().vcs;
        vcs.set_model(Some(&list));
        let tooltip = match found.any_found {
            true => tr("Choose which version control system to use"),
            false => tr("No valid version control system found in this folder"),
        };
        vcs.set_tooltip_text(Some(&tooltip));
        vcs.set_selected(found.active as u32);
        imp.is_filling_vcs.set(false);
        self.recompute_label();
        self.update_actions();
        vc
    }

    /// Ask the version control system for the states of a file, of the files in a folder, or of
    /// all.
    async fn refresh_states(
        this: &WeakRef<Self>,
        vc: SharedVc,
        path: Option<PathBuf>,
    ) -> Option<()> {
        let is_file = path.as_ref().is_some_and(|p| !p.is_dir());
        let refresh = move || {
            let mut vc = vc.boxed_clone();
            let result = vc.refresh_vc_state(path.as_deref());
            // For a single file this is not shown.
            let summary = if is_file { None } else { vc.get_commits_to_push_summary().ok() };
            (SharedVc::from(vc), result, summary)
        };
        let (vc, result, summary) = in_thread(refresh).await?;
        let obj = this.upgrade()?;
        if let Err(error) = result {
            obj.show_error(&error);
        }
        obj.imp().vc.replace(Some(vc));
        if let (Some(summary), Some(root)) = (summary, obj.store().root()) {
            root.set_remarks(&summary);
        }
        Some(())
    }

    /// Add rows for what is in a folder, which must not have any yet.
    async fn fill_folder(this: WeakRef<Self>, root: TreeRow) -> Option<()> {
        let scan = {
            let obj = this.upgrade()?;
            let is_active = |action: &str| obj.imp().base.action_state(action) == Some(true);
            let active = STATE_ACTIONS.iter().filter(|(_, action, _)| is_active(action));
            Scan {
                vc: obj.vc()?,
                root: root.path(0)?.into(),
                filters: active.filter_map(|(_, _, filter)| *filter).collect(),
                is_flat: is_active("vc-flatten"),
            }
        };
        let is_flat = scan.is_flat;
        let (sender, receiver) = mpsc::sync_channel(MAX_MESSAGES);
        // Ends when the receiver is dropped.
        let run = move || scan.run(|message| sender.send(message).is_ok());
        if std::thread::Builder::new().name("meld-scan".to_owned()).spawn(run).is_err() {
            glib::g_critical!("oxymeld", "Cannot start a thread");
            return None;
        }

        let mut started = Instant::now();
        let mut status = None;
        let mut rows = HashMap::from([(0, root)]);
        while let Some(message) = receive(&receiver, &mut status).await {
            match message {
                Message::Reading(name) => {
                    status = Some(tr("Scanning %s").replacen("%s", &name, 1));
                }
                Message::Folder(folder) => {
                    let row = rows.remove(&folder.row)?;
                    Self::add_rows(&this, &row, folder, &mut rows, is_flat, &mut started).await?;
                }
            }
            if started.elapsed() > SLICE {
                pause(status.take().map_or(Step::More, Step::Status)).await;
                started = Instant::now();
            }
        }
        let obj = this.upgrade()?;
        let root = obj.store().root()?;
        obj.store().expand(&root);
        obj.tree().set_cursor(&root);
        // An empty list could not take the focus when the tab was opened.
        let focus = obj.root().and_then(|window| window.focus());
        let is_elsewhere = focus.is_none_or(|w| !w.is_ancestor(&obj.widgets().paned));
        if is_elsewhere && obj.is_mapped() && !obj.widgets().search.bar.is_search_mode() {
            obj.tree().view().grab_focus();
        }
        Some(())
    }

    /// Add the rows for the contents of a folder, and put those of folders into `rows`.
    async fn add_rows(
        this: &WeakRef<Self>,
        parent: &TreeRow,
        folder: Folder,
        rows: &mut HashMap<usize, TreeRow>,
        is_flat: bool,
        started: &mut Instant,
    ) -> Option<()> {
        let mut new = Vec::with_capacity(folder.items.len());
        let mut has_changes = false;
        for item in folder.items {
            new.push(match item {
                Item::Error(text) => TreeRow::new(Pane::error_row(1, &text, 0)),
                Item::Entry(entry, number) => {
                    let mut pane = Pane::for_path(entry.path.as_os_str());
                    pane.set_state(entry.state, entry.isdir, None);
                    has_changes |= entry.state != State::Normal;
                    let row = TreeRow::new(vec![pane]);
                    if !entry.options.is_empty() {
                        row.set_remarks(&entry.options);
                    }
                    if let Some(number) = number {
                        rows.insert(number, row.clone());
                    }
                    row
                }
            });
            if started.elapsed() > SLICE {
                pause(Step::More).await;
                *started = Instant::now();
            }
        }
        let obj = this.upgrade()?;
        if new.is_empty() && !is_flat {
            new.push(TreeRow::new(Pane::empty_row(1, &tr("(Empty)"))));
        }
        parent.append(&new);
        if has_changes && !is_flat {
            obj.store().expand(parent);
        }
        Some(())
    }

    /// Update the part of the tree for a folder, in which a command has been run.
    fn refresh_partial(&self, folder: &OsStr) {
        let imp = self.imp();
        let Some(location) = imp.location.borrow().clone() else { return };
        // If the folder has been deleted, the next one above it will be shown.
        if imp.base.action_state("vc-flatten") == Some(true) || !isdir(&location) {
            self.refresh();
            return;
        }
        // Git and others run commands in the root of the repository.  The original does not
        // update anything if a folder in it is shown.
        let is_above = Path::new(&location).starts_with(folder);
        let folder = if is_above { location } else { folder.to_owned() };
        let view = self.tree().view();
        if view.is_mapped() {
            // The original also takes the focus from another tab.
            view.grab_focus();
        }
        let this = self.downgrade();
        self.add_loading_task(async move {
            pause(Step::Status(tr("Scanning repository"))).await;
            let vc = this.upgrade()?.vc()?;
            this.upgrade()?.find_row(&folder)?;
            Self::refresh_states(&this, vc.clone(), Some(folder.clone().into())).await?;
            let row = this.upgrade()?.empty_folder(&folder)?;
            Self::fill_folder(this, row).await
        });
    }

    /// Remove the rows in the one for a folder, and update that one.
    fn empty_folder(&self, folder: &OsStr) -> Option<TreeRow> {
        let row = self.find_row(folder)?;
        self.store().collapse_all(&row);
        row.clear();
        if !row.is_root() {
            // In the original the row looks as if there were no changes.
            update_row(&row, &self.vc()?.get_entry(Path::new(folder)));
        }
        Some(row)
    }

    /// Update the row of a file that has been saved in another tab.
    fn update_file(&self, path: &Path) {
        let (this, path) = (self.downgrade(), path.to_owned());
        self.imp().base.scheduler.add_coroutine(async move {
            let _ = Self::refresh_file(this, path).await;
        });
    }

    async fn refresh_file(this: WeakRef<Self>, path: PathBuf) -> Option<()> {
        let vc = {
            let obj = this.upgrade()?;
            obj.find_row(path.as_os_str())?;
            obj.vc()?
        };
        Self::refresh_states(&this, vc, Some(path.clone())).await?;
        let obj = this.upgrade()?;
        let row = obj.find_row(path.as_os_str())?;
        update_row(&row, &obj.vc()?.get_entry(&path));
        Some(())
    }

    /// The row for a file.
    fn find_row(&self, path: &OsStr) -> Option<TreeRow> {
        let mut row = self.store().root()?;
        loop {
            if row.path(0)? == path {
                return Some(row);
            }
            // Compares whole names.  In the original a file "ab" is searched for in a folder "a".
            let contains =
                |row: &TreeRow| row.path(0).is_some_and(|p| Path::new(path).starts_with(p));
            let is_same = |row: &TreeRow| row.path(0).as_deref() == Some(path);
            // In a flat view the row of a changed folder has no rows for its files, but they can
            // be further down.
            let next = row.children().find(is_same).or_else(|| row.children().find(contains))?;
            row = next;
        }
    }

    fn recompute_label(&self) {
        let Some(location) = self.imp().location.borrow().clone() else { return };
        let label = basename(&location).to_string_lossy().into_owned();
        let mut tooltip = location.to_string_lossy().into_owned();
        if let Some(vc) = self.vc() {
            // TRANSLATORS: This is the name of the version control system being used, e.g., "Git"
            // or "Subversion"
            let title = tr("{vc} comparison:").replacen("{vc}", &vc.name(), 1);
            tooltip = format!("{title}\n{tooltip}");
        }
        self.emit_label_changed(&label, Some(&tooltip));
    }

    fn on_filter_changed(&self) {
        let is_active = |action: &str| self.imp().base.action_state(action) == Some(true);
        let active = STATE_ACTIONS.iter().filter(|(_, action, _)| is_active(action));
        let names: Vec<&str> = active.map(|(name, ..)| *name).collect();
        if settings().set_strv(STATUS_FILTERS, &names[..]).is_err() {
            glib::g_warning!("oxymeld", "The setting {STATUS_FILTERS} cannot be changed");
        }
        self.refresh();
    }

    // Selection and cursor

    /// The files of the selected rows (None for a row with a message) and their states.
    fn selection(&self) -> Vec<(Option<OsString>, State)> {
        let rows = self.tree().selected();
        rows.iter().map(|row| (row.path(0), row.state(0).unwrap_or(State::Normal))).collect()
    }

    fn selected_files(&self) -> Vec<PathBuf> {
        self.selection().into_iter().filter_map(|(path, _)| path).map(PathBuf::from).collect()
    }

    fn update_actions(&self) {
        // Nothing is disabled until the system is known, which is soon: else a button could lose
        // the focus.
        let Some(vc) = self.vc() else { return };
        let selection = self.selection();
        let is_root = |path: &Option<OsString>| path.as_deref() == Some(vc.root().as_os_str());
        let can_delete =
            !self.is_busy() && !selection.is_empty() && !selection.iter().any(|(p, _)| is_root(p));
        let states: Vec<_> = selection
            .into_iter()
            .map(|(path, state)| (PathBuf::from(path.unwrap_or_default()), state))
            .collect();
        let valid = vc.get_valid_actions(&states);
        let base = &self.imp().base;
        base.set_action_enabled("vc-delete-locally", can_delete);
        for (name, action) in [
            ("compare", Action::Compare),
            ("vc-add", Action::Add),
            ("vc-unstage", Action::Unstage),
            ("vc-commit", Action::Commit),
            ("vc-push", Action::Push),
            ("vc-remove", Action::Remove),
            ("vc-resolve", Action::Resolve),
            ("vc-revert", Action::Revert),
            ("vc-update", Action::Update),
        ] {
            // The original does not consider which actions a system has, so that some do nothing.
            base.set_action_enabled(name, vc.supports(action) && valid.contains(&action));
        }
    }

    /// The cursor has been moved; if `always`, the tree may have changed.
    fn update_cursor(&self, always: bool) {
        let imp = self.imp();
        imp.near.update(self.tree().cursor(), always);
        imp.base.set_action_enabled("previous-change", imp.near.previous.borrow().is_some());
        imp.base.set_action_enabled("next-change", imp.near.next.borrow().is_some());
    }

    fn next_diff(&self, direction: gdk::ScrollDirection) {
        // The tree may have been changed.
        self.update_cursor(true);
        let near = &self.imp().near;
        let row = match direction {
            gdk::ScrollDirection::Up => &near.previous,
            _ => &near.next,
        };
        let Some(row) = row.borrow().clone() else {
            self.error_bell();
            return;
        };
        self.store().expand(&row);
        self.tree().set_cursor(&row);
    }

    fn on_row_activated(&self, row: &TreeRow) {
        if row.has_children() {
            self.store().toggle(row);
        } else if !row.is_folder(0) {
            if let Some(file) = row.path(0) {
                self.compare(vec![file.into()]);
            }
        }
    }

    fn on_key_press(&self, key: gdk::Key, modifiers: gdk::ModifierType) -> glib::Propagation {
        let is_plain = modifiers.is_empty() || modifiers == gdk::ModifierType::SHIFT_MASK;
        let Some(row) = self.tree().cursor().filter(|_| is_plain) else {
            return glib::Propagation::Proceed;
        };
        let store = self.store();
        match key {
            gdk::Key::plus | gdk::Key::KP_Add | gdk::Key::Right => store.expand(&row),
            gdk::Key::minus | gdk::Key::KP_Subtract => store.collapse(&row),
            gdk::Key::Left if row.has_children() && store.is_expanded(&row) => {
                store.collapse(&row);
            }
            gdk::Key::Left => row.parent().iter().for_each(|p| self.tree().set_cursor(p)),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    // Comparisons

    fn order(&self) -> Order {
        let settings = settings();
        Order {
            left_is_local: settings.boolean("vc-left-is-local"),
            local_merge_remote: settings.string("vc-merge-file-order") == "local-merge-remote",
        }
    }

    /// Open a comparison for each of these files, in this order.
    fn compare(&self, files: Vec<PathBuf>) {
        /// Lets the next comparison start a new task, also if the user has stopped this one.
        struct Comparing(WeakRef<VcView>);

        impl Drop for Comparing {
            fn drop(&mut self) {
                if let Some(obj) = self.0.upgrade() {
                    obj.imp().is_comparing.set(false);
                    obj.imp().to_compare.take();
                }
            }
        }

        let imp = self.imp();
        imp.to_compare.borrow_mut().extend(files);
        if imp.is_comparing.replace(true) {
            return;
        }
        let comparing = Comparing(self.downgrade());
        // Does not have to wait for a scan or a command.
        imp.base.scheduler.add_coroutine_at_front(async move {
            let this = &comparing.0;
            while let Some(file) = this.upgrade().and_then(|obj| obj.next_to_compare()) {
                Self::compare_file(this, file).await;
            }
        });
    }

    fn next_to_compare(&self) -> Option<PathBuf> {
        self.imp().to_compare.borrow_mut().pop_front()
    }

    async fn compare_file(this: &WeakRef<Self>, path: PathBuf) -> Option<()> {
        if isdir(path.as_os_str()) {
            let folder = vec![Some(gio::File::for_path(path))];
            this.upgrade()?.emit_create_diff(folder, DiffOptions::default());
            return Some(());
        }
        let (vc, order) = (this.upgrade()?.vc()?, this.upgrade()?.order());
        let file = path.clone();
        let versions = in_thread(move || get_versions(&*vc, &file, order)).await?;
        let obj = this.upgrade()?;
        match versions {
            Ok(versions) => obj.show_versions(&versions, &path, order),
            Err(error) => obj.show_error(&error),
        }
        Some(())
    }

    fn show_versions(&self, versions: &Versions, path: &Path, order: Order) {
        let files = versions.files.iter().map(|file| Some(gio::File::for_path(file)));
        self.emit_create_diff(files.collect(), versions.options(self, path, order));
    }

    /// Open a comparison of a single file at once, for a view that is not shown itself.
    pub fn compare_single_file(&self, path: &Path) -> Result<(), String> {
        let folder = scan::existing_folder(path.as_os_str());
        let found = scan::find_vcs(&folder, None);
        let vc = found.list.into_iter().nth(found.active).and_then(|candidate| candidate.vc);
        let mut vc = vc.ok_or_else(|| VcError::NotInRepository.to_string())?.boxed_clone();
        // Whether there is a conflict
        if let Err(error) = vc.refresh_vc_state(Some(path)) {
            glib::g_critical!("oxymeld", "{error}");
        }
        let order = self.order();
        let versions = get_versions(&*vc, path, order).map_err(|error| scan::error_text(&error))?;
        self.imp().vc.replace(Some(vc.into()));
        self.show_versions(&versions, path, order);
        Ok(())
    }

    /// Open a comparison for each changed file.  Runs as a task.
    pub fn auto_compare(&self) {
        let rows = self.store().state_rows(&[State::Modified, State::Conflict]);
        let files = rows.iter().filter_map(|row| row.path(0)).map(PathBuf::from);
        self.compare(files.filter(|file| file.exists()).collect());
    }

    // Commands

    /// Run commands of the version control system.
    fn run(&self, f: impl FnOnce(&dyn Vc, &Runner) -> Result<(), VcError>) {
        let Some(vc) = self.vc() else { return };
        let result = f(&*vc, &|command: &[OsString], files: &[PathBuf], refresh, folder: &Path| {
            self.run_command(command, files, refresh, folder);
        });
        if let Err(error) = result {
            self.show_error(&error);
        }
    }

    fn run_on_selection(
        &self,
        f: impl FnOnce(&dyn Vc, &Runner, &[PathBuf]) -> Result<(), VcError>,
    ) {
        let files = self.selected_files();
        self.run(|vc, runner| f(vc, runner, &files));
    }

    /// Whether conflicts can be marked as resolved.
    pub fn can_resolve(&self) -> bool {
        self.vc().is_some_and(|vc| vc.supports(Action::Resolve))
    }

    /// Mark the conflict in a file as resolved.
    ///
    /// Waits until that is done, since the program can be about to end.
    pub fn resolve(&self, path: &Path) {
        let Some(vc) = self.vc() else { return };
        let runner = |command: &[OsString], files: &[PathBuf], refresh, folder: &Path| {
            self.run_command_now(command, files, refresh, folder);
        };
        if let Err(error) = vc.resolve(&runner, &[path.to_owned()]) {
            self.show_error(&error);
        }
    }

    fn commit(&self) {
        let files = self.selected_files();
        let this = self.downgrade();
        let ask = async move {
            let vc = this.upgrade()?.vc()?;
            let selected = files.clone();
            let (list, prefill) = in_thread(move || {
                (describe_commit(&*vc, &selected), vc.get_commit_message_prefill())
            })
            .await?;
            // Not in the task, because the others would wait for the dialog.
            spawn(async move {
                let Some(obj) = this.upgrade() else { return };
                let answer = vcdialogs::ask_commit(&obj, &list, prefill.as_deref()).await;
                if let Some(message) = answer {
                    obj.run(|vc, runner| vc.commit(runner, &files, &message));
                }
            });
            Some(())
        };
        self.imp().base.scheduler.add_coroutine_at_front(async move {
            let _ = ask.await;
        });
    }

    async fn remove_selected(self) {
        let files = self.selected_files();
        if files.iter().any(|file| isdir(file.as_os_str())) {
            let (cancel, remove) = (tr("_Cancel"), tr("_Remove"));
            let dialog = question(
                &tr("Remove folder and all its files?"),
                &tr("This will remove all selected files and folders, and all files within any \
                    selected folders, from version control."),
                &[
                    (CANCEL, &cancel, ResponseAppearance::Default),
                    ("remove", &remove, ResponseAppearance::Destructive),
                ],
            );
            if ask(dialog, Some(&self)).await != "remove" {
                return;
            }
        }
        self.run(|vc, runner| vc.remove(runner, &files));
    }

    async fn delete_selected(self) {
        let files = self.selected_files();
        self.imp().is_deleting.set(true);
        self.update_actions();
        for path in &files {
            let file = gio::File::for_path(path);
            if let Err(error) = trash_or_confirm(&file, Some(&self)).await {
                // The original escapes the name for markup, but this text is not markup.
                let title = tr("Error deleting {}").replacen("{}", &file.parse_name(), 1);
                show_error(Some(&self), &title, &markup_escape_text(&error)).await;
            }
        }
        self.imp().is_deleting.set(false);
        self.update_actions();
        if !files.is_empty() {
            self.refresh_partial(&common_folder(&files));
        }
    }
}

fn update_row(row: &TreeRow, entry: &Entry) {
    row.set_path_state(0, entry.state, entry.isdir);
    row.set_remarks(&entry.options);
}
