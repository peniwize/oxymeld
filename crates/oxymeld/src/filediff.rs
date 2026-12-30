// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/filediff.py` of Meld 3.24.1.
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

//! Two or three way comparison of text files; a port of `meld/filediff.py`.
//!
//! This file has the construction, the actions and the state of the cursor.  The rest is in
//! `compare` (finding and showing differences), `edit` (copying and merging changes), `files`
//! (loading and saving) and `view` (navigation, scrolling and layout).

mod compare;
mod edit;
mod files;
mod view;

use crate::actiongutter::{ActionGutter, ActionMode};
use crate::buffer::{BufferAction, MeldBuffer};
use crate::bufferlines::BufferLines;
use crate::chunkmap::TextViewChunkMap;
use crate::externalhelpers::open_files_external;
use crate::gutterrendererchunk::GutterRendererChunkLines;
use crate::inlinematcher::InlineMatcher;
use crate::linkmap::LinkMap;
use crate::melddoc::{DocBase, DocImpl, MeldDoc, Meta};
use crate::menuhelpers::replace_menu_section;
use crate::patchdialog::PatchDialog;
use crate::recent::{Comparison, RecentType};
use crate::settings::{bind_settings_view, meld_settings};
use crate::sourceview::{MeldSourceMap, MeldSourceView};
use crate::template::{self, child, guard, TemplateCallbacks};
use crate::ui::filebutton::MeldFileButton;
use crate::ui::findbar::FindBar;
use crate::ui::gtkutil::{attach_menu, property_action};
use crate::ui::msgarea::MsgAreaController;
use crate::ui::pathlabel::PathLabel;
use crate::ui::statusbar::MeldStatusBar;
use glib::subclass::InitializingObject;
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, CompositeTemplate};
use oxymeld_core::i18n::tr;
use oxymeld_core::matchers::diffutil::{Differ, MergedChunk};
use oxymeld_core::syncpoints::{SyncpointAction, Syncpoints};
use oxymeld_core::undo::{UndoEvent, UndoSequence};
use pyre::filters::FilterEntry;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileComparisonMode {
    #[default]
    Compare,
    AutoMerge,
}

const MASK_SHIFT: u8 = 1;
const MASK_CTRL: u8 = 2;

// Identifiers of messages
const MSG_SAME: u32 = 0;
const MSG_SLOW_HIGHLIGHT: u32 = 1;
const MSG_SYNCPOINTS: u32 = 2;
const MSG_LINE_TOO_LONG: u32 = 3;

/// The widgets of the template, by pane.
pub struct Widgets {
    actiongutter: [ActionGutter; 4],
    dummy_toolbar_actiongutter: [gtk::Widget; 4],
    chunkmap: [TextViewChunkMap; 3],
    chunkmap_hbox: gtk::Widget,
    linkmap: [LinkMap; 2],
    dummy_toolbar_linkmap: [gtk::Widget; 2],
    file_open_button: [MeldFileButton; 3],
    file_save_button: [gtk::Button; 3],
    file_toolbar: [gtk::Widget; 3],
    filelabel: [PathLabel; 3],
    grid: gtk::Grid,
    msgarea_mgr: [MsgAreaController; 3],
    readonlytoggle: [gtk::ToggleButton; 3],
    scrolledwindow: [gtk::ScrolledWindow; 3],
    sourcemap: [MeldSourceMap; 3],
    sourcemap_hbox: gtk::Widget,
    statusbar: [MeldStatusBar; 3],
    textview: [MeldSourceView; 3],
    vbox: [gtk::Widget; 3],
}

/// Names of single children, and how many there are of the numbered ones
const CHILDREN: [(&str, usize); 22] = [
    ("actiongutter", 4),
    ("dummy_toolbar_actiongutter", 4),
    ("chunkmap", 3),
    ("chunkmap_hbox", 0),
    ("linkmap", 2),
    ("dummy_toolbar_linkmap", 2),
    ("file_open_button", 3),
    ("file_save_button", 3),
    ("file_toolbar", 3),
    ("filelabel", 3),
    ("grid", 0),
    ("msgarea_mgr", 3),
    ("readonlytoggle", 3),
    ("scrolledwindow", 3),
    ("sourcemap", 3),
    ("sourcemap_hbox", 0),
    ("statusbar", 3),
    ("textview", 3),
    ("vbox", 3),
    ("toolbar_sourcemap_revealer", 0),
    ("sourcemap_revealer", 0),
    ("statusbar_sourcemap_revealer", 0),
];

