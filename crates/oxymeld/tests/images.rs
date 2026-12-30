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

//! Compares image comparisons with those of the original (see images.py), and tests the actions.

mod common;

use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk::glib::translate::IntoGlib;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use oxymeld::imagediff::{files_are_images, ImageDiff};
use oxymeld::melddoc::{DocWindow, MeldDocExt};
use oxymeld::{settings, style};
use std::cell::RefCell;
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Files with images and others
fn create_files(dir: &Path) -> Vec<String> {
    std::fs::create_dir_all(dir.join("sub é")).unwrap();
    let pixbuf = Pixbuf::new(Colorspace::Rgb, false, 8, 40, 30).unwrap();
    pixbuf.fill(0xff8000ff);
    let mut files = Vec::new();
    for kind in ["png", "jpeg", "bmp", "ico", "tiff", "webp", "avif"] {
        let path = dir.join(format!("image.{kind}"));
        pixbuf.savev(&path, kind, &[]).unwrap();
        files.push(path);
    }
    let png = std::fs::read(&files[0]).unwrap();
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'/>";
    for (name, data) in [
        ("sub é/image.png", &png[..]),
        ("no extension", &png),
        ("wrong.txt", &png),
        ("broken.png", &png[..60]),
        ("empty.png", b""),
        ("text.png", b"only text\n"),
        ("text.txt", b"only text\n"),
        ("i.svg", svg),
        ("i.ppm", b"P3 2 1 255 1 2 3 4 5 6\n"),
        ("i.gif", b"GIF89a\x01\0\x01\0\0\0\0;"),
    ] {
        std::fs::write(dir.join(name), data).unwrap();
        files.push(dir.join(name));
    }
    files.push(dir.join("missing.png"));
    files.push(dir.to_owned());
    files.push(PathBuf::new());
    files.iter().map(|f| f.to_str().unwrap().to_owned()).collect()
}

fn describe(names: &[&str]) -> String {
    let out = Rc::new(RefCell::new(String::new()));
    let file = |name: &&str| (!name.is_empty()).then(|| gio::File::for_path(name));
    let files: Vec<_> = names.iter().map(file).collect();
    let _ = writeln!(out.borrow_mut(), "images {}", files_are_images(&files) as i32);
    let doc = ImageDiff::new(files.len());
    let log = |signal: &str, show: fn(&[glib::Value]) -> String| {
        let out = out.clone();
        doc.connect_local(signal, false, move |args| {
            let _ = writeln!(out.borrow_mut(), "{}", show(args));
            None
        });
    };
    log("label-changed", |args| {
        let tooltip: String = args[2].get().unwrap();
        format!("label {} | {}", args[1].get::<String>().unwrap(), tooltip.replace('\n', "|"))
    });
    log("close", |args| format!("closed {}", args[1].get::<i32>().unwrap()));
    log("tab-state-changed", |args| {
        format!("state {} {}", args[1].get::<i32>().unwrap(), args[2].get::<i32>().unwrap())
    });
    doc.set_files(&files);
    for (event_box, image) in event_boxes(&doc) {
        let kind = image.storage_type().to_value();
        let kind = glib::EnumValue::from_value(&kind).unwrap().1.nick().to_owned();
        let (width, height) = (image.preferred_width().1, image.preferred_height().1);
        let visible = (event_box.get_visible() as i32, image.get_visible() as i32);
        let _ = writeln!(out.borrow_mut(), "{} {} {kind} {width} {height}", visible.0, visible.1);
    }
    let response = doc.implementation().on_delete_event();
    let _ = writeln!(out.borrow_mut(), "{}", response.into_glib());
    out.take()
}

fn event_boxes(doc: &ImageDiff) -> Vec<(gtk::EventBox, gtk::Image)> {
    fn find(widget: &gtk::Widget, found: &mut Vec<(gtk::EventBox, gtk::Image)>) {
        if let Some(event_box) = widget.downcast_ref::<gtk::EventBox>() {
            found.push((event_box.clone(), event_box.child().and_downcast().unwrap()));
        } else if let Some(container) = widget.downcast_ref::<gtk::Container>() {
            container.children().iter().for_each(|c| find(c, found));
        }
    }
    let mut found = Vec::new();
    find(doc.upcast_ref(), &mut found);
    found.sort_by_key(|(event_box, _)| event_box.buildable_name());
    found
}

struct Window(gtk::Window);

