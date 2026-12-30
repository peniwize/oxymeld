#!/usr/bin/env python3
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

"""Compare both versions in a Wayland session: tools/wayland.py [SCENARIO...]

The other tools use X11.  Here Weston runs as a window in the isolated X server of tools/headless.sh, so that input
and pictures work as there, but the programs see only Wayland.  Colours may differ by 2 %, because GTK
draws the shadows of its buttons a little lighter or darker, depending on the parts that it draws at once.
Pictures are in target/compare/wayland.
"""
import concurrent.futures
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import time

import original

sys.dont_write_bytecode = True
top = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(top / "tools"))
from scenarios import FILES, prepare_repository  # noqa: E402

PROGRAMS = {"python": original.program(), "rust": os.environ.get("OXYMELD", str(top / "target/release/oxymeld"))}
TWO = ["a.py", "b.py"]
# name: arguments, scale, keys ("shot" takes a picture)
SCENARIOS = {
    "two": (TWO, 1, ["alt+Down", "alt+Down", "shot", "alt+Right", "shot", "ctrl+z", "ctrl+f", "shot"]),
    "three": ([*TWO, "c.py"], 1, ["alt+Down", "shot"]),
    "scale-2": (TWO, 2, ["alt+Down", "alt+Down", "shot", "alt+Right", "shot"]),
    "scale-2-three": ([*TWO, "c.py"], 2, ["alt+Down", "shot"]),
    "clipboard": (TWO, 1, ["alt+Down", "shift+Down", "ctrl+c", "ctrl+End", "ctrl+v", "shot"]),
    "menu": (TWO, 1, ["F10", "shot", "Escape", "shot"]),
    "new-tab": (TWO, 1, ["ctrl+n", "shot", "ctrl+w", "shot"]),
    "unsaved": (TWO, 1, ["alt+Down", "alt+Right", "ctrl+w", "shot", "Escape", "ctrl+s", "shot"]),
    "folders": (["one", "two"], 1, ["alt+Down", "shot", "Return", "shot"]),
    "folders-scale-2": (["one", "two"], 2, ["alt+Down", "shot"]),
    "vc": (["REPOSITORY"], 1, ["alt+Down", "shot", "Return", "shot"]),
}


def inside(program, out, scale, steps, *arguments):
    """Run one program; this is within headless.sh."""
    out = pathlib.Path(out)
    socket = pathlib.Path(os.environ["XDG_RUNTIME_DIR"]) / "wl-test"
    # A blinking cursor would make pictures different.  With Wayland, GTK reads this from the settings of GNOME.
    settings = pathlib.Path.home() / ".config/glib-2.0/settings"
    settings.mkdir(parents=True)
    (settings / "keyfile").write_text("[org/gnome/desktop/interface]\ncursor-blink=false\nenable-animations=false\n")
    weston = subprocess.Popen(["weston", "--backend=x11", "--renderer=pixman", "--shell=kiosk", "--no-config",
                               "--idle-time=0", f"--socket={socket.name}", "--width=1400", "--height=850",
                               f"--scale={scale}"], stdout=open(out / "weston.log", "w"), stderr=subprocess.STDOUT)
    while not socket.exists():
        assert weston.poll() is None, (out / "weston.log").read_text()
        time.sleep(0.1)
    display = {k: v for k, v in os.environ.items() if k != "DISPLAY"}
    meld = subprocess.Popen([program, *arguments], stdout=open(out / "program.log", "w"), stderr=subprocess.STDOUT,
                            env={**display, "GDK_BACKEND": "wayland", "GSETTINGS_BACKEND": "keyfile",
                                 "WAYLAND_DISPLAY": socket.name})

    def picture():
        return subprocess.run(["import", "-window", "root", "png:-"], check=True, capture_output=True).stdout

    def settled():
        last, since, end = None, time.monotonic(), time.monotonic() + 8
        while time.monotonic() < end:
            now = subprocess.run(["import", "-window", "root", "-depth", "8", "rgb:-"], check=True,
                                 capture_output=True).stdout
            if now != last:
                last, since = now, time.monotonic()
            elif time.monotonic() - since > 0.7:
                return
            time.sleep(0.1)

    time.sleep(3)
    settled()
    number = 0
    for step in steps:
        if step == "shot":
            settled()
            number += 1
            (out / f"{number}.png").write_bytes(picture())
        else:
            subprocess.run(["xdotool", "key", step], check=True)
            time.sleep(0.3)
            settled()
    (out / "state").write_text(f"{meld.poll()} {number}\n")
    meld.kill()
    weston.kill()