/// Position of the cursor in the pane that has, or had, the focus.
#[derive(Clone, Copy, Debug, Default)]
struct CursorDetails {
    pane: Option<usize>,
    pos: Option<i32>,
    line: Option<i32>,
    /// Indices of the change at the cursor, and of those around it
    chunk: Option<usize>,
    prev: Option<usize>,
    next: Option<usize>,
    prev_conflict: Option<usize>,
    next_conflict: Option<usize>,
}

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate, Properties)]
    #[properties(wrapper_type = super::FileDiff)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/filediff.ui")]
    pub struct FileDiff {
        pub base: DocBase,
        #[property(get, set)]
        ignore_blank_lines: Cell<bool>,
        #[property(get, set, default = true)]
        show_overview_map: Cell<bool>,
        #[property(get, set, default = "chunkmap")]
        overview_map_style: RefCell<String>,
        #[property(get, set)]
        lock_scrolling: Cell<bool>,

        pub(super) widgets: OnceCell<Widgets>,
        pub(super) mode: Cell<FileComparisonMode>,
        pub(super) differ: RefCell<Differ>,
        pub(super) undo: OnceCell<Rc<UndoSequence<BufferAction>>>,
        pub(super) lines: OnceCell<[Rc<BufferLines>; 3]>,
        pub(super) text_filters: RefCell<Vec<FilterEntry>>,
        pub(super) inline_matcher: RefCell<Option<InlineMatcher>>,
        pub(super) syncpoints: OnceCell<RefCell<Syncpoints<gtk::TextMark>>>,
        pub(super) cursor: Cell<CursorDetails>,
        /// The pane that had the focus last
        pub(super) focus_pane: Cell<Option<usize>>,
        /// Whether the comparison was finished in a hidden tab and should get the focus with it
        pub(super) needs_focus: Cell<bool>,
        pub(super) keymask: Cell<u8>,
        pub(super) meta: RefCell<Meta>,
        pub(super) middle_saved: Cell<bool>,
        pub(super) label_text: RefCell<String>,
        pub(super) findbar: OnceCell<FindBar>,
        pub(super) toolbar: OnceCell<(gtk::Widget, gtk::MenuButton)>,
        pub(super) popup_menu: RefCell<Option<(gio::Menu, gtk::Menu)>>,
        settings_handler: RefCell<Option<glib::SignalHandlerId>>,

        pub(super) buffer_handlers: RefCell<Vec<(MeldBuffer, glib::SignalHandlerId)>>,
        /// First line of the text that is being inserted
        pub(super) insertion_line: Cell<i32>,
        /// Number of lines that are being deleted
        pub(super) lines_removed: Cell<i32>,
        pub(super) hscroll_locked: Cell<bool>,
        pub(super) vscroll_locked: Cell<bool>,
        pub(super) force_highlight: Cell<bool>,
        pub(super) force_load: Cell<bool>,
        pub(super) warned_bad_comparison: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FileDiff {
        const NAME: &'static str = "FileDiff";
        type Type = super::FileDiff;
        type ParentType = gtk::Box;
        type Interfaces = (MeldDoc,);

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            class.set_css_name("meld-file-diff");
            ActionGutter::ensure_type();
            TextViewChunkMap::ensure_type();
            crate::diffgrid::DiffGrid::ensure_type();
            LinkMap::ensure_type();
            MeldFileButton::ensure_type();
            MeldSourceMap::ensure_type();
            MeldSourceView::ensure_type();
            MeldStatusBar::ensure_type();
            MsgAreaController::ensure_type();
            PathLabel::ensure_type();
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
    impl ObjectImpl for FileDiff {
        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
            self.base.scheduler.close();
        }
    }

    impl WidgetImpl for FileDiff {
        fn realize(&self) {
            self.parent_realize();
            let builder =
                gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/filediff-menus.ui");
            let menu = builder.object::<gio::Menu>("file-copy-actions-menu");
            if let (Some(menu), Some((_, button))) = (menu, self.toolbar.get()) {
                button.set_popover(Some(&gtk::Popover::from_model(Some(button), &menu)));
            }
        }
    }

    impl ContainerImpl for FileDiff {}
    impl BoxImpl for FileDiff {}

    impl DocImpl for FileDiff {
        fn base(&self) -> Option<&DocBase> {
            Some(&self.base)
        }

        fn is_urgent(&self) -> bool {
            // GTK measures shorter texts in no time, and then everything happens in the same order as in
            // the original, which shows in the scroll position.
            const LONG: i32 = 5000;
            self.obj().panes().any(|pane| self.obj().buffer(pane).line_count() > LONG)
        }

        fn toolbar_actions(&self) -> Option<gtk::Widget> {
            self.toolbar.get().map(|t| t.0.clone())
        }

        fn filter_visibility(&self) -> (bool, bool, bool) {
            (true, false, false)
        }

        fn conflict_visibility(&self) -> bool {
            self.base.num_panes.get() == 3
        }

        fn focus_pane(&self) -> Option<gtk::Widget> {
            if self.needs_focus.take() {
                self.focus_pane.set(Some(usize::from(self.obj().num_panes() > 1)));
            }
            self.focus_pane.get().map(|p| self.obj().view(p).clone().upcast())
        }

        fn next_diff(&self, direction: gdk::ScrollDirection) {
            self.obj().next_diff(direction, false);
        }

        fn comparison(&self) -> Option<Comparison> {
            let obj = self.obj();
            let kind = match self.mode.get() {
                FileComparisonMode::AutoMerge => RecentType::Merge,
                FileComparisonMode::Compare => RecentType::File,
            };
            let files = obj.panes().map(|p| obj.buffer(p).data().gfile()).collect();
            Some((kind, files))
        }

        fn set_labels(&self, labels: &[String]) {
            self.obj().set_pane_labels(labels);
        }

        fn on_delete_event(&self) -> gtk::ResponseType {
            self.obj().close_if_possible()
        }
    }

    impl TemplateCallbacks for FileDiff {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            let obj = self.obj();
            let widget = args[0].get::<gtk::Widget>().ok()?;
            let event = || args.get(1)?.get::<gdk::Event>().ok();
            let pane = || obj.widgets().textview.iter().position(|v| *v == widget);
            match handler {
                "on_key_event" => obj.on_key_event(&event()?),
                "on_textview_focus_in_event" => obj.on_focus_in(pane()?),
                "on_textview_focus_out_event" => obj.on_focus_out(),
                "on_textview_button_press_event" => {
                    let event = event()?;
                    let button = event.downcast_ref::<gdk::EventButton>()?.button();
                    if button == 3 {
                        obj.show_popup_menu(pane()?, Some(&event));
                        return Some(true.to_value());
                    }
                }
                "on_textview_popup_menu" => {
                    obj.show_popup_menu(pane()?, None);
                    return Some(true.to_value());
                }
                "on_scrolledwindow_size_allocate" => {
                    let w = self.widgets.get()?;
                    let index = w.scrolledwindow.iter().position(|s| *s == widget)?;
                    if index < 2 {
                        w.linkmap[0].queue_draw();
                    }
                    if index > 0 {
                        w.linkmap[1].queue_draw();
                    }
                }
                "on_linkmap_scroll_event" => {
                    let direction = event()?.downcast_ref::<gdk::EventScroll>()?.direction();
                    obj.next_diff(direction, true);
                }
                "on_file_save_button_clicked" => {
                    let index = obj.widgets().file_save_button.iter().position(|b| *b == widget)?;
                    obj.save_file(index, false, false);
                }
                "on_file_selected" => {
                    let index = args[1].get::<i32>().ok()? as usize;
                    let file = args[2].get::<gio::File>().ok()?;
                    if obj.check_unsaved_changes(&[0, 1, 2]) {
                        obj.set_file(index, &file, None);
                    }
                }
                "on_readonly_button_toggled" => {
                    // Also emitted while the template is being built
                    let toggles = &self.widgets.get()?.readonlytoggle;
                    let index = toggles.iter().position(|b| *b == widget)?;
                    obj.set_pane_editable(index, !toggles[index].is_active());
                }
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }

    impl FileDiff {
        /// Connect everything.  Only called once, by the constructor.
        pub(super) fn set_up(&self, num_panes: usize, mode: FileComparisonMode) {
            fn all<C: IsA<glib::Object>, const N: usize>(
                obj: &super::FileDiff,
                name: &str,
            ) -> [C; N] {
                std::array::from_fn(|i| child(obj, &format!("{name}{i}")))
            }
            let obj = &*self.obj();
            let widgets = self.widgets.get_or_init(|| Widgets {
                actiongutter: all(obj, "actiongutter"),
                dummy_toolbar_actiongutter: all(obj, "dummy_toolbar_actiongutter"),
                chunkmap: all(obj, "chunkmap"),
                chunkmap_hbox: child(obj, "chunkmap_hbox"),
                linkmap: all(obj, "linkmap"),
                dummy_toolbar_linkmap: all(obj, "dummy_toolbar_linkmap"),
                file_open_button: all(obj, "file_open_button"),
                file_save_button: all(obj, "file_save_button"),
                file_toolbar: all(obj, "file_toolbar"),
                filelabel: all(obj, "filelabel"),
                grid: child(obj, "grid"),
                msgarea_mgr: all(obj, "msgarea_mgr"),
                readonlytoggle: all(obj, "readonlytoggle"),
                scrolledwindow: all(obj, "scrolledwindow"),
                sourcemap: all(obj, "sourcemap"),
                sourcemap_hbox: child(obj, "sourcemap_hbox"),
                statusbar: all(obj, "statusbar"),
                textview: all(obj, "textview"),
                vbox: all(obj, "vbox"),
            });
            bind_settings_view(
                obj,
                &[
                    ("ignore-blank-lines", "ignore-blank-lines"),
                    ("show-overview-map", "show-overview-map"),
                    ("overview-map-style", "overview-map-style"),
                ],
            );
            self.mode.set(mode);
            if mode == FileComparisonMode::AutoMerge {
                self.differ.replace(Differ::new_auto_merge(false));
            }
            self.inline_matcher.replace(Some(InlineMatcher::new(&self.base.scheduler)));

            let undo = self.undo.get_or_init(|| Rc::new(UndoSequence::new(3)));
            let _ = self.lines.get_or_init(|| {
                std::array::from_fn(|i| BufferLines::new(&widgets.textview[i].meld_buffer()))
            });
            for (pane, scrolled) in widgets.scrolledwindow.iter().enumerate() {
                let weak = obj.downgrade();
                scrolled.vadjustment().connect_value_changed(move |_| {
                    if let Some(obj) = weak.upgrade() {
                        guard(|| obj.sync_vscroll(pane));
                    }
                });
                // GTK may measure lines, or find that they have changed, after the last drawing.
                let weak = obj.downgrade();
                scrolled.vadjustment().connect_changed(move |_| {
                    if let Some(obj) = weak.upgrade() {
                        obj.redraw_between_panes();
                    }
                });
                let weak = obj.downgrade();
                scrolled.hadjustment().connect_value_changed(move |adjustment| {
                    if let Some(obj) = weak.upgrade() {
                        obj.sync_hscroll(adjustment);
                    }
                });
            }
            obj.connect_buffer_handlers();

            let buffers = widgets.textview.each_ref().map(|v| v.meld_buffer());
            let _ =
                self.syncpoints.set(RefCell::new(Syncpoints::new(num_panes, move |pane, mark| {
                    i64::from(buffers[pane].iter_at_mark(mark).line())
                })));

            self.create_actions();
            self.create_menus();
            obj.create_text_filters();
            let weak = obj.downgrade();
            let handler = meld_settings().connect_local("text-filters-changed", false, move |_| {
                let obj = weak.upgrade()?;
                if obj.create_text_filters() {
                    obj.refresh_comparison();
                }
                None
            });
            self.settings_handler.replace(Some(handler));

            // Because of how the grid is packed, there are three revealers for the overview.
            for name in
                ["toolbar_sourcemap_revealer", "sourcemap_revealer", "statusbar_sourcemap_revealer"]
            {
                let revealer: gtk::Revealer = child(obj, name);
                obj.bind_property("show-overview-map", &revealer, "reveal-child")
                    .sync_create()
                    .build();
            }
            obj.connect_overview_map_style_notify(|obj| obj.update_overview_map_style());
            obj.update_overview_map_style();

            for pane in 0..3 {
                self.set_up_buffer(pane, undo);
            }
            obj.update_text_actions();

            let findbar = FindBar::default();
            widgets.grid.attach(&findbar, 0, 2, 10, 1);
            let _ = self.findbar.set(findbar);

            obj.set_num_panes(num_panes);
            for pane in 0..3 {
                self.set_up_pane(pane);
            }

            // Overwrite mode is common to all panes.
            for view in &widgets.textview[1..] {
                view.bind_property("overwrite", &widgets.textview[0], "overwrite")
                    .bidirectional()
                    .build();
            }
            for gutter in &widgets.actiongutter {
                let weak = obj.downgrade();
                let find = |view: Option<MeldSourceView>| {
                    widgets.textview.iter().position(|v| Some(v) == view.as_ref())
                };
                let (Some(from), Some(to)) =
                    (find(gutter.source_view()), find(gutter.target_view()))
                else {
                    continue;
                };
                gutter.set_action_handler(move |action, chunk| {
                    if let Some(obj) = weak.upgrade() {
                        guard(|| obj.run_chunk_action(action, from, to, chunk));
                    }
                });
            }

            let weak = obj.downgrade();
            undo.set_listener(move |event| {
                let Some(obj) = weak.upgrade() else { return };
                let base = &obj.imp().base;
                match event {
                    UndoEvent::CanUndo(can_undo) => base.set_action_enabled("undo", can_undo),
                    UndoEvent::CanRedo(can_redo) => base.set_action_enabled("redo", can_redo),
                    UndoEvent::Checkpointed(pane, is_saved) => {
                        obj.buffer(pane).set_modified(!is_saved);
                        obj.recompute_label();
                    }
                }
            });
            self.base.set_action_enabled("undo", false);
            self.base.set_action_enabled("redo", false);

            obj.connect_ignore_blank_lines_notify(|obj| obj.refresh_comparison());
        }

        fn create_actions(&self) {
            let obj = &*self.obj();
            // Actions of the status bar change a property in all panes.
            let group = gio::SimpleActionGroup::new();
            let (first, others) = obj.widgets().textview.split_first().expect("3 panes");
            for property in [
                "draw-spaces-bool",
                "highlight-current-line-local",
                "show-line-numbers",
                "wrap-mode-bool",
            ] {
                group.add_action(&gio::PropertyAction::new(property, first, property));
                for view in others {
                    first.bind_property(property, view, property).build();
                }
            }
            obj.insert_action_group("view-local", Some(&group));

            let actions = &self.base.view_action_group;
            for property in ["show-overview-map", "lock-scrolling"] {
                actions.add_action(&property_action(obj, property));
            }

            type Action = fn(&super::FileDiff);
            let simple: [(&str, Action); 41] = [
                ("add-sync-point", |d| d.add_sync_point()),
                ("remove-sync-point", |d| d.remove_sync_point()),
                ("clear-sync-point", |d| d.clear_sync_points()),
                ("copy", |d| d.copy_clipboard()),
                ("copy-full-path", |d| d.copy_full_path()),
                ("cut", |d| d.cut_clipboard()),
                ("file-previous-conflict", |d| {
                    let cursor = d.imp().cursor.get();
                    d.go_to_chunk(cursor.prev_conflict, cursor.pane, false);
                }),
                ("file-next-conflict", |d| {
                    let cursor = d.imp().cursor.get();
                    d.go_to_chunk(cursor.next_conflict, cursor.pane, false);
                }),
                ("file-push-left", |d| d.push_change(-1)),
                ("file-push-right", |d| d.push_change(1)),
                ("file-pull-left", |d| d.pull_change(-1)),
                ("file-pull-right", |d| d.pull_change(1)),
                ("file-copy-left-up", |d| d.copy_change(-1, true)),
                ("file-copy-right-up", |d| d.copy_change(1, true)),
                ("file-copy-left-down", |d| d.copy_change(-1, false)),
                ("file-copy-right-down", |d| d.copy_change(1, false)),
                ("file-delete", |d| d.delete_change()),
                ("find", |d| d.start_find(false)),
                ("find-next", |d| d.find_again(false)),
                ("find-previous", |d| d.find_again(true)),
                ("find-replace", |d| d.start_find(true)),
                ("format-as-patch", |d| d.format_as_patch()),
                ("go-to-line", |d| {
                    if let Some(pane) = d.focused_pane() {
                        d.widgets().statusbar[pane].start_go_to_line();
                    }
                }),
                ("merge-all-left", |d| d.pull_all_changes(-1)),
                ("merge-all-right", |d| d.pull_all_changes(1)),
                ("merge-all", |d| d.merge_all_changes()),
                ("next-change", |d| d.next_diff(gdk::ScrollDirection::Down, false)),
                ("next-pane", |d| d.move_to_pane(1)),
                ("open-external", |d| d.open_external()),
                ("open-folder", |d| d.open_folder()),
                ("paste", |d| d.paste_clipboard()),
                ("previous-change", |d| d.next_diff(gdk::ScrollDirection::Up, false)),
                ("previous-pane", |d| d.move_to_pane(-1)),
                ("redo", |d| d.undo_or_redo(false)),
                ("refresh", |d| d.refresh_comparison()),
                ("revert", |d| d.revert()),
                ("save", |d| {
                    if let Some(pane) = d.focused_pane() {
                        d.save_file(pane, false, false);
                    }
                }),
                ("save-all", |d| {
                    for pane in d.panes().filter(|&p| d.buffer(p).is_modified()) {
                        d.save_file(pane, false, false);
                    }
                }),
                ("save-as", |d| {
                    if let Some(pane) = d.focused_pane() {
                        d.save_file(pane, true, false);
                    }
                }),
                ("undo", |d| d.undo_or_redo(true)),
                ("swap-2-panes", |d| d.swap_panes()),
            ];
            for (name, f) in simple {
                let action = gio::SimpleAction::new(name, None);
                let weak = obj.downgrade();
                action.connect_activate(move |_, _| {
                    if let Some(obj) = weak.upgrade() {
                        guard(|| f(&obj));
                    }
                });
                actions.add_action(&action);
            }
            let text_filter =
                gio::SimpleAction::new_stateful("text-filter", None, &false.to_variant());
            actions.add_action(&text_filter);
        }

        fn create_menus(&self) {
            let builder =
                gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/filediff-menus.ui");
            if let Some(model) = builder.object::<gio::Menu>("filediff-context-menu") {
                let menu = gtk::Menu::from_model(&model);
                attach_menu(&menu, &*self.obj());
                self.popup_menu.replace(Some((model, menu)));
            }
            let builder =
                gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/filediff-actions.ui");
            let toolbar = builder.object::<gtk::Widget>("view-toolbar");
            let button = builder.object::<gtk::MenuButton>("copy_action_button");
            if let (Some(toolbar), Some(button)) = (toolbar, button) {
                let _ = self.toolbar.set((toolbar, button));
            }
        }

        fn set_up_buffer(&self, pane: usize, undo: &Rc<UndoSequence<BufferAction>>) {
            let obj = &*self.obj();
            let buffer = obj.buffer(pane);
            let start = buffer.start_iter();
            buffer.create_mark(Some(files::LOAD_PROGRESS_MARK), &start, true);
            buffer.set_undo_sequence(Some(undo.clone()));
            let weak = obj.downgrade();
            buffer.connect_has_selection_notify(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.update_text_actions();
                }
            });
            let weak = obj.downgrade();
            buffer.data().connect_file_changed(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.notify_file_changed(pane);
                }
            });

            let status = &obj.widgets().statusbar[pane];
            let weak = obj.downgrade();
            buffer.connect_cursor_position_notify(move |buffer| {
                let Some(obj) = weak.upgrade() else { return };
                let place = buffer.iter_at_offset(buffer.cursor_position());
                let column = sourceview4::prelude::ViewExt::visual_column(obj.view(pane), &place);
                obj.widgets().statusbar[pane].set_cursor_position(place.line(), column as i32);
            });
            buffer.bind_property("language", status, "source-language").bidirectional().build();
            buffer.data().bind_property("encoding", status, "source-encoding").build();
        }

        fn set_up_pane(&self, pane: usize) {
            let obj = &*self.obj();
            let view = obj.view(pane);
            for signal in ["focus-in-event", "focus-out-event"] {
                let weak = obj.downgrade();
                view.connect_local(signal, false, move |_| {
                    if let Some(obj) = weak.upgrade() {
                        guard(|| obj.update_change_actions());
                    }
                    Some(false.to_value())
                });
            }
            let label = &obj.widgets().filelabel[pane];
            for widget in [view.upcast_ref::<gtk::Widget>(), label.upcast_ref()] {
                let weak = obj.downgrade();
                widget.connect_drag_data_received(move |_, _, _, _, data, _, _| {
                    if let Some(obj) = weak.upgrade() {
                        guard(|| obj.on_files_dropped(pane, &data.uris()));
                    }
                });
            }

            let status = &obj.widgets().statusbar[pane];
            let weak = obj.downgrade();
            status.connect_encoding_changed(move |encoding| {
                let Some(obj) = weak.upgrade() else { return };
                let file = obj.buffer(pane).data().gfile();
                if obj.check_unsaved_changes(&[pane]) {
                    if let Some(file) = file {
                        obj.set_file(pane, &file, encoding);
                    }
                }
            });
            let weak = obj.downgrade();
            status.connect_go_to_line(move |line| {
                let Some(obj) = weak.upgrade() else { return };
                let cursor = obj.imp().cursor.get();
                if cursor.pane != Some(pane) || cursor.line != Some(line) {
                    obj.move_cursor(pane, line, false);
                }
            });

            let weak = obj.downgrade();
            let renderer = GutterRendererChunkLines::new(move |line| {
                let obj = weak.upgrade()?;
                let differ = obj.imp().differ.borrow();
                let index = differ.locate_chunk(pane, line.into()).0?;
                differ.get_chunk(index, pane, pane.checked_sub(1))
            });
            let is_rtl = view.direction() == gtk::TextDirection::Rtl;
            let side = if is_rtl { gtk::TextWindowType::Right } else { gtk::TextWindowType::Left };
            if let Some(gutter) = sourceview4::prelude::ViewExt::gutter(view, side) {
                sourceview4::prelude::GutterExt::insert(&gutter, &renderer, -30);
            }
            view.set_line_renderer(&renderer);
        }
    }
}

