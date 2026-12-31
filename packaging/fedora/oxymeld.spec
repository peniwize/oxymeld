%global id io.github.peniwize.Oxymeld
# The program is stripped, and no package with debugging information is made.
%global debug_package %{nil}

Name:           oxymeld
Version:        1.2.0
Release:        1%{?dist}
Summary:        Visual diff and merge tool, compatible with Meld
# The program, with the libraries in it, and the help; see AUTHORS
License:        GPL-2.0-or-later AND BSD-2-Clause AND BSD-3-Clause AND Python-2.0.1 AND Unicode-3.0 AND CC-BY-SA-3.0 AND CC0-1.0 AND MIT AND LGPL-2.1-or-later
URL:            https://github.com/peniwize/oxymeld
Source0:        %{name}-%{version}.tar.xz
# The libraries: "cargo vendor"
Source1:        %{name}-%{version}-vendor.tar.xz

BuildRequires:  cargo >= 1.92
BuildRequires:  rust >= 1.92
BuildRequires:  gcc
BuildRequires:  gettext
BuildRequires:  itstool
BuildRequires:  glib2-devel
BuildRequires:  gtk4-devel >= 4.14
BuildRequires:  gtksourceview5-devel >= 5.12
BuildRequires:  libadwaita-devel >= 1.5
BuildRequires:  desktop-file-utils
BuildRequires:  appstream
Requires:       hicolor-icon-theme
Requires:       gsettings-desktop-schemas
Recommends:     dconf
Suggests:       git-core

%description
Oxymeld compares and merges two or three files or folders, and shows the changes
in working copies of Git, Mercurial, Subversion, Bazaar, CVS and Darcs.  It can be
used with "git difftool" and "git mergetool".

It is inspired by Meld 3.24.1, works like it, and is written in Rust to be faster
and to handle very large files.  It is an independent project, and both can be
installed at the same time.

%package meld-link
Summary:        Use Oxymeld as "meld"
BuildArch:      noarch
Requires:       %{name} >= %{version}-%{release}
Provides:       meld = 3.24.1
Conflicts:      meld

%description meld-link
This makes Oxymeld available as the command "meld", for scripts and configurations
that use this name.  It cannot be installed together with Meld.

%prep
%autosetup -a 1

%build
export RUSTFLAGS="-C link-arg=-Wl,-z,relro,-z,now -C strip=symbols"
cargo build --release --locked --offline -p oxymeld \
    --config 'source.crates-io.replace-with="vendored"' --config 'source.vendored.directory="vendor"'

%install
tools/install.sh --no-build --meld-link --prefix %{_prefix} --destdir %{buildroot}
# These are installed by %%license instead.
rm -r %{buildroot}%{_docdir}/%{name}
%find_lang %{name} --with-gnome

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/%{id}.desktop
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/%{id}.metainfo.xml

%files -f %{name}.lang
%license COPYING AUTHORS THIRD-PARTY.txt LICENSES
%doc README.md CHANGELOG.md
%{_bindir}/oxymeld
%{_datadir}/oxymeld/
%{_datadir}/applications/%{id}.desktop
%{_datadir}/glib-2.0/schemas/%{id}.gschema.xml
%{_datadir}/icons/hicolor/*/apps/%{id}*.svg
%{_datadir}/mime/packages/%{id}.xml
%{_metainfodir}/%{id}.metainfo.xml
%{_mandir}/man1/oxymeld.1*

%files meld-link
%{_bindir}/meld
%{_mandir}/man1/meld.1*

%changelog
* Wed Dec 30 2026 Matt Ervin <oxymeld@impsoftware.org> - 1.2.0-1
- Oxymeld runs on Windows and macOS, too; nothing changes on Linux

* Wed Dec 30 2026 Matt Ervin <oxymeld@impsoftware.org> - 1.1.0-1
- The user interface uses GTK 4, libadwaita and GtkSourceView 5

* Tue Dec 29 2026 Matt Ervin <oxymeld@impsoftware.org> - 1.0.0-1
- First release
