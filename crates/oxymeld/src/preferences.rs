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
use crate::template::{self, TemplateCallbacks};
use crate::ui::listwidget::{EditableList, ListParts};
use glib::subclass::InitializingObject;
use glib::value::FromValue;
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, CompositeTemplate};
use oxymeld_core::i18n::tr;
use pyre::filters::{FilterEntry, FilterType};
use sourceview4::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};

/// Call `f` whenever the contents of the list change.
fn connect_model_changes<T: IsA<gtk::Widget>>(list: &T, model: &gtk::ListStore, f: fn(&T)) {
    for signal in ["row-changed", "row-deleted", "row-inserted", "rows-reordered"] {
        let weak = list.downgrade();
        model.connect_local(signal, false, move |_| {
            f(&weak.upgrade()?);
            None
        });
    }
}

/// Reads all rows.  None while a row is incomplete, as when one is moved with the mouse.
fn rows<T>(
    model: &gtk::ListStore,
    read: impl Fn(&gtk::ListStore, &gtk::TreeIter) -> Option<T>,
) -> Option<Vec<T>> {
    let mut rows = Vec::new();
    let mut complete = true;
    model.foreach(|_, _, iter| {
        match read(model, iter) {
            Some(row) => rows.push(row),
            None => complete = false,
        }
        !complete
    });
    complete.then_some(rows)
}

fn cell<T: for<'a> FromValue<'a> + 'static>(
    model: &impl IsA<gtk::TreeModel>,
    iter: &gtk::TreeIter,
    column: i32,
) -> Option<T> {
    model.value(iter, column).get::<T>().ok()
}

fn store(key: &str, value: glib::Variant) {
    if let Err(error) = settings().set_value(key, &value) {
        glib::g_warning!("oxymeld", "Cannot change the setting {key}: {error}");
    }
}