glib::wrapper! {
    pub struct FileDiff(ObjectSubclass<imp::FileDiff>)
        @extends gtk::Box, gtk::Container, gtk::Widget,
        @implements MeldDoc, gtk::Buildable, gtk::Orientable;
}

impl FileDiff {
    pub fn new(num_panes: usize, mode: FileComparisonMode) -> Self {
        debug_assert!((1..=3).contains(&num_panes));
        let doc: Self = glib::Object::new();
        doc.imp().set_up(num_panes, mode);
        doc
    }

    pub(crate) fn widgets(&self) -> &Widgets {
        self.imp().widgets.get().expect("set by the constructor")
    }

    pub fn view(&self, pane: usize) -> &MeldSourceView {
        &self.widgets().textview[pane]
    }

    pub fn buffer(&self, pane: usize) -> MeldBuffer {
        self.view(pane).meld_buffer()
    }

    /// The changes, and the position of the cursor among them; for tests.
    #[doc(hidden)]
    pub fn comparison_state(&self) -> (Vec<MergedChunk>, [Option<i64>; 7]) {
        let c = self.imp().cursor.get();
        let index = |i: Option<usize>| i.map(|i| i as i64);
        let cursor = [
            index(c.pane),
            c.line.map(i64::from),
            index(c.chunk),
            index(c.prev),
            index(c.next),
            index(c.prev_conflict),
            index(c.next_conflict),
        ];
        (self.imp().differ.borrow().all_changes().to_vec(), cursor)
    }

