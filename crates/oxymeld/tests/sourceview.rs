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

//! Draws the views in various states, and compares the colours with those of the original.
//!
//! GTK 4 draws text in another way and gives lines another height, so the pictures cannot be
//! equal.  The colours of the background and of the lines around changes must be.

mod common;

use adw::prelude::*;
use common::run_events;
use gtk::{gdk, glib};
use oxymeld::sourceview::{MeldSourceMap, MeldSourceView};
use oxymeld::{settings, style};
use oxymeld_core::matchers::myers::{DiffChunk, Tag};
use sourceview5::prelude::*;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;
use std::rc::Rc;

/// The colours of a widget
struct Picture {
    widget: gtk::Widget,
    pixels: Vec<u8>,
    stride: usize,
}

impl Picture {
    fn new(widget: &gtk::Widget, file: &Path) -> Self {
        let (width, height) = (widget.width(), widget.height());
        let snapshot = gtk::Snapshot::new();
        let paintable = gtk::WidgetPaintable::new(Some(widget));
        paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
        let node = snapshot.to_node().unwrap();
        let area = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
        let texture =
            widget.native().unwrap().renderer().unwrap().render_texture(&node, Some(&area));
        texture.save_to_png(file).unwrap();
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (pixels, stride) = downloader.download_bytes();
        Picture { widget: widget.clone(), pixels: pixels.to_vec(), stride }
    }

    /// The colour at a place in the coordinates of a buffer
    fn at(&self, view: &gtk::TextView, x: i32, y: i32) -> String {
        let (x, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, x, y);
        let point = gtk::graphene::Point::new(x as f32 + 0.5, y as f32 + 0.5);
        let point = view.compute_point(&self.widget, &point).unwrap();
        let start = point.y() as usize * self.stride + point.x() as usize * 4;
        let [r, g, b] = self.pixels[start..start + 3] else { unreachable!() };
        format!("{r} {g} {b}")
    }
}

/// The colours at some places of each line that is completely visible.
fn dump(log: &mut String, name: &str, picture: &Picture, view: &gtk::TextView) {
    let shown = view.visible_rect();
    let buffer = view.buffer();
    for line in 0..buffer.line_count() {
        let mut iter = buffer.iter_at_line(line).unwrap();
        let (y, height) = view.line_yrange(&iter);
        if y < shown.y() || y + height > shown.y() + shown.height() || height == 0 {
            continue;
        }
        let mut show = |place: &str, x, y| {
            let _ = writeln!(log, "colour {name} {line} {place} {}", picture.at(view, x, y));
        };
        let mut end = iter;
        end.forward_to_line_end();
        let right = shown.x() + shown.width() - 2;
        for (place, x) in [("left", shown.x() + 1), ("right", right)] {
            if place == "right" && view.iter_location(&end).x() >= right {
                continue; // There can be a letter.
            }
            show(&format!("{place}-top"), x, y);
            show(place, x, y + height / 2);
            show(&format!("{place}-bottom"), x, y + height - 1);
        }
        iter.forward_find_char(|c| c == '\t', None);
        let place = view.iter_location(&iter);
        if place.width() > 0 && place.x() > shown.x() {
            show("tab", place.x() + place.width() / 2, y + 2);
        }
    }
}

/// The map shows changed lines in the same colours as the view, below its small text.
fn check_map(picture: &Picture, view: &gtk::TextView, map: &gtk::TextView) {
    let middle = |view: &gtk::TextView, line, part| {
        let (y, height) = view.line_yrange(&view.buffer().iter_at_line(line).unwrap());
        assert!(height > 1, "line {line}");
        y + height - part * height / 2
    };
    let (shown, map_shown) = (view.visible_rect(), map.visible_rect());
    let mut checked = 0;
    // The view has another colour for the current change, which is that in the lines 1 and 2.
    for line in [7, 10] {
        let y = middle(view, line, 1);
        if y > shown.y() && y < shown.y() + shown.height() {
            let expected = picture.at(view, shown.x() + 1, y);
            let right = map_shown.x() + map_shown.width() - 2;
            // Between this line and the next one there is no text.
            let colour = picture.at(map, right, middle(map, line, 0) - 1);
            assert_eq!(colour, expected, "line {line} of the map");
            checked += 1;
        }
    }
    assert!(checked == 2 || shown.y() > 0 || shown.height() < 400, "{checked} lines");
}

