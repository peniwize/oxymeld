//! A port of `meld/ui/util.py`.

use gtk::gio;
use gtk::prelude::*;

/// Register the shortcuts given in a menu, as GtkApplication does for its own menus.
pub fn extract_accels_from_menu(model: &impl IsA<gio::MenuModel>, app: &impl IsA<gtk::Application>) {
    for i in 0..model.n_items() {
        let attribute = |name| {
            model.item_attribute_value(i, name, None).and_then(|v| v.get::<String>())
        };
        if let (Some(accel), Some(action)) = (attribute("accel"), attribute("action")) {
            app.set_accels_for_action(&action, &[&accel]);
        }
        for link in ["section", "submenu"] {
            if let Some(submodel) = model.item_link(i, link) {
                extract_accels_from_menu(&submodel, app);
            }
        }
    }
}