    /// The names of the files, as shown in the tab.
    pub fn label_text(&self) -> String {
        self.imp().label_text.borrow().clone()
    }

    fn undo_sequence(&self) -> &Rc<UndoSequence<BufferAction>> {
        self.imp().undo.get().expect("set by the constructor")
    }

    pub(crate) fn num_panes(&self) -> usize {
        self.imp().base.num_panes.get()
    }

    /// The numbers of the panes that are in use
    pub(crate) fn panes(&self) -> std::ops::Range<usize> {
        0..self.num_panes()
    }

    fn syncpoints(&self) -> &RefCell<Syncpoints<gtk::TextMark>> {
        self.imp().syncpoints.get().expect("set by the constructor")
    }

    fn findbar(&self) -> &FindBar {
        self.imp().findbar.get().expect("set by the constructor")
    }

    fn set_action_enabled(&self, name: &str, enabled: bool) {
        self.imp().base.set_action_enabled(name, enabled);
    }

    fn focused_pane(&self) -> Option<usize> {
        self.panes().find(|&p| self.view(p).is_focus())
    }

    pub fn set_meta(&self, meta: Meta) {
        for (label, text) in self.widgets().filelabel.iter().zip(&meta.labels) {
            label.set_custom_label(text.as_deref());
        }
        self.imp().meta.replace(meta);
    }

