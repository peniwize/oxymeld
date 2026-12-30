//! Compiles the resources (UI definitions, style sheet, icons) into the program.

use std::path::Path;
use std::process::Command;

fn main() {
    let dir = Path::new("resources");
    let manifest = dir.join("meld.gresource.xml");
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("meld.gresource");
    let run = |args: &[&str]| {
        let out = Command::new("glib-compile-resources")
            .args(args)
            .args(["--sourcedir=resources", "--sourcedir=data/icons/hicolor"])
            .arg(&manifest)
            .output()
            .expect("glib-compile-resources (from the GLib development package) is needed");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    run(&[&format!("--target={}", target.display())]);
    println!("cargo:rerun-if-changed={}", manifest.display());
    for file in run(&["--generate-dependencies"]).lines() {
        println!("cargo:rerun-if-changed={file}");
    }

    // What an installed Meld has in `share/meld`, for running it from the build directory.
    let share = target.with_file_name("share");
    let styles = share.join("styles");
    std::fs::create_dir_all(&styles).unwrap();
    for name in ["meld-base", "meld-dark"] {
        let source = format!("data/styles/{name}.style-scheme.xml.in");
        println!("cargo:rerun-if-changed={source}");
        std::fs::copy(&source, styles.join(format!("{name}.style-scheme.xml"))).unwrap();
    }
    let schema = "org.gnome.Meld.gschema.xml";
    println!("cargo:rerun-if-changed=data/{schema}");
    std::fs::copy(format!("data/{schema}"), share.join(schema)).unwrap();
    let status = Command::new("glib-compile-schemas").arg("--strict").arg(&share).status();
    assert!(status.expect("glib-compile-schemas is needed").success());
}
