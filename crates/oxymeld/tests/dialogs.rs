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

//! Operates the page for new comparisons, the dialog for patches, and those of version control.

mod common;

use adw::prelude::*;
use common::wait_until;
use gtk::{gdk, gio, glib};
use oxymeld::dirdiff::DirDiff;
use oxymeld::filediff::FileDiff;
use oxymeld::melddoc::{MeldDoc, MeldDocExt};
use oxymeld::patchdialog::PatchDialog;
use oxymeld::recent::recent_comparisons;
use oxymeld::sourceview::CommitMessageSourceView;
use oxymeld::ui::filebutton::MeldFileButton;
use oxymeld::ui::historyentry::history;
use oxymeld::ui::vcdialogs::{ask_commit, ask_push};
use oxymeld::vcview::VcView;
use oxymeld::window::MeldWindow;
use oxymeld::{misc, settings, style};
use std::cell::RefCell;
use std::future::Future;
use std::path::Path;
use std::rc::Rc;

/// The visible widgets of a type in a widget
fn find<T: IsA<gtk::Widget>>(widget: &impl IsA<gtk::Widget>) -> Vec<T> {
    let widget = widget.upcast_ref::<gtk::Widget>();
    let mut found: Vec<T> = widget.clone().downcast().into_iter().collect();
    let mut child = widget.first_child();
    while let Some(widget) = child {
        if widget.is_child_visible() && widget.get_visible() {
            found.extend(find(&widget));
        }
        child = widget.next_sibling();
    }
    found
}

/// The button with the given text, as soon as it is visible
#[track_caller]
fn button<T: IsA<gtk::Widget>>(widget: &impl IsA<gtk::Widget>, text: &str) -> T {
    let has_text = |b: &T| find::<gtk::Label>(b).iter().any(|l| l.text() == text);
    let mut button = None;
    wait_until(|| {
        button = find(widget).into_iter().find(has_text);
        button.is_some()
    });
    button.unwrap()
}

#[track_caller]
fn click(widget: &impl IsA<gtk::Widget>, text: &str) {
    button::<gtk::Button>(widget, text).emit_clicked();
}

/// Drop a file on a widget, through the target of the window, which gets it from GTK.
fn drop_file(window: &MeldWindow, widget: &impl IsA<gtk::Widget>, file: &Path) {
    let place = || {
        let (width, height) = (widget.width() as f32, widget.height() as f32);
        let middle = gtk::graphene::Point::new(width / 2.0, height / 2.0);
        let point = widget.compute_point(window, &middle).unwrap();
        (f64::from(point.x()), f64::from(point.y()))
    };
    let widget = widget.upcast_ref::<gtk::Widget>();
    wait_until(|| {
        let (x, y) = place();
        let picked = window.pick(x, y, gtk::PickFlags::DEFAULT);
        picked.is_some_and(|w| w == *widget || w.is_ancestor(widget))
    });
    let (x, y) = place();
    let controllers = window.observe_controllers();
    let mut targets = controllers.iter::<glib::Object>().flatten();
    let target = targets.find_map(|c| c.downcast::<gtk::DropTarget>().ok()).unwrap();
    let files =
        glib::BoxedValue(gdk::FileList::from_array(&[gio::File::for_path(file)]).to_value());
    assert!(target.emit_by_name::<bool>("drop", &[&files, &x, &y]));
}

fn text(doc: &FileDiff, pane: usize) -> String {
    let buffer = doc.buffer(pane);
    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).into()
}

fn num_panes(doc: &FileDiff) -> usize {
    doc.implementation().base().unwrap().num_panes.get()
}

fn current_diff(window: &MeldWindow) -> FileDiff {
    window.current_page().and_downcast().expect("a comparison of files")
}

/// Compare folders, and one with its repository, and find that in the list of recent ones.
fn folder_comparisons(window: &MeldWindow, files: &[std::path::PathBuf; 3]) {
    let folder = files[0].parent().unwrap();
    for (kind, count, expected) in
        [("Folder", 2, DirDiff::static_type()), ("Version control", 1, VcView::static_type())]
    {
        let page = window.append_new_comparison();
        button::<gtk::ToggleButton>(&page, kind).set_active(true);
        let choosers = find::<MeldFileButton>(&page);
        drop_file(window, &choosers[0], &files[0]);
        assert!(choosers[0].file().is_none(), "a file is no folder");
        for chooser in &choosers[..count] {
            drop_file(window, chooser, folder);
        }
        click(&page, "Compare");
        let doc = window.current_page().unwrap();
        assert_eq!(doc.type_(), expected);
        let comparison = doc.implementation().comparison().unwrap();
        let paths: Vec<_> = comparison.1.iter().flatten().filter_map(|f| f.path()).collect();
        assert_eq!(paths, vec![folder; count]);
        wait_until(|| window.pages().len() == 2);

        let (_, uri) = recent_comparisons().names().into_iter().next().unwrap();
        let (kind, files) = recent_comparisons().read(&uri).unwrap();
        assert!(kind == comparison.0 && files.len() == count, "{kind:?}");
        let again = window.append_recent(&uri).unwrap();
        assert_eq!(again.type_(), expected);
        for doc in [doc, again] {
            glib::MainContext::default().block_on(doc.implementation().on_delete_event());
        }
        wait_until(|| window.pages().len() == 1);
    }
}

