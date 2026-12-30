// SPDX-FileCopyrightText: 2002-2009 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/preferences.py` of Meld 3.24.1.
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

//! The preferences; a port of `meld/preferences.py`.

use crate::settings::settings;
use crate::ui::listwidget::SettingsList;
use adw::prelude::*;
use glib::markup_escape_text;
use gtk::{gdk, glib, pango};
use oxymeld_core::i18n::tr;
use pyre::filters::{FilterEntry, FilterType};
use std::cell::RefCell;
use std::rc::Rc;

/// The title of a row: a label without the colon that it has beside a widget.
fn title(label: &str) -> &str {
    label.trim_end_matches([':', '：']).trim_end()
}

fn page(title: &str, icon: &str, groups: &[adw::PreferencesGroup]) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title(title).icon_name(icon).build();
    groups.iter().for_each(|group| page.add(group));
    page
}

fn group(title: &str, rows: &[&gtk::Widget]) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(markup_escape_text(title)).build();
    rows.iter().for_each(|row| group.add(*row));
    group
}

/// A row for a setting that is on or off
fn switch(label: &str, key: &str) -> adw::SwitchRow {
    let row = plain_switch(label);
    settings().bind(key, &row, "active").build();
    row
}

fn plain_switch(label: &str) -> adw::SwitchRow {
    // Labels are not valid markup.
    adw::SwitchRow::builder().title(title(label)).use_markup(false).use_underline(true).build()
}

/// A row for a setting that has one of the given values, each with the text shown for it.
///
/// If the setting has another value, that one can be chosen too.
fn combo(label: &str, key: &str, choices: Vec<(glib::Variant, String)>) -> adw::ComboRow {
    combo_row(label, key, choices, false)
}

/// As [`combo`], optionally with the chosen text below the title and not at the right
fn combo_row(
    label: &str,
    key: &str,
    mut choices: Vec<(glib::Variant, String)>,
    use_subtitle: bool,
) -> adw::ComboRow {
    let stored = settings().value(key);
    if !choices.iter().any(|(value, _)| *value == stored) {
        let text = stored.str().map_or_else(|| stored.print(false).into(), str::to_owned);
        choices.push((stored, text));
    }
    let (values, labels): (Vec<_>, Vec<_>) = choices.into_iter().unzip();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title(title(label))
        .use_markup(false)
        .use_underline(true)
        // Has no effect on a model that is there already
        .use_subtitle(use_subtitle)
        .model(&gtk::StringList::new(&labels))
        .build();
    let choices = values.clone();
    settings()
        .bind(key, &row, "selected")
        .mapping(move |value, _| {
            let position = values.iter().position(|v| v == value).map(|i| i as u32);
            // The row ignores an invalid position.
            Some(position.unwrap_or(gtk::INVALID_LIST_POSITION).to_value())
        })
        .set_mapping(move |selected, _| choices.get(selected.get::<u32>().ok()? as usize).cloned())
        .build();
    row
}

/// Let a widget be used only while a setting is on, or off.
///
/// To be called after the widget has been bound to its own setting, since that binding also
/// changes whether it can be used.
fn enable_with(key: &str, enabled: bool, widget: &impl IsA<gtk::Widget>) {
    let (settings, widget) = (settings(), widget.upcast_ref::<gtk::Widget>());
    let binding = settings.bind(key, widget, "sensitive").get_only();
    if enabled { binding } else { binding.invert_boolean() }.build();
}

