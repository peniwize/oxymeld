// SPDX-FileCopyrightText: 2008-2011, 2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/historyentry.py` of Meld 3.24.1.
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

//! A list of texts that the user has entered before; a port of `meld/ui/historyentry.py`.
//!
//! Until there is a file of our own, that of Meld is read, so the format must remain the same.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, pango};
use std::cell::RefCell;
use std::path::PathBuf;

/// Shorter texts are not kept.
const MIN_ITEM_LEN: usize = 3;
const HISTORY_LENGTH: usize = 10;

/// The columns of the list: the first line, and the whole text
const FIRST_LINE: u32 = 0;
const TEXT: u32 = 1;

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::HistoryCombo)]
    pub struct HistoryCombo {
        /// The section of the file.  Set by the template.
        #[property(get, set = Self::set_history_id, nullable)]
        history_id: RefCell<Option<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HistoryCombo {
        const NAME: &'static str = "HistoryCombo";
        type Type = super::HistoryCombo;
        type ParentType = gtk::ComboBox;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for HistoryCombo {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            let text = String::static_type();
            obj.set_model(Some(&gtk::ListStore::new(&[text, text])));
            let cell = gtk::CellRendererText::new();
            cell.set_width_chars(60);
            cell.set_ellipsize(pango::EllipsizeMode::End);
            CellLayoutExt::pack_start(&*obj, &cell, true);
            CellLayoutExt::add_attribute(&*obj, &cell, "text", FIRST_LINE as i32);
        }
    }

    impl WidgetImpl for HistoryCombo {}
    impl ContainerImpl for HistoryCombo {}
    impl BinImpl for HistoryCombo {}
    crate::subclassable!(HistoryCombo: gtk::ComboBox);

    impl HistoryCombo {
        fn set_history_id(&self, id: Option<String>) {
            self.history_id.replace(id.clone());
            let (Some(id), Some(store)) = (id, self.obj().store()) else { return };
            store.clear();
            for text in read_history(&read_file(), &id).iter().take(HISTORY_LENGTH - 1) {
                store.append_text(None, text);
            }
        }
    }
}

glib::wrapper! {
    pub struct HistoryCombo(ObjectSubclass<imp::HistoryCombo>)
        @extends gtk::ComboBox, gtk::Bin, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::CellEditable, gtk::CellLayout;
}

trait HistoryStore {
    fn append_text(&self, position: Option<u32>, text: &str);
    fn text(&self, row: &gtk::TreeIter) -> String;
}

impl HistoryStore for gtk::ListStore {
    fn append_text(&self, position: Option<u32>, text: &str) {
        self.insert_with_values(position, &[(FIRST_LINE, &first_line(text)), (TEXT, &text)]);
    }

    fn text(&self, row: &gtk::TreeIter) -> String {
        self.value(row, TEXT as i32).get().unwrap_or_default()
    }
}

impl HistoryCombo {
    fn store(&self) -> Option<gtk::ListStore> {
        self.model().and_downcast()
    }

    /// The text that the user has chosen.
    pub fn active_text(&self) -> Option<String> {
        Some(self.store()?.text(&self.active_iter()?))
    }

    /// Add a text at the start of the list, and store the list.
    pub fn prepend_history(&self, text: &str) {
        let Some(store) = self.store() else { return };
        if text.chars().count() <= MIN_ITEM_LEN {
            return;
        }
        let rows = || {
            let next = |row: &gtk::TreeIter| crate::treehelpers::next_sibling(&store, row);
            std::iter::successors(store.iter_first(), next)
        };
        let old = rows().find(|row| store.text(row) == text);
        match old {
            Some(row) => {
                store.remove(&row);
            }
            None => {
                for row in rows().skip(HISTORY_LENGTH - 2).collect::<Vec<_>>() {
                    store.remove(&row);
                }
            }
        }
        store.append_text(Some(0), text);

        let Some(id) = self.history_id() else { return };
        let texts: Vec<String> = rows().map(|row| store.text(&row)).collect();
        // Read again, in case that another window has changed another section.
        let content = write_history(&read_file(), &id, &texts);
        let path = history_file();
        let written =
            std::fs::create_dir_all(path.with_file_name("")).map_err(|e| e.to_string()).and_then(
                |()| glib::file_set_contents(&path, content.as_bytes()).map_err(|e| e.to_string()),
            );
        if let Err(error) = written {
            glib::g_critical!("oxymeld", "Cannot write {}: {error}", path.display());
        }
    }
}

fn history_file() -> PathBuf {
    glib::user_config_dir().join("oxymeld/history.ini")
}

