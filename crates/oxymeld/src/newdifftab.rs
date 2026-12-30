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

use crate::melddoc::{CloseFuture, CloseResult, DocBase, DocImpl, DocWindow, MeldDoc, MeldDocExt};
use crate::misc::guard;
use crate::recent::recent_comparisons;
use crate::ui::filebutton::MeldFileButton;
use crate::window::{is_directory, MeldWindow};
use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::subclass::Signal;
use gtk::{gio, glib, Orientation};
use oxymeld_core::i18n::tr;
use std::cell::{Cell, OnceCell};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffType {
    File,
    Folder,
    Version,
}

/// What to choose for one type of comparison
#[derive(Default)]
struct Choosers {
    buttons: Vec<MeldFileButton>,
    three_way: Option<gtk::CheckButton>,
}

impl Choosers {
    fn new(is_folder: bool, titles: &[String]) -> Self {
        let button = |title: &String| {
            let button = MeldFileButton::with_name(is_folder, title);
            button.set_start_folder(&gio::File::for_path(glib::home_dir()));
            button
        };
        let buttons: Vec<_> = titles.iter().map(button).collect();
        let three_way = buttons.get(2).map(|third| {
            let check = gtk::CheckButton::with_mnemonic(&tr("_3-way comparison"));
            check.bind_property("active", third, "sensitive").sync_create().build();
            check
        });
        Choosers { buttons, three_way }
    }

    fn grid(&self) -> gtk::Grid {
        let grid =
            gtk::Grid::builder().row_spacing(6).column_spacing(12).column_homogeneous(true).build();
        // The columns are as wide as those of the buttons for the types.
        match &self.buttons[..] {
            [button] => {
                grid.attach(button, 0, 0, 2, 1);
                grid.attach(&gtk::Label::new(None), 2, 0, 1, 1);
            }
            buttons => {
                (0..).zip(buttons).for_each(|(column, b)| grid.attach(b, column, 0, 1, 1));
            }
        }
        if let Some(check) = &self.three_way {
            grid.attach(check, 2, 1, 1, 1);
        }
        grid
    }

    fn files(&self) -> Vec<Option<gio::File>> {
        let is_three_way = self.three_way.as_ref().is_none_or(|b| b.is_active());
        let count = if is_three_way { self.buttons.len() } else { 2 };
        self.buttons[..count].iter().map(|b| b.file()).collect()
    }
}

mod imp {
    use super::*;

    pub struct Widgets {
        files: Choosers,
        folders: Choosers,
        repository: Choosers,
        pages: gtk::Stack,
        new_blank: gtk::Button,
        compare: gtk::Button,
    }

    #[derive(Default)]
    pub struct NewDiffTab {
        widgets: OnceCell<Widgets>,
        diff_type: Cell<Option<DiffType>>,
        pub window: glib::WeakRef<MeldWindow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NewDiffTab {
        const NAME: &'static str = "NewDiffTab";
        type Type = super::NewDiffTab;
        type ParentType = adw::Bin;
        type Interfaces = (MeldDoc,);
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
            let _ = self.widgets.set(self.create_widgets());
        }
    }

    impl WidgetImpl for NewDiffTab {}
    impl BinImpl for NewDiffTab {}

