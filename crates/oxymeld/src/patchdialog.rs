// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2010, 2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/patchdialog.py` of Meld 3.24.1.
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

//! Shows the differences between two panes as a patch; a port of `meld/patchdialog.py`.

use crate::filediff::FileDiff;
use crate::fileio;
use crate::iohelpers::prompt_save_filename;
use crate::misc::{error_dialog, guard, spawn};
use crate::sourceview::{follow_style_scheme, language_from_mime_type};
use crate::style::EDITOR_CLASS;
use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::markup_escape_text;
use gtk::{gio, glib, Orientation};
use oxymeld_core::i18n::tr;
use oxymeld_core::unifieddiff::{patch_lines, unified_diff};
use sourceview5::prelude::BufferExt as _;
use std::cell::{OnceCell, RefCell};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct PatchDialog {
        pub sides: gtk::Box,
        right: gtk::CheckButton,
        reverse: gtk::CheckButton,
        pub buffer: OnceCell<sourceview5::Buffer>,
        /// Texts and names of the panes
        pub panes: RefCell<Vec<(Vec<String>, String)>>,
        pub parent: glib::WeakRef<FileDiff>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PatchDialog {
        const NAME: &'static str = "PatchDialog";
        type Type = super::PatchDialog;
        type ParentType = adw::Dialog;
    }

    impl ObjectImpl for PatchDialog {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_title(&tr("Format as Patch"));
            obj.set_content_width(800);
            obj.set_content_height(600);

            let label = gtk::Label::new(Some(&tr("Use differences between:")));
            let left = gtk::CheckButton::with_mnemonic(&tr("Left and middle panes"));
            left.set_active(true);
            self.right.set_label(Some(&tr("Middle and right panes")));
            self.right.set_group(Some(&left));
            self.reverse.set_label(Some(&tr("_Reverse patch direction")));
            self.reverse.set_use_underline(true);
            self.reverse.set_halign(gtk::Align::Start);
            for button in [&self.right, &self.reverse] {
                let weak = obj.downgrade();
                button.connect_toggled(move |_| {
                    if let Some(dialog) = weak.upgrade() {
                        dialog.imp().update_patch();
                    }
                });
            }
            self.sides.set_spacing(12);
            self.sides.append(&label);
            self.sides.append(&left);
            self.sides.append(&self.right);

            let buffer = sourceview5::Buffer::new(None);
            buffer.set_language(language_from_mime_type("text/x-diff").as_ref());
            buffer.set_highlight_syntax(true);
            follow_style_scheme(&buffer);
            let view = sourceview5::View::with_buffer(&buffer);
            view.set_editable(false);
            view.set_accepts_tab(false);
            view.add_css_class(EDITOR_CLASS);
            let _ = self.buffer.set(buffer);
            let scrolled =
                gtk::ScrolledWindow::builder().child(&view).vexpand(true).has_frame(true).build();

            let content = gtk::Box::builder()
                .orientation(Orientation::Vertical)
                .spacing(6)
                .margin_top(6)
                .margin_bottom(12)
                .margin_start(12)
                .margin_end(12)
                .build();
            content.append(&self.sides);
            content.append(&self.reverse);
            content.append(&scrolled);

            let copy = self.button(&tr("Copy to Clipboard"), |dialog| {
                dialog.clipboard().set_text(&dialog.imp().patch());
                dialog.close();
            });
            let cancel = self.button(&tr("_Cancel"), |dialog| {
                dialog.close();
            });
            let save = self.button(&tr("Save Patch"), |dialog| {
                let dialog = dialog.clone();
                spawn(async move { dialog.save().await });
            });
            save.add_css_class("suggested-action");
            let header = adw::HeaderBar::builder()
                .show_start_title_buttons(false)
                .show_end_title_buttons(false)
                .build();
            header.pack_start(&cancel);
            header.pack_end(&save);
            header.pack_end(&copy);
            let toolbar_view = adw::ToolbarView::builder().content(&content).build();
            toolbar_view.add_top_bar(&header);
            obj.set_child(Some(&toolbar_view));
            obj.set_focus(Some(&save));
        }
    }

    impl WidgetImpl for PatchDialog {}
    impl AdwDialogImpl for PatchDialog {}

    impl PatchDialog {
        fn button(&self, label: &str, clicked: fn(&super::PatchDialog)) -> gtk::Button {
            let button = gtk::Button::with_mnemonic(label);
            let weak = self.obj().downgrade();
            button.connect_clicked(move |_| {
                if let Some(dialog) = weak.upgrade() {
                    guard(|| clicked(&dialog));
                }
            });
            button
        }

        pub fn update_patch(&self) {
            let first = if self.right.is_active() { 1 } else { 0 };
            let (from, to) =
                if self.reverse.is_active() { (first + 1, first) } else { (first, first + 1) };
            let panes = self.panes.borrow();
            let (Some(from), Some(to)) = (panes.get(from), panes.get(to)) else { return };
            let [a, b] = [from, to].map(|p| p.0.iter().map(|l| &l[..]).collect::<Vec<_>>());
            if let Some(buffer) = self.buffer.get() {
                buffer.set_text(&unified_diff(&a, &b, &from.1, &to.1));
            }
        }

        pub fn patch(&self) -> glib::GString {
            let Some(buffer) = self.buffer.get() else { return glib::GString::new() };
            let (start, end) = buffer.bounds();
            buffer.text(&start, &end, false)
        }
    }
}