fn new_comparisons(window: &MeldWindow, files: &[std::path::PathBuf; 3]) {
    let page = window.append_new_comparison();
    let created = Rc::new(RefCell::new(Vec::new()));
    let log = created.clone();
    page.connect_local("diff-created", false, move |args| {
        log.borrow_mut().push(args[1].get::<MeldDoc>().unwrap());
        None
    });
    let is_sensitive = |text| button::<gtk::Button>(&page, text).is_sensitive();
    assert!(!is_sensitive("Compare") && !is_sensitive("Blank comparison"));
    button::<gtk::ToggleButton>(&page, "Version control").set_active(true);
    assert!(is_sensitive("Compare") && !is_sensitive("Blank comparison"));
    assert_eq!(find::<MeldFileButton>(&page).len(), 1);
    button::<gtk::ToggleButton>(&page, "Folder").set_active(true);
    button::<MeldFileButton>(&page, "Select Second Folder");
    button::<gtk::ToggleButton>(&page, "File").set_active(true);
    assert!(is_sensitive("Compare") && is_sensitive("Blank comparison"));

    let choosers = find::<MeldFileButton>(&page);
    assert_eq!(choosers.len(), 3);
    drop_file(window, &choosers[0], files[0].parent().unwrap());
    assert!(choosers[0].file().is_none(), "a folder is no file");
    for (chooser, file) in choosers.iter().zip(files).take(2) {
        drop_file(window, chooser, file);
        assert_eq!(chooser.file().and_then(|f| f.path()).as_ref(), Some(file));
        button::<MeldFileButton>(&page, file.file_name().unwrap().to_str().unwrap());
    }
    assert!(!choosers[2].is_sensitive());
    button::<gtk::CheckButton>(&page, "3-way comparison").set_active(true);
    assert!(choosers[2].is_sensitive());
    drop_file(window, &choosers[2], &files[2]);

    click(&page, "Compare");
    // The page is replaced.
    let doc = current_diff(window);
    assert_eq!(num_panes(&doc), 3);
    wait_until(|| window.pages().len() == 1);
    assert_eq!(*created.borrow(), [doc.clone().upcast::<MeldDoc>()]);
    // At the end the loader removes the last line end.
    let shows =
        |pane, file: &Path| text(&doc, pane) + "\n" == std::fs::read_to_string(file).unwrap();
    wait_until(|| (0..3).all(|pane| shows(pane, &files[pane])));

    // A file dropped on a pane replaces that one.
    drop_file(window, doc.view(0), &files[1]);
    wait_until(|| shows(0, &files[1]));
    drop_file(window, doc.view(0), &files[0]);
    wait_until(|| shows(0, &files[0]));

    folder_comparisons(window, files);

    let page = window.append_new_comparison();
    button::<gtk::ToggleButton>(&page, "File").set_active(true);
    click(&page, "Blank comparison");
    let blank = current_diff(window);
    assert_eq!(num_panes(&blank), 2);
    wait_until(|| window.pages().len() == 2);
    assert_eq!(text(&blank, 0), "");
    window.show_page(&doc);
}

fn patches(window: &MeldWindow) {
    let doc = current_diff(window);
    let show = || {
        let dialog = PatchDialog::new(&doc);
        dialog.show();
        let shown = window.visible_dialog().and_downcast::<PatchDialog>();
        assert_eq!(shown.as_ref(), Some(&dialog));
        wait_until(|| !find::<sourceview5::View>(&dialog).is_empty());
        dialog
    };
    let patch = |dialog: &PatchDialog| {
        let buffer = find::<sourceview5::View>(dialog)[0].buffer();
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string()
    };
    let dialog = show();
    assert_eq!(patch(&dialog), "--- a.txt\n+++ b.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n");
    button::<gtk::CheckButton>(&dialog, "Reverse patch direction").set_active(true);
    assert_eq!(patch(&dialog), "--- b.txt\n+++ a.txt\n@@ -1,3 +1,3 @@\n one\n-2\n+two\n three\n");
    button::<gtk::CheckButton>(&dialog, "Middle and right panes").set_active(true);
    let expected = "--- c.txt\n+++ b.txt\n@@ -1,4 +1,3 @@\n one\n-two\n+2\n three\n-4\n";
    assert_eq!(patch(&dialog), expected);
    click(&dialog, "Copy to Clipboard");
    let clipboard = window.clipboard().read_text_future();
    let copied = glib::MainContext::default().block_on(clipboard).unwrap();
    assert_eq!(copied.as_deref(), Some(expected));
    wait_until(|| window.visible_dialog().is_none());

    click(&show(), "Cancel");
    wait_until(|| window.visible_dialog().is_none());
}

