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

use crate::chunkmap::{add_area, ChunkMap, MapSource, TaggedAreas};
use crate::diffgrid::DiffGrid;
use crate::externalhelpers::open_files_external;
use crate::iohelpers::find_shared_parent_path;
use crate::linkmap::LinkMap;
use crate::melddoc::{
    CloseFuture, CloseResult, DiffOptions, DocBase, DocImpl, MeldDoc, MeldDocExt,
};
use crate::menuhelpers::menu;
use crate::misc::{guard, spawn};
use crate::recent::{Comparison, RecentType};
use crate::settings::{bind_settings, meld_settings, settings};
use crate::tree::{FileStore, State, TreeRow, MISSING_TIMESTAMP};
use crate::treeview::{text_column, FileTree, NearChanges, TreeSearch};
use crate::ui::cellrenderers::{format_date, format_iso_date, format_mode, format_size};
use crate::ui::filebutton::MeldFileButton;
use crate::ui::msgarea::MsgAreaController;
use crate::ui::pathlabel::PathLabel;
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::misc::shorten_names;
use oxymeld_core::task::Scheduler;
use oxymeld_vc::ospath::{abspath, basename, isdir, isfile};
use pyre::filters::FilterEntry;
use std::array::from_fn;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::Path;

/// The states that can be shown or hidden, with their names in the settings and their actions
const STATE_ACTIONS: [(State, &str, &str); 4] = [
    (State::Normal, "normal", "folder-status-same"),
    (State::NoChange, "normal", "folder-status-same"),
    (State::New, "new", "folder-status-new"),
    (State::Modified, "modified", "folder-status-modified"),
];

struct Widgets {
    chunkmap: [ChunkMap; 3],
    dummy_toolbar_linkmap: [gtk::Widget; 2],
    folder_label: [PathLabel; 3],
    folder_open_button: [MeldFileButton; 3],
    linkmap: [LinkMap; 2],
    msgarea_mgr: [MsgAreaController; 3],
    pane_actionbar: [gtk::CenterBox; 3],
    tree: [FileTree; 3],
    vbox: [gtk::Box; 3],
    /// The parts of the column at the right
    overview: [gtk::Revealer; 2],
    search: TreeSearch,
}

/// The columns of the panes in the grid, and those between them
const PANE_COLUMN: [usize; 3] = [0, 4, 8];
const LINKMAP_COLUMN: [usize; 2] = [2, 6];

/// The changes in the visible rows of a pane
struct TreeSource {
    doc: glib::WeakRef<DirDiff>,
    adjustment: gtk::Adjustment,
    pane: usize,
}

impl MapSource for TreeSource {
    fn adjustment(&self) -> gtk::Adjustment {
        self.adjustment.clone()
    }

    fn areas_by_tag(&self) -> TaggedAreas {
        let mut areas = TaggedAreas::new();
        let Some(doc) = self.doc.upgrade() else { return areas };
        let tag = |row: TreeRow| match row.state(self.pane)? {
            State::New => Some("insert"),
            State::Error => Some("error"),
            State::Modified => Some("replace"),
            _ => None,
        };
        let tags: Vec<_> = doc.store().visible_rows().map(tag).collect();
        let count = tags.len() as f64;
        let mut start = 0;
        for rows in tags.chunk_by(|a, b| a == b) {
            let end = start + rows.len();
            if let Some(tag) = rows[0] {
                add_area(&mut areas, tag, (start as f64 / count, end as f64 / count));
            }
            start = end;
        }
        areas
    }

    fn scroll_to_location(&self, location: f64, _animate: bool) {
        self.adjustment.set_value(location - self.adjustment.page_size() / 2.0);
    }
}

/// A file or folder that the user has marked, to compare it with one that has another name.
struct Marker {
    pane: usize,
    row: TreeRow,
}

