//! The back end for folders without version control

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::{ospath, process, Core, Plugin, Result, Vc};

#[derive(Clone)]
pub struct Null(Core);

impl Null {
    pub fn new(path: &Path) -> Result<Self> {
        Plugin::Null.new_core(path).map(Null)
    }
}

impl Vc for Null {
    fn plugin(&self) -> Plugin {
        Plugin::Null
    }
    fn boxed_clone(&self) -> Box<dyn Vc> {
        Box::new(self.clone())
    }
    fn core(&self) -> &Core {
        &self.0
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.0
    }
    fn update_states(&mut self, _path: &OsStr) -> Result<()> {
        Ok(())
    }

    fn get_path_for_repo_file(&self, path: &Path, _commit: Option<&str>) -> Result<PathBuf> {
        let suffix = ospath::extension(path.as_os_str());
        Ok(process::copy_to_temp(path, &suffix)?)
    }
}