/// Start asking the user.  The result is there when the dialog has been closed.
fn start<T: 'static>(future: impl Future<Output = T> + 'static) -> Rc<RefCell<Option<T>>> {
    let result = Rc::new(RefCell::new(None));
    let answer = result.clone();
    misc::spawn(async move {
        let value = future.await;
        answer.replace(Some(value));
    });
    result
}

fn version_control(window: &MeldWindow) {
    let commit = |prefill: Option<&'static str>, message: Option<&str>, answer: &str| {
        let parent = window.clone();
        let result =
            start(async move { ask_commit(&parent, "(in /r)\n\tsome file", prefill).await });
        wait_until(|| window.visible_dialog().is_some());
        let dialog = window.visible_dialog().unwrap();
        wait_until(|| !find::<CommitMessageSourceView>(&dialog).is_empty());
        let files = find::<gtk::Label>(&dialog);
        assert!(files.iter().any(|l| l.text() == "(in /r)\n\tsome file"));
        let view = find::<CommitMessageSourceView>(&dialog).remove(0);
        let buffer = view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        assert_eq!(text, prefill.unwrap_or_default());
        let logs = find::<gtk::MenuButton>(&dialog).remove(0);
        assert_eq!(logs.is_sensitive(), !history("commit-messages").is_empty());
        if let Some(message) = message {
            buffer.set_text(message);
        }
        click(&dialog, answer);
        wait_until(|| result.borrow().is_some());
        wait_until(|| window.visible_dialog().is_none());
        result.take().unwrap()
    };
    assert_eq!(commit(None, Some("no"), "Cancel"), None);
    assert!(history("commit-messages").is_empty());
    // Even an empty message is accepted, but not remembered.
    assert_eq!(commit(None, None, "Commit").as_deref(), Some(""));
    assert_eq!(commit(Some("A merge\n"), None, "Commit").as_deref(), Some("A merge\n"));

    let settings = settings::settings();
    settings.set_boolean("vc-break-commit-message", true).unwrap();
    settings.set_int("vc-commit-margin", 70).unwrap();
    let long = "word ".repeat(20);
    let lines = [["word"; 14].join(" "), ["word"; 6].join(" ")].join("\n");
    let broken = format!("{lines}\n\nend");
    let message = format!("{}\n\nend", long.trim());
    assert_eq!(commit(None, Some(&message), "Commit").as_deref(), Some(&*broken));
    // Without a margin the lines are left as they are.
    settings.set_boolean("vc-show-commit-margin", false).unwrap();
    assert_eq!(commit(None, Some(&message), "Commit").as_deref(), Some(&*message));
    assert_eq!(history("commit-messages"), [&*message, &broken, "A merge\n"]);

    for (answer, expected) in [("Cancel", false), ("Push commits", true)] {
        let parent = window.clone();
        let result = start(async move { ask_push(&parent).await });
        wait_until(|| window.visible_dialog().is_some());
        click(&window.visible_dialog().unwrap(), answer);
        wait_until(|| result.borrow().is_some());
        assert_eq!(result.take(), Some(expected));
        wait_until(|| window.visible_dialog().is_none());
    }
}

fn main() {
    common::init();
    gtk::Settings::default().unwrap().set_gtk_enable_animations(false);
    oxymeld::register_resources().unwrap();
    style::add_search_path();
    settings::create_settings().unwrap();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("dialogs");
    std::fs::create_dir_all(&dir).unwrap();
    let files = ["a.txt", "b.txt", "c.txt"].map(|name| dir.join(name));
    let texts = ["one\ntwo\nthree\n", "one\n2\nthree\n", "one\ntwo\nthree\n4\n"];
    for (file, text) in files.iter().zip(texts) {
        std::fs::write(file, text).unwrap();
    }
    let window = MeldWindow::default();
    window.present();
    new_comparisons(&window, &files);
    patches(&window);
    version_control(&window);

    // GTK shows the overview of the keys from this resource.
    let path = format!("{}/gtk/help-overlay.ui", oxymeld::conf::RESOURCE_BASE);
    let overview =
        gtk::Builder::from_resource(&path).object::<gtk::ShortcutsWindow>("help_overlay");
    assert!(overview.is_some());
    println!("dialogs: ok");
}