impl DocWindow for Window {
    fn widget(&self) -> gtk::Widget {
        self.0.clone().upcast()
    }
    fn set_filter_visibility(&self, text: bool, folder: bool, vc: bool) {
        assert!(!text && !folder && !vc);
    }
    fn set_conflict_visibility(&self, visible: bool) {
        assert!(!visible);
    }
}

fn wait_until(mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "timeout");
        gtk::main_iteration_do(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The actions work on the image that has the focus.
fn test_actions(dir: &Path, files: &[&str]) {
    let log = dir.join("log");
    let script = dir.join("viewer");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nprintf '%s ' \"$@\" >'{0}.new'\nmv '{0}.new' '{0}'\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    std::fs::create_dir_all(home.join(".local/share/applications")).unwrap();
    std::fs::create_dir_all(home.join(".config")).unwrap();
    std::fs::write(
        home.join(".local/share/applications/viewer.desktop"),
        format!("[Desktop Entry]\nType=Application\nName=viewer\nExec=\"{}\" %f\nMimeType=image/png;inode/directory;\n", script.display()),
    )
    .unwrap();
    std::fs::write(
        home.join(".config/mimeapps.list"),
        "[Default Applications]\nimage/png=viewer.desktop\ninode/directory=viewer.desktop\n",
    )
    .unwrap();

    let window = Window(gtk::Window::new(gtk::WindowType::Toplevel));
    let doc = ImageDiff::new(files.len());
    doc.set_files(&files.iter().map(|f| Some(gio::File::for_path(f))).collect::<Vec<_>>());
    window.0.add(&doc);
    doc.container_switch_in(&window);
    window.0.show();
    let group = &doc.implementation().base().unwrap().view_action_group;
    let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);

    // Without a focus the actions do nothing.
    window.0.set_focus(None::<&gtk::Widget>);
    clipboard.set_text("unchanged");
    group.activate_action("copy-full-path", None);
    assert_eq!(clipboard.wait_for_text().as_deref(), Some("unchanged"));
    for ((event_box, _), file) in event_boxes(&doc).iter().zip(files) {
        event_box.grab_focus();
        group.activate_action("copy-full-path", None);
        assert_eq!(clipboard.wait_for_text().as_deref(), Some(*file));
        for (action, expected) in
            [("open-external", Path::new(file)), ("open-folder", Path::new(file).parent().unwrap())]
        {
            group.activate_action(action, None);
            wait_until(|| log.exists());
            assert_eq!(std::fs::read_to_string(&log).unwrap(), format!("{} ", expected.display()));
            std::fs::remove_file(&log).unwrap();
        }
    }
    let weak = doc.downgrade();
    doc.container_switch_out(&window);
    window.0.remove(&doc);
    drop(doc);
    wait_until(|| weak.upgrade().is_none());
}

fn main() {
    common::init();
    let source = env!("CARGO_MANIFEST_DIR");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("images");
    let _ = std::fs::remove_dir_all(&dir);
    let files = create_files(&dir);
    let mut cases: Vec<Vec<&str>> = Vec::new();
    for (i, a) in files.iter().enumerate() {
        cases.extend(files.iter().map(|b| vec![a.as_str(), b]));
        cases.extend((0..3).map(|k| {
            vec![a.as_str(), &files[(i + k) % files.len()], &files[(i * k) % files.len()]]
        }));
    }
    // The original fails for comparisons without any file, but also does not use images then.
    cases.retain(|c| c.iter().any(|f| !f.is_empty()));
    let mut python = Command::new("python3")
        .args(["-B", &format!("{source}/tests/images.py")])
        .arg(format!("{source}/../../reference/meld-3.24.1"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = python.stdin.take().unwrap();
    let text = cases.iter().map(|c| c.join("\t") + "\n").collect::<String>();
    let writer = std::thread::spawn(move || input.write_all(text.as_bytes()).unwrap());
    let output = python.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success());
    let expected = String::from_utf8(output.stdout).unwrap();

    oxymeld::register_resources().unwrap();
    style::add_search_path();
    settings::create_settings().unwrap();
    let mut got = String::new();
    let mut images = 0;
    for case in &cases {
        let text = describe(case);
        images += text.starts_with("images 1") as i32;
        got += &text;
        let expected = expected.get(got.len() - text.len()..got.len());
        assert_eq!(Some(text.as_str()), expected, "{case:?}");
    }
    assert_eq!(got.len(), expected.len());
    assert!(!files_are_images(&[None, None]));
    test_actions(&dir, &[&files[0], files[7].as_str()]);
    println!("{} comparisons equal, {images} of images", cases.len());
}