fn editor_page() -> adw::PreferencesPage {
    let font_dialog = gtk::FontDialog::new();
    let font_button = gtk::FontDialogButton::builder()
        .dialog(&font_dialog)
        .use_font(true)
        .valign(gtk::Align::Center)
        .build();
    settings()
        .bind("custom-font", &font_button, "font-desc")
        .mapping(|font, _| Some(pango::FontDescription::from_string(font.str()?).to_value()))
        .set_mapping(|font, _| {
            Some(font.get::<pango::FontDescription>().ok()?.to_str().to_variant())
        })
        .build();
    let font = adw::ActionRow::builder()
        .title(title(&tr("_Editor font:")))
        .use_markup(false)
        .use_underline(true)
        .activatable_widget(&font_button)
        .build();
    font.add_suffix(&font_button);
    enable_with("use-system-font", false, &font);

    let tab_width = adw::SpinRow::with_range(1.0, 8.0, 1.0);
    tab_width.set_title(title(&tr("_Tab width:")));
    tab_width.set_use_underline(true);
    settings().bind("indent-width", &tab_width, "value").build();

    let [wrap, wrap_words] = wrap_mode();

    let manager = sourceview5::StyleSchemeManager::default();
    let schemes = manager.scheme_ids().into_iter();
    let schemes = schemes.filter_map(|id| Some((id.to_variant(), manager.scheme(&id)?.name())));
    let schemes = schemes.map(|(id, name)| (id, name.into())).collect();

    let editor_command = adw::EntryRow::builder()
        .title(title(&tr("Edito_r command:")))
        .use_markup(false)
        .use_underline(true)
        .build();
    settings().bind("custom-editor-command", &editor_command, "text").build();
    enable_with("use-system-editor", false, &editor_command);

    let maps = [
        ("chunkmap", tr("Simple change map")),
        ("compact-sourcemap", tr("Compact source map")),
        ("full-sourcemap", tr("Full source map")),
    ];
    let maps = maps.map(|(value, label)| (value.to_variant(), label)).into();
    page(
        &tr("Editor"),
        "document-edit-symbolic",
        &[
            group(
                &tr("Font"),
                &[
                    switch(&tr("_Use the system fixed width font"), "use-system-font").upcast_ref(),
                    font.upcast_ref(),
                ],
            ),
            group(
                &tr("Display"),
                &[
                    tab_width.upcast_ref(),
                    switch(&tr("_Insert spaces instead of tabs"), "insert-spaces-instead-of-tabs")
                        .upcast_ref(),
                    wrap.upcast_ref(),
                    wrap_words.upcast_ref(),
                    switch(&tr("Highlight _current line"), "highlight-current-line").upcast_ref(),
                    switch(&tr("Show _line numbers"), "show-line-numbers").upcast_ref(),
                    switch(&tr("Show w_hitespace"), "enable-space-drawer").upcast_ref(),
                    switch(&tr("Prefer dark theme"), "prefer-dark-theme").upcast_ref(),
                    switch(&tr("Use s_yntax highlighting"), "highlight-syntax").upcast_ref(),
                    combo(&tr("Syntax highlighting color scheme:"), "style-scheme", schemes)
                        .upcast_ref(),
                ],
            ),
            group(
                &tr("Code Overview"),
                &[
                    switch(&tr("Show overview map"), "show-overview-map").upcast_ref(),
                    combo(&tr("Overview map style:"), "overview-map-style", maps).upcast_ref(),
                ],
            ),
            group(
                &tr("External Editor"),
                &[
                    switch(&tr("Use _default system editor"), "use-system-editor").upcast_ref(),
                    editor_command.upcast_ref(),
                ],
            ),
        ],
    )
}

/// Two rows for one setting
fn wrap_mode() -> [adw::SwitchRow; 2] {
    /// Meaning of the values of the setting
    const NONE: i32 = 0;
    const CHAR: i32 = 1;
    const WORD: i32 = 2;
    const KEY: &str = "wrap-mode";

    let wrap = plain_switch(&tr("Enable text _wrapping"));
    let words = plain_switch(&tr("Do not _split words over two lines"));
    wrap.bind_property("active", &words, "sensitive").sync_create().build();
    let mode = settings().enum_(KEY);
    wrap.set_active(mode != NONE);
    words.set_active(mode == WORD);
    let weak = (wrap.downgrade(), words.downgrade());
    let store = move |_: &adw::SwitchRow| {
        let (Some(wrap), Some(words)) = (weak.0.upgrade(), weak.1.upgrade()) else { return };
        let mode = match (wrap.is_active(), words.is_active()) {
            (false, _) => NONE,
            (true, false) => CHAR,
            (true, true) => WORD,
        };
        if let Err(error) = settings().set_enum(KEY, mode) {
            glib::g_warning!("oxymeld", "Cannot change the setting {KEY}: {error}");
        }
    };
    wrap.connect_active_notify(store.clone());
    words.connect_active_notify(store);
    [wrap, words]
}

fn folder_page() -> adw::PreferencesPage {
    let shallow = "folder-shallow-comparison";
    let resolutions = [
        (1, tr("1ns (ext4)")),
        (100, tr("100ns (NTFS)")),
        (1_000_000_000, tr("1s (ext2/ext3)")),
        (2_000_000_000, tr("2s (VFAT)")),
        (-1, tr("Ignore timestamp")),
    ];
    let resolutions = resolutions.map(|(value, label)| (value.to_variant(), label)).into();
    let filter = switch(&tr("Apply text filters during folder comparisons"), "folder-filter-text");
    filter.set_subtitle(&tr(
        "Note: enabling text filters may make comparing large files much slower",
    ));
    filter.set_subtitle_lines(0);
    enable_with(shallow, false, &filter);
    page(
        &tr("Folder Comparisons"),
        "folder-symbolic",
        &[
            group(
                &tr("Shallow Comparison"),
                &[
                    switch(&tr("C_ompare files based only on size and timestamp"), shallow)
                        .upcast_ref(),
                    combo(&tr("_Timestamp resolution:"), "folder-time-resolution", resolutions)
                        .upcast_ref(),
                    filter.upcast_ref(),
                ],
            ),
            group(
                &tr("Symbolic Links"),
                &[switch(&tr("Ignore symbolic links"), "folder-ignore-symlinks").upcast_ref()],
            ),
            group(&tr("Visible Columns"), &[column_list().upcast_ref()]),
        ],
    )
}

