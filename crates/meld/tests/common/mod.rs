/// Initialise GTK on a virtual display, never on the display of the user.
pub fn init() {
    if std::env::var_os("MELD_HEADLESS").is_none() || gtk::init().is_err() {
        eprintln!("Run the GUI tests with tools/test.sh meld");
        std::process::exit(1);
    }
}
