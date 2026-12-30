# SPDX-FileCopyrightText: 2026 The Oxymeld authors
# SPDX-License-Identifier: GPL-2.0-or-later
#
# This file is part of Oxymeld.
#
# This program is free software; you can redistribute it and/or modify it under the terms of the GNU General
# Public License as published by the Free Software Foundation; either version 2 of the License, or (at your
# option) any later version.
#
# This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the
# implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU General Public License
# for more details.
#
# You should have received a copy of the GNU General Public License along with this program.  If not, see
# <https://www.gnu.org/licenses/>.

"""The original Meld with nothing changed but its name, for comparing texts and pictures.

`program()` returns the path of a copy of the installed `/usr/bin/meld`, as target/original/bin/oxymeld.  It calls itself
Oxymeld, uses the resources of `reference` and the translations of this project with the new name, and runs the
installed Python modules.  `python3 original.py` creates it and prints the path.
"""
import fcntl
import os
import pathlib
import re
import shutil
import subprocess

top = pathlib.Path(__file__).resolve().parents[1]
ID = "io.github.peniwize.Oxymeld"
REFERENCE = top / "reference/meld-3.24.1"
PO = top / "crates/oxymeld/data/po"
START = "import meld.conf  # noqa: E402\n"
TRANSLATE = "_ = meld.conf._ = trans.gettext\n"


def renamed(text):
    return re.sub(r"\bMeld\b", "Oxymeld", re.sub(r"\ba Meld\b", "an Oxymeld", text))


def program():
    out = top / "target/original"
    out.mkdir(parents=True, exist_ok=True)
    result = out / "bin/oxymeld"
    with open(out / "lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        sources = [__file__, "/usr/bin/meld", *PO.glob("*.po")]
        if not result.exists() or result.stat().st_mtime < max(os.stat(s).st_mtime for s in sources):
            create(out, result)
    return str(result)


def create(out, result):
    for old in ("bin", "share", "resources"):
        shutil.rmtree(out / old, ignore_errors=True)
    shutil.copytree(REFERENCE / "meld/resources", out / "resources")
    for ui in (out / "resources").rglob("*.ui"):
        ui.write_text(re.sub(r'(translatable="yes"[^>]*>)([^<]*)', lambda m: m[1] + renamed(m[2]), ui.read_text()))
    # The icon is that of Oxymeld as well, since it is shown in title bars.
    manifest = out / "resources/meld.gresource.xml"
    manifest.write_text(manifest.read_text().replace("apps/org.gnome.Meld.svg", f"apps/{ID}.svg"))
    (out / "share/meld").mkdir(parents=True)
    subprocess.run(["glib-compile-resources", f"--target={out}/share/meld/{ID}.gresource",
                    f"--sourcedir={out}/resources", f"--sourcedir={REFERENCE}/data/icons/hicolor",
                    f"--sourcedir={top}/crates/oxymeld/data/icons/hicolor",
                    manifest], check=True)
    (out / "share/meld/styles").symlink_to("/usr/share/meld/styles")
    for language in (PO / "LINGUAS").read_text().split():
        folder = out / "share/locale" / language / "LC_MESSAGES"
        folder.mkdir(parents=True)
        subprocess.run(["msgfmt", "-o", folder / "meld.mo", PO / f"{language}.po"], check=True)
    text = pathlib.Path("/usr/bin/meld").read_text()
    assert START in text and TRANSLATE in text
    text = text.replace(START, START + f"""
import sys as _sys
_sys.path.insert(0, {str(top / 'tools')!r})
from original import renamed as _renamed  # noqa: E402
del _sys.path[0]
meld.conf.APPLICATION_ID = {ID!r}
meld.conf.APPLICATION_NAME = "Oxymeld"
meld.conf.DATADIR = {str(out / 'share/meld')!r}
meld.conf.LOCALEDIR = {str(out / 'share/locale')!r}
""").replace(TRANSLATE, "_ = meld.conf._ = lambda text: trans.gettext(_renamed(text))\n")
    result.parent.mkdir()
    result.write_text(text)
    result.chmod(0o755)


if __name__ == "__main__":
    print(program())