/// The list of the columns of folder comparisons
fn column_list() -> SettingsList {
    const KEY: &str = "folder-columns";
    let stored = settings().value(KEY).get::<Vec<(String, bool)>>().unwrap_or_default();
    // The last one counts if a name is there twice.
    let position = |name: &str| stored.iter().rposition(|(n, _)| n == name);
    let mut columns = [
        ("size", tr("Size")),
        ("modification time", tr("Modification time")),
        ("iso-time", tr("Modification time (ISO)")),
        ("permissions", tr("Permissions")),
    ];
    // Columns that are not in the setting: hidden, at the end
    let end = stored.len();
    columns.sort_by_key(|(name, _)| position(name).unwrap_or(end));
    let list = SettingsList::new(KEY);
    for (name, label) in columns {
        let visible = position(name).is_some_and(|i| stored[i].1);
        let button = gtk::CheckButton::builder().label(label).active(visible).hexpand(true).build();
        store_when_toggled(&button, &list);
        let content = button.clone();
        list.push(&content, move || (name, button.is_active()).to_variant(), None);
    }
    list
}

fn store_when_toggled(button: &gtk::CheckButton, list: &SettingsList) {
    let weak = list.downgrade();
    button.connect_toggled(move |_| {
        if let Some(list) = weak.upgrade() {
            list.store();
        }
    });
}

fn version_control_page() -> adw::PreferencesPage {
    let margin = "vc-show-commit-margin";
    let order = [
        (false, tr("Left is remote, right is local")),
        (true, tr("Left is local, right is remote")),
    ];
    let order = order.map(|(value, label)| (value.to_variant(), label)).into();
    let merge_order = [
        ("remote-merge-local", tr("Remote, merge, local")),
        ("local-merge-remote", tr("Local, merge, remote")),
    ];
    let merge_order = merge_order.map(|(value, label)| (value.to_variant(), label)).into();

    // The texts are too long to be shown at the right.
    let order =
        combo_row(&tr("_Order when comparing file revisions:"), "vc-left-is-local", order, true);
    let merge_order =
        combo_row(&tr("Order when _merging files:"), "vc-merge-file-order", merge_order, true);

    let show_margin = gtk::Switch::builder().valign(gtk::Align::Center).build();
    settings().bind(margin, &show_margin, "active").build();
    let column = gtk::SpinButton::with_range(70.0, 120.0, 1.0);
    column.set_valign(gtk::Align::Center);
    settings().bind("vc-commit-margin", &column, "value").build();
    enable_with(margin, true, &column);
    let margin_row = adw::ActionRow::builder()
        .title(title(&tr("Show _right margin at:")))
        .use_markup(false)
        .use_underline(true)
        .activatable_widget(&show_margin)
        .build();
    margin_row.add_suffix(&column);
    margin_row.add_suffix(&show_margin);

    let break_lines = switch(
        &tr("Automatically _break lines at right margin on commit"),
        "vc-break-commit-message",
    );
    enable_with(margin, true, &break_lines);
    page(
        &tr("Version Control"),
        "vc-push-symbolic",
        &[
            group(&tr("Version Comparisons"), &[order.upcast_ref(), merge_order.upcast_ref()]),
            group(&tr("Commit Messages"), &[margin_row.upcast_ref(), break_lines.upcast_ref()]),
        ],
    )
}

