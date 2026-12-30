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
use crate::melddoc::{ComparisonState, MeldDocExt};
use crate::misc::{error_dialog, modal_dialog, Buttons};
use crate::sourceview::custom_encoding_candidates;
use gio::prelude::{CancellableExt, FileExt};
use glib::markup_escape_text;
use gtk::prelude::{
    BinExt, BoxExt, BuilderExtManual, Cast, CastNone, DialogExt, GtkWindowExt, ImageExt,
    InfoBarExt, IsA, LabelExt, MessageDialogExt, ObjectExt, TextBufferExt, TextViewExt,
    ToggleButtonExt, WidgetExt, WidgetExtManual,
};
use gtk::subclass::prelude::*;
use gtk::{gio, glib, MessageType, ResponseType};
use oxymeld_core::i18n::tr;
use oxymeld_core::misc::shorten_names;
use sourceview4::prelude::{BufferExt as _, FileExt as _, FileLoaderExt, FileSaverExt};
use sourceview4::{Encoding, FileLoader, FileSaver, FileSaverFlags};
use std::cell::RefCell;
use std::rc::Rc;

/// Up to here the length of the lines has been checked while loading.
pub(super) const LOAD_PROGRESS_MARK: &str = "meld-load-progress";
/// Longer lines may make GTK hang.
const LINE_LENGTH_LIMIT: i32 = 16 * 1024;

