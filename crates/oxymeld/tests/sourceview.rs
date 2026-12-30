// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.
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

//! Draws the views in various states, and compares the pixels with those of the original.

mod common;

use gtk::gdk::prelude::*;
use gtk::glib;
use gtk::prelude::*;
use oxymeld::sourceview::{MeldSourceMap, MeldSourceView};
use oxymeld::{settings, style};
use oxymeld_core::matchers::myers::{DiffChunk, Tag};
use sourceview4::prelude::*;
use std::fmt::Write;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

fn load(dir: &Path, name: &str) -> (i32, i32, i32, Vec<u8>) {
    let p = gtk::gdk_pixbuf::Pixbuf::from_file(dir.join(format!("{name}.png"))).unwrap();
    (p.width(), p.height(), p.rowstride(), p.read_pixel_bytes().to_vec())
}

fn main() {
    common::init();
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("sourceview");
    let (want, got) = (out.join("python"), out.join("rust"));
    for dir in [&want, &got] {
        std::fs::create_dir_all(dir).unwrap();
    }
    // One after the other: only one of the windows can have the focus.
    let python = std::process::Command::new("python3")
        .args(["-B", &format!("{manifest_dir}/tests/sourceview.py")])
        .arg(format!("{manifest_dir}/../../reference/meld-3.24.1"))
        .arg(&want)
        .output()
        .unwrap();
    assert!(python.status.success(), "{}", String::from_utf8_lossy(&python.stderr));
    let expected = String::from_utf8(python.stdout).unwrap();

    style::add_search_path();
    settings::create_settings().unwrap();
    let s = settings::settings();
    gtk::Settings::default().unwrap().set_gtk_cursor_blink(false);
    let view: MeldSourceView = glib::Object::new();
    let chunks = [
        DiffChunk::new(Tag::Replace, 1, 3, 1, 2),
        DiffChunk::new(Tag::Insert, 5, 5, 4, 6),
        DiffChunk::new(Tag::Delete, 7, 8, 8, 8),
        DiffChunk::new(Tag::Conflict, 10, 12, 10, 11),
        DiffChunk::new(Tag::Replace, 38, 40, 38, 40),
    ];
    let overlapping = move |first: i32, last: i32| {
        let (first, last) = (i64::from(first), i64::from(last));
        let overlaps = |c: &&DiffChunk| c.end_a >= first && c.start_a <= last;
        chunks.iter().filter(overlaps).copied().collect()
    };
    view.set_chunks(Rc::new(overlapping), Rc::new(|c| c.start_a == 1));
    let buf = view.meld_buffer();
    let text: String =
        (0..40).map(|i| format!("line {i}\tä {}\n", "long text ".repeat(i % 13))).collect();
    buf.set_text(&text);
    let scrolled = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scrolled.add(&view);
    let map: MeldSourceMap = glib::Object::new();
    map.set_view(&view);
    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    hbox.pack_start(&scrolled, true, true, 0);
    hbox.pack_start(&map, false, false, 0);
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.add(&hbox);
    window.resize(500, 400);
    window.show_all();

    let mut log = String::new();
    let mut shot = |name: &str| {
        let end = Instant::now() + Duration::from_millis(400);
        while Instant::now() < end {
            gtk::main_iteration_do(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        let pixbuf = window.window().unwrap().pixbuf(0, 0, 500, 400).unwrap();
        pixbuf.savev(got.join(format!("{name}.png")), "png", &[]).unwrap();
        let mode =
            glib::EnumValue::from_value(&view.wrap_mode().to_value()).unwrap().1.nick().to_owned();
        let python_bool = |b| if b { "True" } else { "False" };
        let _ = writeln!(
            log,
            "{name} {} {} {} {mode} {} {} {}",
            view.bottom_margin(),
            view.line_height(),
            python_bool(view.wrap_mode_bool()),
            view.tab_width(),
            python_bool(view.is_focus()),
            map.allocated_width(),
        );
    };

    view.grab_focus();
    buf.place_cursor(&buf.iter_at_line(4));
    shot("plain");
    s.set_boolean("highlight-current-line", true).unwrap();
    let mark = buf.create_mark(None, &buf.iter_at_line(6), true);
    view.set_syncpoints(vec![mark, None]);
    view.queue_draw();
    shot("line");
    s.set_enum("wrap-mode", 2).unwrap();
    s.set_int("indent-width", 3).unwrap();
    s.set_boolean("enable-space-drawer", true).unwrap();
    shot("wrap");
    view.set_wrap_mode_bool(false);
    shot("nowrap");
    view.set_wrap_mode_bool(true);
    map.set_compact_view(true);
    s.set_string("style-scheme", "meld-dark").unwrap();
    s.set_boolean("prefer-dark-theme", true).unwrap();
    shot("dark");
    view.set_overscroll_num_lines(9);
    buf.apply_tag_by_name("inline", &buf.iter_at_line(38), &buf.iter_at_line(39));
    buf.apply_tag_by_name("dimmed", &buf.iter_at_line(36), &buf.iter_at_line(37));
    s.set_string("custom-font", "monospace 14").unwrap();
    s.set_boolean("use-system-font", false).unwrap();
    shot("font");
    let adjustment = scrolled.vadjustment();
    adjustment.set_value(adjustment.upper());
    shot("end");

    let mut failed = log != expected;
    if failed {
        eprintln!("expected:\n{expected}\ngot:\n{log}");
    }
    let names: Vec<_> = log.lines().filter_map(|l| l.split(' ').next()).collect();
    let mut previous = None;
    for name in &names {
        let (a, b) = (load(&want, name), load(&got, name));
        let differing = a.3.iter().zip(&b.3).filter(|(a, b)| a != b).count();
        if (a.0, a.1, a.2, a.3.len()) != (b.0, b.1, b.2, b.3.len()) || differing > 0 {
            failed = true;
            eprintln!("{name}: {differing} of {} bytes differ, see {}", a.3.len(), out.display());
        }
        // Each step has to change something, or the comparison would say nothing about it.
        assert_ne!(previous.as_ref(), Some(&a.3), "{name} looks like the state before it");
        previous = Some(a.3);
    }
    assert!(!failed, "the views differ");
    println!("{} images equal", names.len());
}