def run(name):
    arguments, scale, steps = SCENARIOS[name]
    folder = top / "target/compare/wayland" / name
    problems = []
    for attempt in range(1, 4):
        with tempfile.TemporaryDirectory() as root:
            for side, program in PROGRAMS.items():
                out = folder / side
                out.mkdir(parents=True, exist_ok=True)
                for old in [*out.glob("*.png"), out / "state"]:
                    old.unlink(missing_ok=True)
                data = pathlib.Path(root) / side
                data.mkdir()
                if "REPOSITORY" in arguments:
                    prepare_repository(data)
                else:
                    for place in [data, data / "one", data / "two"]:
                        place.mkdir(exist_ok=True)
                        for file, text in FILES.items():
                            (place / file).write_text(text if place.name != "two" or file != "b.py" else "other\n")
                            os.utime(place / file, (1.7e9, 1.7e9))
                    (data / "one/only").write_text("")
                    for place in ["one/only", "one", "two"]:
                        os.utime(data / place, (1.7e9, 1.7e9))
                paths = [f"/mnt/{a}" if a != "REPOSITORY" else "/mnt" for a in arguments]
                subprocess.run([top / "tools/headless.sh", "unshare", "--map-root-user", "--mount", "sh", "-c",
                                'mount --bind "$1" /mnt && shift && exec "$@"', "sh", data, sys.executable, __file__,
                                "--inside", program, out, str(scale), json.dumps(steps), *paths], timeout=120,
                               env={**os.environ, "HEADLESS_SIZE": f"{1400 * scale}x{850 * scale}"})
        problems = []
        count = steps.count("shot")
        states = [(folder / side / "state") for side in PROGRAMS]
        if not all(s.exists() and s.read_text() == f"None {count}\n" for s in states):
            problems.append(f"not completed: {[s.exists() and s.read_text() for s in states]}")
        for i in range(1, count + 1):
            files = [folder / side / f"{i}.png" for side in PROGRAMS]
            if all(f.exists() for f in files):
                done = subprocess.run(["compare", "-fuzz", "2%", "-metric", "AE", *files, "null:"],
                                      capture_output=True, text=True)
                if done.returncode:
                    problems.append(f"picture {i}: {done.stderr.strip()} pixels differ")
        logs = [(folder / side / "program.log").read_text() for side in PROGRAMS]
        if logs[1]:
            problems.append(f"output: {logs[1][:600]!r}; original: {logs[0][:300]!r}")
        if problems:
            print(f"{name}, attempt {attempt}:", *problems, file=sys.stderr, flush=True)
        else:
            return True, f"{name}: {count} pictures equal" + (f" (attempt {attempt})" if attempt > 1 else "")
    return False, "\n    ".join([f"{name}: DIFFERENT", *problems])


def main():
    if sys.argv[1:2] == ["--inside"]:
        return inside(sys.argv[2], sys.argv[3], sys.argv[4], json.loads(sys.argv[5]), *sys.argv[6:])
    print(f"testing {PROGRAMS['rust']}, built {time.ctime(os.stat(PROGRAMS['rust']).st_mtime)}")
    good = True
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        for equal, report in pool.map(run, sys.argv[1:] or SCENARIOS):
            good &= equal
            print(report, flush=True)
    sys.exit(not good)


if __name__ == "__main__":
    main()
