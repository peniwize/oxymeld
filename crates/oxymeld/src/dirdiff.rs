// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/dirdiff.py` of Meld 3.24.1.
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

//! Two or three way comparison of folders; a port of `meld/dirdiff.py`.
//!
//! This file has the construction, the actions and the signal handlers.  The rest is in `compare`
//! (comparing files), `scan` (reading folders in another thread), `update` (showing what has been
//! found in the tree) and `operations` (copying and deleting).

#[doc(hidden)]
pub mod compare;
mod operations;
#[doc(hidden)]
pub mod scan;
pub(crate) mod update;

use crate::chunkmap::TreeViewChunkMap;
use crate::externalhelpers::open_files_external;
use crate::iohelpers::find_shared_parent_path;
use crate::linkmap::ScrollLinkMap;
use crate::melddoc::{DiffOptions, DocBase, DocImpl, MeldDoc, MeldDocExt};
use crate::recent::{Comparison, RecentType};
use crate::settings::{bind_settings, meld_settings, settings};
use crate::template::{self, child, guard, TemplateCallbacks};
use crate::tree::{self, DiffTreeStore, Pane, State};
use crate::treehelpers::{next_sibling, refocus_deleted_path};
use crate::ui::cellrenderers::{
    CellRendererByteSize, CellRendererDate, CellRendererFileMode, CellRendererISODate,
};
use crate::ui::emblemcellrenderer::EmblemCellRenderer;
use crate::ui::filebutton::MeldFileButton;
use crate::ui::gtkutil::attach_menu;
use crate::ui::msgarea::MsgAreaController;
use crate::ui::pathlabel::PathLabel;
use glib::subclass::InitializingObject;
use glib::Properties;
use gtk::gio::prelude::FileExt as _;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, CompositeTemplate, TreeIter, TreePath, TreeViewColumn};
use oxymeld_core::i18n::tr;
use oxymeld_core::misc::shorten_names;
use oxymeld_core::task::Scheduler;
use oxymeld_vc::ospath::{abspath, basename, isdir, isfile};
use pyre::filters::FilterEntry;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::Path;

/// The states that can be shown or hidden, with their names in the settings and their actions
const STATE_ACTIONS: [(State, &str, &str); 4] = [
    (State::Normal, "normal", "folder-status-same"),
    (State::NoChange, "normal", "folder-status-same"),
    (State::New, "new", "folder-status-new"),
    (State::Modified, "modified", "folder-status-modified"),
];

/// The widgets of the template, by pane.
struct Widgets {
    chunkmap: [TreeViewChunkMap; 3],
    dummy_toolbar_linkmap: [gtk::Widget; 2],
    folder_label: [PathLabel; 3],
    folder_open_button: [MeldFileButton; 3],
    linkmap: [gtk::Widget; 2],
    msgarea_mgr: [MsgAreaController; 3],
    pane_actionbar: [gtk::Widget; 3],
    scrolledwindow: [gtk::ScrolledWindow; 3],
    treeview: [gtk::TreeView; 3],
    vbox: [gtk::Widget; 3],
}

/// Names of single children, and how many there are of the numbered ones
const CHILDREN: [(&str, usize); 12] = [
    ("chunkmap", 3),
    ("dummy_toolbar_linkmap", 2),
    ("folder_label", 3),
    ("folder_open_button", 3),
    ("linkmap", 2),
    ("msgarea_mgr", 3),
    ("overview_map_revealer", 0),
    ("pane_actionbar", 3),
    ("scrolledwindow", 3),
    ("toolbar_sourcemap_revealer", 0),
    ("treeview", 3),
    ("vbox", 3),
];

/// A file or folder that the user has marked, to compare it with one that has another name.
struct Marker {
    pane: usize,
    row: gtk::TreeRowReference,
}