/// The columns of a view, with their names in the settings.
type Columns = Vec<(&'static str, gtk::ColumnViewColumn)>;

impl Widgets {
    fn new(doc: &DirDiff, grid: &DiffGrid) -> Self {
        let name = tr("Name");
        let tree: [FileTree; 3] = from_fn(|pane| FileTree::new(&name, pane));
        let msgarea_mgr: [MsgAreaController; 3] = from_fn(|_| Default::default());
        let vbox = from_fn(|i| {
            let vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
            vbox.append(&msgarea_mgr[i]);
            vbox.append(tree[i].window());
            grid.attach(&vbox, (PANE_COLUMN[i], 1), (1, 1));
            vbox
        });

        let folder_open_button = from_fn(|_| MeldFileButton::new(true));
        let folder_label = from_fn(|_| PathLabel::default());
        let pane_actionbar = from_fn(|i| {
            let center = gtk::Box::builder().css_classes(["linked"]).build();
            center.append(&folder_open_button[i]);
            center.append(&folder_label[i]);
            let bar = gtk::CenterBox::builder()
                .center_widget(&center)
                .css_classes(["meld-actionbar"])
                .build();
            grid.attach(&bar, (PANE_COLUMN[i], 0), (1, 1));
            bar
        });
        let bar_part = || -> gtk::Widget {
            gtk::Box::builder().css_classes(["meld-actionbar"]).build().upcast()
        };
        let dummy_toolbar_linkmap = LINKMAP_COLUMN.map(|column| {
            let part = bar_part();
            grid.attach(&part, (column, 0), (1, 1));
            part
        });
        // Nothing is drawn between folders, but there is the same space as between files.
        let linkmap = LINKMAP_COLUMN.map(|column| {
            let map = LinkMap::default();
            map.set_width_request(50);
            grid.attach(&map, (column, 1), (1, 1));
            map
        });

        let maps = gtk::Box::builder().spacing(2).css_classes(["sourcemap-container"]).build();
        let chunkmap = from_fn(|pane| {
            let adjustment = tree[pane].window().vadjustment();
            let map = ChunkMap::new(TreeSource { doc: doc.downgrade(), adjustment, pane });
            maps.append(&map);
            map
        });
        let overview = [bar_part(), maps.upcast()].map(|child| {
            let slide = gtk::RevealerTransitionType::SlideRight;
            gtk::Revealer::builder().child(&child).transition_type(slide).reveal_child(true).build()
        });
        for (row, part) in overview.iter().enumerate() {
            grid.attach(part, (9, row), (1, 1));
        }

        let weak = doc.downgrade();
        let search = TreeSearch::new(move || {
            let doc = weak.upgrade()?;
            Some(doc.trees()[doc.imp().focus_pane.get().unwrap_or(0)].clone())
        });
        search.capture(doc);
        grid.attach(&search.bar, (0, 2), (10, 1));
        Widgets {
            chunkmap,
            dummy_toolbar_linkmap,
            folder_label,
            folder_open_button,
            linkmap,
            msgarea_mgr,
            pane_actionbar,
            tree,
            vbox,
            overview,
            search,
        }
    }
}

mod imp {
    use super::*;

    #[derive(Properties)]
    #[properties(wrapper_type = super::DirDiff)]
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
        pub(super) store: RefCell<Option<FileStore>>,
        pub(super) folders: RefCell<Vec<Option<gio::File>>>,
        pub(super) name_filters: RefCell<Vec<FilterEntry>>,
        pub(super) text_filters: RefCell<Vec<FilterEntry>>,
        pub(super) state_filters: RefCell<Vec<State>>,
        pub(super) label_text: RefCell<String>,
        pub(super) custom_labels: RefCell<Vec<String>>,
        pub(super) toolbar: OnceCell<gtk::Widget>,

        /// The pane that had the focus last
        pub(super) focus_pane: Cell<Option<usize>>,
        pub(super) is_deleting: Cell<bool>,
        pub(super) near: NearChanges,
        pub(super) force_cursor_recalculate: Cell<bool>,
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
                store: RefCell::default(),
                folders: RefCell::default(),
                name_filters: RefCell::default(),
                text_filters: RefCell::default(),
                state_filters: RefCell::default(),
                label_text: RefCell::default(),
                custom_labels: RefCell::default(),
                toolbar: OnceCell::default(),
                focus_pane: Cell::default(),
                is_deleting: Cell::default(),
                near: NearChanges::default(),
                force_cursor_recalculate: Cell::default(),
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
            class.set_css_name("meld-folder-diff");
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
            Some(self.obj().trees()[self.focus_pane.get()?].view().clone().upcast())
        }

        fn next_diff(&self, direction: gdk::ScrollDirection) {
            self.obj().next_diff(direction);
        }

        fn comparison(&self) -> Option<Comparison> {
            let root = self.obj().store().root();
            let paths = root.map(|root| root.paths()).unwrap_or_default();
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

        fn on_delete_event(&self) -> CloseFuture {
            let result = self.obj().close();
            Box::pin(async move { result })
        }
    }

    impl DirDiff {
        pub(super) fn disconnect_settings(&self) {
            for handler in self.meld_settings_handlers.take() {
                meld_settings().disconnect(handler);
            }
            if let Some(handler) = self.settings_handler.take() {
                settings().disconnect(handler);
            }
        }

        /// Connect everything.  Only called once, by the constructor.
        pub(super) fn set_up(&self, num_panes: usize) {
            let obj = &*self.obj();
            let grid = DiffGrid::default();
            grid.set_hexpand(true);
            grid.set_vexpand(true);
            obj.append(&grid);
            let widgets = self.widgets.get_or_init(|| Widgets::new(obj, &grid));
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
            self.create_actions();
            let _ = self.toolbar.set(create_toolbar());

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

            for part in &widgets.overview {
                obj.bind_property("show-overview-map", part, "reveal-child").sync_create().build();
            }
            obj.set_num_panes(num_panes);
            let _ = self.columns.set(from_fn(|pane| create_columns(&widgets.tree[pane], pane)));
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
            let tree = &widgets.tree[pane];
            let connect = |f: fn(&super::DirDiff, usize)| {
                let weak = obj.downgrade();
                move || {
                    if let Some(obj) = weak.upgrade() {
                        f(&obj, pane);
                    }
                }
            };
            tree.connect_selected(connect(|obj, pane| {
                if obj.trees().get(pane).is_some_and(|tree| tree.is_focused()) {
                    obj.imp().focus_pane.set(Some(pane));
                    obj.update_action_sensitivity();
                    obj.on_cursor_changed(pane);
                }
            }));
            tree.connect_focus(connect(super::DirDiff::on_focus_in));
            let weak = obj.downgrade();
            tree.connect_activated(move |row| {
                if let Some(obj) = weak.upgrade() {
                    obj.on_row_activated(pane, row);
                }
            });
            let weak = obj.downgrade();
            tree.connect_key(move |key, modifiers| match weak.upgrade() {
                Some(obj) => obj.on_key_press(pane, key, modifiers),
                None => glib::Propagation::Proceed,
            });
            // Nothing remains selected in the other panes.
            let clicked = connect(|obj, pane| {
                let others = obj.trees().iter().enumerate().filter(|(i, _)| *i != pane);
                others.for_each(|(_, tree)| tree.unselect_all());
            });
            tree.set_menu(&context_menu(), clicked);

            let weak = obj.downgrade();
            widgets.folder_open_button[pane].connect_file_selected(move |file| {
                let Some(obj) = weak.upgrade() else { return };
                if let Some(folder) = obj.imp().folders.borrow_mut().get_mut(pane) {
                    *folder = Some(file.clone());
                }
                obj.set_locations();
            });

            type Get = fn(&gtk::ScrolledWindow) -> gtk::Adjustment;
            let directions: [Get; 2] = [|w| w.vadjustment(), |w| w.hadjustment()];
            for adjustment in directions {
                let weak = obj.downgrade();
                adjustment(tree.window()).connect_value_changed(move |changed| {
                    let Some(obj) = weak.upgrade() else { return };
                    obj.do_to_others(pane, |other| {
                        let window = obj.widgets().tree[other].window();
                        adjustment(window).set_value(changed.value().trunc());
                    });
                });
            }
            if let Some(map) = widgets.linkmap.get(pane) {
                let scroll = gtk::EventControllerScroll::new(
                    gtk::EventControllerScrollFlags::VERTICAL
                        | gtk::EventControllerScrollFlags::DISCRETE,
                );
                let weak = obj.downgrade();
                scroll.connect_scroll(move |_, _, dy| {
                    let direction = match dy {
                        dy if dy < 0.0 => gdk::ScrollDirection::Up,
                        _ => gdk::ScrollDirection::Down,
                    };
                    if let Some(obj) = weak.upgrade() {
                        guard(|| obj.next_diff(direction));
                    }
                    glib::Propagation::Stop
                });
                map.add_controller(scroll);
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
                obj.widgets().search.open();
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
            add("folder-delete", |obj| spawn(super::DirDiff::delete_selected(obj.downgrade())));
            add("folder-expand", |obj| {
                let Some((_, rows)) = obj.selected() else { return };
                for row in rows {
                    obj.store().expand_all(&row);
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
                    obj.clipboard().set_text(&lines.join("\n"));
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
    }
}

fn context_menu() -> gio::Menu {
    let sections: [&[(&str, &str)]; 5] = [
        &[("_Compare Selected Files", "view.folder-compare")],
        &[
            ("_Mark Selected File", "view.folder-mark"),
            ("Compare _with Marked File", "view.folder-compare-marked"),
        ],
        &[
            ("Copy to _Left", "view.folder-copy-left"),
            ("Copy to _Right", "view.folder-copy-right"),
            ("_Delete Selected", "view.folder-delete"),
        ],
        &[
            ("Collapse Recursively", "view.folder-collapse"),
            ("Expand Recursively", "view.folder-expand"),
        ],
        &[("_Open Externally", "view.open-external"), ("_Copy File Paths", "view.copy-file-paths")],
    ];
    let model = gio::Menu::new();
    for section in sections {
        let items: Vec<_> = section.iter().map(|(label, action)| (tr(label), *action)).collect();
        model.append_section(None, &menu(&items));
    }
    model
}

fn create_toolbar() -> gtk::Widget {
    let button = |icon: &str, action: &str, tooltip: &str| {
        gtk::Button::builder()
            .icon_name(icon)
            .action_name(action)
            .tooltip_text(tooltip)
            .focus_on_click(false)
            .build()
    };
    let copy = gtk::Box::builder().homogeneous(true).css_classes(["linked"]).build();
    copy.append(&button("go-previous-symbolic", "view.folder-copy-left", &tr("Copy to left")));
    copy.append(&button("go-next-symbolic", "view.folder-copy-right", &tr("Copy to right")));
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    toolbar.append(&copy);
    toolbar.append(&button("user-trash-symbolic", "view.folder-delete", &tr("Delete selected")));
    toolbar.upcast()
}

/// The names and titles of the columns after the name, in the order of `details`
const COLUMNS: [(&str, &str, f32); 4] = [
    ("size", "Size", 1.0),
    ("modification time", "Modification time", 0.0),
    ("iso-time", "Modification time (ISO)", 0.0),
    ("permissions", "Permissions", 0.0),
];

/// The text of a column.  Rows without a file have none.
#[doc(hidden)]
pub fn detail(pane: &crate::tree::Pane, column: usize) -> String {
    if pane.path.is_none() {
        return String::new();
    }
    match column {
        0 => format_size(pane.size),
        1 => time(pane.time, format_date),
        2 => time(pane.time, format_iso_date),
        _ => format_mode(pane.mode),
    }
}

fn create_columns(tree: &FileTree, pane: usize) -> Columns {
    let mut index = 0..;
    let create = |(name, title, xalign): (_, &str, _)| {
        let i = index.next().unwrap();
        let column = text_column(&tr(title), xalign, move |label, row| {
            label.set_text(&detail(&row.pane(pane), i));
        });
        tree.view().append_column(&column);
        (name, column)
    };
    COLUMNS.map(create).into()
}

fn time(timestamp: f64, format: fn(f64) -> String) -> String {
    if timestamp <= MISSING_TIMESTAMP {
        String::new()
    } else {
        format(timestamp)
    }
}

glib::wrapper! {
    pub struct DirDiff(ObjectSubclass<imp::DirDiff>)
        @extends gtk::Box, gtk::Widget,
        @implements MeldDoc, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl DirDiff {
    pub fn new(num_panes: usize) -> Self {
        debug_assert!((1..=3).contains(&num_panes));
        let doc: Self = glib::Object::new();
        doc.imp().set_up(num_panes);
        doc
    }

    pub fn set_folders(&self, folders: &[gio::File]) {
        self.imp().folders.replace(folders.iter().cloned().map(Some).collect());
        self.set_locations();
    }

    /// Open a comparison for each differing file.  Runs as a task.
    pub fn auto_compare(&self) {
        for row in self.store().state_rows(&[State::Modified, State::Conflict]) {
            self.compare_row(&row);
        }
    }

    fn widgets(&self) -> &Widgets {
        self.imp().widgets.get().expect("set by the constructor")
    }

    /// The views of the panes that are shown.
    #[doc(hidden)]
    pub fn trees(&self) -> &[FileTree] {
        &self.widgets().tree[..self.num_panes()]
    }

    fn num_panes(&self) -> usize {
        self.imp().base.num_panes.get()
    }

    /// The tree, of which there is a new one if the number of panes changes.
    #[doc(hidden)]
    pub fn store(&self) -> FileStore {
        self.imp().store.borrow().clone().expect("set by the constructor")
    }

    fn set_num_panes(&self, num_panes: usize) {
        let imp = self.imp();
        if num_panes == self.num_panes() || !(1..=3).contains(&num_panes) {
            return;
        }
        let store = FileStore::new(num_panes);
        let weak = self.downgrade();
        store.list().connect_items_changed(move |_, _, _, _| {
            if let Some(obj) = weak.upgrade() {
                obj.redraw_maps();
            }
        });
        let widgets = self.widgets();
        imp.focus_pane.set(imp.focus_pane.get().filter(|&pane| pane < num_panes));
        for (pane, tree) in widgets.tree.iter().enumerate() {
            tree.set_store((pane < num_panes).then_some(&store));
        }
        imp.store.replace(Some(store));

        fn show<W: IsA<gtk::Widget>>(widgets: &[W], count: usize) {
            for (i, widget) in widgets.iter().enumerate() {
                widget.set_visible(i < count);
            }
        }
        show(&widgets.vbox, num_panes);
        show(&widgets.pane_actionbar, num_panes);
        show(&widgets.chunkmap, num_panes);
        show(&widgets.linkmap, num_panes - 1);
        show(&widgets.dummy_toolbar_linkmap, num_panes - 1);
        imp.base.num_panes.set(num_panes);
    }

    fn redraw_maps(&self) {
        self.widgets().chunkmap.iter().for_each(|map| map.redraw());
    }

    fn update_columns(&self) {
        let Some(columns) = self.imp().columns.get() else { return };
        let configured = settings().get::<Vec<(String, bool)>>("folder-columns");
        let has_extra_columns = configured.iter().any(|(_, visible)| *visible);
        for (tree, columns) in self.widgets().tree.iter().zip(columns) {
            // The name is always first.
            let mut position = 1;
            for (name, visible) in &configured {
                let Some((_, column)) = columns.iter().find(|(n, _)| n == name) else {
                    if name != "name" {
                        glib::g_info!("oxymeld", "Invalid column {name} in settings");
                    }
                    continue;
                };
                column.set_visible(*visible);
                tree.view().insert_column(position, column);
                position += 1;
            }
            let is_missing = |name: &str| !configured.iter().any(|(n, _)| n == name);
            for (_, column) in columns.iter().filter(|(name, _)| is_missing(name)) {
                column.set_visible(false);
            }
            tree.set_header_visible(has_extra_columns);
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

        imp.near.clear();
        imp.marked.replace(None);
        for area in &widgets.msgarea_mgr {
            area.clear();
        }
        let root = TreeRow::for_paths(&locations);
        // The focus stays in the pane where it is.
        let focused = self.focused_pane();
        self.store().set_root(&root);
        if let Some(pane) = focused {
            self.trees()[pane].focus_on(&root);
        }
        self.on_focus_in(focused.unwrap_or(0));
        self.update_row_state(&root);
        self.recompute_label();
        self.recursively_update(&root);
    }

    fn recompute_label(&self) {
        let Some(root) = self.store().root() else { return };
        let name = |path: Option<OsString>| match path.filter(|p| !p.is_empty()) {
            Some(path) => path.to_string_lossy().into_owned(),
            None => tr("No folder"),
        };
        let mut names: Vec<String> = root.paths().into_iter().map(name).collect();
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
        self.trees().iter().position(|tree| tree.is_focused())
    }

    /// The focused pane and the selected rows; None if there are no such.
    fn selected(&self) -> Option<(usize, Vec<TreeRow>)> {
        // The focus can be in a menu or on a button.
        let pane = self.focused_pane().or(self.imp().focus_pane.get())?;
        let rows = self.trees().get(pane)?.selected();
        (!rows.is_empty()).then_some((pane, rows))
    }

    fn selected_files(&self) -> Vec<OsString> {
        let Some((pane, rows)) = self.selected() else { return Vec::new() };
        rows.iter().filter_map(|row| row.path(pane).filter(|f| !f.is_empty())).collect()
    }

    fn update_action_sensitivity(&self) {
        let imp = self.imp();
        let set = |action, enabled| imp.base.set_action_enabled(action, enabled);
        let Some((pane, rows)) = self.selected() else {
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
        let exists =
            |row: &TreeRow| !matches!(row.state(pane), Some(State::Error | State::NonExist));
        let is_valid = !self.is_busy() && rows.iter().all(exists);
        let is_foldable = matches!(&rows[..], [row] if row.has_children());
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

    /// Remove a row.  If the cursor is on it, then the row at its place gets the cursor.
    ///
    /// That row is not selected, so that nothing is deleted when Delete is pressed again.
    fn remove_row(&self, row: &TreeRow) {
        let imp = self.imp();
        let place = row.place();
        let is_current = imp.near.current().as_ref() == Some(row);
        if row.is_root() {
            let focused = self.focused_pane();
            self.store().clear();
            if let Some(pane) = focused {
                self.trees()[pane].window().grab_focus();
            }
            return;
        }
        row.remove();
        if let Some(pane) = imp.focus_pane.get().filter(|_| is_current) {
            if let Some(new) = self.store().nearest(&place) {
                self.trees()[pane].move_focus(&new);
            }
        }
    }

    fn on_cursor_changed(&self, pane: usize) {
        let imp = self.imp();
        let Some(tree) = self.trees().get(pane) else { return };
        // Recalculation is forced after loading and after changes of the tree.
        imp.near.update(tree.cursor(), imp.force_cursor_recalculate.replace(false));
        imp.base.set_action_enabled("previous-change", imp.near.previous.borrow().is_some());
        imp.base.set_action_enabled("next-change", imp.near.next.borrow().is_some());
    }

    /// Find the changes around the cursor again, because the tree has been changed.
    fn recalculate_cursor(&self) {
        self.imp().force_cursor_recalculate.set(true);
        self.on_cursor_changed(self.imp().focus_pane.get().unwrap_or(0));
    }

    fn on_focus_in(&self, pane: usize) {
        self.imp().focus_pane.set(Some(pane));
        self.update_action_sensitivity();
        self.on_cursor_changed(pane);
    }

    fn on_key_press(
        &self,
        pane: usize,
        key: gdk::Key,
        modifiers: gdk::ModifierType,
    ) -> glib::Propagation {
        use gdk::ModifierType as Modifier;
        let cursor = || self.trees()[pane].cursor();
        let activate = |action| {
            // Nothing happens if the action is disabled.
            let _ = self.activate_action(action, None);
        };
        match (key, modifiers) {
            (gdk::Key::Left, Modifier::NO_MODIFIER_MASK) => {
                if let Some(target) = pane.checked_sub(1) {
                    self.change_focused_tree(pane, target);
                }
            }
            (gdk::Key::Right, Modifier::NO_MODIFIER_MASK) => {
                if pane + 1 < self.num_panes() {
                    self.change_focused_tree(pane, pane + 1);
                }
            }
            (gdk::Key::Return | gdk::Key::KP_Enter, Modifier::NO_MODIFIER_MASK) => {
                activate("view.folder-compare");
            }
            (gdk::Key::Delete | gdk::Key::KP_Delete, Modifier::NO_MODIFIER_MASK) => {
                activate("view.folder-delete");
            }
            (gdk::Key::plus | gdk::Key::KP_Add, _) | (gdk::Key::Right, Modifier::SHIFT_MASK) => {
                cursor().iter().for_each(|row| self.store().expand(row));
            }
            (gdk::Key::minus | gdk::Key::KP_Subtract, _)
            | (gdk::Key::Left, Modifier::SHIFT_MASK) => {
                cursor().iter().for_each(|row| self.store().collapse(row));
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    fn change_pane(&self, distance: usize) {
        if let Some(pane) = self.focused_pane() {
            self.change_focused_tree(pane, (pane + distance) % self.num_panes());
        }
    }

    fn change_focused_tree(&self, old: usize, new: usize) {
        let (old, new) = (&self.trees()[old], &self.trees()[new]);
        let rows = old.selected();
        old.unselect_all();
        // Before it gets the focus, so that it has the right row then.
        new.select(&rows);
        new.view().grab_focus();
    }

    fn on_row_activated(&self, pane: usize, row: &TreeRow) {
        let files = row.paths();
        // For a missing file use the next one that exists.
        let exists = |&p: &usize| {
            files.get(p).and_then(Option::as_ref).is_some_and(|f| Path::new(f).exists())
        };
        let order = [[0, 1, 2], [1, 2, 0], [2, 1, 0]][pane];
        let Some(file) = order.into_iter().find(exists).and_then(|p| files[p].as_ref()) else {
            return;
        };
        if isfile(file) {
            self.compare_row(row);
        } else if isdir(file) {
            self.store().toggle(row);
        }
    }

    fn collapse_recursively(&self) {
        if let Some((_, rows)) = self.selected() {
            self.store().collapse_all(&rows[0]);
        }
    }

    /// Open a comparison of the files or folders of a row.
    fn compare_row(&self, row: &TreeRow) {
        let paths: Vec<OsString> = row.paths().into_iter().map(Option::unwrap_or_default).collect();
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
        // Showing the first comparison may change the selection.
        for row in self.selected().map(|(_, rows)| rows).unwrap_or_default() {
            self.compare_row(&row);
        }
    }

    fn mark_selected(&self) {
        let Some((pane, rows)) = self.selected() else { return };
        // With several selected rows, the first one is assumed to be meant.
        let row = rows[0].clone();
        if row.path(pane).is_none() {
            return;
        }
        let mut changed = vec![row.clone()];
        let old = self.imp().marked.replace(Some(Marker { pane, row: row.clone() }));
        if let Some(old) = old.filter(|old| old.row.is_in_tree()) {
            old.row.update(|panes| panes[old.pane].is_marked = false);
            changed.push(old.row);
        }
        row.update(|panes| panes[pane].is_marked = true);
        self.update_rows_later(changed);
        self.update_action_sensitivity();
    }

    /// Compare the selected file with the marked one, which can have another name.
    fn compare_marked(&self) {
        let Some((pane, rows)) = self.selected() else { return };
        let marked = self.imp().marked.borrow();
        let Some(marked) = marked.as_ref().filter(|m| m.row.is_in_tree()) else { return };
        let mut files = [(marked.pane, marked.row.path(marked.pane)), (pane, rows[0].path(pane))];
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
        // The tree may have been changed.
        self.recalculate_cursor();
        let row = match direction {
            gdk::ScrollDirection::Up => &imp.near.previous,
            _ => &imp.near.next,
        };
        let Some(row) = row.borrow().clone() else {
            self.error_bell();
            return;
        };
        self.store().expand(&row);
        self.trees()[imp.focus_pane.get().unwrap_or(0)].set_cursor(&row);
    }

    /// Update the state of a file that has been saved in another tab.
    fn on_file_changed(&self, changed: &OsStr) {
        let Some(root) = self.store().root() else { return };
        let mut rows = Vec::new();
        for pane in 0..self.num_panes() {
            let Some(folder) = root.path(pane) else { continue };
            let Ok(relative) = Path::new(changed).strip_prefix(&folder) else { continue };
            // Follow the parts of the path through the tree.
            let mut row = Some(root.clone());
            for part in relative {
                let has_name = |r: &TreeRow| r.path(pane).is_some_and(|p| basename(&p) == part);
                row = row.and_then(|row| row.children().find(has_name));
            }
            rows.extend(row.filter(|row| !rows.contains(row)));
        }
        self.update_rows_later(rows);
    }

    fn close(&self) -> CloseResult {
        let imp = self.imp();
        if self.is_copying() {
            // The tab is closed when that is done.
            imp.close_later.set(true);
            return CloseResult::Saving;
        }
        imp.disconnect_settings();
        imp.base.scheduler.remove_all_tasks();
        self.emit_closed(0);
        CloseResult::Closed
    }
}
