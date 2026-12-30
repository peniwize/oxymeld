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

use common::wait_until;
use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib};
use oxymeld::imagediff::{files_are_images, ImageDiff};
use oxymeld::melddoc::{CloseResult, MeldDocExt};
use oxymeld::{settings, style};
use std::cell::RefCell;
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;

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
    for pane in panes(&doc) {
        let image = pane.child().and_downcast::<gtk::Picture>().and_then(|p| p.paintable());
        let text = match image {
            Some(image) => format!("{} {}", image.intrinsic_width(), image.intrinsic_height()),
            None => "missing".to_owned(),
        };
        let _ = writeln!(out.borrow_mut(), "{text}");
    }
    let closed = glib::MainContext::default().block_on(doc.implementation().on_delete_event());
    assert_eq!(closed, CloseResult::Closed);
    out.take()
}

/// The widgets that can have the focus and contain the images
fn panes(doc: &ImageDiff) -> Vec<gtk::Overlay> {
    doc.imp().panes.borrow().clone()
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

    let window = gtk::Window::new();
    let doc = ImageDiff::new(files.len());
    doc.set_files(&files.iter().map(|f| Some(gio::File::for_path(f))).collect::<Vec<_>>());
    window.set_child(Some(&doc));
    let group = doc.implementation().base().unwrap().view_action_group.clone();
    let clipboard = window.clipboard();
    let copied = || {
        let text = clipboard.read_text_future();
        glib::MainContext::default().block_on(text).unwrap().unwrap()
    };

    // Before a pane has had the focus the actions do nothing.
    assert!(!group.is_action_enabled("copy-full-path"));
    clipboard.set_text("unchanged");
    group.activate_action("copy-full-path", None);
    assert_eq!(copied(), "unchanged");
    window.present();
    wait_until(|| window.is_active());
    for (pane, file) in panes(&doc).iter().zip(files) {
        assert!(pane.grab_focus());
        group.activate_action("copy-full-path", None);
        assert_eq!(copied(), *file);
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
    drop(doc);
    window.set_child(None::<&gtk::Widget>);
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