glib::wrapper! {
    pub struct PatchDialog(ObjectSubclass<imp::PatchDialog>)
        @extends adw::Dialog, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget,
            gtk::ShortcutManager;
}

/// Remove the folder that all names have in common.
fn remove_common_folder(names: &mut [String]) {
    let Some((first, others)) = names.split_first() else { return };
    let common = first
        .char_indices()
        .find(|&(i, c)| others.iter().any(|o| !o.get(i..).is_some_and(|o| o.starts_with(c))))
        .map_or(first.len(), |(i, _)| i);
    let folder = first[..common].rfind(std::path::is_separator).map_or(0, |i| i + 1);
    for name in names {
        name.drain(..folder);
    }
}

fn save_patch(buffer: &sourceview5::Buffer, file: &gio::File) {
    let source = sourceview5::File::new();
    let saver = sourceview5::FileSaver::with_target(buffer, &source, file);
    let name = file.parse_name();
    let used = (buffer.clone(), source);
    fileio::save(&saver, move |_, result| {
        // The saver does nothing if one of these is gone, but does not keep them itself.
        drop(used);
        if let Err(error) = result {
            let message = markup_escape_text(error.message());
            error_dialog(
                &tr("Could not save file %s.").replacen("%s", &name, 1),
                &tr("Couldn’t save file due to:\n%s").replacen("%s", &message, 1),
            );
        }
    });
}

impl PatchDialog {
    pub fn new(doc: &FileDiff) -> Self {
        let dialog: Self = glib::Object::new();
        let imp = dialog.imp();
        imp.parent.set(Some(doc));
        imp.sides.set_visible(doc.num_panes() > 2);
        // An unused pane has a name, too.
        let mut names: Vec<String> = (0..3).map(|p| doc.buffer(p).data().label()).collect();
        remove_common_folder(&mut names);
        let panes = names.into_iter().enumerate().map(|(pane, name)| {
            let buffer = doc.buffer(pane);
            let (start, end) = buffer.bounds();
            (patch_lines(&buffer.text(&start, &end, false)), name)
        });
        imp.panes.replace(panes.collect());
        imp.update_patch();
        dialog
    }

    /// Show the dialog, in which the user can copy or save the patch.
    pub fn show(&self) {
        self.present(self.imp().parent.upgrade().as_ref());
    }

    /// Ask for a file, save the patch to it, and close the dialog.
    async fn save(&self) {
        match prompt_save_filename(&tr("Save Patch"), self).await {
            Ok(Some(file)) => {
                if let Some(buffer) = self.imp().buffer.get() {
                    save_patch(buffer, &file);
                }
                self.close();
            }
            Ok(None) => {}
            Err(error) => {
                error_dialog(&tr("Saving failed"), &markup_escape_text(error.message()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        let mut names = ["/a/bc/x", "/a/bd/x", "/a/b"].map(String::from);
        super::remove_common_folder(&mut names);
        assert_eq!(names, ["bc/x", "bd/x", "b"]);
        let mut names = ["/ä/x", "/ö/x", "<unnamed>"].map(String::from);
        super::remove_common_folder(&mut names);
        assert_eq!(names, ["/ä/x", "/ö/x", "<unnamed>"]);
    }
}