/// The columns of a view, with their names in the settings.
type Columns = Vec<(&'static str, TreeViewColumn)>;

mod imp {
    use super::*;

    #[derive(CompositeTemplate, Properties)]
    #[properties(wrapper_type = super::DirDiff)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/dirdiff.ui")]
    pub struct DirDiff {
        pub base: DocBase,
        /// Whether text filters etc. are applied when comparing files
        #[property(get, set)]
        apply_text_filters: Cell<bool>,
        #[property(get, set)]
        ignore_blank_lines: Cell<bool>,
        #[property(get, set)]
        ignore_symlinks: Cell<bool>,
        /// Whether only size and time are compared
        #[property(get, set)]
        shallow_comparison: Cell<bool>,
        /// Names of the states that are shown
        #[property(get, set)]
        status_filters: RefCell<Vec<String>>,
        /// Differences in time of less nanoseconds than this do not count.
        #[property(get, set, minimum = i32::MIN, default = 100)]
        time_resolution: Cell<i32>,
        #[property(get, set, default = true)]
        show_overview_map: Cell<bool>,

        pub(super) widgets: OnceCell<Widgets>,
        pub(super) columns: OnceCell<[Columns; 3]>,
        pub(super) model: RefCell<Option<DiffTreeStore>>,
        pub(super) folders: RefCell<Vec<Option<gio::File>>>,
        pub(super) name_filters: RefCell<Vec<FilterEntry>>,
        pub(super) text_filters: RefCell<Vec<FilterEntry>>,
        pub(super) state_filters: RefCell<Vec<State>>,
        pub(super) label_text: RefCell<String>,
        pub(super) custom_labels: RefCell<Vec<String>>,
        pub(super) toolbar: OnceCell<gtk::Widget>,
        pub(super) popup_menu: OnceCell<gtk::Menu>,

        /// The pane that had the focus last
        pub(super) focus_pane: Cell<Option<usize>>,
        /// The row of the cursor, and the nearest changes around it
        pub(super) current_path: RefCell<Option<TreePath>>,
        pub(super) prev_path: RefCell<Option<TreePath>>,
        pub(super) next_path: RefCell<Option<TreePath>>,
        pub(super) force_cursor_recalculate: Cell<bool>,
        /// Rows that are to be expanded again when their parent is
        pub(super) row_expansions: RefCell<BTreeSet<Vec<i32>>>,
        pub(super) do_to_others_lock: Cell<bool>,
        pub(super) marked: RefCell<Option<Marker>>,

        /// The number of scans that are running or waiting
        pub(super) scans: Cell<usize>,
        /// Copying; not stopped when other tasks are
        pub(super) operations: Scheduler,
        pub(super) operation_source: RefCell<Option<glib::SourceId>>,
        /// What the user has requested while files were being copied
        pub(super) refresh_later: Cell<bool>,
        pub(super) close_later: Cell<bool>,

        meld_settings_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        settings_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    impl Default for DirDiff {
        fn default() -> Self {
            DirDiff {
                base: DocBase::default(),
                apply_text_filters: Cell::default(),
                ignore_blank_lines: Cell::default(),
                ignore_symlinks: Cell::default(),
                shallow_comparison: Cell::default(),
                status_filters: RefCell::default(),
                time_resolution: Cell::new(100),
                show_overview_map: Cell::new(true),
                widgets: OnceCell::default(),
                columns: OnceCell::default(),
                model: RefCell::default(),
                folders: RefCell::default(),
                name_filters: RefCell::default(),
                text_filters: RefCell::default(),
                state_filters: RefCell::default(),
                label_text: RefCell::default(),
                custom_labels: RefCell::default(),
                toolbar: OnceCell::default(),
                popup_menu: OnceCell::default(),
                focus_pane: Cell::default(),
                current_path: RefCell::default(),
                prev_path: RefCell::default(),
                next_path: RefCell::default(),
                force_cursor_recalculate: Cell::default(),
                row_expansions: RefCell::default(),
                do_to_others_lock: Cell::default(),
                marked: RefCell::default(),
                scans: Cell::default(),
                operations: Scheduler::fifo(),
                operation_source: RefCell::default(),
                refresh_later: Cell::default(),
                close_later: Cell::default(),
                meld_settings_handlers: RefCell::default(),
                settings_handler: RefCell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DirDiff {
        const NAME: &'static str = "DirDiff";
        type Type = super::DirDiff;
        type ParentType = gtk::Box;
        type Interfaces = (MeldDoc,);

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            class.set_css_name("meld-folder-diff");
            MeldFileButton::ensure_type();
            MsgAreaController::ensure_type();
            PathLabel::ensure_type();
            ScrollLinkMap::ensure_type();
            TreeViewChunkMap::ensure_type();
            template::bind::<Self>(class);
            template::bind_children::<Self>(
                class,
                CHILDREN.iter().flat_map(|&(name, count)| {
                    let number = move |i| format!("{name}{i}");
                    (count == 0).then(|| name.to_owned()).into_iter().chain((0..count).map(number))
                }),
            );
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for DirDiff {
        fn dispose(&self) {
            self.disconnect_settings();
            self.base.scheduler.close();
            self.operations.close();
            if let Some(source) = self.operation_source.take() {
                source.remove();
            }
        }
    }

    impl WidgetImpl for DirDiff {}
    impl ContainerImpl for DirDiff {}
    impl BoxImpl for DirDiff {}

    impl DocImpl for DirDiff {
        fn base(&self) -> Option<&DocBase> {
            Some(&self.base)
        }

        fn toolbar_actions(&self) -> Option<gtk::Widget> {
            self.toolbar.get().cloned()
        }

        fn filter_visibility(&self) -> (bool, bool, bool) {
            // TODO of the original: make text filters available in folder comparison
            (false, true, false)
        }

        fn focus_pane(&self) -> Option<gtk::Widget> {
            Some(self.obj().views()[self.focus_pane.get()?].clone().upcast())
        }

        fn next_diff(&self, direction: gdk::ScrollDirection) {
            self.obj().next_diff(direction);
        }

        fn comparison(&self) -> Option<Comparison> {
            let model = self.obj().model();
            let root = model.iter_first();
            let paths = root.map(|root| model.value_paths(&root)).unwrap_or_default();
            let files = paths.iter().map(|p| p.as_ref().map(gio::File::for_path)).collect();
            Some((RecentType::Folder, files))
        }

        fn on_file_changed(&self, path: &str) {
            self.obj().on_file_changed(OsStr::new(path));
        }

        fn set_labels(&self, labels: &[String]) {
            let panes = self.base.num_panes.get();
            let mut labels = labels[..labels.len().min(panes)].to_vec();
            let obj = self.obj();
            let widgets = obj.widgets();
            for (label, widget) in labels.iter().zip(&widgets.folder_label) {
                if !label.is_empty() {
                    widget.set_custom_label(Some(label.as_str()));
                }
            }
            labels.resize(panes, String::new());
            self.custom_labels.replace(labels);
            obj.recompute_label();
        }

        fn on_delete_event(&self) -> gtk::ResponseType {
            if self.obj().is_copying() {
                // The tab is closed when that is done.
                self.close_later.set(true);
                return gtk::ResponseType::Apply;
            }
            self.disconnect_settings();
            self.base.scheduler.remove_all_tasks();
            self.obj().emit_closed(0);
            gtk::ResponseType::Ok
        }
    }

    impl TemplateCallbacks for DirDiff {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            let obj = self.obj();
            // Some signals are emitted while the widgets are being created.
            let widgets = self.widgets.get()?;
            let view = args[0].get::<gtk::TreeView>().ok();
            let pane = || widgets.treeview.iter().position(|v| Some(v) == view.as_ref());
            let event = || args.get(1)?.get::<gdk::Event>().ok();
            match handler {
                "on_file_selected" => {
                    let pane = args[1].get::<i32>().ok()? as usize;
                    let file = args[2].get::<gio::File>().ok()?;
                    *self.folders.borrow_mut().get_mut(pane)? = Some(file);
                    obj.set_locations();
                }
                "on_linkmap_scroll_event" => {
                    obj.next_diff(event()?.downcast_ref::<gdk::EventScroll>()?.direction());
                }
                "on_treeview_button_press_event" => {
                    let menu = self.popup_menu.get()?;
                    let is_done = tree::on_button_press(&view?, obj.views(), menu, &event()?);
                    return Some(is_done.to_value());
                }
                "on_treeview_popup_menu" => {
                    let is_done = tree::on_popup_menu(&view?, self.popup_menu.get()?);
                    return Some(is_done.to_value());
                }
                "on_treeview_cursor_changed" => obj.on_cursor_changed(pane()?),
                "on_treeview_focus_in_event" => obj.on_focus_in(pane()?),
                "on_treeview_key_press_event" => {
                    let key = event()?.downcast_ref::<gdk::EventKey>()?.keyval();
                    return Some(obj.on_key_press(pane()?, key).to_value());
                }
                "on_treeview_row_activated" => obj.on_row_activated(pane()?, &args[1].get().ok()?),
                "on_treeview_row_collapsed" => obj.on_row_collapsed(pane()?, &args[2].get().ok()?),
                "on_treeview_row_expanded" => obj.on_row_expanded(pane()?, &args[2].get().ok()?),
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }

    impl DirDiff {
        fn disconnect_settings(&self) {
            for handler in self.meld_settings_handlers.take() {
                meld_settings().disconnect(handler);
            }
            if let Some(handler) = self.settings_handler.take() {
                settings().disconnect(handler);
            }
        }

        /// Connect everything.  Only called once, by the constructor.
        pub(super) fn set_up(&self, num_panes: usize) {
            fn all<C: IsA<glib::Object>, const N: usize>(
                obj: &super::DirDiff,
                name: &str,
            ) -> [C; N] {
                std::array::from_fn(|i| child(obj, &format!("{name}{i}")))
            }
            let obj = &*self.obj();
            let widgets = self.widgets.get_or_init(|| Widgets {
                chunkmap: all(obj, "chunkmap"),
                dummy_toolbar_linkmap: all(obj, "dummy_toolbar_linkmap"),
                folder_label: all(obj, "folder_label"),
                folder_open_button: all(obj, "folder_open_button"),
                linkmap: all(obj, "linkmap"),
                msgarea_mgr: all(obj, "msgarea_mgr"),
                pane_actionbar: all(obj, "pane_actionbar"),
                scrolledwindow: all(obj, "scrolledwindow"),
                treeview: all(obj, "treeview"),
                vbox: all(obj, "vbox"),
            });
            bind_settings(
                obj,
                &[
                    ("folder-ignore-symlinks", "ignore-symlinks"),
                    ("folder-shallow-comparison", "shallow-comparison"),
                    ("folder-time-resolution", "time-resolution"),
                    ("folder-status-filters", "status-filters"),
                    ("folder-filter-text", "apply-text-filters"),
                    ("ignore-blank-lines", "ignore-blank-lines"),
                ],
            );
            tree::remove_scroll_bindings();
            self.create_actions();
            self.create_menus();

            obj.create_name_filters();
            obj.create_text_filters();
            let connect = |signal, create: fn(&super::DirDiff) -> bool| {
                let weak = obj.downgrade();
                meld_settings().connect_local(signal, false, move |_| {
                    let obj = weak.upgrade()?;
                    if create(&obj) {
                        obj.refresh();
                    }
                    None
                })
            };
            self.meld_settings_handlers.replace(vec![
                connect("file-filters-changed", super::DirDiff::create_name_filters),
                connect("text-filters-changed", super::DirDiff::create_text_filters),
            ]);

            // Because of how the grid is packed, there are two revealers for the overview.
            for name in ["toolbar_sourcemap_revealer", "overview_map_revealer"] {
                let revealer: gtk::Revealer = child(obj, name);
                obj.bind_property("show-overview-map", &revealer, "reveal-child")
                    .sync_create()
                    .build();
            }
            for (pane, map) in widgets.chunkmap.iter().enumerate() {
                map.set_tag_func(move |model, row| {
                    match model.downcast_ref::<DiffTreeStore>()?.state(row, pane)? {
                        State::New => Some("insert"),
                        State::Error => Some("error"),
                        State::Modified => Some("replace"),
                        _ => None,
                    }
                });
            }

            obj.set_num_panes(num_panes);
            let _ = self
                .columns
                .set(std::array::from_fn(|pane| create_columns(&widgets.treeview[pane], pane)));
            for pane in 0..3 {
                self.set_up_pane(pane);
            }

            obj.update_columns();
            let weak = obj.downgrade();
            let handler = settings().connect_changed(Some("folder-columns"), move |_, _| {
                if let Some(obj) = weak.upgrade() {
                    obj.update_columns();
                }
            });
            self.settings_handler.replace(Some(handler));

            for property in [
                "shallow-comparison",
                "time-resolution",
                "ignore-blank-lines",
                "apply-text-filters",
            ] {
                obj.connect_notify_local(Some(property), |obj, _| obj.refresh());
            }

            let names = self.status_filters.borrow().clone();
            let shown = STATE_ACTIONS.iter().filter(|(_, name, _)| names.iter().any(|n| n == name));
            for (state, _, action) in shown {
                self.state_filters.borrow_mut().push(*state);
                self.base.set_action_state(action, true);
            }
        }

        fn set_up_pane(&self, pane: usize) {
            let obj = &*self.obj();
            let widgets = obj.widgets();
            let selection = widgets.treeview[pane].selection();
            selection.set_mode(gtk::SelectionMode::Multiple);
            let weak = obj.downgrade();
            selection.connect_changed(move |_| {
                let Some(obj) = weak.upgrade() else { return };
                if obj.views()[pane].is_focus() {
                    guard(|| obj.update_action_sensitivity());
                }
            });
            type Get = fn(&gtk::ScrolledWindow) -> gtk::Adjustment;
            let directions: [Get; 2] = [|w| w.vadjustment(), |w| w.hadjustment()];
            for adjustment in directions {
                let weak = obj.downgrade();
                adjustment(&widgets.scrolledwindow[pane]).connect_value_changed(move |changed| {
                    let Some(obj) = weak.upgrade() else { return };
                    obj.do_to_others(pane, |other| {
                        let window = &obj.widgets().scrolledwindow[other];
                        adjustment(window).set_value(changed.value().trunc());
                    });
                });
            }
        }

        fn create_actions(&self) {
            let obj = self.obj();
            let group = &self.base.view_action_group;
            let add = |name: &str, f: fn(&super::DirDiff)| {
                let action = gio::SimpleAction::new(name, None);
                let weak = obj.downgrade();
                action.connect_activate(move |_, _| {
                    if let Some(obj) = weak.upgrade() {
                        guard(|| f(&obj));
                    }
                });
                group.add_action(&action);
            };
            add("find", |obj| {
                if let Some(pane) = obj.imp().focus_pane.get() {
                    obj.views()[pane].emit_start_interactive_search();
                }
            });
            add("folder-collapse", super::DirDiff::collapse_recursively);
            add("folder-compare", super::DirDiff::compare_selected);
            add("folder-mark", super::DirDiff::mark_selected);
            add("folder-compare-marked", super::DirDiff::compare_marked);
            add("folder-copy-left", |obj| obj.copy_selected(-1));
            add("folder-copy-right", |obj| obj.copy_selected(1));
            add("swap-2-panes", |obj| {
                obj.imp().folders.borrow_mut().reverse();
                obj.refresh();
            });
            add("folder-delete", super::DirDiff::delete_selected);
            add("folder-expand", |obj| {
                let Some((pane, paths)) = obj.selected() else { return };
                for path in paths {
                    obj.views()[pane].expand_row(&path, true);
                }
            });
            add("next-change", |obj| obj.next_diff(gdk::ScrollDirection::Down));
            add("previous-change", |obj| obj.next_diff(gdk::ScrollDirection::Up));
            add("next-pane", |obj| obj.change_pane(1));
            add("previous-pane", |obj| obj.change_pane(obj.num_panes().saturating_sub(1)));
            add("open-external", |obj| {
                let files: Vec<_> = obj.selected_files().iter().map(gio::File::for_path).collect();
                open_files_external(&files, 0);
            });
            add("refresh", super::DirDiff::refresh);
            add("copy-file-paths", |obj| {
                let files = obj.selected_files();
                if !files.is_empty() {
                    let lines: Vec<_> = files.iter().map(|f| f.to_string_lossy()).collect();
                    let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
                    clipboard.set_text(&lines.join("\n"));
                    clipboard.store();
                }
            });

            let add_stateful = |name: &str, state: bool, f: fn(&super::DirDiff)| {
                let action = gio::SimpleAction::new_stateful(name, None, &state.to_variant());
                let weak = obj.downgrade();
                action.connect_change_state(move |action, state| {
                    let (Some(obj), Some(state)) = (weak.upgrade(), state) else { return };
                    action.set_state(state);
                    guard(|| f(&obj));
                });
                group.add_action(&action);
            };
            add_stateful("folder-filter", false, |_| {});
            for name in ["folder-status-same", "folder-status-new", "folder-status-modified"] {
                add_stateful(name, false, super::DirDiff::on_state_filter_changed);
            }
            for name in ["folder-ignore-case", "folder-normalize-encoding"] {
                add_stateful(name, false, super::DirDiff::refresh);
            }
            // Not a GPropertyAction, which would keep the document alive.
            add_stateful("show-overview-map", self.show_overview_map.get(), |obj| {
                let state = obj.imp().base.action_state("show-overview-map");
                obj.set_show_overview_map(state.unwrap_or(true));
            });
            obj.connect_show_overview_map_notify(|obj| {
                obj.imp().base.set_action_state("show-overview-map", obj.show_overview_map());
            });
        }

        fn create_menus(&self) {
            let builder =
                gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/dirdiff-menus.ui");
            if let Some(model) = builder.object::<gio::Menu>("dirdiff-context-menu") {
                let menu = gtk::Menu::from_model(&model);
                attach_menu(&menu, &*self.obj());
                let _ = self.popup_menu.set(menu);
            }
            let builder =
                gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/dirdiff-actions.ui");
            if let Some(toolbar) = builder.object::<gtk::Widget>("view-toolbar") {
                let _ = self.toolbar.set(toolbar);
            }
        }
    }
}

fn create_columns(view: &gtk::TreeView, pane: usize) -> Columns {
    let mut columns = Columns::new();
    let mut add = |name, title: &str, pack: &dyn Fn(&TreeViewColumn)| {
        let column = TreeViewColumn::new();
        column.set_title(title);
        column.set_resizable(true);
        pack(&column);
        view.append_column(&column);
        columns.push((name, column));
    };
    add("name", &tr("Name"), &|column| {
        let (icon, text) = (EmblemCellRenderer::default(), gtk::CellRendererText::new());
        TreeViewColumnExt::pack_start(column, &icon, false);
        TreeViewColumnExt::pack_start(column, &text, true);
        tree::set_name_cell_data(column, &icon, &text, pane);
    });
    let show = |column: &TreeViewColumn,
                cell: gtk::CellRenderer,
                expand,
                set: fn(&gtk::CellRenderer, &Pane)| {
        TreeViewColumnExt::pack_start(column, &cell, expand);
        tree::set_cell_data(column, &cell, pane, set);
    };
    let set_time =
        |cell: &gtk::CellRenderer, pane: &Pane| cell.set_property("timestamp", pane.time);
    add("size", &tr("Size"), &|column| {
        let cell: CellRendererByteSize = glib::Object::new();
        show(column, cell.upcast(), true, |cell, pane| cell.set_property("bytesize", pane.size));
    });
    add("modification time", &tr("Modification time"), &|column| {
        show(column, glib::Object::new::<CellRendererDate>().upcast(), true, set_time);
    });
    add("iso-time", &tr("Modification time (ISO)"), &|column| {
        show(column, glib::Object::new::<CellRendererISODate>().upcast(), true, set_time);
    });
    add("permissions", &tr("Permissions"), &|column| {
        let cell: CellRendererFileMode = glib::Object::new();
        show(column, cell.upcast(), false, |cell, pane| cell.set_property("file-mode", pane.mode));
    });
    columns
}

glib::wrapper! {
    pub struct DirDiff(ObjectSubclass<imp::DirDiff>)
        @extends gtk::Box, gtk::Container, gtk::Widget,
        @implements MeldDoc, gtk::Buildable, gtk::Orientable;
}

impl DirDiff {
    pub fn new(num_panes: usize) -> Self {
        debug_assert!((1..=3).contains(&num_panes));
        let doc: Self = glib::Object::new();
        doc.imp().set_up(num_panes);
        doc.show();
        doc
    }

    pub fn set_folders(&self, folders: &[gio::File]) {
        self.imp().folders.replace(folders.iter().cloned().map(Some).collect());
        self.set_locations();
    }

    /// Open a comparison for each differing file.  Runs as a task.
    pub fn auto_compare(&self) {
        let model = self.model();
        for row in model.state_rows(&[State::Modified, State::Conflict]) {
            self.compare_row(&row);
        }
    }

    fn widgets(&self) -> &Widgets {
        self.imp().widgets.get().expect("set by the constructor")
    }

    /// The views of the panes that are shown.
    fn views(&self) -> &[gtk::TreeView] {
        &self.widgets().treeview[..self.num_panes()]
    }

    fn num_panes(&self) -> usize {
        self.imp().base.num_panes.get()
    }

    /// The tree, of which there is a new one if the number of panes changes.
    #[doc(hidden)]
    pub fn model(&self) -> DiffTreeStore {
        self.imp().model.borrow().clone().expect("set by the constructor")
    }

    fn set_num_panes(&self, num_panes: usize) {
        let imp = self.imp();
        if num_panes == self.num_panes() || !(1..=3).contains(&num_panes) {
            return;
        }
        let model = DiffTreeStore::new(num_panes, &[]);
        let weak = self.downgrade();
        model.connect_row_deleted(move |model, path| {
            if let Some(obj) = weak.upgrade() {
                guard(|| obj.on_row_deleted(model, path));
            }
        });
        let widgets = self.widgets();
        imp.focus_pane.set(imp.focus_pane.get().filter(|&pane| pane < num_panes));
        for (pane, view) in widgets.treeview.iter().enumerate() {
            if pane < num_panes {
                tree::set_model(view, &model);
            } else {
                view.set_model(None::<&DiffTreeStore>);
            }
        }
        imp.model.replace(Some(model));

        let show = |widgets: &[gtk::Widget], count: usize| {
            for (i, widget) in widgets.iter().enumerate() {
                widget.set_visible(i < count);
            }
        };
        show(&widgets.vbox, num_panes);
        show(&widgets.pane_actionbar, num_panes);
        show(&widgets.chunkmap.each_ref().map(|w| w.clone().upcast()), num_panes);
        show(&widgets.linkmap, num_panes - 1);
        show(&widgets.dummy_toolbar_linkmap, num_panes - 1);
        imp.base.num_panes.set(num_panes);
    }

    fn update_columns(&self) {
        let Some(columns) = self.imp().columns.get() else { return };
        let configured = settings().get::<Vec<(String, bool)>>("folder-columns");
        let has_extra_columns = configured.iter().any(|(_, visible)| *visible);
        for (view, columns) in self.widgets().treeview.iter().zip(columns) {
            let mut last = view.column(0);
            for (name, visible) in &configured {
                let Some((_, column)) = columns.iter().find(|(n, _)| n == name) else {
                    glib::g_info!("oxymeld", "Invalid column {name} in settings");
                    continue;
                };
                column.set_visible(*visible);
                view.move_column_after(column, last.as_ref());
                last = Some(column.clone());
            }
            let is_missing =
                |name: &str| name != "name" && !configured.iter().any(|(n, _)| n == name);
            for (_, column) in columns.iter().filter(|(name, _)| is_missing(name)) {
                column.set_visible(false);
            }
            view.set_headers_visible(has_extra_columns);
        }
    }

    /// Returns whether other filters are active than before.
    fn create_name_filters(&self) -> bool {
        let imp = self.imp();
        let filters = meld_settings().file_filters();
        // The order does not matter.
        let active = |filters: &[FilterEntry]| -> HashSet<String> {
            filters.iter().filter(|f| f.active).map(|f| f.filter_string.clone()).collect()
        };
        for (i, filter) in filters.iter().enumerate() {
            let action = gio::SimpleAction::new_stateful(
                &format!("folder-custom-filter-{i}"),
                None,
                &filter.active.to_variant(),
            );
            let weak = self.downgrade();
            action.connect_change_state(move |action, state| {
                let (Some(obj), Some(state)) = (weak.upgrade(), state) else { return };
                if let Some(filter) = obj.imp().name_filters.borrow_mut().get_mut(i) {
                    filter.active = state.get().unwrap_or(false);
                }
                action.set_state(state);
                guard(|| obj.refresh());
            });
            action.set_enabled(filter.filter.is_some());
            imp.base.view_action_group.add_action(&action);
        }
        let old = imp.name_filters.replace(filters.clone());
        active(&old) != active(&filters)
    }

    /// Returns whether other filters are active than before.
    fn create_text_filters(&self) -> bool {
        let filters = meld_settings().text_filters();
        let active = |filters: &[FilterEntry]| -> Vec<String> {
            filters.iter().filter(|f| f.active).map(|f| f.filter_string.clone()).collect()
        };
        let old = self.imp().text_filters.replace(filters.clone());
        active(&old) != active(&filters)
    }

    fn on_state_filter_changed(&self) {
        let imp = self.imp();
        let is_active = |action: &str| imp.base.action_state(action) == Some(true);
        let active = STATE_ACTIONS.iter().filter(|(_, _, action)| is_active(action));
        let (states, names): (Vec<State>, Vec<String>) =
            active.map(|(state, name, _)| (*state, name.to_string())).unzip();
        if states == *imp.state_filters.borrow() {
            return;
        }
        imp.state_filters.replace(states);
        self.set_status_filters(names);
        self.refresh();
    }

    fn refresh(&self) {
        self.set_locations();
    }

    fn set_locations(&self) {
        let imp = self.imp();
        if self.is_copying() {
            imp.refresh_later.set(true);
            return;
        }
        let folders = imp.folders.borrow().clone();
        let locations: Vec<OsString> = folders
            .iter()
            .flatten()
            .map(|f| f.path().filter(|p| !p.as_os_str().is_empty()))
            .map(|path| path.map(|p| abspath(p.as_os_str())).unwrap_or_default())
            .collect();
        if locations.is_empty() {
            return;
        }
        // Before the model changes, which they are working on.
        imp.base.scheduler.remove_all_tasks();
        self.set_num_panes(locations.len());
        let widgets = self.widgets();
        let parent = find_shared_parent_path(&folders);
        let labels = widgets.folder_label.iter().zip(&widgets.folder_open_button);
        for (folder, (label, button)) in folders.iter().zip(labels) {
            label.set_gfile(folder.clone());
            label.set_parent_gfile(parent.clone());
            button.set_file(folder.clone());
        }

        imp.current_path.replace(None);
        imp.marked.replace(None);
        let model = self.model();
        model.clear();
        for area in &widgets.msgarea_mgr {
            area.clear();
        }
        let root = model.add_entries(None, &locations);
        self.on_focus_in(0);
        self.update_row_state(&root);
        self.recompute_label();
        self.recursively_update(&root);
    }

    fn recompute_label(&self) {
        let model = self.model();
        let Some(root) = model.iter_first() else { return };
        let name = |path: Option<OsString>| match path.filter(|p| !p.is_empty()) {
            Some(path) => path.to_string_lossy().into_owned(),
            None => tr("No folder"),
        };
        let mut names: Vec<String> = model.value_paths(&root).into_iter().map(name).collect();
        let custom = self.imp().custom_labels.borrow().clone();
        let short_names = if custom.is_empty() {
            shorten_names(&names)
        } else {
            for (name, label) in names.iter_mut().zip(custom).filter(|(_, l)| !l.is_empty()) {
                *name = label;
            }
            names.clone()
        };
        let label = short_names.join(" : ");
        let tooltip = format!("{}\n{}", tr("Folder comparison:"), names.join("\n"));
        self.imp().label_text.replace(label.clone());
        self.emit_label_changed(&label, Some(&tooltip));
    }

    /// Do something with the panes that are shown, except `pane`, but not as a consequence of
    /// doing it.
    fn do_to_others(&self, pane: usize, f: impl Fn(usize)) {
        if self.imp().do_to_others_lock.replace(true) {
            return;
        }
        guard(|| (0..self.num_panes()).filter(|&other| other != pane).for_each(f));
        self.imp().do_to_others_lock.set(false);
    }

    fn focused_pane(&self) -> Option<usize> {
        self.views().iter().position(|view| view.is_focus())
    }

    /// The focused pane and the selected rows; None if there are no such.
    fn selected(&self) -> Option<(usize, Vec<TreePath>)> {
        let pane = self.focused_pane()?;
        let (paths, _) = self.views()[pane].selection().selected_rows();
        (!paths.is_empty()).then_some((pane, paths))
    }

    fn selected_files(&self) -> Vec<OsString> {
        let Some((pane, paths)) = self.selected() else { return Vec::new() };
        let model = self.model();
        let file = |path| model.value_path(&model.iter(path)?, pane).filter(|f| !f.is_empty());
        paths.iter().filter_map(file).collect()
    }

    fn update_action_sensitivity(&self) {
        let imp = self.imp();
        let set = |action, enabled| imp.base.set_action_enabled(action, enabled);
        let Some((pane, paths)) = self.selected() else {
            for action in [
                "folder-collapse",
                "folder-compare",
                "folder-mark",
                "folder-compare-marked",
                "folder-copy-left",
                "folder-copy-right",
                "folder-delete",
                "folder-expand",
                "open-external",
            ] {
                set(action, false);
            }
            return;
        };
        let model = self.model();
        let exists = |path: &TreePath| {
            let state = model.iter(path).and_then(|row| model.state(&row, pane));
            !matches!(state, Some(State::Error | State::NonExist))
        };
        let is_valid = !self.is_busy() && paths.iter().all(exists);
        let single_row = if let [path] = &paths[..] { model.iter(path) } else { None };
        let is_foldable = single_row.is_some_and(|row| model.iter_has_child(&row));
        let marked_pane = imp.marked.borrow().as_ref().map(|m| m.pane);

        set("folder-collapse", is_foldable);
        set("folder-expand", is_foldable);
        set("folder-compare", true);
        set("folder-mark", true);
        set("folder-compare-marked", marked_pane.is_some_and(|marked| marked != pane));
        set("swap-2-panes", self.num_panes() == 2);
        set("folder-delete", is_valid);
        set("folder-copy-left", is_valid && pane > 0);
        set("folder-copy-right", is_valid && pane + 1 < self.num_panes());
        set("open-external", is_valid);
    }

    fn on_row_deleted(&self, model: &DiffTreeStore, path: &TreePath) {
        let imp = self.imp();
        let is_current = imp.current_path.borrow().as_ref() == Some(path);
        if is_current {
            let new = refocus_deleted_path(model, path);
            imp.current_path.replace(new.clone());
            if let (Some(new), Some(pane)) = (new, imp.focus_pane.get()) {
                set_cursor(&self.views()[pane], &new);
            }
        }
        imp.row_expansions.borrow_mut().clear();
    }

    fn on_cursor_changed(&self, pane: usize) {
        let imp = self.imp();
        let Some(view) = self.views().get(pane) else { return };
        let model = self.model();
        if model.iter_first().is_none() {
            return;
        }
        let set_enabled = |previous, next| {
            imp.base.set_action_enabled("previous-change", previous);
            imp.base.set_action_enabled("next-change", next);
        };
        let Some(cursor) = TreeViewExt::cursor(view).0 else {
            set_enabled(false, false);
            imp.current_path.replace(None);
            return;
        };
        // Recalculation is forced after loading and after changes of the tree.  Otherwise it is
        // not needed if the cursor stays between two changes, and was not on one.
        let is_forced = imp.force_cursor_recalculate.replace(false);
        let old = imp.current_path.borrow().as_ref().and_then(|path| model.iter(path));
        let old_state = old.and_then(|row| model.state(&row, 0));
        let was_on_change =
            !matches!(old_state, Some(State::Normal | State::NoChange | State::Empty));
        let is_after = imp.prev_path.borrow().as_ref().is_none_or(|prev| *prev < cursor);
        let is_before = imp.next_path.borrow().as_ref().is_none_or(|next| cursor < *next);
        if is_forced || was_on_change || !is_after || !is_before {
            let (previous, next) = model.find_previous_next_diff(&cursor);
            set_enabled(previous.is_some(), next.is_some());
            imp.prev_path.replace(previous);
            imp.next_path.replace(next);
        }
        imp.current_path.replace(Some(cursor));
    }

    fn on_focus_in(&self, pane: usize) {
        self.imp().focus_pane.set(Some(pane));
        self.update_action_sensitivity();
        emit_cursor_changed(&self.widgets().treeview[pane]);
    }

    fn on_key_press(&self, pane: usize, key: gdk::keys::Key) -> bool {
        let target = match key {
            gdk::keys::constants::Left => pane.checked_sub(1),
            gdk::keys::constants::Right => Some(pane + 1).filter(|&p| p < self.num_panes()),
            _ => return false,
        };
        if let Some(target) = target {
            self.change_focused_tree(pane, target);
        }
        true
    }

    fn change_pane(&self, distance: usize) {
        if let Some(pane) = self.focused_pane() {
            self.change_focused_tree(pane, (pane + distance) % self.num_panes());
        }
    }

    fn change_focused_tree(&self, old: usize, new: usize) {
        let (old, new) = (&self.views()[old], &self.views()[new]);
        let (paths, _) = old.selection().selected_rows();
        old.selection().unselect_all();
        new.grab_focus();
        new.selection().unselect_all();
        if let Some(first) = paths.first() {
            set_cursor(new, first);
            for path in &paths {
                new.selection().select_path(path);
            }
        }
        emit_cursor_changed(new);
    }

    fn on_row_activated(&self, pane: usize, path: &TreePath) {
        let model = self.model();
        let Some(row) = model.iter(path) else { return };
        let files = model.value_paths(&row);
        // For a missing file use the next one that exists.
        let exists = |&p: &usize| {
            files.get(p).and_then(Option::as_ref).is_some_and(|f| Path::new(f).exists())
        };
        let order = [[0, 1, 2], [1, 2, 0], [2, 1, 0]][pane];
        let Some(file) = order.into_iter().find(exists).and_then(|p| files[p].as_ref()) else {
            return;
        };
        let view = &self.views()[pane];
        if isfile(file) {
            self.compare_row(&row);
        } else if isdir(file) {
            if view.row_expanded(path) {
                view.collapse_row(path);
            } else {
                view.expand_row(path, false);
            }
        }
    }

    /// The rows in `row_expansions` that are below `path`.
    fn expansions_below(&self, path: &TreePath) -> Vec<Vec<i32>> {
        let parent = path.indices();
        let expansions = self.imp().row_expansions.borrow();
        let below = expansions.range(parent.clone()..).skip_while(|p| **p == parent);
        below.take_while(|p| p.starts_with(&parent)).cloned().collect()
    }

    fn on_row_expanded(&self, pane: usize, path: &TreePath) {
        let view = &self.views()[pane];
        let depth = path.indices().len() + 1;
        for child in self.expansions_below(path).iter().filter(|p| p.len() == depth) {
            view.expand_row(&TreePath::from_indicesv(child), false);
        }
        self.imp().row_expansions.borrow_mut().insert(path.indices());
        self.do_to_others(pane, |other| {
            self.views()[other].expand_row(path, false);
        });
    }

    fn on_row_collapsed(&self, pane: usize, path: &TreePath) {
        self.imp().row_expansions.borrow_mut().remove(&path.indices());
        self.do_to_others(pane, |other| {
            self.views()[other].collapse_row(path);
        });
    }

    fn collapse_recursively(&self) {
        let Some((pane, paths)) = self.selected() else { return };
        let (view, root) = (&self.views()[pane], &paths[0]);
        let mut expanded = Vec::new();
        view.map_expanded_rows(|_, path| {
            if path == root || path.is_descendant(root) {
                expanded.push(path.clone());
            }
        });
        for path in expanded.iter().rev() {
            view.collapse_row(path);
        }
    }

    /// Open a comparison of the files or folders of a row.
    fn compare_row(&self, row: &TreeIter) {
        let paths: Vec<OsString> =
            self.model().value_paths(row).into_iter().map(Option::unwrap_or_default).collect();
        let Some(first) = paths.iter().find(|p| Path::new(p).exists()) else { return };
        let is_same_kind = match (isfile(first), isdir(first)) {
            (true, _) => isfile,
            (_, true) => isdir,
            _ => return,
        };
        let file = |path: &OsString| is_same_kind(path).then(|| gio::File::for_path(path));
        self.emit_create_diff(paths.iter().map(file).collect(), DiffOptions::default());
    }

    fn compare_selected(&self) {
        let Some((_, paths)) = self.selected() else { return };
        let model = self.model();
        // Showing the first comparison may change the selection, but not the tree.
        for row in paths.iter().filter_map(|path| model.iter(path)) {
            self.compare_row(&row);
        }
    }

    fn mark_selected(&self) {
        let Some((pane, paths)) = self.selected() else { return };
        let model = self.model();
        // With several selected rows, the first one is assumed to be meant.
        let (Some(row), Some(reference)) =
            (model.iter(&paths[0]), gtk::TreeRowReference::new(&model, &paths[0]))
        else {
            return;
        };
        if model.value_path(&row, pane).is_none() {
            return;
        }
        let mut changed = vec![paths[0].clone()];
        let old = self.imp().marked.replace(Some(Marker { pane, row: reference }));
        if let Some((old_pane, path)) = old.and_then(|old| Some((old.pane, old.row.path()?))) {
            if let Some(row) = model.iter(&path) {
                model.update(&row, |panes| panes[old_pane].is_marked = false);
                changed.push(path);
            }
        }
        model.update(&row, |panes| panes[pane].is_marked = true);
        self.update_rows_later(&changed);
    }

    /// Compare the selected file with the marked one, which can have another name.
    fn compare_marked(&self) {
        let Some((pane, paths)) = self.selected() else { return };
        let model = self.model();
        let marked =
            self.imp().marked.borrow().as_ref().and_then(|m| Some((m.pane, m.row.path()?)));
        let Some((marked_pane, marked_path)) = marked else { return };
        let file = |path: &TreePath, pane| model.value_path(&model.iter(path)?, pane);
        let mut files =
            [(marked_pane, file(&marked_path, marked_pane)), (pane, file(&paths[0], pane))];
        // In the order of the panes, whichever is the marked one
        files.sort_by_key(|(pane, _)| *pane);
        // None for a row with a message
        let Some(files) = files.into_iter().map(|(_, file)| file).collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let files = files.into_iter();
        let files = files.filter(|f| Path::new(f).exists()).map(|f| Some(gio::File::for_path(f)));
        self.emit_create_diff(files.collect(), DiffOptions::default());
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
        let view = &self.views()[imp.focus_pane.get().unwrap_or(0)];
        view.expand_to_path(&path);
        set_cursor(view, &path);
    }

    /// Update the state of a file that has been saved in another tab.
    fn on_file_changed(&self, changed: &OsStr) {
        let model = self.model();
        let Some(root) = model.iter_first() else { return };
        let mut rows = Vec::new();
        for pane in 0..self.num_panes() {
            let Some(folder) = model.value_path(&root, pane) else { continue };
            let Ok(relative) = Path::new(changed).strip_prefix(&folder) else { continue };
            // Follow the parts of the path through the tree.
            let mut row = Some(root);
            for part in relative {
                let has_name =
                    |r: &TreeIter| model.value_path(r, pane).is_some_and(|p| basename(&p) == part);
                let next = |r: &TreeIter| next_sibling(&model, r);
                let first = row.and_then(|row| model.iter_children(Some(&row)));
                row = std::iter::successors(first, next).find(has_name);
            }
            if let Some(path) = row.and_then(|row| model.path(&row)) {
                if !rows.contains(&path) {
                    rows.push(path);
                }
            }
        }
        self.update_rows_later(&rows);
    }
}

fn emit_cursor_changed(view: &gtk::TreeView) {
    view.emit_by_name::<()>("cursor-changed", &[]);
}

fn set_cursor(view: &gtk::TreeView, path: &TreePath) {
    TreeViewExt::set_cursor(view, path, None::<&TreeViewColumn>, false);
}