type Colours = BTreeMap<(String, i32, String), [i32; 3]>;

/// The states and the colours in the output of one side.
fn parse(text: &str) -> (Vec<&str>, Colours) {
    let mut colours = Colours::new();
    for line in text.lines().filter_map(|line| line.strip_prefix("colour ")) {
        let words: Vec<_> = line.split(' ').collect();
        let number = |i: usize| words[i].parse::<i32>().unwrap();
        let key = (words[0].to_owned(), number(1), words[2].to_owned());
        colours.insert(key, [number(3), number(4), number(5)]);
    }
    (text.lines().filter(|line| line.starts_with("state ")).collect(), colours)
}

fn main() {
    common::init();
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("sourceview");
    std::fs::create_dir_all(&out).unwrap();
    // One after the other: only one of the windows can have the focus.
    let python = std::process::Command::new("python3")
        .args(["-B", &format!("{manifest_dir}/tests/sourceview.py")])
        .arg(format!("{manifest_dir}/../../reference/meld-3.24.1"))
        .arg(&out)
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
    // Neither scroll bars nor the cursor at the places whose colours are compared
    view.set_cursor_visible(false);
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&view)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::External)
        .build();
    let map: MeldSourceMap = glib::Object::new();
    map.set_view(&view);
    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    hbox.append(&scrolled);
    hbox.append(&map);
    let window = adw::Window::builder().default_width(500).default_height(400).build();
    window.set_content(Some(&hbox));
    window.present();

    let mut log = String::new();
    let mut shot = |name: &str| {
        run_events(400);
        let mode = view.wrap_mode().to_value();
        let mode = glib::EnumValue::from_value(&mode).unwrap().1;
        let python_bool = |b| if b { "True" } else { "False" };
        let _ = writeln!(
            log,
            "state {name} {} {} {} {}",
            python_bool(view.wrap_mode_bool()),
            mode.nick(),
            view.tab_width(),
            python_bool(view.is_focus()),
        );
        let picture = Picture::new(hbox.upcast_ref(), &out.join(format!("{name}.png")));
        dump(&mut log, name, &picture, view.upcast_ref());
        check_map(&picture, view.upcast_ref(), map.upcast_ref());
    };

    view.grab_focus();
    buf.place_cursor(&buf.iter_at_line(4).unwrap());
    shot("plain");
    s.set_boolean("highlight-current-line", true).unwrap();
    let mark = buf.create_mark(None, &buf.iter_at_line(6).unwrap(), true);
    view.set_syncpoints(vec![Some(mark), None]);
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
    buf.apply_tag_by_name("inline", &buf.iter_at_line(38).unwrap(), &buf.iter_at_line(39).unwrap());
    buf.apply_tag_by_name("dimmed", &buf.iter_at_line(36).unwrap(), &buf.iter_at_line(37).unwrap());
    s.set_string("custom-font", "monospace 14").unwrap();
    s.set_boolean("use-system-font", false).unwrap();
    shot("font");
    let adjustment = scrolled.vadjustment();
    adjustment.set_value(adjustment.upper());
    shot("end");

    std::fs::write(out.join("python.txt"), &expected).unwrap();
    std::fs::write(out.join("rust.txt"), &log).unwrap();
    let ((want_states, want), (states, got)) = (parse(&expected), parse(&log));
    let mut failed = 0;
    for (want, got) in want_states.iter().zip(&states).filter(|(a, b)| a != b) {
        println!("- {want}\n+ {got}");
        failed += 1;
    }
    // As many lines as possible, as the lines do not have the same height
    let common: Vec<_> = want.iter().filter_map(|(k, v)| Some((k, v, got.get(k)?))).collect();
    for ((state, line, place), want, got) in &common {
        if want.iter().zip(got.iter()).any(|(a, b)| (a - b).abs() > 2) {
            println!("{state}, line {line}, {place}: {want:?} {got:?}");
            failed += 1;
        }
    }
    println!("{} of {} colours compared", common.len(), want.len());
    if failed > 0 {
        println!("{failed} differ; see {}", out.display());
        std::process::exit(1);
    }
}
