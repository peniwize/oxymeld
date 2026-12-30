//! A port of `meld/menuhelpers.py`.

use gtk::gio;
use gtk::prelude::*;

/// Replace the section of `menu` that has the same `id` attribute as `section`.
///
/// Returns whether there is one.
pub fn replace_menu_section(menu: &gio::Menu, section: &gio::MenuItem) -> bool {
    let id = section.attribute_value("id", None);
    let same_id = |i: &i32| id.is_some() && menu.item_attribute_value(*i, "id", None) == id;
    let Some(index) = (0..menu.n_items()).find(same_id) else { return false };
    menu.remove(index);
    menu.insert_item(index, section);
    true
}