    fn set_pane_labels(&self, labels: &[String]) {
        for (pane, label) in self.panes().zip(labels).filter(|(_, l)| !l.is_empty()) {
            self.buffer(pane).data().set_label(label);
            self.widgets().filelabel[pane].set_custom_label(Some(label.as_str()));
        }
    }

    // Keys and focus

    fn on_key_event(&self, event: &gdk::Event) {
        let Some(key) = event.downcast_ref::<gdk::EventKey>() else { return };
        // The key without modifiers
        let keymap = gdk::Display::default().and_then(|d| gdk::Keymap::for_display(&d));
        let none = gdk::ModifierType::empty();
        let translated = keymap.and_then(|k| {
            k.translate_keyboard_state(key.hardware_keycode().into(), none, key.group().into())
        });
        use gdk::keys::constants as keys;
        let mask = match translated.map(|t| gdk::keys::Key::from(t.0)) {
            Some(keys::Shift_L | keys::Shift_R) => MASK_SHIFT,
            Some(keys::Control_L | keys::Control_R) => MASK_CTRL,
            _ => 0,
        };
        let old = self.imp().keymask.get();
        if event.event_type() == gdk::EventType::KeyPress {
            self.set_keymask(old | mask);
            if key.keyval() == keys::Escape {
                self.findbar().close();
            }
        } else {
            self.set_keymask(old & !mask);
        }
    }

