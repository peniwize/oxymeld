// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/meldbuffer.py` of Meld 3.24.1.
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

//! Text buffers and what is known about their files; a port of `meld/meldbuffer.py`.

use crate::settings::bind_settings;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::undo::{UndoAction, UndoSequence};
use sourceview4::prelude::FileExt as _;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BufferState {
    #[default]
    Empty,
    Loading,
    LoadFinished,
    LoadError,
}

/// Seconds and microseconds.
type Mtime = (u64, u32);

mod imp {
    use super::*;
    use glib::subclass::Signal;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct MeldBuffer {
        pub data: OnceCell<super::MeldBufferData>,
        pub undo_sequence: RefCell<Option<Rc<UndoSequence<BufferAction>>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldBuffer {
        const NAME: &'static str = "MeldBuffer";
        type Type = super::MeldBuffer;
        type ParentType = sourceview4::Buffer;

        fn class_init(class: &mut Self::Class) {
            let class = class as *mut _ as *mut gtk::ffi::GtkTextBufferClass;
            unsafe {
                (*class).begin_user_action = Some(begin_user_action);
                (*class).end_user_action = Some(end_user_action);
            }
        }
    }

    // As in Python these do not call the parent's implementation.

    unsafe extern "C" fn begin_user_action(buffer: *mut gtk::ffi::GtkTextBuffer) {
        let imp = (*(buffer as *mut <MeldBuffer as ObjectSubclass>::Instance)).imp();
        let sequence = imp.undo_sequence.borrow().clone();
        if let Some(sequence) = sequence {
            sequence.begin_group();
        }
    }

    unsafe extern "C" fn end_user_action(buffer: *mut gtk::ffi::GtkTextBuffer) {
        let imp = (*(buffer as *mut <MeldBuffer as ObjectSubclass>::Instance)).imp();
        let sequence = imp.undo_sequence.borrow().clone();
        if let Some(sequence) = sequence {
            sequence.end_group();
        }
    }

    impl ObjectImpl for MeldBuffer {
        fn constructed(&self) {
            self.parent_constructed();
            bind_settings(&*self.obj(), &[("highlight-syntax", "highlight-syntax")]);
        }
    }

    crate::subclassable!(MeldBuffer: sourceview4::Buffer, gtk::TextBuffer);

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::MeldBufferData)]
    pub struct MeldBufferData {
        #[property(get, set, nullable)]
        pub encoding: RefCell<Option<sourceview4::Encoding>>,
        pub state: Cell<BufferState>,
        pub gfile: RefCell<Option<gio::File>>,
        pub savefile: RefCell<Option<gio::File>>,
        pub label: RefCell<Option<String>>,
        pub monitor: RefCell<Option<(gio::FileMonitor, glib::SignalHandlerId)>>,
        pub sourcefile: RefCell<Option<sourceview4::File>>,
        pub mtime: Cell<Option<Mtime>>,
        pub disk_mtime: Cell<Option<Mtime>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldBufferData {
        const NAME: &'static str = "MeldBufferData";
        type Type = super::MeldBufferData;
    }

    #[glib::derived_properties]
    impl ObjectImpl for MeldBufferData {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("file-changed").run_first().build()])
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.encoding.replace(sourceview4::Encoding::utf8());
            self.obj().reset(None, BufferState::Empty);
        }

        fn dispose(&self) {
            self.obj().disconnect_monitor();
        }
    }
}

glib::wrapper! {
    pub struct MeldBuffer(ObjectSubclass<imp::MeldBuffer>)
        @extends sourceview4::Buffer, gtk::TextBuffer;
}

glib::wrapper! {
    /// The file that belongs to a buffer.
    pub struct MeldBufferData(ObjectSubclass<imp::MeldBufferData>);
}

impl Default for MeldBuffer {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl MeldBuffer {
    pub fn data(&self) -> &MeldBufferData {
        self.imp().data.get_or_init(glib::Object::new)
    }

    pub fn set_undo_sequence(&self, sequence: Option<Rc<UndoSequence<BufferAction>>>) {
        self.imp().undo_sequence.replace(sequence);
    }

    /// The start of a line, or the end of the buffer if there is no such line.
    ///
    /// `iter_at_line` returns the start of the last line in that case.
    pub fn iter_at_line_or_eof(&self, line: i32) -> gtk::TextIter {
        if line >= self.line_count() {
            self.end_iter()
        } else {
            self.iter_at_line(line)
        }
    }

