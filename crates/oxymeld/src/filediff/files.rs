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

//! Loading and saving files, and what the user must decide about them.

use super::{FileDiff, MSG_LINE_TOO_LONG};
use crate::buffer::{BufferState, MeldBuffer};
use crate::externalhelpers::open_files_external;
use crate::fileio;
use crate::iohelpers::{find_shared_parent_path, prompt_save_filename};
use crate::melddoc::{CloseResult, ComparisonState, MeldDocExt};
use crate::misc::{ask, error_dialog, question, spawn, CANCEL};
use crate::sourceview::custom_encoding_candidates;
use adw::prelude::*;
use adw::ResponseAppearance;
use glib::markup_escape_text;
use gtk::subclass::prelude::*;
use gtk::{gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::misc::shorten_names;
use sourceview5::{Encoding, FileLoader, FileSaver, FileSaverFlags};
use std::cell::RefCell;
use std::rc::Rc;

/// Up to here the length of the lines has been checked while loading.
pub(super) const LOAD_PROGRESS_MARK: &str = "meld-load-progress";
/// Longer lines may make GTK hang.
const LINE_LENGTH_LIMIT: i32 = 16 * 1024;

impl FileDiff {
    // Loading

    /// Load files.  The text of a pane without one is left as it is.
    pub fn set_files(&self, files: &[Option<gio::File>], encodings: &[Option<Encoding>]) {
        if files.len() != self.num_panes() {
            return;
        }
        self.prepare_comparison();
        self.undo_sequence().clear();
        for (pane, _) in files.iter().enumerate().filter(|(_, f)| f.is_none()) {
            self.buffer(pane).data().set_state(BufferState::LoadFinished);
        }
        if files.iter().all(Option::is_none) {
            self.schedule_comparison();
        }
        for (pane, file) in files.iter().enumerate() {
            if let Some(file) = file {
                self.load_file(pane, file, encodings.get(pane).cloned().flatten());
            }
        }
    }

    pub(super) fn set_file(&self, pane: usize, file: &gio::File, encoding: Option<Encoding>) {
        self.prepare_comparison();
        self.undo_sequence().clear();
        self.load_file(pane, file, encoding);
    }

    fn load_file(&self, pane: usize, file: &gio::File, encoding: Option<Encoding>) {
        let widgets = self.widgets();
        widgets.msgarea_mgr[pane].clear();
        let buffer = self.buffer(pane);
        let data = buffer.data();
        data.reset(Some(file.clone()), BufferState::Loading);
        widgets.file_open_button[pane].set_file(Some(file.clone()));
        widgets.filelabel[pane].set_parent_gfile(None::<gio::File>);
        widgets.filelabel[pane].set_gfile(Some(file.clone()));

        let loader = if data.is_special() {
            match file.read(gio::Cancellable::NONE) {
                Ok(stream) => FileLoader::from_stream(&buffer, &data.sourcefile(), &stream),
                Err(error) => {
                    self.show_load_error(pane, file, error.message(), false);
                    self.finish_loading(pane);
                    return;
                }
            }
        } else {
            FileLoader::new(&buffer, &data.sourcefile())
        };
        let candidates = encoding.map_or_else(custom_encoding_candidates, |e| vec![e]);
        if !candidates.is_empty() {
            fileio::set_candidate_encodings(&loader, &candidates);
        }

        buffer.move_mark_by_name(LOAD_PROGRESS_MARK, &buffer.start_iter());
        let cancellable = gio::Cancellable::new();
        let line_error = Rc::new(RefCell::new(None));
        let (obj, cancel, error) = (self.downgrade(), cancellable.clone(), line_error.clone());
        fileio::load(
            &loader,
            &cancellable,
            move |current, total| {
                Self::upgrade_then(&obj, |obj| {
                    let is_complete = current == total;
                    if let Some(message) = obj.check_line_lengths(pane, is_complete) {
                        error.replace(Some(message));
                        cancel.cancel();
                    }
                });
            },
            glib::clone!(
                #[weak(rename_to = obj)]
                self,
                #[strong]
                file,
                move |loader, result| {
                    let line_error = line_error.take();
                    obj.file_loaded(pane, &file, loader, result, line_error);
                }
            ),
        );
    }

    /// Look for very long lines in the text that has been loaded since the last call.
    fn check_line_lengths(&self, pane: usize, is_complete: bool) -> Option<String> {
        if self.imp().force_load.get() {
            return None;
        }
        let buffer = self.buffer(pane);
        let mark = buffer.mark(LOAD_PROGRESS_MARK)?;
        let mut place = buffer.iter_at_mark(&mark);
        // The start of a line whose end has perhaps not been loaded yet
        let mut last = place;
        let mut failed = None;
        while place.forward_line() {
            if last.chars_in_line() > LINE_LENGTH_LIMIT {
                failed = Some(last);
                break;
            }
            last = place;
        }
        if is_complete && place.chars_in_line() > LINE_LENGTH_LIMIT {
            failed = Some(place);
        }
        let message = failed.map(|line| {
            tr("Line {line_number} exceeded maximum line length \
                ({line_length} > {LINE_LENGTH_LIMIT}).\n\n\
                Loading files with very long lines may make Oxymeld slow or unresponsive.")
            .replacen("{line_number}", &(line.line() + 1).to_string(), 1)
            .replacen("{line_length}", &line.chars_in_line().to_string(), 1)
            .replacen("{LINE_LENGTH_LIMIT}", &LINE_LENGTH_LIMIT.to_string(), 1)
        });
        buffer.move_mark(&mark, &last);
        message
    }

    fn file_loaded(
        &self,
        pane: usize,
        file: &gio::File,
        loader: &FileLoader,
        result: Result<(), glib::Error>,
        line_error: Option<String>,
    ) {
        let buffer = self.buffer(pane);
        match result {
            Ok(()) => buffer.data().set_state(BufferState::LoadFinished),
            Err(error) => {
                let is_too_long = line_error.is_some();
                let message = line_error.unwrap_or_else(|| error.message().to_owned());
                self.show_load_error(pane, file, &message, is_too_long);
            }
        }

        let area = &self.widgets().msgarea_mgr[pane];
        if fileio::detected_encoding(loader).is_none() && !area.has_message() {
            let (start, end) = buffer.bounds();
            let text = buffer.text(&start, &end, false);
            // This is how the loader displays null characters.
            if text.contains("\\00") {
                let name = markup_escape_text(&file.parse_name());
                let file = file.clone();
                area.add_action_msg(
                    "dialog-warning-symbolic",
                    &tr("File %s appears to be a binary file.").replacen("%s", &name, 1),
                    &tr("Do you want to open the file using the default application?"),
                    &tr("Open"),
                    move || open_files_external(std::slice::from_ref(&file), 0),
                );
            }
        }
        self.finish_loading(pane);
    }

    fn show_load_error(&self, pane: usize, file: &gio::File, message: &str, is_too_long: bool) {
        let name = markup_escape_text(&file.parse_name());
        let primary = tr("There was a problem opening the file “%s”.").replacen("%s", &name, 1);
        let message = markup_escape_text(message);
        if is_too_long {
            self.prompt_load_long_lines(pane, &primary, &message);
        } else {
            let area = &self.widgets().msgarea_mgr[pane];
            area.add_dismissable_msg("dialog-error-symbolic", &primary, &message, &[]);
        }
        self.buffer(pane).data().set_state(BufferState::LoadError);
    }

    fn finish_loading(&self, pane: usize) {
        let buffer = self.buffer(pane);
        let data = buffer.data();
        // This also marks the buffer as not modified.
        self.undo_sequence().checkpoint(pane);
        if data.savefile().is_some() {
            // Saving to another file is necessary even without changes.
            buffer.set_modified(true);
        }
        self.update_buffer_writable(pane);
        data.update_mtime();
        if self.panes().all(|p| self.buffer(p).data().state() == BufferState::LoadFinished) {
            self.schedule_comparison();
        }
        self.recompute_label();
    }

    fn prompt_load_long_lines(&self, pane: usize, primary: &str, secondary: &str) {
        let area = &self.widgets().msgarea_mgr[pane];
        let icon = Some("dialog-warning-symbolic");
        let message = area.new_from_text_and_icon(primary, Some(secondary), icon);
        area.set_msg_id(MSG_LINE_TOO_LONG);
        self.add_common_button(&message, &tr("Hi_de"), |_| {});
        self.add_common_button(&message, &tr("_Load anyway"), |obj| {
            obj.imp().force_load.set(true);
            obj.reload_files();
        });
    }

    fn reload_files(&self) {
        let data = |p: usize| self.buffer(p).data().clone();
        let files: Vec<_> = self.panes().map(|p| data(p).gfile()).collect();
        let encodings: Vec<_> = self.panes().map(|p| data(p).encoding()).collect();
        self.set_files(&files, &encodings);
    }

    pub(super) fn revert(&self) {
        let obj = self.clone();
        spawn(async move {
            if obj.check_unsaved_changes(&[0, 1, 2]).await {
                obj.reload_files();
            }
        });
    }

    pub(super) fn notify_file_changed(&self, pane: usize) {
        let Some(file) = self.buffer(pane).data().gfile() else { return };
        let name = markup_escape_text(&file.parse_name());
        let weak = self.downgrade();
        self.widgets().msgarea_mgr[pane].add_action_msg(
            "dialog-warning-symbolic",
            &tr("File %s has changed on disk").replacen("%s", &name, 1),
            &tr("Do you want to reload the file?"),
            &tr("_Reload"),
            move || {
                let Some(obj) = weak.upgrade() else { return };
                spawn(async move {
                    let buffer = obj.buffer(pane);
                    let data = buffer.data();
                    let Some(file) = data.gfile() else { return };
                    if obj.check_unsaved_changes(&[pane]).await {
                        obj.set_file(pane, &file, data.encoding());
                    }
                });
            },
        );
    }

    pub(super) fn on_files_dropped(&self, pane: usize, files: Vec<gio::File>) {
        let obj = self.clone();
        spawn(async move {
            if files.len() == obj.num_panes() {
                if obj.check_unsaved_changes(&[0, 1, 2]).await {
                    let files: Vec<_> = files.into_iter().map(Some).collect();
                    obj.set_files(&files, &[]);
                }
            } else if let [file] = &files[..] {
                if obj.check_unsaved_changes(&[pane]).await {
                    obj.set_file(pane, file, None);
                }
            }
        });
    }

    // State of the files

    /// Set the file to which the middle pane will be saved.
    pub fn set_merge_output_file(&self, file: &gio::File) {
        if self.num_panes() < 2 {
            return;
        }
        let buffer = self.buffer(1);
        buffer.data().set_savefile(Some(file.clone()));
        if let Some(path) = file.path() {
            buffer.data().set_label(&path.to_string_lossy());
        }
        self.update_buffer_writable(1);
        self.widgets().filelabel[1].set_gfile(Some(file.clone()));
        self.recompute_label();
    }

    fn update_buffer_writable(&self, pane: usize) {
        let is_writable = self.buffer(pane).data().writable();
        self.recompute_label();
        self.widgets().readonlytoggle[pane].set_visible(!is_writable);
        self.set_pane_editable(pane, is_writable);
    }

    pub(super) fn set_pane_editable(&self, pane: usize, editable: bool) {
        let toggle = &self.widgets().readonlytoggle[pane];
        toggle.set_active(!editable);
        let icon = if editable { "changes-allow-symbolic" } else { "changes-prevent-symbolic" };
        toggle.set_icon_name(icon);
        self.view(pane).set_editable(editable);
        self.update_cursor(pane, true);
    }

    /// Update everything that shows the names of the files, or whether they are modified.
    pub(super) fn recompute_label(&self) {
        self.update_save_actions();
        let buffers: Vec<MeldBuffer> = self.panes().map(|p| self.buffer(p)).collect();
        let names: Vec<String> = buffers.iter().map(|b| b.data().label()).collect();
        let mut short_names = shorten_names(&names);
        for ((buffer, name), button) in
            buffers.iter().zip(&mut short_names).zip(&self.widgets().file_save_button)
        {
            if buffer.is_modified() {
                name.push('*');
            }
            button.set_sensitive(buffer.is_modified());
            let is_writable = buffer.data().writable();
            let icon =
                if is_writable { "document-save-symbolic" } else { "document-save-as-symbolic" };
            button.set_icon_name(icon);
        }
        let targets: Vec<_> = buffers.iter().map(|b| b.data().gfiletarget()).collect();
        let parent = find_shared_parent_path(&targets);
        for label in &self.widgets().filelabel {
            label.set_parent_gfile(parent.clone());
        }

        let tab_label = self.imp().meta.borrow().tablabel.clone().filter(|l| !l.is_empty());
        let (label, tooltip) = match tab_label {
            Some(label) => (label.clone(), label),
            None => (short_names.join(" — "), names.join("\n")),
        };
        let tooltip = format!("{}\n{tooltip}", tr("File comparison:"));
        self.imp().label_text.replace(label.clone());
        self.emit_label_changed(&label, Some(&tooltip));
    }

    // Saving

    /// Save a pane.  The user is asked for a name if necessary.
    pub(super) fn save_file(&self, pane: usize, save_as: bool, force_overwrite: bool) {
        let buffer = self.buffer(pane);
        let data = buffer.data();
        if save_as || data.gfiletarget().is_none() || !data.writable() {
            let obj = self.clone();
            spawn(async move {
                if obj.choose_new_name(pane).await {
                    obj.write_file(pane, force_overwrite);
                } else if obj.state() == ComparisonState::Closing {
                    obj.set_state(ComparisonState::Normal);
                }
            });
        } else {
            self.write_file(pane, force_overwrite);
        }
    }

    /// Ask for another file to save a pane to.  Returns whether the user has chosen one.
    async fn choose_new_name(&self, pane: usize) -> bool {
        let prompt = match (pane, self.num_panes()) {
            (0, _) => tr("Save Left Pane As"),
            (1, 3) => tr("Save Middle Pane As"),
            _ => tr("Save Right Pane As"),
        };
        let file = match prompt_save_filename(&prompt, self).await {
            Ok(Some(file)) => file,
            Ok(None) => return false,
            Err(error) => {
                let message = tr("Please consider copying any critical changes to \
                    another program or file to avoid data loss.");
                let error = markup_escape_text(error.message());
                let secondary = tr("{}\n\n\
                    Oxymeld encountered a critical error while running:\n<tt>{}</tt>")
                .replacen("{}", &message, 1)
                .replacen("{}", &error, 1);
                error_dialog(&tr("Saving failed"), &secondary);
                return false;
            }
        };
        let buffer = self.buffer(pane);
        let data = buffer.data();
        if let Some(path) = file.path() {
            data.set_label(&path.to_string_lossy());
        }
        data.set_gfile(Some(file.clone()));
        data.set_savefile(None);
        self.widgets().filelabel[pane].set_gfile(Some(file));
        true
    }

    fn write_file(&self, pane: usize, force_overwrite: bool) {
        let buffer = self.buffer(pane);
        let data = buffer.data();
        if !force_overwrite && !data.current_on_disk() {
            let name =
                data.gfile().map(|f| markup_escape_text(&f.parse_name())).unwrap_or_default();
            let message = self.widgets().msgarea_mgr[pane].new_from_text_and_icon(
                &tr("File %s has changed on disk since it was opened").replacen("%s", &name, 1),
                Some(&tr("If you save it, any external changes will be lost.")),
                Some("dialog-warning-symbolic"),
            );
            for (label, save) in [(tr("Save Anyway"), true), (tr("Don’t Save"), false)] {
                let weak = self.downgrade();
                message.add_button(&label, move || {
                    Self::upgrade_then(&weak, |obj| {
                        obj.widgets().msgarea_mgr[pane].clear();
                        if save {
                            obj.write_file(pane, true);
                        }
                    });
                });
            }
            return;
        }

        let Some(target) = data.gfiletarget() else { return };
        let saver = FileSaver::with_target(&buffer, &data.sourcefile(), &target);
        if force_overwrite {
            saver.set_flags(FileSaverFlags::IGNORE_MODIFICATION_TIME);
        }
        data.disconnect_monitor();
        // Keeps the document until the file has been written.
        let obj = self.clone();
        fileio::save(&saver, move |_, result| obj.file_saved(pane, &target, result));
    }

    fn file_saved(&self, pane: usize, file: &gio::File, result: Result<(), glib::Error>) {
        let buffer = self.buffer(pane);
        buffer.data().connect_monitor();
        if let Err(error) = result {
            let name = file.parse_name();
            let escaped = markup_escape_text(&name);
            let encoding = buffer.data().encoding();
            let secondary = match encoding {
                Some(encoding) if error.matches(gio::IOErrorEnum::InvalidData) => {
                    tr("File “{}” contains characters that can’t be encoded \
                        using its current encoding “{}”.")
                    .replacen("{}", &escaped, 1)
                    .replacen("{}", &markup_escape_text(&encoding.to_str()), 1)
                }
                _ => tr("Couldn’t save file due to:\n%s").replacen(
                    "%s",
                    &markup_escape_text(error.message()),
                    1,
                ),
            };
            error_dialog(&tr("Could not save file %s.").replacen("%s", &name, 1), &secondary);
            self.set_state(ComparisonState::SavingError);
            return;
        }

        if let Some(path) = file.path() {
            self.emit_file_changed(&path.to_string_lossy());
        }
        self.undo_sequence().checkpoint(pane);
        buffer.data().update_mtime();
        if pane == 1 && self.num_panes() == 3 {
            self.imp().middle_saved.set(true);
        }
        if self.state() == ComparisonState::Closing {
            if (0..3).all(|p| !self.buffer(p).is_modified()) {
                let obj = self.clone();
                spawn(async move {
                    obj.close_if_possible().await;
                });
            }
        } else {
            self.set_state(ComparisonState::Normal);
        }
    }

    // Closing

    /// Ask whether changes may be lost.  Returns true if so, or if there are none.
    pub(super) async fn check_unsaved_changes(&self, panes: &[usize]) -> bool {
        let unsaved: Vec<String> = panes
            .iter()
            .map(|&p| self.buffer(p))
            .filter(|b| b.is_modified())
            .map(|b| format!("• {}", b.data().label()))
            .collect();
        if unsaved.is_empty() {
            return true;
        }
        let (cancel, replace) = (tr("_Cancel"), tr("_Discard"));
        let dialog = question(
            &tr("Discard unsaved changes to documents?"),
            &tr("Changes made to the following documents will be permanently lost:"),
            &[
                (CANCEL, &cancel, ResponseAppearance::Default),
                ("discard", &replace, ResponseAppearance::Destructive),
            ],
        );
        let list = gtk::Label::builder().label(unsaved.join("\n")).xalign(0.0).wrap(true).build();
        dialog.set_extra_child(Some(&list));
        ask(dialog, Some(self)).await == "discard"
    }

    /// Ask whether to save changes.  Returns `Closed` if there is nothing (more) to save.
    async fn check_save_modified(&self) -> CloseResult {
        let buffers: Vec<MeldBuffer> = self.panes().map(|p| self.buffer(p)).collect();
        if buffers.iter().any(|b| b.is_modified()) {
            let [cancel, close, save] = [tr("_Cancel"), tr("Close _without Saving"), tr("_Save")];
            let dialog = question(
                &tr("Save changes to documents before closing?"),
                &tr("If you don’t save, changes will be permanently lost."),
                &[
                    (CANCEL, &cancel, ResponseAppearance::Default),
                    ("close", &close, ResponseAppearance::Destructive),
                    ("save", &save, ResponseAppearance::Suggested),
                ],
            );
            let list = gtk::Box::new(gtk::Orientation::Vertical, 6);
            let buttons: Vec<gtk::CheckButton> = buffers
                .iter()
                .map(|buffer| {
                    let button = gtk::CheckButton::with_label(&buffer.data().label());
                    button.set_sensitive(buffer.is_modified());
                    button.set_active(buffer.is_modified());
                    list.append(&button);
                    button
                })
                .collect();
            dialog.set_extra_child(Some(&list));
            match &ask(dialog, Some(self)).await[..] {
                "save" => {
                    for (pane, _) in buttons.iter().enumerate().filter(|(_, b)| b.is_active()) {
                        self.save_file(pane, false, false);
                    }
                    // The tab is closed when the files have been written.
                    return CloseResult::Saving;
                }
                "close" => {}
                _ => {
                    self.set_state(ComparisonState::Normal);
                    return CloseResult::Cancelled;
                }
            }
        }
        self.prompt_resolve_conflict().await;
        CloseResult::Closed
    }

    /// Offer to tell the version control system that a conflict has been resolved.
    async fn prompt_resolve_conflict(&self) {
        let meta = self.imp().meta.borrow().clone();
        if !meta.prompt_resolve || !self.imp().middle_saved.get() {
            return;
        }
        let Some(parent) = meta.parent.filter(|p| p.can_resolve()) else { return };
        let (cancel, resolve) = (tr("Cancel"), tr("Mark _Resolved"));
        let dialog = question(
            &tr("Mark conflict as resolved?"),
            &tr("If the conflict was resolved successfully, you may mark it as resolved now."),
            &[
                (CANCEL, &cancel, ResponseAppearance::Default),
                ("resolve", &resolve, ResponseAppearance::Suggested),
            ],
        );
        let answer = ask(dialog, Some(self)).await;
        let path = self.buffer(1).data().gfiletarget().and_then(|f| f.path());
        if let ("resolve", Some(path)) = (&answer[..], path) {
            parent.resolve(&path);
        }
    }

    /// Close the tab, unless the user wants to keep it.
    pub(super) async fn close_if_possible(&self) -> CloseResult {
        self.set_state(ComparisonState::Closing);
        let result = self.check_save_modified().await;
        if result == CloseResult::Closed {
            for pane in 0..3 {
                self.buffer(pane).data().disconnect_monitor();
            }
            self.imp().inline_matcher.replace(None);
            self.emit_closed(0);
        }
        result
    }
}
