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
use crate::melddoc::{DiffOptions, DocBase, DocImpl, DocWindow, MeldDoc, MeldDocExt};
use crate::misc::{error_dialog, modal_dialog, Buttons};
use crate::recent::{Comparison, RecentType};
use crate::settings::settings;
use crate::template::{self, guard, TemplateCallbacks};
use crate::tree::{self, DiffTreeStore, Pane, State, FIRST_EXTRA_COLUMN};
use crate::treehelpers::next_sibling;
use crate::ui::emblemcellrenderer::EmblemCellRenderer;
use crate::ui::filebutton::MeldFileButton;
use crate::ui::gtkutil::attach_menu;
use crate::ui::msgarea::MsgAreaController;
use crate::ui::pathlabel::PathLabel;
use crate::ui::vcdialogs::{common_folder, describe_commit, CommitDialog, PushDialog};
use commands::Console;
use glib::subclass::InitializingObject;
use glib::{markup_escape_text, WeakRef};
use gtk::gio::prelude::FileExt as _;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{
    gdk, gio, glib, CompositeTemplate, MessageType, ResponseType, TreeIter, TreePath,
    TreeViewColumn,
};
use oxymeld_core::i18n::tr;
use oxymeld_core::task::{pause, Step, TaskId};
use oxymeld_vc::ospath::{basename, isdir};
use oxymeld_vc::{Action, Entry, Vc, VcError};
use scan::{Candidates, EntryFilter, Folder, Item, Message, Scan, SharedVc};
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

/// The column with remarks about the state (markup)
const OPTIONS_COLUMN: u32 = FIRST_EXTRA_COLUMN;

/// How many messages of a scan can wait until they are shown.
const MAX_MESSAGES: usize = 64;

type Runner<'a> = oxymeld_vc::Runner<'a>;