    fn set_keymask(&self, mask: u8) {
        self.imp().keymask.set(mask);
        let mode = if mask & MASK_SHIFT != 0 {
            ActionMode::Delete
        } else if mask & MASK_CTRL != 0 {
            ActionMode::Insert
        } else {
            ActionMode::Replace
        };
        for gutter in &self.widgets().actiongutter {
            gutter.set_action_mode(mode);
        }
    }

    fn on_focus_in(&self, pane: usize) {
        self.imp().focus_pane.set(Some(pane));
        self.findbar().set_text_view(Some(self.view(pane).upcast_ref()));
        self.update_cursor(pane, true);
        self.update_save_actions();
        self.update_merge_actions();
        self.set_action_enabled("open-external", true);
    }

    fn on_focus_out(&self) {
        self.set_keymask(0);
        self.update_merge_actions();
        self.set_action_enabled("open-external", self.imp().focus_pane.get().is_some());
    }

    /// Follow the cursor to another change, if it has moved to one.
    fn update_cursor(&self, pane: usize, force: bool) {
        let imp = self.imp();
        // The cursor also moves in other panes, for example when a change is copied.
        if imp.focus_pane.get() != Some(pane) {
            return;
        }
        let buffer = self.buffer(pane);
        let pos = buffer.cursor_position();
        let mut cursor = imp.cursor.get();
        if cursor.pane == Some(pane) && cursor.pos == Some(pos) && !force {
            return;
        }
        (cursor.pane, cursor.pos) = (Some(pane), Some(pos));
        let line = buffer.iter_at_offset(pos).line();
        if cursor.line == Some(line) && !force {
            imp.cursor.set(cursor);
            return;
        }

        let (chunk, prev, next) = imp.differ.borrow().locate_chunk(pane, line.into());
        let is_other_chunk = chunk != cursor.chunk || force;
        cursor.chunk = chunk;
        imp.cursor.set(cursor);
        if is_other_chunk {
            self.update_change_actions();
        }
        if prev != cursor.prev || next != cursor.next || force {
            self.set_action_enabled("previous-change", prev.is_some());
            self.set_action_enabled("next-change", next.is_some());
        }
        let (prev_conflict, next_conflict) = {
            let differ = imp.differ.borrow();
            let conflicts = &differ.conflicts;
            let last = prev.and_then(|p| conflicts.iter().rev().find(|&&c| c <= p));
            let first = next.and_then(|n| conflicts.iter().find(|&&c| c >= n));
            (last.copied(), first.copied())
        };
        if (prev_conflict, next_conflict) != (cursor.prev_conflict, cursor.next_conflict) || force {
            self.set_action_enabled("file-previous-conflict", prev_conflict.is_some());
            self.set_action_enabled("file-next-conflict", next_conflict.is_some());
        }
        imp.cursor.set(CursorDetails {
            line: Some(line),
            prev,
            next,
            prev_conflict,
            next_conflict,
            ..cursor
        });
    }

