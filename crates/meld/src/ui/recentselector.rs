//! The list of recent comparisons; a port of `meld/ui/recentselector.py`.

use crate::recent::MIME_TYPE;
use crate::template::{self, guard, TemplateCallbacks};
use glib::ffi::gpointer;
use glib::subclass::{InitializingObject, Signal};
use glib::translate::*;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{ffi, glib, CompositeTemplate};
use std::cell::RefCell;
use std::ffi::{c_char, CStr};
use std::sync::OnceLock;

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/org/gnome/meld/ui/recent-selector.ui")]
    pub struct RecentSelector {
        #[template_child]
        pub recent_chooser: TemplateChild<gtk::RecentChooserWidget>,
        #[template_child]
        pub search_entry: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub open_button: TemplateChild<gtk::Button>,
        filter_text: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RecentSelector {
        const NAME: &'static str = "RecentSelector";
        type Type = super::RecentSelector;
        type ParentType = gtk::Grid;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RecentSelector {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("open-recent")
                    .run_first()
                    .action()
                    .param_types([String::static_type()])
                    .build()]
            })
        }
    }

    impl WidgetImpl for RecentSelector {
        fn realize(&self) {
            self.filter_text.take();
            self.update_filter();
            self.parent_realize();
        }
    }
    impl ContainerImpl for RecentSelector {}
    crate::subclassable!(RecentSelector: gtk::Grid);

    impl RecentSelector {
        /// Show only comparisons whose name contains the text of the search entry.
        fn update_filter(&self) {
            let filter = gtk::RecentFilter::new();
            let text = Box::new(self.filter_text.borrow().clone());
            unsafe {
                ffi::gtk_recent_filter_add_custom(
                    filter.to_glib_none().0,
                    ffi::GTK_RECENT_FILTER_MIME_TYPE | ffi::GTK_RECENT_FILTER_DISPLAY_NAME,
                    Some(is_shown),
                    Box::into_raw(text) as gpointer,
                    Some(drop_text),
                );
            }
            self.recent_chooser.set_filter(Some(&filter));
        }
    }

    unsafe extern "C" fn drop_text(text: gpointer) {
        drop(Box::from_raw(text as *mut String));
    }

    unsafe extern "C" fn is_shown(
        info: *const ffi::GtkRecentFilterInfo,
        text: gpointer,
    ) -> glib::ffi::gboolean {
        let string = |p: *const c_char| (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy());
        let text = &*(text as *const String);
        let is_ours = string((*info).mime_type).is_some_and(|m| m == MIME_TYPE);
        let name = string((*info).display_name).unwrap_or_default();
        guard(|| is_ours && name.to_lowercase().contains(text)).unwrap_or(false).into_glib()
    }

    impl TemplateCallbacks for RecentSelector {
        fn callback(&self, handler: &str, _: &[glib::Value]) -> Option<glib::Value> {
            let uri = || self.recent_chooser.current_uri().filter(|u| !u.is_empty());
            match handler {
                "on_filter_text_changed" => {
                    self.filter_text.replace(self.search_entry.text().to_lowercase());
                    self.update_filter();
                }
                "on_selection_changed" => self.open_button.set_sensitive(uri().is_some()),
                "on_activate" => {
                    if let Some(uri) = uri() {
                        self.obj().emit_by_name::<()>("open-recent", &[&uri]);
                    }
                    if let Some(popover) = self.obj().parent().and_downcast::<gtk::Popover>() {
                        popover.popdown();
                    }
                }
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }
}

glib::wrapper! {
    pub struct RecentSelector(ObjectSubclass<imp::RecentSelector>)
        @extends gtk::Grid, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Orientable;
}
