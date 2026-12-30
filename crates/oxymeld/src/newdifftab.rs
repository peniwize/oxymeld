// SPDX-FileCopyrightText: 2011-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/newdifftab.py` of Meld 3.24.1.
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

//! The tab for choosing what to compare; a port of `meld/newdifftab.py`.

use crate::melddoc::{DocBase, DocImpl, DocWindow, MeldDoc, MeldDocExt};
use crate::recent::recent_comparisons;
use crate::template::{self, TemplateCallbacks};
use crate::ui::gtkutil::Alignment;
use crate::window::MeldWindow;
use glib::subclass::{InitializingObject, Signal};
use gtk::gio::prelude::FileExt as _;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, CompositeTemplate};
use oxymeld_core::i18n::tr;
use std::cell::Cell;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffType {
    File,
    Folder,
    Version,
}

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/new-diff-tab.ui")]
    pub struct NewDiffTab {
        #[template_child]
        pub button_compare: TemplateChild<gtk::Button>,
        #[template_child]
        pub button_new_blank: TemplateChild<gtk::Button>,
        #[template_child]
        pub button_type_dir: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub button_type_file: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub button_type_vc: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub choosers_notebook: TemplateChild<gtk::Notebook>,
        #[template_child]
        pub dir_chooser0: TemplateChild<gtk::FileChooserButton>,
        #[template_child]
        pub dir_chooser1: TemplateChild<gtk::FileChooserButton>,
        #[template_child]
        pub dir_chooser2: TemplateChild<gtk::FileChooserButton>,
        #[template_child]
        pub dir_three_way_checkbutton: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub file_chooser0: TemplateChild<gtk::FileChooserButton>,
        #[template_child]
        pub file_chooser1: TemplateChild<gtk::FileChooserButton>,
        #[template_child]
        pub file_chooser2: TemplateChild<gtk::FileChooserButton>,
        #[template_child]
        pub file_three_way_checkbutton: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub vc_chooser0: TemplateChild<gtk::FileChooserButton>,
        diff_type: Cell<Option<DiffType>>,
        pub window: glib::WeakRef<MeldWindow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NewDiffTab {
        const NAME: &'static str = "NewDiffTab";
        type Type = super::NewDiffTab;
        type ParentType = Alignment;
        type Interfaces = (MeldDoc,);

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for NewDiffTab {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                let doc = [MeldDoc::static_type()];
                vec![Signal::builder("diff-created").run_first().param_types(doc).build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            for chooser in self.file_choosers() {
                chooser.set_current_folder(glib::home_dir());
            }
        }
    }

    impl WidgetImpl for NewDiffTab {}
    impl ContainerImpl for NewDiffTab {}
    impl BinImpl for NewDiffTab {}
    crate::subclassable!(NewDiffTab: Alignment);

    impl NewDiffTab {
        fn file_choosers(&self) -> [&gtk::FileChooserButton; 3] {
            [&self.file_chooser0, &self.file_chooser1, &self.file_chooser2]
        }

        /// The files chosen for the current type of comparison; None if there is no such type.
        fn chosen_files(&self) -> Option<(DiffType, Vec<Option<gio::File>>)> {
            let diff_type = self.diff_type.get()?;
            let (choosers, three_way) = match diff_type {
                DiffType::File => (self.file_choosers(), &self.file_three_way_checkbutton),
                DiffType::Folder => (
                    [&*self.dir_chooser0, &self.dir_chooser1, &self.dir_chooser2],
                    &self.dir_three_way_checkbutton,
                ),
                DiffType::Version => return Some((diff_type, vec![self.vc_chooser0.file()])),
            };
            let count = if three_way.is_active() { 3 } else { 2 };
            Some((diff_type, choosers[..count].iter().map(|c| c.file()).collect()))
        }

        fn create_diff(&self, diff_type: DiffType, files: &[Option<gio::File>]) -> Option<MeldDoc> {
            let window = self.window.upgrade()?;
            Some(match diff_type {
                DiffType::File => window.append_filediff(files, &[], None, None),
                DiffType::Folder => window.append_dirdiff(files, false).upcast(),
                DiffType::Version => window.append_vcview(files[0].as_ref(), false).upcast(),
            })
        }

        fn on_type_toggled(&self, button: &gtk::ToggleButton) {
            let types = [
                (&*self.button_type_file, DiffType::File),
                (&*self.button_type_dir, DiffType::Folder),
                (&*self.button_type_vc, DiffType::Version),
            ];
            if !button.is_active() {
                if !types.iter().any(|(b, _)| b.is_active()) {
                    button.set_active(true);
                }
                return;
            }
            for (other, _) in types.iter().filter(|(b, _)| *b != button) {
                other.set_active(false);
            }
            let Some(index) = types.iter().position(|(b, _)| *b == button) else { return };
            let diff_type = types[index].1;
            self.diff_type.set(Some(diff_type));
            self.choosers_notebook.set_current_page(Some(index as u32 + 1));
            self.button_new_blank.set_sensitive(diff_type != DiffType::Version);
            self.button_compare.set_sensitive(true);
        }

        /// Let the other choosers start in the folder of the first chosen file.
        fn on_file_set(&self, chooser: &gtk::FileChooserButton) {
            let Some(parent) = chooser.file().and_then(|f| f.parent()) else { return };
            let kind =
                parent.query_file_type(gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE);
            if kind == gio::FileType::Directory {
                for chooser in self.file_choosers().iter().filter(|c| c.file().is_none()) {
                    let _ = chooser.set_current_folder_file(&parent);
                }
            }
        }
    }

    impl TemplateCallbacks for NewDiffTab {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            match handler {
                "on_button_type_toggled" => self.on_type_toggled(&args[0].get().ok()?),
                "on_three_way_checkbutton_toggled" => {
                    let button = args[0].get::<gtk::CheckButton>().ok()?;
                    let is_file = button == *self.file_three_way_checkbutton;
                    let chooser = if is_file { &self.file_chooser2 } else { &self.dir_chooser2 };
                    chooser.set_sensitive(button.is_active());
                }
                "on_file_set" => self.on_file_set(&args[0].get().ok()?),
                "on_button_compare_clicked" => {
                    let (diff_type, files) = self.chosen_files()?;
                    let tab = self.create_diff(diff_type, &files)?;
                    recent_comparisons().add(tab.implementation());
                    self.obj().emit_by_name::<()>("diff-created", &[&tab]);
                }
                "on_button_new_blank_clicked" => {
                    let (diff_type, files) = self.chosen_files()?;
                    let tab = self.create_diff(diff_type, &vec![None; files.len()])?;
                    self.obj().emit_by_name::<()>("diff-created", &[&tab]);
                }
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }

    impl DocImpl for NewDiffTab {
        fn base(&self) -> Option<&DocBase> {
            None
        }

        fn switched_in(&self, _: &dyn DocWindow) {
            self.obj().emit_label_changed(&tr("New comparison"), None);
        }

        fn on_delete_event(&self) -> gtk::ResponseType {
            self.obj().emit_closed(0);
            gtk::ResponseType::Ok
        }
    }
}

glib::wrapper! {
    pub struct NewDiffTab(ObjectSubclass<imp::NewDiffTab>)
        @extends Alignment, gtk::Bin, gtk::Container, gtk::Widget,
        @implements MeldDoc, gtk::Buildable;
}

impl NewDiffTab {
    pub fn new(window: &MeldWindow) -> Self {
        let tab: Self = glib::Object::new();
        tab.imp().window.set(Some(window));
        tab.show();
        tab
    }
}
