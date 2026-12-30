// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2011-2021 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/melddoc.py` of Meld 3.24.1.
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

//! What all kinds of tabs have in common; a port of `meld/melddoc.py`.

use crate::recent::Comparison;
use glib::subclass::prelude::*;
use glib::subclass::Signal;
use gtk::prelude::*;
use gtk::{gio, glib};
use oxymeld_core::task::Scheduler;
use std::cell::Cell;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum ComparisonState {
    #[default]
    Normal = 0,
    Closing = 1,
    SavingError = 2,
}

/// The data of a document.
pub struct DocBase {
    pub scheduler: Scheduler,
    pub num_panes: Cell<usize>,
    pub view_action_group: gio::SimpleActionGroup,
    state: Cell<ComparisonState>,
}

impl Default for DocBase {
    fn default() -> Self {
        DocBase {
            scheduler: Scheduler::fifo(),
            num_panes: Cell::new(0),
            view_action_group: gio::SimpleActionGroup::new(),
            state: Cell::default(),
        }
    }
}

impl DocBase {
    fn action(&self, name: &str) -> Option<gio::SimpleAction> {
        let action = self.view_action_group.lookup_action(name).and_downcast();
        if action.is_none() {
            glib::g_critical!("oxymeld", "No action {name} found");
        }
        action
    }

    pub fn action_state<T: glib::FromVariant>(&self, name: &str) -> Option<T> {
        self.action(name)?.state()?.get()
    }

    pub fn set_action_state(&self, name: &str, state: impl ToVariant) {
        if let Some(action) = self.action(name) {
            action.set_state(&state.to_variant());
        }
    }

    pub fn set_action_enabled(&self, name: &str, enabled: bool) {
        if let Some(action) = self.action(name) {
            action.set_enabled(enabled);
        }
    }
}

/// The parts of the main window that depend on the current tab.
pub trait DocWindow {
    fn widget(&self) -> gtk::Widget;
    fn set_filter_visibility(&self, text: bool, folder: bool, vc: bool);
    fn set_conflict_visibility(&self, visible: bool);
}

/// What the kinds of tabs do differently.
pub trait DocImpl {
    /// None for a tab that is not a comparison, i.e. has no actions and no tasks.
    fn base(&self) -> Option<&DocBase>;

    fn toolbar_actions(&self) -> Option<gtk::Widget> {
        None
    }

    /// Whether to show the menus for text, folder and version control filters.
    fn filter_visibility(&self) -> (bool, bool, bool) {
        (false, false, false)
    }

    fn conflict_visibility(&self) -> bool {
        false
    }

    /// Whether to run its tasks before GTK measures all lines of the texts, which takes minutes for
    /// very long ones.
    fn is_urgent(&self) -> bool {
        false
    }

    /// The widget that gets the focus when the tab becomes the current one.
    fn focus_pane(&self) -> Option<gtk::Widget> {
        None
    }

    fn next_diff(&self, _direction: gtk::gdk::ScrollDirection) {}

    /// What is compared, for the list of recent comparisons.
    fn comparison(&self) -> Option<Comparison> {
        None
    }

    /// A file has been saved in another tab.
    fn on_file_changed(&self, _path: &str) {}

    fn set_labels(&self, _labels: &[String]) {}

    /// The user wants to close the tab.
    ///
    /// Returns `Ok` if it has been closed, `Cancel` if not, `Apply` if it is still being saved.
    fn on_delete_event(&self) -> gtk::ResponseType {
        gtk::ResponseType::Ok
    }

    /// Called after the tab has become the current one.
    fn switched_in(&self, _window: &dyn DocWindow) {}

    /// Called before another tab becomes the current one.
    fn switched_out(&self, _window: &dyn DocWindow) {}
}

mod iface {
    use super::*;

    #[derive(Clone, Copy)]
    #[repr(C)]
    pub struct MeldDocInterface {
        parent: glib::gobject_ffi::GTypeInterface,
        pub implementation: Option<fn(&super::MeldDoc) -> &dyn DocImpl>,
    }

