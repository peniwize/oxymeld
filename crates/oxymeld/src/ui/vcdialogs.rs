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

use crate::misc::{ask, question, CANCEL};
use crate::settings::{meld_settings, settings};
use crate::sourceview::{follow_style_scheme, CommitMessageSourceView};
use crate::style::EDITOR_CLASS;
use crate::ui::historyentry::{history_button, prepend_history};
use crate::ui::textwrap::fill;
use adw::prelude::*;
use adw::ResponseAppearance;
use gtk::{gdk, gio, glib, pango, Orientation};
use oxymeld_core::i18n::tr;
use oxymeld_core::platform::{bytes, from_bytes};
use oxymeld_vc::ospath::dirname;
use oxymeld_vc::Vc;
use sourceview5::prelude::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

/// The section of the history that contains the messages
const HISTORY: &str = "commit-messages";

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
    let mut files = files.iter().map(|f| bytes(f.as_os_str()));
    let first = files.next().unwrap_or_default();
    let length = files.fold(first.len(), |length, file| {
        first[..length].iter().zip(file).take_while(|(a, b)| a == b).count()
    });
    dirname(&from_bytes(&first[..length]))
}

/// Break the lines of each paragraph of a message.
fn break_lines(message: &str, width: usize) -> String {
    let paragraphs = message.split("\n\n").map(|paragraph| fill(paragraph, width));
    paragraphs.collect::<Vec<_>>().join("\n\n")
}

/// The message in the view, as it is to be used for the commit.
fn message(view: &CommitMessageSourceView) -> String {
    let buffer = view.buffer();
    let (start, end) = buffer.bounds();
    let text = buffer.text(&start, &end, false);
    // Depends on the margin, because of its column
    if view.shows_right_margin() && settings().boolean("vc-break-commit-message") {
        return break_lines(&text, view.right_margin_position() as usize);
    }
    text.into()
}

/// A view for the message
fn message_view(prefill: Option<&str>) -> (CommitMessageSourceView, gtk::ScrolledWindow) {
    let view: CommitMessageSourceView = glib::Object::new();
    view.add_css_class(EDITOR_CLASS);
    view.set_wrap_mode(gtk::WrapMode::Word);
    settings().bind("vc-show-commit-margin", &view, "show-right-margin").build();
    settings().bind("vc-commit-margin", &view, "right-margin-position").build();
    let buffer = view.buffer();
    if let Some(buffer) = buffer.downcast_ref::<sourceview5::Buffer>() {
        follow_style_scheme(buffer);
    }
    if let Some(text) = prefill {
        buffer.set_text(text);
        buffer.place_cursor(&buffer.start_iter());
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&view)
        .min_content_height(200)
        .vexpand(true)
        .has_frame(true)
        .build();
    (view, scrolled)
}

/// The width of lines with this number of characters in the font of the editor
fn width_of_columns(view: &impl IsA<gtk::Widget>, columns: i32) -> i32 {
    let metrics = view.pango_context().metrics(Some(&meld_settings().font()), None);
    columns * metrics.approximate_char_width() / pango::SCALE
}

/// Call the function when the user presses Ctrl+Return.
fn connect_commit_key(dialog: &adw::Dialog, f: impl Fn() + 'static) {
    let keys = gtk::EventControllerKey::new();
    // Before the text view, where it is a line end
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let is_enter = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
        if is_enter && modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
            f();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    dialog.add_controller(keys);
}

/// Ask the user for the message of a commit.  Returns None if there is to be no commit.
///
/// `files` is what [`describe_commit`] returns, and `prefill` the text to start with.
pub async fn ask_commit(
    parent: &impl IsA<gtk::Widget>,
    files: &str,
    prefill: Option<&str>,
) -> Option<String> {
    let title =
        |text: &str| gtk::Label::builder().label(text).xalign(0.0).css_classes(["heading"]).build();
    let changed_files = gtk::Label::builder()
        .label(files)
        .xalign(0.0)
        .yalign(0.0)
        .wrap(true)
        .selectable(true)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    let changed_files = gtk::ScrolledWindow::builder()
        .child(&changed_files)
        .min_content_height(150)
        .has_frame(true)
        .build();
    let (view, scrolled) = message_view(prefill);
    let buffer = view.buffer();
    let previous = tr("Previous logs:");
    let previous = previous.trim_end_matches([':', '：']).trim_end();
    let previous = history_button(previous, HISTORY, move |text| buffer.set_text(&text));
    previous.set_halign(gtk::Align::Start);
    let content = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .margin_top(6)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    let message_title = title(&tr("Log Message"));
    message_title.set_margin_top(6);
    content.append(&title(&tr("Commit Files")));
    content.append(&changed_files);
    content.append(&message_title);
    content.append(&scrolled);
    content.append(&previous);

    let cancel = gtk::Button::with_mnemonic(&tr("_Cancel"));
    let commit = gtk::Button::with_mnemonic(&tr("Co_mmit"));
    commit.add_css_class("suggested-action");
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    header.pack_start(&cancel);
    header.pack_end(&commit);
    let toolbar_view = adw::ToolbarView::builder().content(&content).build();
    toolbar_view.add_top_bar(&header);
    let dialog = adw::Dialog::builder()
        .title(tr("Commit"))
        .child(&toolbar_view)
        .focus_widget(&view)
        .content_width(width_of_columns(&view, 80) + 60)
        .build();

    let is_wanted = Rc::new(Cell::new(false));
    let weak = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(dialog) = weak.upgrade() {
            dialog.close();
        }
    });
    let (weak, wanted) = (dialog.downgrade(), is_wanted.clone());
    let accept = move || {
        if let Some(dialog) = weak.upgrade() {
            wanted.set(true);
            dialog.close();
        }
    };
    connect_commit_key(&dialog, accept.clone());
    commit.connect_clicked(move |_| accept());

    let closed = gio::Cancellable::new();
    let signal = closed.clone();
    dialog.connect_closed(move |_| signal.cancel());
    dialog.present(Some(parent));
    closed.future().await;
    let message = is_wanted.get().then(|| message(&view))?;
    if !message.trim().is_empty() {
        prepend_history(HISTORY, &message);
    }
    Some(message)
}

/// Ask the user whether to push the local commits.
pub async fn ask_push(parent: &impl IsA<gtk::Widget>) -> bool {
    let (cancel, push) = (tr("_Cancel"), tr("_Push commits"));
    let dialog = question(
        &tr("Push local commits to remote?"),
        &tr("The commits to be pushed are determined by your version control system."),
        &[
            (CANCEL, &cancel, ResponseAppearance::Default),
            ("push", &push, ResponseAppearance::Suggested),
        ],
    );
    ask(dialog, Some(parent)).await == "push"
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