    /// Insert text at the start of a line, or on a new line at the end of the buffer.
    pub fn insert_at_line(&self, line: i32, text: &str) -> gtk::TextIter {
        let mut iter = self.iter_at_line_or_eof(line);
        if line >= self.line_count() {
            self.insert(&mut iter, &format!("\n{text}"));
        } else {
            self.insert(&mut iter, text);
        }
        iter
    }
}

fn query_info(file: &gio::File, attributes: &str) -> Result<gio::FileInfo, glib::Error> {
    file.query_info(attributes, gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
}

fn query_mtime(file: &gio::File) -> Option<Mtime> {
    let info = query_info(file, "time::modified,time::modified-usec").ok()?;
    Some((info.attribute_uint64("time::modified"), info.attribute_uint32("time::modified-usec")))
}

impl MeldBufferData {
    pub fn reset(&self, gfile: Option<gio::File>, state: BufferState) {
        let same_file = match (&gfile, &*self.imp().gfile.borrow()) {
            (Some(new), Some(old)) => new.equal(old),
            _ => false,
        };
        self.set_gfile(gfile.clone());
        if let Some(gfile) = gfile.filter(|_| !same_file) {
            self.set_label(&gfile.parse_name());
        }
        self.imp().state.set(state);
        self.imp().savefile.replace(None);
    }

    pub fn state(&self) -> BufferState {
        self.imp().state.get()
    }

    pub fn set_state(&self, state: BufferState) {
        self.imp().state.set(state);
    }

    pub fn label(&self) -> String {
        // TRANSLATORS: This is the label of a new, currently-unnamed file.
        self.imp().label.borrow().clone().unwrap_or_else(|| tr("<unnamed>"))
    }

    /// An empty label is ignored.
    pub fn set_label(&self, label: &str) {
        if !label.is_empty() {
            self.imp().label.replace(Some(label.to_owned()));
        }
    }

    pub fn connect_file_changed(&self, f: impl Fn(&Self) + 'static) -> glib::SignalHandlerId {
        self.connect_local("file-changed", false, move |args| {
            f(&args[0].get().ok()?);
            None
        })
    }

    pub fn connect_monitor(&self) {
        let Some(gfile) = self.gfile() else { return };
        let monitor = match gfile.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            Ok(monitor) => monitor,
            Err(error) => {
                glib::g_warning!("oxymeld", "Cannot watch {}: {error}", gfile.parse_name());
                return;
            }
        };
        let this = self.downgrade();
        let handler = monitor.connect_changed(move |_, file, _, _| {
            let Some(this) = this.upgrade() else { return };
            let mtime = query_mtime(file);
            let old = this.imp().disk_mtime.get();
            if old.is_some() && mtime > old {
                this.emit_by_name::<()>("file-changed", &[]);
            }
            this.imp().disk_mtime.set(mtime.or(old));
        });
        self.imp().monitor.replace(Some((monitor, handler)));
    }

    pub fn disconnect_monitor(&self) {
        if let Some((monitor, handler)) = self.imp().monitor.take() {
            monitor.disconnect(handler);
            monitor.cancel();
        }
    }

    pub fn gfile(&self) -> Option<gio::File> {
        self.imp().gfile.borrow().clone()
    }

    pub fn set_gfile(&self, gfile: Option<gio::File>) {
        self.disconnect_monitor();
        let sourcefile = sourceview4::File::new();
        sourcefile.set_location(gfile.as_ref());
        sourcefile.bind_property("encoding", self, "encoding").build();
        self.imp().sourcefile.replace(Some(sourcefile));
        self.imp().gfile.replace(gfile);
        self.update_mtime();
        self.connect_monitor();
    }

    pub fn sourcefile(&self) -> sourceview4::File {
        self.imp().sourcefile.borrow().clone().expect("set by the constructor")
    }

    pub fn savefile(&self) -> Option<gio::File> {
        self.imp().savefile.borrow().clone()
    }

    pub fn set_savefile(&self, file: Option<gio::File>) {
        self.imp().savefile.replace(file);
    }

    /// The file to which the buffer will be saved.
    pub fn gfiletarget(&self) -> Option<gio::File> {
        self.savefile().or_else(|| self.gfile())
    }

    /// Whether the file is, for example, a pipe.
    pub fn is_special(&self) -> bool {
        self.gfile()
            .and_then(|f| query_info(&f, "standard::type").ok())
            .is_some_and(|info| info.file_type() == gio::FileType::Special)
    }

    /// Equal for different names of the same file.
    pub fn file_id(&self) -> Option<String> {
        let info = query_info(&self.gfile()?, "id::file").ok()?;
        info.attribute_string("id::file").map(String::from)
    }

    pub fn writable(&self) -> bool {
        const CAN_WRITE: &str = "access::can-write";
        let Some(file) = self.gfiletarget() else { return false };
        match query_info(&file, CAN_WRITE) {
            Ok(info) => info.boolean(CAN_WRITE),
            Err(error) => error.matches(gio::IOErrorEnum::NotFound),
        }
    }

    pub fn update_mtime(&self) {
        if let Some(gfile) = self.gfile() {
            let mtime = query_mtime(&gfile);
            self.imp().disk_mtime.set(mtime);
            self.imp().mtime.set(mtime);
        }
    }

    /// Whether nobody else has changed the file since it was loaded or saved.
    pub fn current_on_disk(&self) -> bool {
        self.imp().mtime.get() == self.imp().disk_mtime.get()
    }
}

/// An insertion or deletion of text that can be undone.
pub struct BufferAction {
    buffer: MeldBuffer,
    /// The position of the buffer in the comparison.
    pane: usize,
    /// In characters.
    offset: i32,
    text: String,
    is_insertion: bool,
}

impl BufferAction {
    pub fn insertion(buffer: &MeldBuffer, pane: usize, offset: i32, text: &str) -> Self {
        let (buffer, text) = (buffer.clone(), text.to_owned());
        BufferAction { buffer, pane, offset, text, is_insertion: true }
    }

    pub fn deletion(buffer: &MeldBuffer, pane: usize, offset: i32, text: &str) -> Self {
        BufferAction { is_insertion: false, ..Self::insertion(buffer, pane, offset, text) }
    }

    fn apply(&self, insert: bool) {
        let mut start = self.buffer.iter_at_offset(self.offset);
        if insert {
            self.buffer.place_cursor(&start);
            self.buffer.insert(&mut start, &self.text);
        } else {
            let length = self.text.chars().count() as i32;
            let mut end = self.buffer.iter_at_offset(self.offset + length);
            self.buffer.delete(&mut start, &mut end);
            self.buffer.place_cursor(&end);
        }
    }
}

impl UndoAction for BufferAction {
    fn buffer(&self) -> usize {
        self.pane
    }

    fn undo(&self) {
        self.apply(!self.is_insertion);
    }

    fn redo(&self) {
        self.apply(self.is_insertion);
    }
}
