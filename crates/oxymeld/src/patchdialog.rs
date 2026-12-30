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
use crate::misc::error_dialog;
use crate::settings::meld_settings;
use crate::sourceview::language_from_mime_type;
use crate::template::{self, TemplateCallbacks};
use crate::ui::gtkutil::override_font;
use glib::markup_escape_text;
use glib::subclass::InitializingObject;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, CompositeTemplate, ResponseType};
use oxymeld_core::i18n::tr;
use oxymeld_core::unifieddiff::{patch_lines, unified_diff};
use sourceview4::prelude::BufferExt as _;
use std::cell::RefCell;

const COPY: ResponseType = ResponseType::Other(1);

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/patch-dialog.ui")]
    pub struct PatchDialog {
        #[template_child]
        pub left_radiobutton: TemplateChild<gtk::RadioButton>,
        #[template_child]
        pub reverse_checkbutton: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub right_radiobutton: TemplateChild<gtk::RadioButton>,
        #[template_child]
        pub side_selection_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub side_selection_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub textview: TemplateChild<sourceview4::View>,
        /// Texts and names of the panes
        pub panes: RefCell<Vec<(Vec<String>, String)>>,
        settings_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PatchDialog {
        const NAME: &'static str = "PatchDialog";
        type Type = super::PatchDialog;
        type ParentType = gtk::Dialog;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            sourceview4::View::ensure_type();
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for PatchDialog {
        fn constructed(&self) {
            self.parent_constructed();
            let buffer = sourceview4::Buffer::new(None::<&gtk::TextTagTable>);
            buffer.set_language(language_from_mime_type("text/x-diff").as_ref());
            buffer.set_highlight_syntax(true);
            self.textview.set_buffer(Some(&buffer));
            self.textview.set_editable(false);
            let settings = meld_settings();
            override_font(&*self.textview, &settings.font());
            let view = self.textview.downgrade();
            let handler = settings.connect_changed(move |settings, key| {
                if let Some(view) = view.upgrade().filter(|_| key == "font") {
                    override_font(&view, &settings.font());
                }
            });
            self.settings_handler.replace(Some(handler));
        }

        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
        }
    }

    impl WidgetImpl for PatchDialog {}
    impl ContainerImpl for PatchDialog {}
    impl BinImpl for PatchDialog {}
    impl WindowImpl for PatchDialog {}
    impl DialogImpl for PatchDialog {}

    impl PatchDialog {
        pub fn update_patch(&self) {
            let first = if self.right_radiobutton.is_active() { 1 } else { 0 };
            let (from, to) = if self.reverse_checkbutton.is_active() {
                (first + 1, first)
            } else {
                (first, first + 1)
            };
            let panes = self.panes.borrow();
            let (Some(from), Some(to)) = (panes.get(from), panes.get(to)) else { return };
            let lines = |pane: &(Vec<String>, String)| -> Vec<String> { pane.0.clone() };
            let (a, b) = (lines(from), lines(to));
            let [a, b] = [&a, &b].map(|t| t.iter().map(|l| &l[..]).collect::<Vec<_>>());
            let text = unified_diff(&a, &b, &from.1, &to.1);
            if let Some(buffer) = self.textview.buffer() {
                buffer.set_text(&text);
            }
        }
    }

    impl TemplateCallbacks for PatchDialog {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            match handler {
                "on_buffer_selection_changed" => {
                    // Emitted for both buttons
                    if args[0].get::<gtk::RadioButton>().is_ok_and(|b| b.is_active()) {
                        self.update_patch();
                    }
                }
                "on_reverse_checkbutton_toggled" => self.update_patch(),
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }
}

glib::wrapper! {
    pub struct PatchDialog(ObjectSubclass<imp::PatchDialog>)
        @extends gtk::Dialog, gtk::Window, gtk::Bin, gtk::Container, gtk::Widget,
        @implements gtk::Buildable;
}

/// Remove the folder that all names have in common.
fn remove_common_folder(names: &mut [String]) {
    let Some((first, others)) = names.split_first() else { return };
    let common = first
        .char_indices()
        .find(|&(i, c)| others.iter().any(|o| !o.get(i..).is_some_and(|o| o.starts_with(c))))
        .map_or(first.len(), |(i, _)| i);
    let folder = first[..common].rfind('/').map_or(0, |i| i + 1);
    for name in names {
        name.drain(..folder);
    }
}

fn save_patch(buffer: &sourceview4::Buffer, file: &gio::File) {
    let source = sourceview4::File::new();
    let saver = sourceview4::FileSaver::with_target(buffer, &source, file);
    let name = gio::prelude::FileExt::parse_name(file);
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
        dialog.set_transient_for(doc.toplevel().and_downcast_ref::<gtk::Window>());
        let imp = dialog.imp();
        if doc.num_panes() < 3 {
            imp.side_selection_label.hide();
            imp.side_selection_box.hide();
        }
        // An unused pane has a name, too.
        let mut names: Vec<String> = (0..3).map(|p| doc.buffer(p).data().label()).collect();
        remove_common_folder(&mut names);
        let panes = names.into_iter().enumerate().map(|(pane, name)| {
            let buffer = doc.buffer(pane);
            let (start, end) = buffer.bounds();
            let text = buffer.text(&start, &end, false).unwrap_or_default();
            (patch_lines(&text), name)
        });
        imp.panes.replace(panes.collect());
        dialog
    }

    /// Show the dialog, and copy or save the patch if the user wants that.
    pub fn run(&self) {
        self.imp().update_patch();
        let response = DialogExt::run(self);
        let buffer = self.imp().textview.buffer().and_downcast::<sourceview4::Buffer>();
        if let Some(buffer) = buffer {
            if response == COPY {
                let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
                let (start, end) = buffer.bounds();
                clipboard.set_text(&buffer.text(&start, &end, false).unwrap_or_default());
                clipboard.store();
            } else if let ResponseType::Other(_) = response {
                match prompt_save_filename(&tr("Save Patch"), None) {
                    Ok(Some(file)) => save_patch(&buffer, &file),
                    Ok(None) => {}
                    Err(error) => {
                        error_dialog(&tr("Saving failed"), &markup_escape_text(error.message()));
                    }
                }
            }
        }
        // Nothing uses the dialog after this.
        unsafe { self.destroy() };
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