fn read_file() -> String {
    let content = std::fs::read(history_file())
        .or_else(|_| std::fs::read(glib::user_config_dir().join("meld/history.ini")))
        .unwrap_or_default();
    String::from_utf8_lossy(&content).into_owned()
}

/// `text.splitlines()[0]`
fn first_line(text: &str) -> &str {
    let is_end =
        |c| matches!(c, '\n'..='\r' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}');
    text.split(is_end).next().unwrap_or("")
}

/// The name in a line such as "[name]"
fn section_name(line: &str) -> Option<&str> {
    line.strip_prefix('[')?.rsplit_once(']').map(|(name, _)| name)
}

/// The texts in a section, in the order of their keys: that of `item10` is after `item1`.
fn read_history(content: &str, id: &str) -> Vec<String> {
    let mut items: Vec<(String, String)> = Vec::new();
    let mut is_inside = false;
    for line in content.lines() {
        if let Some(name) = section_name(line) {
            is_inside = name == id;
        } else if is_inside && !line.starts_with(['#', ';']) {
            if let Some((key, value)) = line.split_once(['=', ':']) {
                items.push((key.trim().to_lowercase(), unescape(value.trim())));
            }
        }
    }
    items.sort();
    items.into_iter().map(|(_, text)| text).collect()
}

/// Replace a section, and keep the others.
fn write_history(content: &str, id: &str, texts: &[String]) -> String {
    let mut out = String::new();
    let mut is_inside = false;
    for line in content.lines() {
        if let Some(name) = section_name(line) {
            is_inside = name == id;
        }
        if !is_inside {
            out += line;
            out.push('\n');
        }
    }
    out += &format!("[{id}]\n");
    for (i, text) in texts.iter().enumerate() {
        out += &format!("item{i} = {}\n", escape(text));
    }
    out.push('\n');
    out
}

/// Python's codec `unicode-escape`
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match (c, u32::from(c)) {
            ('\\', _) => out += "\\\\",
            ('\t', _) => out += "\\t",
            ('\n', _) => out += "\\n",
            ('\r', _) => out += "\\r",
            (' '..='~', _) => out.push(c),
            (_, n @ ..=0xff) => out += &format!("\\x{n:02x}"),
            (_, n @ ..=0xffff) => out += &format!("\\u{n:04x}"),
            (_, n) => out += &format!("\\U{n:08x}"),
        }
    }
    out
}

/// The reverse of [`escape`].  Everything else is kept.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((start, after)) = rest.split_once('\\') {
        out += start;
        let mut chars = after.chars();
        let digits = match chars.next() {
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            _ => 0,
        };
        let number = after.get(1..=digits).and_then(|d| u32::from_str_radix(d, 16).ok());
        let (c, length) = match (after.chars().next(), number.and_then(char::from_u32)) {
            (_, Some(c)) => (c, 1 + digits),
            (Some('\\'), _) => ('\\', 1),
            (Some('t'), _) => ('\t', 1),
            (Some('n'), _) => ('\n', 1),
            (Some('r'), _) => ('\r', 1),
            _ => ('\\', 0),
        };
        out.push(c);
        rest = &after[length..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes() {
        let text = "a\\n\t\n\r é\x7f\x01 € 🎉 [x] = :";
        let escaped = escape(text);
        assert_eq!(escaped, r"a\\n\t\n\r \xe9\x7f\x01 \u20ac \U0001f389 [x] = :");
        assert_eq!(unescape(&escaped), text);
        assert_eq!(unescape(r"\ \x \xg1 \u12 \U99999999 \"), r"\ \x \xg1 \u12 \U99999999 \");
        assert_eq!(unescape(r"\xé"), r"\xé");
    }

    #[test]
    fn sections() {
        let old = "[other]\nitem0 = x\n\n[mine]\nitem0 = old\n\n[last]\nA: b\n\n";
        let texts: Vec<String> = (0..11).map(|i| format!("text {i}\n[mine]")).collect();
        let new = write_history(old, "mine", &texts);
        assert!(new.starts_with("[other]\nitem0 = x\n\n[last]\nA: b\n\n[mine]\nitem0 = text 0\\n"));
        let read = read_history(&new, "mine");
        assert_eq!(read.len(), 11);
        assert_eq!(read[..3], [&texts[0], &texts[1], &texts[10]].map(String::clone));
        assert_eq!(read_history(&new, "last"), ["b"]);
        assert!(read_history(&new, "none").is_empty());
    }

    #[test]
    fn first_lines() {
        assert_eq!(first_line("a b\r\nc"), "a b");
        assert_eq!(first_line("\n"), "");
        assert_eq!(first_line("a\u{2028}b"), "a");
    }
}
