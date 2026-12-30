//! Placeholder; will be a port of `meld/vcview.py`.  The public interface is final.

use crate::melddoc::{DocBase, DocImpl, MeldDoc, MeldDocExt};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::glib;
use std::path::Path;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct VcView {
        pub base: DocBase,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for VcView {
        const NAME: &'static str = "VcView";
        type Type = super::VcView;
        type ParentType = gtk::Box;
        type Interfaces = (MeldDoc,);

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            class.set_css_name("meld-vc-view");
        }
    }

    impl ObjectImpl for VcView {}
    impl WidgetImpl for VcView {}
    impl ContainerImpl for VcView {}
    impl BoxImpl for VcView {}

    impl DocImpl for VcView {
        fn base(&self) -> Option<&DocBase> {
            Some(&self.base)
        }

        fn on_delete_event(&self) -> gtk::ResponseType {
            self.obj().emit_closed(0);
            gtk::ResponseType::Ok
        }
    }
}

glib::wrapper! {
    pub struct VcView(ObjectSubclass<imp::VcView>)
        @extends gtk::Box, gtk::Container, gtk::Widget,
        @implements MeldDoc, gtk::Buildable, gtk::Orientable;
}

impl Default for VcView {
    fn default() -> Self {
        Self::new()
    }
}

impl VcView {
    pub fn new() -> Self {
        let doc: Self = glib::Object::new();
        doc.show();
        doc
    }

    pub fn set_location(&self, _location: Option<&Path>) {}

    /// Read the states of all files again.
    pub fn refresh_vc_state(&self) {}

    /// Compare a file with its version in the repository.
    pub fn run_diff(&self, _path: &Path) {}

    /// Whether conflicts can be marked as resolved.
    pub fn can_resolve(&self) -> bool {
        false
    }

    /// Mark the conflict in a file as resolved.
    pub fn resolve(&self, _path: &Path) {}

    /// Open a comparison for each changed file.  Runs as a task.
    pub fn auto_compare(&self) {}
}
