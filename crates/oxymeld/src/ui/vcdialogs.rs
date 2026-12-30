// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/vcdialogs.py` of Meld 3.24.1.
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

//! The dialogs before a commit and a push; a port of `meld/ui/vcdialogs.py`.

use crate::settings::{meld_settings, settings};
use crate::sourceview::CommitMessageSourceView;
use crate::template::{self, TemplateCallbacks};
use crate::ui::gtkutil::override_font;
use crate::ui::historyentry::HistoryCombo;
use crate::ui::textwrap::fill;
use glib::subclass::InitializingObject;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, pango, CompositeTemplate, ResponseType};
use oxymeld_core::i18n::tr;
use oxymeld_vc::ospath::dirname;
use oxymeld_vc::Vc;
use sourceview4::prelude::*;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/commit-dialog.ui")]
    pub struct CommitDialog {
        #[template_child]
        pub changedfiles: TemplateChild<gtk::Label>,
        #[template_child]
        pub previousentry: TemplateChild<HistoryCombo>,
        #[template_child]
        pub scrolledwindow1: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub textview: TemplateChild<CommitMessageSourceView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CommitDialog {
        const NAME: &'static str = "CommitDialog";
        type Type = super::CommitDialog;
        type ParentType = gtk::Dialog;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            CommitMessageSourceView::ensure_type();
            HistoryCombo::ensure_type();
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for CommitDialog {
        fn constructed(&self) {
            self.parent_constructed();
            let view = &*self.textview;
            override_font(view, &meld_settings().font());
            // Try to make the view wide enough for a commit message with 80 columns.
            let metrics = view.pango_context().metrics(None, None);
            let width = 80 * metrics.approximate_char_width() / pango::SCALE;
            let (_, height) = self.scrolledwindow1.size_request();
            self.scrolledwindow1.set_size_request(width, height);

            let settings = settings();
            settings.bind("vc-show-commit-margin", view, "show-right-margin").build();
            settings.bind("vc-commit-margin", view, "right-margin-position").build();
        }
    }

    impl WidgetImpl for CommitDialog {}
    impl ContainerImpl for CommitDialog {}
    impl BinImpl for CommitDialog {}
    impl WindowImpl for CommitDialog {}
    impl DialogImpl for CommitDialog {}

    impl TemplateCallbacks for CommitDialog {
        fn callback(&self, handler: &str, _: &[glib::Value]) -> Option<glib::Value> {
            match handler {
                "on_previousentry_activate" => {
                    let text = self.previousentry.active_text()?;
                    self.textview.buffer()?.set_text(&text);
                }
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/push-dialog.ui")]
    pub struct PushDialog;

    #[glib::object_subclass]
    impl ObjectSubclass for PushDialog {
        const NAME: &'static str = "PushDialog";
        type Type = super::PushDialog;
        type ParentType = gtk::MessageDialog;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            Self::bind_template(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for PushDialog {}
    impl WidgetImpl for PushDialog {}
    impl ContainerImpl for PushDialog {}
    impl BinImpl for PushDialog {}
    impl WindowImpl for PushDialog {}
    impl DialogImpl for PushDialog {}
    crate::subclassable!(PushDialog: gtk::MessageDialog);
}

glib::wrapper! {
    pub struct CommitDialog(ObjectSubclass<imp::CommitDialog>)
        @extends gtk::Dialog, gtk::Window, gtk::Bin, gtk::Container, gtk::Widget,
        @implements gtk::Buildable;
}

glib::wrapper! {
    pub struct PushDialog(ObjectSubclass<imp::PushDialog>)
        @extends gtk::MessageDialog, gtk::Dialog, gtk::Window, gtk::Bin, gtk::Container,
            gtk::Widget,
        @implements gtk::Buildable;
}

/// Show a dialog for `view`.
fn show(dialog: &gtk::Dialog, view: &gtk::Widget) {
    dialog.set_transient_for(view.toplevel().and_downcast_ref::<gtk::Window>());
    dialog.show_all();
}

/// Which files a commit of `selected` will include, for the dialog.  Can take long.
pub fn describe_commit(vc: &dyn Vc, selected: &[PathBuf]) -> String {
    let (folder, files) = match vc.get_files_to_commit(selected) {
        Ok(files) if files.is_empty() => {
            (vc.root().to_owned(), vec![PathBuf::from(tr("No files will be committed"))])
        }
        Ok(files) => (vc.root().to_owned(), files),
        // Not known
        Err(_) => {
            let folder = PathBuf::from(common_folder(selected));
            let relative = |f: &PathBuf| f.strip_prefix(&folder).unwrap_or(f).to_owned();
            let files = selected.iter().map(relative).collect();
            (folder, files)
        }
    };
    let files: Vec<_> = files.iter().map(|f| format!("\t{}", f.to_string_lossy())).collect();
    format!("(in {})\n{}", folder.to_string_lossy(), files.join("\n"))
}

/// The folder that contains all files; empty if there are none.
pub fn common_folder(files: &[PathBuf]) -> std::ffi::OsString {
    let mut files = files.iter().map(|f| f.as_os_str().as_bytes());
    let first = files.next().unwrap_or_default();
    let length = files.fold(first.len(), |length, file| {
        first[..length].iter().zip(file).take_while(|(a, b)| a == b).count()
    });
    dirname(OsStr::from_bytes(&first[..length]))
}

/// Break the lines of each paragraph of a message.
fn break_lines(message: &str, width: usize) -> String {
    let paragraphs = message.split("\n\n").map(|paragraph| fill(paragraph, width));
    paragraphs.collect::<Vec<_>>().join("\n\n")
}

impl CommitDialog {
    /// `files` is what [`describe_commit`] returns.
    pub fn new(view: &gtk::Widget, files: &str, prefill: Option<&str>) -> Self {
        let dialog: Self = glib::Object::new();
        dialog.imp().changedfiles.set_text(files);
        if let (Some(text), Some(buffer)) =
            (prefill.filter(|t| !t.is_empty()), dialog.imp().textview.buffer())
        {
            buffer.set_text(text);
            buffer.place_cursor(&buffer.start_iter());
        }
        show(dialog.upcast_ref(), view);
        dialog
    }

    /// Returns the message if the user wants to commit.
    pub fn ask(self) -> Option<String> {
        let imp = self.imp();
        imp.previousentry.set_active(None);
        imp.textview.grab_focus();
        let response = self.run();
        let message = (response == ResponseType::Ok).then(|| self.message());
        if let Some(text) = message.as_ref().filter(|text| !text.trim().is_empty()) {
            imp.previousentry.prepend_history(text);
        }
        // Nothing uses the dialog after this.
        unsafe { self.destroy() };
        message
    }

    fn message(&self) -> String {
        let view = &self.imp().textview;
        let text = view.buffer().and_then(|buffer| {
            let (start, end) = buffer.bounds();
            buffer.text(&start, &end, false)
        });
        let text = text.map(String::from).unwrap_or_default();
        // Depends on the margin, because of its column
        if view.shows_right_margin() && settings().boolean("vc-break-commit-message") {
            return break_lines(&text, view.right_margin_position() as usize);
        }
        text
    }
}

impl PushDialog {
    pub fn new(view: &gtk::Widget) -> Self {
        let dialog: Self = glib::Object::new();
        show(dialog.upcast_ref(), view);
        dialog
    }

    /// Returns whether the user wants to push.
    pub fn ask(self) -> bool {
        let response = self.run();
        // Nothing uses the dialog after this.
        unsafe { self.destroy() };
        response == ResponseType::Ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_folders() {
        let folder =
            |files: &[&str]| common_folder(&files.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert_eq!(folder(&[]), "");
        assert_eq!(folder(&["/r/a/b"]), "/r/a");
        assert_eq!(folder(&["/r/foo/x", "/r/foobar/y"]), "/r");
        assert_eq!(folder(&["/r/a", "/r/a/b"]), "/r");
    }
}