/// The value of the column for the version control system in the list of the template, which has
/// this name for the type.
#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "PyObject", nullable)]
struct VcValue(SharedVc);

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/vcview.ui")]
    pub struct VcView {
        pub base: DocBase,
        #[template_child]
        pub combobox_vcs: TemplateChild<gtk::ComboBox>,
        #[template_child]
        pub console_vbox: TemplateChild<gtk::Box>,
        #[template_child]
        pub consoleview: TemplateChild<gtk::TextView>,
        #[template_child]
        pub emblem_renderer: TemplateChild<EmblemCellRenderer>,
        #[template_child]
        pub extra_column: TemplateChild<TreeViewColumn>,
        #[template_child]
        pub extra_renderer: TemplateChild<gtk::CellRendererText>,
        #[template_child]
        pub filelabel: TemplateChild<PathLabel>,
        #[template_child]
        pub location_column: TemplateChild<TreeViewColumn>,
        #[template_child]
        pub location_renderer: TemplateChild<gtk::CellRendererText>,
        #[template_child]
        pub name_column: TemplateChild<TreeViewColumn>,
        #[template_child]
        pub name_renderer: TemplateChild<gtk::CellRendererText>,
        #[template_child]
        pub status_column: TemplateChild<TreeViewColumn>,
        #[template_child]
        pub status_renderer: TemplateChild<gtk::CellRendererText>,
        #[template_child]
        pub treeview: TemplateChild<gtk::TreeView>,
        #[template_child]
        pub vc_console_vpaned: TemplateChild<gtk::Paned>,

        pub(super) model: OnceCell<DiffTreeStore>,
        pub(super) console: OnceCell<Console>,
        pub(super) popup_menu: OnceCell<gtk::Menu>,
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

        /// The row of the cursor, and the nearest changes around it
        pub(super) current_path: RefCell<Option<TreePath>>,
        pub(super) prev_path: RefCell<Option<TreePath>>,
        pub(super) next_path: RefCell<Option<TreePath>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for VcView {
        const NAME: &'static str = "VcView";
        type Type = super::VcView;
        type ParentType = gtk::Box;
        type Interfaces = (MeldDoc,);

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            class.set_css_name("meld-vc-view");
            EmblemCellRenderer::ensure_type();
            MeldFileButton::ensure_type();
            MsgAreaController::ensure_type();
            PathLabel::ensure_type();
            VcValue::static_type();
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for VcView {
        fn constructed(&self) {
            self.parent_constructed();
            tree::remove_scroll_bindings();
            self.create_actions();
            let builder =
                gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/vcview-menus.ui");
            if let Some(model) = builder.object::<gio::Menu>("vcview-context-menu") {
                let menu = gtk::Menu::from_model(&model);
                attach_menu(&menu, &*self.obj());
                let _ = self.popup_menu.set(menu);
            }
            if let Some(console) = Console::new(&self.consoleview) {
                let _ = self.console.set(console);
            }
            self.set_up_tree();
            let settings = settings();
            settings.bind("vc-console-visible", &*self.console_vbox, "visible").build();
            settings.bind("vc-console-pane-position", &*self.vc_console_vpaned, "position").build();
        }

        fn dispose(&self) {
            self.base.scheduler.close();
        }
    }

    impl WidgetImpl for VcView {}
    impl ContainerImpl for VcView {}
    impl BoxImpl for VcView {}

    impl DocImpl for VcView {
        fn base(&self) -> Option<&DocBase> {
            Some(&self.base)
        }

        fn filter_visibility(&self) -> (bool, bool, bool) {
            (false, false, true)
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
                self.filelabel.set_custom_label(Some(label.as_str()));
            }
            self.obj().recompute_label();
        }

        fn on_delete_event(&self) -> ResponseType {
            // Also ends commands that are still running.
            self.base.scheduler.close();
            self.obj().emit_closed(0);
            ResponseType::Ok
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

    impl TemplateCallbacks for VcView {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            let obj = self.obj();
            // Some signals are emitted while the widgets are being created.
            self.model.get()?;
            let event = || args.get(1)?.get::<gdk::Event>().ok();
            match handler {
                "on_consoleview_populate_popup" => {
                    self.add_clear_item(&args[1].get::<gtk::Widget>().ok()?.downcast().ok()?);
                }
                "on_file_selected" => {
                    let folder = args[2].get::<gio::File>().ok()?;
                    obj.set_location(folder.path().as_deref());
                }
                "on_row_activated" => obj.on_row_activated(&args[1].get().ok()?),
                "on_treeview_button_press_event" => {
                    let menu = self.popup_menu.get()?;
                    let is_done = tree::on_button_press(&self.treeview, &[], menu, &event()?);
                    return Some(is_done.to_value());
                }
                "on_treeview_cursor_changed" => obj.update_cursor(false),
                "on_treeview_popup_menu" => {
                    let is_done = tree::on_popup_menu(&self.treeview, self.popup_menu.get()?);
                    return Some(is_done.to_value());
                }
                "on_vc_change" => obj.on_vc_changed(),
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }

    impl VcView {
        fn set_up_tree(&self) {
            let model = self.model.get_or_init(|| DiffTreeStore::new(1, &[String::static_type()]));
            tree::set_model(&self.treeview, model);
            let weak = self.obj().downgrade();
            self.treeview.selection().connect_changed(move |_| {
                if let Some(obj) = weak.upgrade() {
                    guard(|| obj.update_actions());
                }
            });
            let (icon, name) = (&self.emblem_renderer, &self.name_renderer);
            tree::set_name_cell_data(&self.name_column, icon, name, 0);

            let weak = self.obj().downgrade();
            let set_location = move |cell: &gtk::CellRenderer, pane: &Pane| {
                let obj = weak.upgrade();
                let location = obj.as_ref().and_then(|obj| obj.imp().location.borrow().clone());
                cell.set_property("text", location.and_then(|l| folder_below(pane, &l)));
            };
            let cell = &*self.location_renderer;
            tree::set_cell_data(&self.location_column, cell, 0, set_location);
            tree::set_cell_data(&self.status_column, &*self.status_renderer, 0, |cell, pane| {
                let state = pane.state.filter(|_| pane.path.is_some());
                cell.set_property("markup", state.map(State::label));
            });
            let (column, cell) = (&self.extra_column, &*self.extra_renderer);
            TreeViewColumnExt::add_attribute(&**column, cell, "markup", OPTIONS_COLUMN as i32);
        }

        /// Add an item to the context menu of the console.
        fn add_clear_item(&self, menu: &gtk::Menu) {
            let item = gtk::MenuItem::with_label(&tr("Clear"));
            let view = self.consoleview.downgrade();
            item.connect_activate(move |_| {
                if let Some(buffer) = view.upgrade().and_then(|view| view.buffer()) {
                    buffer.delete(&mut buffer.start_iter(), &mut buffer.end_iter());
                }
            });
            menu.insert(&item, 0);
            menu.insert(&gtk::SeparatorMenuItem::new(), 1);
            menu.show_all();
        }

        fn create_actions(&self) {
            let obj = self.obj();
            let group = &self.base.view_action_group;
            // This one keeps only the console alive, not the document.
            let console = &*self.console_vbox;
            group.add_action(&gio::PropertyAction::new("vc-console-visible", console, "visible"));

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
            add("find", |obj| {
                obj.imp().treeview.emit_start_interactive_search();
            });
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
            add("vc-delete-locally", super::VcView::delete_selected);
            add("vc-push", |obj| {
                if PushDialog::new(obj.upcast_ref()).ask() {
                    obj.run(|vc, runner| vc.push(runner));
                }
            });
            add("vc-remove", super::VcView::remove_selected);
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
        @extends gtk::Box, gtk::Container, gtk::Widget,
        @implements MeldDoc, gtk::Buildable, gtk::Orientable;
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
    pub fn model(&self) -> &DiffTreeStore {
        self.imp().model.get().expect("set by the constructor")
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
        let combobox = &imp.combobox_vcs;
        let value = combobox.active_iter().zip(combobox.model()).map(|(row, m)| m.value(&row, 1));
        let vc = value.and_then(|value| value.get::<Option<VcValue>>().ok().flatten());
        let Some(VcValue(vc)) = vc else { return };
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
        let root = this.upgrade()?.model().iter_first()?;
        Self::fill_folder(this, root).await
    }

    /// Start with a tree that has only the root.  Returns its path.
    fn show_root(&self) -> Option<OsString> {
        let imp = self.imp();
        let location = imp.location.borrow().clone()?;
        imp.current_path.replace(None);
        let model = self.model();
        model.clear();
        imp.filelabel.set_gfile(Some(gio::File::for_path(&location)));
        let root = model.add_entries(None, &[&location]);
        imp.treeview.selection().select_iter(&root);
        model.set_path_state(&root, 0, State::Normal, true);
        Some(location)
    }

    /// Let the user choose between the systems, and return the active one.
    fn show_vcs(&self, found: Candidates) -> Option<SharedVc> {
        let imp = self.imp();
        let vc = found.list.get(found.active)?.vc.clone();
        imp.vc.replace(vc.clone());
        let list = imp.combobox_vcs.model().and_downcast::<gtk::ListStore>()?;
        imp.is_filling_vcs.set(true);
        list.clear();
        for candidate in found.list {
            let is_usable = candidate.vc.is_some();
            let vc = candidate.vc.map(VcValue);
            list.insert_with_values(None, &[(0, &candidate.label), (1, &vc), (2, &is_usable)]);
        }
        let tooltip = match found.any_found {
            true => tr("Choose which version control system to use"),
            false => tr("No valid version control system found in this folder"),
        };
        imp.combobox_vcs.set_tooltip_text(Some(&tooltip));
        imp.combobox_vcs.set_active(Some(found.active as u32));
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
        if let (Some(summary), Some(root)) = (summary, obj.model().iter_first()) {
            obj.model().set_value(&root, OPTIONS_COLUMN, &summary.to_value());
        }
        Some(())
    }

    /// Add rows for what is in a folder, which must not have any yet.
    ///
    /// The iterators remain valid, since only tasks remove rows, and they run one after another.
    async fn fill_folder(this: WeakRef<Self>, root: TreeIter) -> Option<()> {
        let scan = {
            let obj = this.upgrade()?;
            let is_active = |action: &str| obj.imp().base.action_state(action) == Some(true);
            let active = STATE_ACTIONS.iter().filter(|(_, action, _)| is_active(action));
            Scan {
                vc: obj.vc()?,
                root: obj.model().value_path(&root, 0)?.into(),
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
        let view = this.upgrade()?.imp().treeview.clone();
        let first = TreePath::new_first();
        view.expand_row(&first, false);
        set_cursor(&view, &first);
        Some(())
    }

    /// Add the rows for the contents of a folder, and put those of folders into `rows`.
    ///
    /// The rows are inserted from the last to the first one, always at the start of the folder:
    /// the time that GTK needs to insert a row depends on its position.
    async fn add_rows(
        this: &WeakRef<Self>,
        parent: &TreeIter,
        folder: Folder,
        rows: &mut HashMap<usize, TreeIter>,
        is_flat: bool,
        started: &mut Instant,
    ) -> Option<()> {
        let is_empty = folder.items.is_empty();
        let mut has_changes = false;
        for item in folder.items.into_iter().rev() {
            let obj = this.upgrade()?;
            let model = obj.model();
            match item {
                Item::Error(text) => {
                    model.insert_row(Some(parent), Some(0), model.error_row(&text, 0));
                }
                Item::Entry(entry, number) => {
                    let mut pane = Pane::for_path(entry.path.as_os_str());
                    pane.set_state(entry.state, entry.isdir, None);
                    has_changes |= entry.state != State::Normal;
                    let row = model.insert_row(Some(parent), Some(0), vec![pane]);
                    if !entry.options.is_empty() {
                        set_remarks(model, &row, &entry);
                    }
                    if let Some(number) = number {
                        rows.insert(number, row);
                    }
                }
            }
            drop(obj);
            if started.elapsed() > SLICE {
                pause(Step::More).await;
                *started = Instant::now();
            }
        }
        if !is_flat {
            let obj = this.upgrade()?;
            let model = obj.model();
            if is_empty {
                model.add_empty(Some(parent), &tr("(Empty)"));
            } else if has_changes {
                obj.imp().treeview.expand_to_path(&model.path(parent)?);
            }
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
        if imp.treeview.is_mapped() {
            // The original also takes the focus from another tab.
            imp.treeview.grab_focus();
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
    fn empty_folder(&self, folder: &OsStr) -> Option<TreeIter> {
        let model = self.model();
        let row = self.find_row(folder)?;
        while let Some(child) = model.iter_children(Some(&row)) {
            model.remove(&child);
        }
        if model.iter_parent(&row).is_some() {
            // In the original the row looks as if there were no changes.
            self.update_row(&row, &self.vc()?.get_entry(Path::new(folder)));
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
        obj.update_row(&row, &obj.vc()?.get_entry(&path));
        Some(())
    }

    fn update_row(&self, row: &TreeIter, entry: &Entry) {
        let model = self.model();
        model.set_path_state(row, 0, entry.state, entry.isdir);
        set_remarks(model, row, entry);
    }

    /// The row for a file.
    fn find_row(&self, path: &OsStr) -> Option<TreeIter> {
        let model = self.model();
        let mut row = model.iter_first()?;
        loop {
            let row_path = model.value_path(&row, 0)?;
            if row_path == path {
                return Some(row);
            }
            // Compares whole names.  In the original a file "ab" is searched for in a folder "a".
            let contains = |row: &TreeIter| {
                let row_path = model.value_path(row, 0);
                row_path.is_some_and(|p| Path::new(path).starts_with(p))
            };
            let is_same = |row: &TreeIter| model.value_path(row, 0).as_deref() == Some(path);
            let first = model.iter_children(Some(&row));
            let mut children = std::iter::successors(first, |row| next_sibling(model, row));
            // In a flat view the row of a changed folder has no rows for its files, but they can
            // be further down.
            let folder = children.clone().find(contains);
            row = children.find(is_same).or(folder)?;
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
        let model = self.model();
        let (paths, _) = self.imp().treeview.selection().selected_rows();
        let rows = paths.iter().filter_map(|path| model.iter(path));
        rows.map(|row| {
            let state = model.state(&row, 0).unwrap_or(State::Normal);
            (model.value_path(&row, 0), state)
        })
        .collect()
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
        let can_delete = !selection.is_empty() && !selection.iter().any(|(p, _)| is_root(p));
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
        let model = self.model();
        let set_enabled = |previous, next| {
            imp.base.set_action_enabled("previous-change", previous);
            imp.base.set_action_enabled("next-change", next);
        };
        let Some(cursor) = TreeViewExt::cursor(&*imp.treeview).0 else {
            set_enabled(false, false);
            imp.current_path.replace(None);
            return;
        };
        // Nothing changes if the cursor stays between two changes, and was not on one.
        let old = imp.current_path.borrow().as_ref().and_then(|path| model.iter(path));
        let old_state = old.and_then(|row| model.state(&row, 0));
        let was_on_change = !matches!(old_state, Some(State::Normal | State::Empty));
        let is_after = imp.prev_path.borrow().as_ref().is_none_or(|prev| *prev < cursor);
        let is_before = imp.next_path.borrow().as_ref().is_none_or(|next| cursor < *next);
        if always || was_on_change || !is_after || !is_before {
            let (previous, next) = model.find_previous_next_diff(&cursor);
            set_enabled(previous.is_some(), next.is_some());
            imp.prev_path.replace(previous);
            imp.next_path.replace(next);
        }
        imp.current_path.replace(Some(cursor));
    }

    fn next_diff(&self, direction: gdk::ScrollDirection) {
        let imp = self.imp();
        let path = match direction {
            gdk::ScrollDirection::Up => &imp.prev_path,
            _ => &imp.next_path,
        };
        let Some(path) = path.borrow().clone() else {
            self.error_bell();
            return;
        };
        imp.treeview.expand_to_path(&path);
        set_cursor(&imp.treeview, &path);
    }

    fn on_row_activated(&self, path: &TreePath) {
        let (model, view) = (self.model(), &self.imp().treeview);
        let Some(row) = model.iter(path) else { return };
        if model.iter_has_child(&row) {
            if view.row_expanded(path) {
                view.collapse_row(path);
            } else {
                view.expand_row(path, false);
            }
        } else if !model.is_folder(&row, 0) {
            if let Some(file) = model.value_path(&row, 0) {
                self.compare(vec![file.into()]);
            }
        }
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
        let model = self.model();
        let rows = model.state_rows(&[State::Modified, State::Conflict]);
        let files = rows.iter().filter_map(|row| model.value_path(row, 0)).map(PathBuf::from);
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
            glib::idle_add_local_once(move || {
                let Some(obj) = this.upgrade() else { return };
                guard(|| {
                    let dialog = CommitDialog::new(obj.upcast_ref(), &list, prefill.as_deref());
                    if let Some(message) = dialog.ask() {
                        obj.run(|vc, runner| vc.commit(runner, &files, &message));
                    }
                });
            });
            Some(())
        };
        self.imp().base.scheduler.add_coroutine_at_front(async move {
            let _ = ask.await;
        });
    }

    fn remove_selected(&self) {
        let files = self.selected_files();
        if files.iter().any(|file| isdir(file.as_os_str())) {
            let response = modal_dialog(
                &tr("Remove folder and all its files?"),
                &tr("This will remove all selected files and folders, and all files within any \
                    selected folders, from version control."),
                Buttons::Custom(&[
                    ("gtk-cancel", ResponseType::Cancel, None),
                    (&tr("_Remove"), ResponseType::Ok, None),
                ]),
                Some(self.upcast_ref()),
                MessageType::Warning,
            );
            if response != ResponseType::Ok {
                return;
            }
        }
        self.run(|vc, runner| vc.remove(runner, &files));
    }

    fn delete_selected(&self) {
        let files = self.selected_files();
        for path in &files {
            let file = gio::File::for_path(path);
            if let Err(error) = trash_or_confirm(&file) {
                // The original escapes the name for markup, but this text is not markup.
                let title = tr("Error deleting {}").replacen("{}", &file.parse_name(), 1);
                error_dialog(&title, &markup_escape_text(&error));
            }
        }
        if !files.is_empty() {
            self.refresh_partial(&common_folder(&files));
        }
    }
}

/// Show more about the state of an entry.
fn set_remarks(model: &DiffTreeStore, row: &TreeIter, entry: &Entry) {
    // Escaped, unlike in the original, since they can have names of files.
    let remarks = markup_escape_text(&entry.options);
    model.set_value(row, OPTIONS_COLUMN, &remarks.to_value());
}

fn set_cursor(view: &gtk::TreeView, path: &TreePath) {
    TreeViewExt::set_cursor(view, path, None::<&TreeViewColumn>, false);
}