fn set_button_icon(button: &impl IsA<gtk::Bin>, name: &str) {
    if let Some(image) = button.child().and_downcast::<gtk::Image>() {
        image.set_icon_name(Some(name));
    }
}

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
            glib::clone!(@weak self as obj, @strong file => move |loader, result| {
                let line_error = line_error.take();
                obj.file_loaded(pane, &file, loader, result, line_error);
            }),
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
                if error.matches(glib::ConvertError::IllegalSequence) {
                    // The loader does not end these in this case (GNOME bug 795387).
                    buffer.end_not_undoable_action();
                    buffer.end_user_action();
                }
                let is_too_long = line_error.is_some();
                let message = line_error.unwrap_or_else(|| error.message().to_owned());
                self.show_load_error(pane, file, &message, is_too_long);
            }
        }

        let area = &self.widgets().msgarea_mgr[pane];
        if loader.encoding().is_none() && !area.has_message() {
            let (start, end) = buffer.bounds();
            let text = buffer.text(&start, &end, false).unwrap_or_default();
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
        message.add_button(&tr("Hi_de"), ResponseType::Close);
        message.add_button(&tr("_Load anyway"), ResponseType::Ok);
        self.connect_message(&message, |obj| {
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
        if self.check_unsaved_changes(&[0, 1, 2]) {
            self.reload_files();
        }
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
                Self::upgrade_then(&weak, |obj| {
                    let buffer = obj.buffer(pane);
                    let data = buffer.data();
                    if let Some(file) = data.gfile() {
                        if obj.check_unsaved_changes(&[pane]) {
                            obj.set_file(pane, &file, data.encoding());
                        }
                    }
                });
            },
        );
    }

    pub(super) fn on_files_dropped(&self, pane: usize, uris: &[glib::GString]) {
        let files: Vec<_> = uris.iter().map(|uri| gio::File::for_uri(uri)).collect();
        if files.len() == self.num_panes() {
            if self.check_unsaved_changes(&[0, 1, 2]) {
                let files: Vec<_> = files.into_iter().map(Some).collect();
                self.set_files(&files, &[]);
            }
        } else if let [file] = &files[..] {
            if self.check_unsaved_changes(&[pane]) {
                self.set_file(pane, file, None);
            }
        }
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
        set_button_icon(toggle, icon);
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
            set_button_icon(button, icon);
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
            let prompt = match (pane, self.num_panes()) {
                (0, _) => tr("Save Left Pane As"),
                (1, 3) => tr("Save Middle Pane As"),
                _ => tr("Save Right Pane As"),
            };
            let file = match prompt_save_filename(&prompt, Some(self.upcast_ref())) {
                Ok(Some(file)) => file,
                Ok(None) => return,
                Err(error) => {
                    let message = tr("Please consider copying any critical changes to \
                        another program or file to avoid data loss.");
                    let error = markup_escape_text(error.message());
                    let secondary = tr("{}\n\n\
                        Oxymeld encountered a critical error while running:\n<tt>{}</tt>")
                    .replacen("{}", &message, 1)
                    .replacen("{}", &error, 1);
                    error_dialog(&tr("Saving failed"), &secondary);
                    return;
                }
            };
            if let Some(path) = file.path() {
                data.set_label(&path.to_string_lossy());
            }
            data.set_gfile(Some(file.clone()));
            data.set_savefile(None);
            self.widgets().filelabel[pane].set_gfile(Some(file));
        }

        if !force_overwrite && !data.current_on_disk() {
            let name =
                data.gfile().map(|f| markup_escape_text(&f.parse_name())).unwrap_or_default();
            let message = self.widgets().msgarea_mgr[pane].new_from_text_and_icon(
                &tr("File %s has changed on disk since it was opened").replacen("%s", &name, 1),
                Some(&tr("If you save it, any external changes will be lost.")),
                Some("dialog-warning-symbolic"),
            );
            message.add_button(&tr("Save Anyway"), ResponseType::Accept);
            message.add_button(&tr("Don’t Save"), ResponseType::Close);
            let weak = self.downgrade();
            message.connect_response(move |_, response| {
                Self::upgrade_then(&weak, |obj| {
                    obj.widgets().msgarea_mgr[pane].clear();
                    if response == ResponseType::Accept {
                        obj.save_file(pane, save_as, true);
                    }
                });
            });
            message.show_all();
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
        fileio::save(&saver, move |saver, result| obj.file_saved(pane, &target, saver, result));
    }

    fn file_saved(
        &self,
        pane: usize,
        file: &gio::File,
        saver: &FileSaver,
        result: Result<(), glib::Error>,
    ) {
        let buffer = self.buffer(pane);
        buffer.data().connect_monitor();
        if let Err(error) = result {
            let name = file.parse_name();
            let escaped = markup_escape_text(&name);
            let encoding = FileSaverExt::file(saver).and_then(|f| f.encoding());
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
                self.close_if_possible();
            }
        } else {
            self.set_state(ComparisonState::Normal);
        }
    }

    // Closing

    fn dialog_from_resource(&self, resource: &str, id: &str) -> Option<gtk::MessageDialog> {
        let dialog: gtk::MessageDialog = gtk::Builder::from_resource(resource).object(id)?;
        dialog.set_transient_for(self.toplevel().and_downcast_ref::<gtk::Window>());
        Some(dialog)
    }

    /// Ask whether changes may be lost.  Returns true if so, or if there are none.
    pub(super) fn check_unsaved_changes(&self, panes: &[usize]) -> bool {
        let unsaved: Vec<String> = panes
            .iter()
            .map(|&p| self.buffer(p))
            .filter(|b| b.is_modified())
            .map(|b| format!("\t• {}", b.data().label()))
            .collect();
        if unsaved.is_empty() {
            return true;
        }
        let resource = "/io/github/peniwize/Oxymeld/ui/revert-dialog.ui";
        let Some(dialog) = self.dialog_from_resource(resource, "revert_dialog") else {
            return false;
        };
        let list = gtk::Label::new(Some(&unsaved.join("\n")));
        list.set_xalign(0.0);
        list.show();
        if let Ok(area) = dialog.message_area().downcast::<gtk::Box>() {
            area.pack_start(&list, false, true, 0);
        }
        let response = dialog.run();
        // Nothing uses the dialog after this.
        unsafe { dialog.destroy() };
        response == ResponseType::Ok
    }

    /// Ask whether to save changes.
    ///
    /// Returns `Ok` if there is nothing to save, `Apply` if files are being saved, and `Cancel`.
    fn check_save_modified(&self) -> ResponseType {
        let buffers: Vec<MeldBuffer> = self.panes().map(|p| self.buffer(p)).collect();
        if buffers.iter().any(|b| b.is_modified()) {
            let resource = "/io/github/peniwize/Oxymeld/ui/save-confirm-dialog.ui";
            let Some(dialog) = self.dialog_from_resource(resource, "save-confirm-dialog") else {
                return ResponseType::Cancel;
            };
            let area = dialog.message_area().downcast::<gtk::Box>().ok();
            let buttons: Vec<gtk::CheckButton> = buffers
                .iter()
                .map(|buffer| {
                    let button = gtk::CheckButton::with_label(&buffer.data().label());
                    button.set_sensitive(buffer.is_modified());
                    button.set_active(buffer.is_modified());
                    if let Some(area) = &area {
                        area.pack_start(&button, false, true, 0);
                    }
                    button
                })
                .collect();
            if let Some(area) = &area {
                area.show_all();
            }
            let response = dialog.run();
            let to_save: Vec<bool> = buttons.iter().map(|b| b.is_active()).collect();
            // Nothing uses the dialog after this.
            unsafe { dialog.destroy() };
            match response {
                ResponseType::Ok => {
                    for (pane, _) in to_save.iter().enumerate().filter(|(_, save)| **save) {
                        self.save_file(pane, false, false);
                    }
                    // The tab is closed when the files have been written.
                    return ResponseType::Apply;
                }
                ResponseType::Close => {}
                _ => {
                    self.set_state(ComparisonState::Normal);
                    return ResponseType::Cancel;
                }
            }
        }
        self.prompt_resolve_conflict();
        ResponseType::Ok
    }

    /// Offer to tell the version control system that a conflict has been resolved.
    fn prompt_resolve_conflict(&self) {
        let meta = self.imp().meta.borrow().clone();
        if !meta.prompt_resolve || !self.imp().middle_saved.get() {
            return;
        }
        let Some(parent) = meta.parent.filter(|p| p.can_resolve()) else { return };
        let response = modal_dialog(
            &tr("Mark conflict as resolved?"),
            &tr("If the conflict was resolved successfully, you may mark it as resolved now."),
            Buttons::Custom(&[
                (&tr("Cancel"), ResponseType::Cancel, None),
                (&tr("Mark _Resolved"), ResponseType::Ok, None),
            ]),
            Some(self.upcast_ref()),
            MessageType::Question,
        );
        let path = self.buffer(1).data().gfiletarget().and_then(|f| f.path());
        if let (ResponseType::Ok, Some(path)) = (response, path) {
            parent.resolve(&path);
        }
    }

    /// Close the tab, unless the user wants to keep it.
    pub(super) fn close_if_possible(&self) -> ResponseType {
        self.set_state(ComparisonState::Closing);
        let response = self.check_save_modified();
        if response == ResponseType::Ok {
            for pane in 0..3 {
                self.buffer(pane).data().disconnect_monitor();
            }
            self.imp().inline_matcher.replace(None);
            self.emit_closed(0);
        }
        response
    }
}
