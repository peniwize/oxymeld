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

//! Compiles the resources (UI definitions, style sheet, icons) into the program.

use std::path::Path;
use std::process::Command;

fn main() {
    windows_resources();
    let dir = Path::new("resources");
    let manifest = dir.join("oxymeld.gresource.xml");
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("oxymeld.gresource");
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

    // What an installed Oxymeld has in `share/oxymeld`, for running it from the build directory.
    let share = target.with_file_name("share");
    let styles = share.join("styles");
    std::fs::create_dir_all(&styles).unwrap();
    for name in ["meld-base", "meld-dark"] {
        let source = format!("data/styles/{name}.style-scheme.xml.in");
        println!("cargo:rerun-if-changed={source}");
        std::fs::copy(&source, styles.join(format!("{name}.style-scheme.xml"))).unwrap();
    }
    // Translations, for the same purpose; gettext is not needed for anything else here.
    let languages = std::fs::read_to_string("data/po/LINGUAS").unwrap();
    println!("cargo:rerun-if-changed=data/po");
    for language in languages.split_whitespace() {
        let folder = share.join("locale").join(language).join("LC_MESSAGES");
        std::fs::create_dir_all(&folder).unwrap();
        let mut msgfmt = Command::new("msgfmt");
        msgfmt.arg("-o").arg(folder.join("oxymeld.mo")).arg(format!("data/po/{language}.po"));
        if msgfmt.status().is_err() {
            println!(
                "cargo:warning=msgfmt (gettext) not found; no translations when not installed"
            );
            break;
        }
    }
    let schema = "io.github.peniwize.Oxymeld.gschema.xml";
    println!("cargo:rerun-if-changed=data/{schema}");
    std::fs::copy(format!("data/{schema}"), share.join(schema)).unwrap();
    let status = Command::new("glib-compile-schemas").arg("--strict").arg(&share).status();
    assert!(status.expect("glib-compile-schemas is needed").success());
}

/// The icon, the version and the manifest of the program, as Windows shows and uses them
fn windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    println!("cargo:rerun-if-changed=data/windows");
    let out = std::env::var("OUT_DIR").unwrap();
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let numbers = version.replace('.', ",");
    let script = format!(
        r#"1 ICON "data/windows/oxymeld.ico"
1 24 "data/windows/oxymeld.manifest"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "The Oxymeld authors"
      VALUE "FileDescription", "Oxymeld"
      VALUE "FileVersion", "{version}"
      VALUE "LegalCopyright", "The Meld and Oxymeld authors, GPL-2.0-or-later"
      VALUE "OriginalFilename", "oxymeld.exe"
      VALUE "ProductName", "Oxymeld"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let source = format!("{out}/oxymeld.rc");
    let object = format!("{out}/oxymeld-rc.o");
    std::fs::write(&source, script).unwrap();
    match Command::new("windres").args([&source, &object]).status() {
        Ok(status) => {
            assert!(status.success(), "windres failed");
            println!("cargo:rustc-link-arg-bins={object}");
        }
        // Checking the source on another system does not need it.
        Err(_) => println!("cargo:warning=windres not found; the program gets no icon"),
    }
}
