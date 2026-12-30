//! Comparison with the Python module in a translated environment
//!
//! This is a separate program because the locale belongs to the process.

mod common;

use std::os::unix::ffi::OsStrExt;

use common::Repo;

#[test]
fn german() {
    let catalogue = std::path::Path::new("/usr/share/locale/de/LC_MESSAGES/meld.mo");
    let repo = Repo::new("german");
    std::env::set_var("LC_ALL", "de_DE.UTF-8");
    if !catalogue.exists() || !meld_core::i18n::init("/usr/share/locale".as_ref()) {
        eprintln!("skipped: no German translation of Meld");
        return;
    }
    repo.sh(
        ".",
        r#"git init -q -b main r; cd r; echo 1 > c.txt; echo 1 > s; echo 1 > d; git add -A
        git commit -qm 1; git branch other; echo 2 > c.txt; git commit -qam 2; git branch -t up other
        git branch -u other -q; git checkout -q other; echo 3 > c.txt; git commit -qam 3
        git checkout -q main; ! git merge -q other >/dev/null 2>&1
        echo 2 >> s; git add s; chmod +x d; touch u ../$'bad\xff'; echo '*.o' > .gitignore"#,
    );
    let conflict = repo.path("r/c.txt");
    let ops = [
        op!("refresh"),
        op!("walk"),
        op!("summary"),
        op!("entry", repo.path(std::ffi::OsStr::from_bytes(b"bad\xff"))),
        op!("conflict", &conflict, "0"),
        op!("conflict", &conflict, "1"),
        op!("conflict", &conflict, "2"),
        op!("conflict", &conflict, "3"),
    ];
    let found = common::differences(&repo, "git", &repo.path("r"), &ops);
    // Python never translates this message, although there are translations.
    assert_eq!(
        found,
        [
            "-entry r/c.txt | c.txt | 9 | False | Mode%20changed%20from%20100644%20to%20000000;%20Mode%20changed%20from%20000000%20to%20100644 | <b>Konflikt</b> | 10001",
            "-entry r/d | d | 7 | False | Mode%20changed%20from%20100644%20to%20100755 | Ge%c3%a4ndert | 10001",
            "+entry r/c.txt | c.txt | 9 | False | Modus%20wechselte%20von%20100644%20zu%20000000;%20Modus%20wechselte%20von%20000000%20zu%20100644 | <b>Konflikt</b> | 10001",
            "+entry r/d | d | 7 | False | Modus%20wechselte%20von%20100644%20zu%20100755 | Ge%c3%a4ndert | 10001",
        ]
    );
}