/// An entry whose text is taken over when the user has finished, not with each key.  Escape
/// restores it.  Returns also the text that is valid at the moment.
fn cell(label: &str, text: &str, edited: impl Fn() + 'static) -> (gtk::Entry, Rc<RefCell<String>>) {
    let entry = gtk::Entry::builder().text(text).placeholder_text(label).build();
    entry.update_property(&[gtk::accessible::Property::Label(label)]);
    let valid = Rc::new(RefCell::new(text.to_owned()));
    let current = valid.clone();
    let finish = Rc::new(move |entry: &gtk::Entry| {
        if entry.text() != *current.borrow() {
            current.replace(entry.text().into());
            edited();
        }
    });
    let finished = finish.clone();
    entry.connect_activate(move |entry| finished(entry));
    let focus = gtk::EventControllerFocus::new();
    focus.connect_leave(move |focus| {
        if let Some(entry) = focus.widget().and_downcast::<gtk::Entry>() {
            finish(&entry);
        }
    });
    entry.add_controller(focus);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let old = valid.clone();
    keys.connect_key_pressed(move |keys, key, _, _| {
        let entry = keys.widget().and_downcast::<gtk::Entry>();
        match entry.filter(|e| key == gdk::Key::Escape && e.text() != *old.borrow()) {
            Some(entry) => {
                entry.set_text(&old.borrow());
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    });
    entry.add_controller(keys);
    (entry, valid)
}

/// Add a row for a filter.  Returns the entry with its name.
fn add_filter(
    list: &SettingsList,
    kind: FilterType,
    (label, active, pattern): (&str, bool, &str),
) -> gtk::Entry {
    let button = gtk::CheckButton::builder().active(active).tooltip_text(tr("Active")).build();
    store_when_toggled(&button, list);
    let store = || {
        let weak = list.downgrade();
        move || {
            if let Some(list) = weak.upgrade() {
                list.store();
            }
        }
    };
    let (name_entry, name) = cell(&tr("Name"), label, store());
    name_entry.set_width_chars(17);
    name_entry.set_max_width_chars(17);
    let (pattern_entry, pattern) = cell(&tr("Pattern"), pattern, store());
    pattern_entry.set_hexpand(true);
    let weak = button.downgrade();
    let show_validity = move |entry: &gtk::Entry| {
        // The original fails for a few patterns, such as `[]`, and ignores the input.
        let valid = FilterEntry::check_filter(&entry.text(), kind);
        entry.set_secondary_icon_name((!valid).then_some("dialog-warning-symbolic"));
        if let Some(button) = weak.upgrade() {
            button.set_sensitive(valid);
        }
    };
    show_validity(&pattern_entry);
    pattern_entry.connect_changed(show_validity);

    let content = gtk::Box::builder().spacing(6).hexpand(true).build();
    content.append(&button);
    content.append(&name_entry);
    content.append(&pattern_entry);
    let value = move || (&*name.borrow(), button.is_active(), &*pattern.borrow()).to_variant();
    list.push(&content, value, Some(&tr("Remove selected filter")));
    name_entry
}

/// The list of the file name filters or of the text filters
fn filter_group(
    title: &str,
    description: &str,
    key: &'static str,
    kind: FilterType,
) -> adw::PreferencesGroup {
    let list = SettingsList::new(key);
    let filters = settings().value(key).get::<Vec<(String, bool, String)>>();
    for (label, active, pattern) in filters.unwrap_or_default() {
        let filter = FilterEntry::new_from_gsetting((&label, active, &pattern), kind);
        add_filter(&list, kind, (&label, filter.active, &pattern));
    }
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(tr("Add new filter"))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    let weak = list.downgrade();
    add.connect_clicked(move |_| {
        if let Some(list) = weak.upgrade() {
            let name = add_filter(&list, kind, (&tr("label"), false, &tr("pattern")));
            list.store();
            name.grab_focus();
        }
    });
    let group = group(title, &[list.upcast_ref()]);
    group.set_description(Some(&markup_escape_text(description)));
    group.set_header_suffix(Some(&add));
    group
}

/// The dialog, which must still be presented.
pub fn dialog() -> adw::PreferencesDialog {
    let dialog = adw::PreferencesDialog::builder()
        .title(tr("Preferences"))
        .search_enabled(true)
        .content_width(960)
        .content_height(700)
        .build();
    dialog.add(&editor_page());
    dialog.add(&folder_page());
    dialog.add(&version_control_page());
    dialog.add(&page(
        &tr("File Filters"),
        "edit-find-symbolic",
        &[filter_group(
            &tr("Filename filters"),
            &tr("When performing directory comparisons, you may filter out files and directories \
                by name. Each pattern is a list of shell style wildcards separated by spaces."),
            "filename-filters",
            FilterType::Shell,
        )],
    ));
    dialog.add(&page(
        &tr("Text Filters"),
        "edit-find-replace-symbolic",
        &[
            group(
                &tr("Change trimming"),
                &[switch(
                    &tr("Trim blank line differences from the start and end of changes"),
                    "ignore-blank-lines",
                )
                .upcast_ref()],
            ),
            filter_group(
                &tr("Text filters"),
                &tr("When performing file comparisons, you may ignore certain types of changes. \
                    Each pattern here is a python regular expression which replaces matching \
                    text with the empty string before comparison is performed. If the expression \
                    contains groups, only the groups are replaced. See the user manual for more \
                    details."),
                "text-filters",
                FilterType::Regex,
            ),
        ],
    ));
    dialog
}

/// Show the preferences, unless the window shows them already.
pub fn show(parent: Option<&gtk::Window>) {
    let window = parent.and_then(|p| p.downcast_ref::<adw::ApplicationWindow>());
    let visible = window.and_then(|w| w.visible_dialog());
    if !visible.is_some_and(|d| d.is::<adw::PreferencesDialog>()) {
        dialog().present(parent);
    }
}