    impl NewDiffTab {
        fn create_widgets(&self) -> Widgets {
            let files = Choosers::new(
                false,
                &[tr("Select First File"), tr("Select Second File"), tr("Select Third File")],
            );
            let folders = Choosers::new(
                true,
                &[tr("Select First Folder"), tr("Select Second Folder"), tr("Select Third Folder")],
            );
            let repository = Choosers::new(true, &[tr("Select A Version-Controlled Folder")]);
            for button in &files.buttons {
                let weak = self.obj().downgrade();
                button.connect_file_selected(move |file| {
                    if let Some(tab) = weak.upgrade() {
                        tab.imp().on_file_selected(file);
                    }
                });
            }

            let pages = gtk::Stack::new();
            pages.add_child(&gtk::Box::new(Orientation::Horizontal, 0));
            let types = gtk::Box::builder().spacing(12).homogeneous(true).build();
            let mut first: Option<gtk::ToggleButton> = None;
            for (diff_type, icon, label, choosers) in [
                (DiffType::File, "document-new-symbolic", tr("File"), &files),
                (DiffType::Folder, "folder-new-symbolic", tr("Folder"), &folders),
                (
                    DiffType::Version,
                    "document-open-recent-symbolic",
                    tr("Version control"),
                    &repository,
                ),
            ] {
                let grid = choosers.grid();
                pages.add_child(&grid);
                let content = gtk::Box::new(Orientation::Vertical, 6);
                content.append(&gtk::Image::builder().icon_name(icon).pixel_size(48).build());
                content.append(&gtk::Label::new(Some(&label)));
                let button = gtk::ToggleButton::builder()
                    .child(&content)
                    .css_classes(["new-diff-button"])
                    .build();
                // One of them remains active once the user has chosen one.
                button.set_group(first.as_ref());
                first.get_or_insert_with(|| button.clone());
                let weak = self.obj().downgrade();
                button.connect_toggled(move |button| {
                    if let Some(tab) = weak.upgrade().filter(|_| button.is_active()) {
                        tab.imp().on_type_chosen(diff_type, &grid);
                    }
                });
                types.append(&button);
            }

            let button = |label: &str, clicked: fn(&Self)| {
                let button = gtk::Button::with_mnemonic(label);
                button.set_sensitive(false);
                let weak = self.obj().downgrade();
                button.connect_clicked(move |_| {
                    if let Some(tab) = weak.upgrade() {
                        guard(|| clicked(tab.imp()));
                    }
                });
                button
            };
            let new_blank = button(&tr("_Blank comparison"), Self::on_new_blank);
            let compare = button(&tr("C_ompare"), Self::on_compare);
            compare.add_css_class("suggested-action");
            let buttons =
                gtk::Box::builder().spacing(6).homogeneous(true).halign(gtk::Align::End).build();
            buttons.append(&new_blank);
            buttons.append(&compare);

            let title = gtk::Label::builder()
                .label(tr("New comparison"))
                .xalign(0.0)
                .css_classes(["new-diff-title"])
                .build();
            let content = gtk::Box::builder()
                .orientation(Orientation::Vertical)
                .spacing(18)
                .margin_top(24)
                .margin_bottom(24)
                .margin_start(12)
                .margin_end(12)
                .valign(gtk::Align::Center)
                .build();
            content.append(&title);
            content.append(&types);
            content.append(&pages);
            content.append(&buttons);
            let clamp = adw::Clamp::builder().maximum_size(720).child(&content).build();
            let scrolled = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&clamp)
                .build();
            self.obj().set_child(Some(&scrolled));
            Widgets { files, folders, repository, pages, new_blank, compare }
        }

        /// The files chosen for the current type of comparison; None if there is no such type.
        fn chosen_files(&self) -> Option<(DiffType, Vec<Option<gio::File>>)> {
            let diff_type = self.diff_type.get()?;
            let widgets = self.widgets.get()?;
            let choosers = match diff_type {
                DiffType::File => &widgets.files,
                DiffType::Folder => &widgets.folders,
                DiffType::Version => &widgets.repository,
            };
            Some((diff_type, choosers.files()))
        }

        fn create_diff(&self, diff_type: DiffType, files: &[Option<gio::File>]) -> Option<MeldDoc> {
            let window = self.window.upgrade()?;
            Some(match diff_type {
                DiffType::File => window.append_filediff(files, &[], None, None),
                DiffType::Folder => window.append_dirdiff(files, false).upcast(),
                DiffType::Version => window.append_vcview(files[0].as_ref(), false).upcast(),
            })
        }

        fn on_type_chosen(&self, diff_type: DiffType, page: &gtk::Grid) {
            let Some(widgets) = self.widgets.get() else { return };
            self.diff_type.set(Some(diff_type));
            widgets.pages.set_visible_child(page);
            widgets.new_blank.set_sensitive(diff_type != DiffType::Version);
            widgets.compare.set_sensitive(true);
        }

        /// Let the other choosers start in the folder of the first chosen file.
        fn on_file_selected(&self, file: &gio::File) {
            let folder = file.parent().filter(is_directory);
            if let (Some(folder), Some(widgets)) = (folder, self.widgets.get()) {
                for button in widgets.files.buttons.iter().filter(|b| b.file().is_none()) {
                    button.set_start_folder(&folder);
                }
            }
        }

        fn on_compare(&self) {
            let Some((diff_type, files)) = self.chosen_files() else { return };
            if let Some(tab) = self.create_diff(diff_type, &files) {
                recent_comparisons().add(tab.implementation());
                self.obj().emit_by_name::<()>("diff-created", &[&tab]);
            }
        }

        fn on_new_blank(&self) {
            let Some((diff_type, files)) = self.chosen_files() else { return };
            if let Some(tab) = self.create_diff(diff_type, &vec![None; files.len()]) {
                self.obj().emit_by_name::<()>("diff-created", &[&tab]);
            }
        }
    }

    impl DocImpl for NewDiffTab {
        fn base(&self) -> Option<&DocBase> {
            None
        }

        fn switched_in(&self, _: &dyn DocWindow) {
            self.obj().emit_label_changed(&tr("New comparison"), None);
        }

        fn on_delete_event(&self) -> CloseFuture {
            let obj = self.obj().clone();
            Box::pin(async move {
                obj.emit_closed(0);
                CloseResult::Closed
            })
        }
    }
}

glib::wrapper! {
    pub struct NewDiffTab(ObjectSubclass<imp::NewDiffTab>)
        @extends adw::Bin, gtk::Widget,
        @implements MeldDoc, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl NewDiffTab {
    pub fn new(window: &MeldWindow) -> Self {
        let tab: Self = glib::Object::new();
        tab.imp().window.set(Some(window));
        tab
    }
}