    /// Enable the actions that are possible with the change at the cursor.
    fn update_change_actions(&self) {
        let imp = self.imp();
        let cursor = imp.cursor.get();
        let num_panes = self.num_panes();
        // The focus and the cursor can be in different panes.
        let pane = imp.focus_pane.get().and(cursor.pane);
        let is_editable = |pane: usize| self.view(pane).is_editable();

        let (mut push_left, mut push_right) = (false, false);
        let (mut pull_left, mut pull_right) = (false, false);
        let (mut delete, mut copy_left, mut copy_right) = (false, false, false);
        if let (Some(pane), Some(index)) = (pane, cursor.chunk) {
            // Push is possible if the other pane is editable, pull if there is something in the
            // other pane and this one is editable, copying if there is something in both panes
            // and the other one is editable.
            let editable = is_editable(pane);
            let editable_left = pane > 0 && is_editable(pane - 1);
            let editable_right = pane + 1 < num_panes && is_editable(pane + 1);
            let differ = imp.differ.borrow();
            if pane == 1 {
                // Whether there are lines in this pane, and in the other one
                let contents = |to| {
                    let chunk = differ.get_chunk(index, 1, Some(to));
                    chunk.map(|c| (c.start_a != c.end_a, c.start_b != c.end_b))
                };
                let left = contents(0);
                let right = if num_panes == 3 { contents(2) } else { None };
                let (left_mid_exists, left_exists) = left.unwrap_or_default();
                let (right_mid_exists, right_exists) = right.unwrap_or_default();
                push_left = editable_left && (num_panes != 3 || left.is_some());
                push_right = editable_right && (num_panes != 3 || right.is_some());
                pull_left = editable && left_exists;
                pull_right = editable && right_exists;
                delete = editable && (left_mid_exists || right_mid_exists);
                copy_left = editable_left && left_mid_exists && left_exists;
                copy_right = editable_right && right_mid_exists && right_exists;
            } else if let Some(chunk) = differ.get_chunk(index, pane, None) {
                let is_insert = chunk.start_a == chunk.end_a;
                let is_delete = chunk.start_b == chunk.end_b;
                push_left = editable_left;
                push_right = editable_right;
                pull_left = pane == 2 && editable && !is_delete;
                pull_right = pane == 0 && editable && !is_delete;
                delete = editable && !is_insert;
                copy_left = editable_left && !is_insert && !is_delete;
                copy_right = editable_right && !is_insert && !is_delete;
            }
            // With two panes it does not matter which one has the cursor.
            if num_panes == 2 {
                push_left = is_editable(0);
                push_right = is_editable(1);
            }
        }

        for (name, enabled) in [
            ("file-push-left", push_left),
            ("file-push-right", push_right),
            ("file-pull-left", pull_left),
            ("file-pull-right", pull_right),
            ("file-delete", delete),
            ("file-copy-left-up", copy_left),
            ("file-copy-left-down", copy_left),
            ("file-copy-right-up", copy_right),
            ("file-copy-right-down", copy_right),
            ("previous-pane", pane.is_some_and(|p| p > 0)),
            ("next-pane", pane.map_or(num_panes > 0, |p| p + 1 < num_panes)),
            ("swap-2-panes", num_panes == 2),
        ] {
            self.set_action_enabled(name, enabled);
        }
        self.update_text_actions();
        self.redraw();
    }

    fn update_text_actions(&self) {
        let pane = self.imp().focus_pane.get();
        let has_selection = pane.is_some_and(|p| self.buffer(p).has_selection());
        self.set_action_enabled("cut", has_selection);
        self.set_action_enabled("copy", has_selection);
        self.set_action_enabled("paste", pane.is_some_and(|p| self.view(p).is_editable()));
    }

    fn update_merge_actions(&self) {
        let differ = self.imp().differ.borrow();
        let focused = self.imp().focus_pane.get().filter(|&p| self.view(p).is_editable());
        let (left, right) = focused.map_or((false, false), |p| differ.has_mergeable_changes(p));
        let can_merge_all = self.num_panes() == 3 && self.view(1).is_editable();
        let all = if can_merge_all { differ.has_mergeable_changes(1) } else { (false, false) };
        drop(differ);
        self.set_action_enabled("merge-all-left", left);
        self.set_action_enabled("merge-all-right", right);
        self.set_action_enabled("merge-all", all.0 || all.1);
    }

    fn update_save_actions(&self) {
        let is_modified = |pane: usize| self.buffer(pane).is_modified();
        self.set_action_enabled("save", self.focused_pane().is_some_and(is_modified));
        self.set_action_enabled("save-all", (0..3).any(is_modified));
    }

    // Text filters

    /// Take over the filters from the settings.  Returns whether other ones are active now.
    fn create_text_filters(&self) -> bool {
        let filters = meld_settings().text_filters();
        let active = |filters: &[FilterEntry]| -> Vec<String> {
            filters.iter().filter(|f| f.active).map(|f| f.filter_string.clone()).collect()
        };
        // The order of the filters matters.
        let has_changed = active(&self.imp().text_filters.borrow()) != active(&filters);
        for (i, filter) in filters.iter().enumerate() {
            let name = format!("text-custom-filter-{i}");
            let action = gio::SimpleAction::new_stateful(&name, None, &filter.active.to_variant());
            let weak = self.downgrade();
            action.connect_change_state(move |action, state| {
                let (Some(obj), Some(state)) = (weak.upgrade(), state) else { return };
                let active = state.get::<bool>().unwrap_or(false);
                if let Some(filter) = obj.imp().text_filters.borrow_mut().get_mut(i) {
                    filter.active = active;
                }
                action.set_state(state);
                obj.refresh_comparison();
            });
            action.set_enabled(filter.filter.is_some());
            self.imp().base.view_action_group.add_action(&action);
        }
        self.imp().text_filters.replace(filters);
        has_changed
    }