    #[glib::object_interface]
    unsafe impl ObjectInterface for MeldDocInterface {
        const NAME: &'static str = "MeldDoc";
        type Prerequisites = (gtk::Widget,);

        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                let (int, string) = (i32::static_type(), String::static_type());
                vec![
                    Signal::builder("close").run_first().param_types([int]).build(),
                    Signal::builder("create-diff")
                        .run_first()
                        .param_types([glib::BoxedAnyObject::static_type()])
                        .build(),
                    Signal::builder("file-changed").run_first().param_types([string]).build(),
                    Signal::builder("tab-state-changed")
                        .run_first()
                        .param_types([int, int])
                        .build(),
                    Signal::builder("label-changed")
                        .run_first()
                        .param_types([string, string])
                        .build(),
                    // Bound to keys in the style sheet
                    Signal::builder("move-diff")
                        .run_first()
                        .action()
                        .param_types([int])
                        .class_handler(|_, args| {
                            let doc = args[0].get::<super::MeldDoc>().ok()?;
                            let direction = match args[1].get::<i32>().ok()? {
                                0 => gtk::gdk::ScrollDirection::Up,
                                _ => gtk::gdk::ScrollDirection::Down,
                            };
                            crate::template::guard(|| doc.implementation().next_diff(direction));
                            None
                        })
                        .build(),
                ]
            })
        }
    }
}

glib::wrapper! {
    pub struct MeldDoc(ObjectInterface<iface::MeldDocInterface>)
        @requires gtk::Widget;
}

unsafe impl<T> IsImplementable<T> for MeldDoc
where
    T: ObjectSubclass + DocImpl,
    T::Type: IsA<glib::Object>,
{
    fn interface_init(iface: &mut glib::Interface<Self>) {
        iface.as_mut().implementation = Some(|doc| {
            let doc: &glib::Object = doc.upcast_ref();
            // Only called for instances of the type whose interface this is.
            doc.dynamic_cast_ref::<T::Type>().expect("an instance of the type").imp()
        });
    }
}

/// Options of a comparison that is opened by another one.
#[derive(Clone, Default)]
pub struct DiffOptions {
    pub auto_compare: bool,
    pub auto_merge: bool,
    pub merge_output: Option<gio::File>,
    pub meta: Option<Meta>,
}

/// What a version control view tells about a comparison that it opens.
#[derive(Clone, Default)]
pub struct Meta {
    /// Keeps the view alive, which is needed if it was closed or never shown.
    pub parent: Option<crate::vcview::VcView>,
    pub prompt_resolve: bool,
    pub tablabel: Option<String>,
    /// Replacements for the labels of the panes; may be empty.
    pub labels: Vec<Option<String>>,
}

pub struct DiffRequest {
    pub files: Vec<Option<gio::File>>,
    pub options: DiffOptions,
}

pub trait MeldDocExt: IsA<MeldDoc> {
    fn implementation(&self) -> &dyn DocImpl {
        let doc = self.as_ref();
        let iface = doc.interface::<MeldDoc>().expect("implemented by definition");
        iface.as_ref().implementation.expect("set by interface_init")(doc)
    }

    fn state(&self) -> ComparisonState {
        self.implementation().base().map(|b| b.state.get()).unwrap_or_default()
    }

    fn set_state(&self, state: ComparisonState) {
        let Some(base) = self.implementation().base() else { return };
        let old = base.state.get();
        if state != old {
            self.as_ref()
                .emit_by_name::<()>("tab-state-changed", &[&(old as i32), &(state as i32)]);
            base.state.set(state);
        }
    }

    /// Stop the current task.
    fn action_stop(&self) {
        if let Some(base) = self.implementation().base() {
            base.scheduler.remove_current_task();
        }
    }

    fn emit_closed(&self, exit_code: i32) {
        self.as_ref().emit_by_name::<()>("close", &[&exit_code]);
    }

    fn emit_create_diff(&self, files: Vec<Option<gio::File>>, options: DiffOptions) {
        let request = glib::BoxedAnyObject::new(DiffRequest { files, options });
        self.as_ref().emit_by_name::<()>("create-diff", &[&request]);
    }

    fn emit_file_changed(&self, path: &str) {
        self.as_ref().emit_by_name::<()>("file-changed", &[&path]);
    }

    fn emit_label_changed(&self, label: &str, tooltip: Option<&str>) {
        self.as_ref().emit_by_name::<()>("label-changed", &[&label, &tooltip]);
    }

    fn container_switch_in(&self, window: &dyn DocWindow) {
        let imp = self.implementation();
        let widget = window.widget();
        widget.insert_action_group("view", imp.base().map(|b| &b.view_action_group));
        let (text, folder, vc) = imp.filter_visibility();
        window.set_filter_visibility(text, folder, vc);
        window.set_conflict_visibility(imp.conflict_visibility());
        if let (Some(base), Some(pane)) = (imp.base(), imp.focus_pane()) {
            base.scheduler.add_once(move || pane.grab_focus());
        }
        imp.switched_in(window);
    }

    fn container_switch_out(&self, window: &dyn DocWindow) {
        window.widget().insert_action_group("view", None::<&gio::SimpleActionGroup>);
        self.implementation().switched_out(window);
    }
}

impl<T: IsA<MeldDoc>> MeldDocExt for T {}