mod filter_list {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/filter-list.ui")]
    pub struct FilterList {
        #[template_child]
        pub treeview: TemplateChild<gtk::TreeView>,
        #[template_child]
        pub remove: TemplateChild<gtk::ToolButton>,
        #[template_child]
        pub move_up: TemplateChild<gtk::ToolButton>,
        #[template_child]
        pub move_down: TemplateChild<gtk::ToolButton>,
        #[template_child]
        pub pattern_column: TemplateChild<gtk::TreeViewColumn>,
        #[template_child]
        pub validity_renderer: TemplateChild<gtk::CellRendererPixbuf>,
        /// The kind of the filters and the name of their setting
        pub kind: OnceCell<(FilterType, &'static str)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FilterList {
        const NAME: &'static str = "FilterList";
        type Type = super::FilterList;
        type ParentType = gtk::Box;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for FilterList {}
    impl WidgetImpl for FilterList {}
    impl ContainerImpl for FilterList {}
    impl BoxImpl for FilterList {}

    impl TemplateCallbacks for FilterList {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            let obj = self.obj();
            let model = obj.model()?;
            let row = || model.iter_from_string(args[1].get().ok()?);
            match handler {
                "on_add_clicked" => {
                    let (label, pattern) = (tr("label"), tr("pattern"));
                    let entry: [(u32, &dyn ToValue); 4] =
                        [(0, &label), (1, &false), (2, &pattern), (3, &true)];
                    model.insert_with_values(None, &entry);
                }
                "on_remove_clicked" => obj.remove_selected_entry(),
                "on_move_up_clicked" => obj.move_selected_entry(-1),
                "on_move_down_clicked" => obj.move_selected_entry(1),
                "on_name_edited" => model.set_value(&row()?, 0, &args[2]),
                "on_cellrenderertoggle_toggled" => {
                    let renderer: gtk::CellRendererToggle = args[0].get().ok()?;
                    model.set_value(&row()?, 1, &(!renderer.is_active()).to_value());
                }
                "on_pattern_edited" => {
                    let (row, text) = (row()?, args[2].get::<&str>().ok()?);
                    // The original fails for a few patterns, such as `[]`, and ignores the input.
                    let valid = FilterEntry::check_filter(text, self.kind.get()?.0);
                    model.set_value(&row, 2, &args[2]);
                    model.set_value(&row, 3, &valid.to_value());
                }
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }
}

glib::wrapper! {
    /// The list of the file name filters or of the text filters.
    pub struct FilterList(ObjectSubclass<filter_list::FilterList>)
        @extends gtk::Box, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Orientable;
}

impl EditableList for FilterList {
    fn parts(&self) -> ListParts {
        let imp = self.imp();
        ListParts {
            treeview: imp.treeview.get(),
            remove: imp.remove.get(),
            move_up: imp.move_up.get(),
            move_down: imp.move_down.get(),
        }
    }
}

impl FilterList {
    pub fn new(filter_type: FilterType, key: &'static str) -> Self {
        let list: Self = glib::Object::new();
        let imp = list.imp();
        let _ = imp.kind.set((filter_type, key));
        let renderer = imp.validity_renderer.get();
        gtk::prelude::TreeViewColumnExt::set_cell_data_func(
            &imp.pattern_column.get(),
            &renderer,
            Some(Box::new(|_, renderer, model, iter| {
                let valid = cell::<bool>(model, iter, 3).unwrap_or(false);
                let icon = (!valid).then_some("dialog-warning-symbolic");
                renderer.set_property("icon-name", icon);
            })),
        );
        let Some(model) = list.model() else { return list };
        let filters = settings().value(key).get::<Vec<(String, bool, String)>>();
        for (label, active, pattern) in filters.unwrap_or_default() {
            let filter = FilterEntry::new_from_gsetting((&label, active, &pattern), filter_type);
            let valid = filter.filter.is_some();
            let row: [(u32, &dyn ToValue); 4] =
                [(0, &label), (1, &filter.active), (2, &pattern), (3, &valid)];
            model.insert_with_values(None, &row);
        }
        connect_model_changes(&list, &model, Self::update_setting);
        list.setup_sensitivity_handling();
        list
    }

    fn update_setting(&self) {
        let (Some(model), Some((_, key))) = (self.model(), self.imp().kind.get()) else { return };
        let filters: Option<Vec<(String, bool, String)>> = rows(&model, |model, iter| {
            Some((cell(model, iter, 0)?, cell(model, iter, 1)?, cell(model, iter, 2)?))
        });
        if let Some(filters) = filters {
            store(key, filters.to_variant());
        }
    }
}

mod column_list {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/column-list.ui")]
    pub struct ColumnList {
        #[template_child]
        pub treeview: TemplateChild<gtk::TreeView>,
        #[template_child]
        pub remove: TemplateChild<gtk::ToolButton>,
        #[template_child]
        pub move_up: TemplateChild<gtk::ToolButton>,
        #[template_child]
        pub move_down: TemplateChild<gtk::ToolButton>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ColumnList {
        const NAME: &'static str = "ColumnList";
        type Type = super::ColumnList;
        type ParentType = gtk::Box;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ColumnList {}
    impl WidgetImpl for ColumnList {}
    impl ContainerImpl for ColumnList {}
    impl BoxImpl for ColumnList {}

    impl TemplateCallbacks for ColumnList {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            let obj = self.obj();
            match handler {
                "on_move_up_clicked" => obj.move_selected_entry(-1),
                "on_move_down_clicked" => obj.move_selected_entry(1),
                "on_cellrenderertoggle_toggled" => {
                    let renderer: gtk::CellRendererToggle = args[0].get().ok()?;
                    let model = obj.model()?;
                    let row = model.iter_from_string(args[1].get().ok()?)?;
                    model.set_value(&row, 0, &(!renderer.is_active()).to_value());
                }
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }
}

glib::wrapper! {
    /// The list of the columns of folder comparisons.
    pub struct ColumnList(ObjectSubclass<column_list::ColumnList>)
        @extends gtk::Box, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Orientable;
}

impl EditableList for ColumnList {
    fn parts(&self) -> ListParts {
        let imp = self.imp();
        ListParts {
            treeview: imp.treeview.get(),
            remove: imp.remove.get(),
            move_up: imp.move_up.get(),
            move_down: imp.move_down.get(),
        }
    }
}

impl Default for ColumnList {
    fn default() -> Self {
        let list: Self = glib::Object::new();
        let Some(model) = list.model() else { return list };
        let stored = settings().value(Self::KEY).get::<Vec<(String, bool)>>().unwrap_or_default();
        // The last one counts if a name is there twice.
        let position = |name: &str| stored.iter().rposition(|(n, _)| n == name);
        let mut columns = [
            ("size", tr("Size")),
            ("modification time", tr("Modification time")),
            ("iso-time", tr("Modification time (ISO)")),
            ("permissions", tr("Permissions")),
        ];
        // Columns that are not in the setting: hidden, at the end
        let end = columns.len();
        columns.sort_by_key(|(name, _)| position(name).unwrap_or(end));
        for (name, label) in &columns {
            let visible = position(name).is_some_and(|i| stored[i].1);
            let row: [(u32, &dyn ToValue); 3] = [(0, &visible), (1, name), (2, label)];
            model.insert_with_values(None, &row);
        }
        connect_model_changes(&list, &model, Self::update_setting);
        list.setup_sensitivity_handling();
        list
    }
}

impl ColumnList {
    const KEY: &'static str = "folder-columns";

    fn update_setting(&self) {
        let Some(model) = self.model() else { return };
        let columns: Option<Vec<(String, bool)>> =
            rows(&model, |model, iter| Some((cell(model, iter, 1)?, cell(model, iter, 0)?)));
        if let Some(columns) = columns {
            store(Self::KEY, columns.to_variant());
        }
    }
}

/// Select the row that has the value of the setting, or else the first one.
fn select_value<T: for<'a> FromValue<'a> + PartialEq + 'static>(combo: &gtk::ComboBox) {
    let Some(model) = combo.model() else { return };
    let column: i32 = combo.property("gsettings-column");
    let value: T = combo.property("gsettings-value");
    let mut index = 0;
    model.foreach(|model, path, iter| {
        let found = cell::<T>(model, iter, column).is_some_and(|v| v == value);
        if found {
            index = path.indices()[0];
        }
        found
    });
    if combo.active() != Some(index as u32) {
        combo.set_active(Some(index as u32));
    }
}

fn store_selection(combo: &gtk::ComboBox) {
    if let (Some(model), Some(iter)) = (combo.model(), combo.active_iter()) {
        let column = combo.property("gsettings-column");
        combo.set_property_from_value("gsettings-value", &model.value(&iter, column));
    }
}

/// Defines a combo box for a setting of the given type.
macro_rules! gsettings_combo_box {
    ($name:ident, $module:ident, $type:ty) => {
        mod $module {
            use super::*;

            #[derive(Default, Properties)]
            #[properties(wrapper_type = super::$name)]
            pub struct $name {
                /// The column of the model that contains the values
                #[property(get, set)]
                gsettings_column: Cell<i32>,
                #[property(get, set)]
                gsettings_value: RefCell<$type>,
            }

            #[glib::object_subclass]
            impl ObjectSubclass for $name {
                const NAME: &'static str = stringify!($name);
                type Type = super::$name;
                type ParentType = gtk::ComboBox;

                fn class_init(class: &mut Self::Class) {
                    crate::subclass::keep_style_path::<Self>(class);
                }
            }

            #[glib::derived_properties]
            impl ObjectImpl for $name {
                fn constructed(&self) {
                    self.parent_constructed();
                    let obj = self.obj();
                    obj.connect_gsettings_value_notify(|o| select_value::<$type>(o.upcast_ref()));
                    obj.connect_active_notify(|o| store_selection(o.upcast_ref()));
                }
            }
            impl WidgetImpl for $name {}
            impl ContainerImpl for $name {}
            impl BinImpl for $name {}
            crate::subclassable!($name: gtk::ComboBox);
        }

        glib::wrapper! {
            pub struct $name(ObjectSubclass<$module::$name>)
                @extends gtk::ComboBox, gtk::Bin, gtk::Container, gtk::Widget,
                @implements gtk::Buildable, gtk::CellLayout, gtk::CellEditable;
        }
    };
}

gsettings_combo_box!(GSettingsIntComboBox, int_combo_box, i32);
gsettings_combo_box!(GSettingsBoolComboBox, bool_combo_box, bool);
gsettings_combo_box!(GSettingsStringComboBox, string_combo_box, String);

/// Meaning of the values of the setting `wrap-mode`
const WRAP_NONE: i32 = 0;
const WRAP_CHAR: i32 = 1;
const WRAP_WORD: i32 = 2;

mod dialog {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/preferences.ui")]
    pub struct PreferencesDialog {
        #[template_child]
        pub checkbutton_break_commit_lines: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_default_font: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_folder_filter_text: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_highlight_current_line: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_ignore_blank_lines: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_ignore_symlinks: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_prefer_dark_theme: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_shallow_compare: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_show_commit_margin: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_show_line_numbers: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_show_overview_map: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_show_whitespace: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_spaces_instead_of_tabs: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_use_syntax_highlighting: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_wrap_text: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub checkbutton_wrap_word: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub column_list_vbox: TemplateChild<gtk::Box>,
        #[template_child]
        pub combo_file_order: TemplateChild<GSettingsBoolComboBox>,
        #[template_child]
        pub combo_merge_order: TemplateChild<GSettingsStringComboBox>,
        #[template_child]
        pub combo_overview_map: TemplateChild<GSettingsStringComboBox>,
        #[template_child]
        pub combo_timestamp: TemplateChild<GSettingsIntComboBox>,
        #[template_child]
        pub combobox_style_scheme: TemplateChild<GSettingsStringComboBox>,
        #[template_child]
        pub custom_edit_command_entry: TemplateChild<gtk::Entry>,
        #[template_child]
        pub file_filters_vbox: TemplateChild<gtk::Box>,
        #[template_child]
        pub fontpicker: TemplateChild<gtk::FontButton>,
        #[template_child]
        pub spinbutton_commit_margin: TemplateChild<gtk::SpinButton>,
        #[template_child]
        pub spinbutton_tabsize: TemplateChild<gtk::SpinButton>,
        #[template_child]
        pub syntaxschemestore: TemplateChild<gtk::ListStore>,
        #[template_child]
        pub system_editor_checkbutton: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub text_filters_vbox: TemplateChild<gtk::Box>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PreferencesDialog {
        const NAME: &'static str = "PreferencesDialog";
        type Type = super::PreferencesDialog;
        type ParentType = gtk::Dialog;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            GSettingsIntComboBox::ensure_type();
            GSettingsBoolComboBox::ensure_type();
            GSettingsStringComboBox::ensure_type();
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for PreferencesDialog {}
    impl WidgetImpl for PreferencesDialog {}
    impl ContainerImpl for PreferencesDialog {}
    impl BinImpl for PreferencesDialog {}
    impl WindowImpl for PreferencesDialog {}
    impl DialogImpl for PreferencesDialog {}

    impl TemplateCallbacks for PreferencesDialog {
        fn callback(&self, handler: &str, _: &[glib::Value]) -> Option<glib::Value> {
            match handler {
                "on_checkbutton_wrap_text_toggled" => {
                    let mode = if !self.checkbutton_wrap_text.is_active() {
                        WRAP_NONE
                    } else if self.checkbutton_wrap_word.is_active() {
                        WRAP_WORD
                    } else {
                        WRAP_CHAR
                    };
                    if let Err(error) = settings().set_enum("wrap-mode", mode) {
                        glib::g_warning!("oxymeld", "Cannot change the setting wrap-mode: {error}");
                    }
                }
                // Nothing uses the dialog after this.
                "on_response" => unsafe { self.obj().destroy() },
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }

    impl PreferencesDialog {
        pub fn set_up(&self) {
            let settings = settings();
            let bind = |key: &str, widget: &gtk::Widget, property: &str| {
                settings.bind(key, widget, property).flags(gio::SettingsBindFlags::DEFAULT).build();
            };
            for (key, button) in [
                ("use-system-font", &self.checkbutton_default_font),
                ("insert-spaces-instead-of-tabs", &self.checkbutton_spaces_instead_of_tabs),
                ("highlight-current-line", &self.checkbutton_highlight_current_line),
                ("show-line-numbers", &self.checkbutton_show_line_numbers),
                ("prefer-dark-theme", &self.checkbutton_prefer_dark_theme),
                ("highlight-syntax", &self.checkbutton_use_syntax_highlighting),
                ("enable-space-drawer", &self.checkbutton_show_whitespace),
                ("use-system-editor", &self.system_editor_checkbutton),
                ("folder-shallow-comparison", &self.checkbutton_shallow_compare),
                ("folder-filter-text", &self.checkbutton_folder_filter_text),
                ("folder-ignore-symlinks", &self.checkbutton_ignore_symlinks),
                ("vc-show-commit-margin", &self.checkbutton_show_commit_margin),
                ("show-overview-map", &self.checkbutton_show_overview_map),
                ("vc-break-commit-message", &self.checkbutton_break_commit_lines),
                ("ignore-blank-lines", &self.checkbutton_ignore_blank_lines),
            ] {
                bind(key, button.upcast_ref(), "active");
            }
            bind("custom-font", self.fontpicker.upcast_ref(), "font");
            bind("indent-width", self.spinbutton_tabsize.upcast_ref(), "value");
            bind("vc-commit-margin", self.spinbutton_commit_margin.upcast_ref(), "value");
            bind("custom-editor-command", self.custom_edit_command_entry.upcast_ref(), "text");
            // Sensitivity bindings must come after value bindings, or the key writability in
            // gsettings overrides manual sensitivity setting.
            let margin = "vc-show-commit-margin";
            bind(margin, self.spinbutton_commit_margin.upcast_ref(), "sensitive");
            bind(margin, self.checkbutton_break_commit_lines.upcast_ref(), "sensitive");
            let inverted: [(&str, &gtk::Widget); 3] = [
                ("use-system-editor", self.custom_edit_command_entry.upcast_ref()),
                ("use-system-font", self.fontpicker.upcast_ref()),
                ("folder-shallow-comparison", self.checkbutton_folder_filter_text.upcast_ref()),
            ];
            for (key, widget) in inverted {
                settings.bind(key, widget, "sensitive").invert_boolean().build();
            }

            self.checkbutton_wrap_text
                .bind_property("active", &*self.checkbutton_wrap_word, "sensitive")
                .build();
            let wrap_mode = settings.enum_("wrap-mode");
            self.checkbutton_wrap_text.set_active(wrap_mode != WRAP_NONE);
            self.checkbutton_wrap_word.set_active(wrap_mode == WRAP_WORD);

            let filters = FilterList::new(FilterType::Shell, "filename-filters");
            self.file_filters_vbox.pack_start(&filters, true, true, 0);
            let filters = FilterList::new(FilterType::Regex, "text-filters");
            self.text_filters_vbox.pack_start(&filters, true, true, 0);
            self.column_list_vbox.pack_start(&ColumnList::default(), true, true, 0);

            let value = "gsettings-value";
            bind("folder-time-resolution", self.combo_timestamp.upcast_ref(), value);
            bind("vc-left-is-local", self.combo_file_order.upcast_ref(), value);
            bind("overview-map-style", self.combo_overview_map.upcast_ref(), value);
            bind("vc-merge-file-order", self.combo_merge_order.upcast_ref(), value);

            if let Some(manager) = sourceview4::StyleSchemeManager::default() {
                for id in manager.scheme_ids() {
                    let Some(scheme) = manager.scheme(&id) else { continue };
                    let row: [(u32, &dyn ToValue); 2] = [(0, &id), (1, &scheme.name())];
                    self.syntaxschemestore.insert_with_values(None, &row);
                }
            }
            bind("style-scheme", self.combobox_style_scheme.upcast_ref(), value);
        }
    }
}

glib::wrapper! {
    pub struct PreferencesDialog(ObjectSubclass<dialog::PreferencesDialog>)
        @extends gtk::Dialog, gtk::Window, gtk::Bin, gtk::Container, gtk::Widget,
        @implements gtk::Buildable;
}

impl PreferencesDialog {
    pub fn new(parent: Option<&gtk::Window>) -> Self {
        let dialog: Self = glib::Object::builder().property("transient-for", parent).build();
        dialog.imp().set_up();
        dialog.show();
        dialog
    }
}