    // Clipboard, search and other programs

    fn copy_clipboard(&self) {
        let Some(pane) = self.focused_pane() else { return };
        self.buffer(pane).copy_clipboard(&self.view(pane).clipboard(&gdk::SELECTION_CLIPBOARD));
    }

    fn cut_clipboard(&self) {
        let Some(pane) = self.focused_pane() else { return };
        let view = self.view(pane);
        let clipboard = view.clipboard(&gdk::SELECTION_CLIPBOARD);
        self.buffer(pane).cut_clipboard(&clipboard, view.is_editable());
        self.show_cursor(pane);
    }

    fn paste_clipboard(&self) {
        let Some(pane) = self.focused_pane() else { return };
        let view = self.view(pane);
        let clipboard = view.clipboard(&gdk::SELECTION_CLIPBOARD);
        self.buffer(pane).paste_clipboard(&clipboard, None, view.is_editable());
        self.show_cursor(pane);
    }

    fn show_cursor(&self, pane: usize) {
        if let Some(cursor) = self.buffer(pane).get_insert() {
            self.view(pane).scroll_to_mark(&cursor, 0.1, false, 0.0, 0.0);
        }
    }

    fn copy_full_path(&self) {
        let file = self.focused_pane().and_then(|p| self.buffer(p).data().gfile());
        if let Some(file) = file {
            crate::ui::pathlabel::copy_path(&file);
        }
    }

    fn open_folder(&self) {
        let file = self.focused_pane().and_then(|p| self.buffer(p).data().gfile());
        if let Some(folder) = file.and_then(|f| gio::prelude::FileExt::parent(&f)) {
            open_files_external(&[folder], 0);
        }
    }

    fn open_external(&self) {
        let Some(pane) = self.focused_pane() else { return };
        let buffer = self.buffer(pane);
        if let Some(file) = buffer.data().gfile() {
            let line = buffer.iter_at_offset(buffer.cursor_position()).line() + 1;
            open_files_external(&[file], line);
        }
    }

    fn start_find(&self, replace: bool) {
        let selected = self.focused_pane().and_then(|pane| {
            let buffer = self.buffer(pane);
            let (start, end) = buffer.selection_bounds()?;
            buffer.text(&start, &end, false)
        });
        let view = self.imp().focus_pane.get().map(|p| self.view(p).upcast_ref());
        self.findbar().start_find(view, replace, selected.as_deref());
    }

    fn find_again(&self, backwards: bool) {
        let view = self.imp().focus_pane.get().map(|p| self.view(p).upcast_ref());
        self.findbar().start_find_next(view, backwards);
    }

    fn format_as_patch(&self) {
        PatchDialog::new(self).run();
    }

    // Context menu

    /// Show the menu at the pointer, or at the cursor if there is no event.
    fn show_popup_menu(&self, pane: usize, event: Option<&gdk::Event>) {
        let view = self.view(pane);
        if event.is_some() {
            view.grab_focus();
        }
        self.update_syncpoint_menu(pane);
        let menu = self.imp().popup_menu.borrow().as_ref().map(|m| m.1.clone());
        let Some(menu) = menu else { return };
        if event.is_some() {
            menu.popup_at_pointer(event);
            return;
        }
        let buffer = self.buffer(pane);
        let (Some(cursor), Some(window)) = (buffer.get_insert(), WidgetExt::window(view)) else {
            return;
        };
        let place = view.iter_location(&buffer.iter_at_mark(&cursor));
        let (x, y) =
            view.buffer_to_window_coords(gtk::TextWindowType::Widget, place.x(), place.y());
        let place = gdk::Rectangle::new(x, y, 0, 0);
        let gravity = (gdk::Gravity::SouthEast, gdk::Gravity::NorthWest);
        menu.popup_at_rect(&window, &place, gravity.0, gravity.1, None);
    }

    /// Adapt the menu to what can be done with synchronization points at the cursor.
    fn update_syncpoint_menu(&self, pane: usize) {
        let Some(cursor) = self.buffer(pane).get_insert() else { return };
        if pane >= self.num_panes() {
            return;
        }
        let action = self.syncpoints().borrow().action(pane, &cursor);
        self.set_action_enabled("add-sync-point", action != SyncpointAction::Disabled);
        let (label, name) = match action {
            SyncpointAction::Add | SyncpointAction::Disabled => {
                (tr("Add Synchronization Point"), "view.add-sync-point")
            }
            SyncpointAction::Delete => {
                (tr("Remove Synchronization Point"), "view.remove-sync-point")
            }
            SyncpointAction::Move => (tr("Move Synchronization Point"), "view.add-sync-point"),
            SyncpointAction::Match => (tr("Match Synchronization Point"), "view.add-sync-point"),
        };
        let menu = gio::Menu::new();
        menu.append(Some(&label), Some(name));
        menu.append(Some(&tr("Clear Synchronization Points")), Some("view.clear-sync-point"));
        let section = gio::MenuItem::new_section(None, &menu);
        section.set_attribute_value("id", Some(&"syncpoint-section".to_variant()));

        let old = self.imp().popup_menu.take();
        let Some((model, old_menu)) = old else { return };
        old_menu.detach();
        replace_menu_section(&model, &section);
        let new_menu = gtk::Menu::from_model(&model);
        attach_menu(&new_menu, self);
        self.imp().popup_menu.replace(Some((model, new_menu)));
    }
}
