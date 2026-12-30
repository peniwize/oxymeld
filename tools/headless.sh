#!/bin/bash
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

# Run a command isolated from the user's desktop: usage: headless.sh COMMAND [ARGUMENT...]
#
# It gets its own X server (which has no physical keyboard or mouse), D-Bus session, clipboard,
# home directory and settings, and a low priority.  HEADLESS_SIZE is the size of the screen.  Input of the user cannot reach the command,
# and the command cannot reach the user's windows, settings, recent files or running Meld.
set -u
dir=$(mktemp -d "${TMPDIR:-/tmp}/meld-headless.XXXXXX") || exit 125
xvfb=
cleanup() {
    # What the command has started and left, for example helper processes of a killed Meld
    local left
    left=$(grep -lszxF "HOME=$dir/home" /proc/[0-9]*/environ 2>/dev/null | cut -d/ -f3)
    [ -z "$left" ] || kill $left 2>/dev/null
    [ -n "$xvfb" ] && kill "$xvfb" 2>/dev/null && wait "$xvfb" 2>/dev/null
    rm -rf "$dir"
}
trap cleanup EXIT
trap 'exit 143' TERM INT
mkdir -m 700 "$dir/home" "$dir/run"

# The server chooses a free display number itself, so that many can be started at once.
nice -n 10 Xvfb -displayfd 3 -screen 0 "${HEADLESS_SIZE:-1280x1024}x24" -nolisten tcp -noreset \
    3>"$dir/display" 2>"$dir/xvfb.log" &
xvfb=$!
for _ in $(seq 100); do
    [ -s "$dir/display" ] && break
    kill -0 "$xvfb" 2>/dev/null || break
    sleep 0.1
done
[ -s "$dir/display" ] || { echo "Xvfb did not start:" >&2; cat "$dir/xvfb.log" >&2; exit 125; }

unset WAYLAND_DISPLAY WAYLAND_SOCKET XAUTHORITY DBUS_SESSION_BUS_ADDRESS SESSION_MANAGER
unset DESKTOP_STARTUP_ID XDG_ACTIVATION_TOKEN GTK_THEME GTK_MODULES
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME
export DISPLAY=":$(cat "$dir/display")" GDK_BACKEND=x11 GSETTINGS_BACKEND=memory
export HOME="$dir/home" XDG_RUNTIME_DIR="$dir/run" MELD_HEADLESS=1
# Set KEEP_AT_SPI to control the program through its accessibility interface.
[ -n "${KEEP_AT_SPI:-}" ] || export NO_AT_BRIDGE=1 GTK_A11Y=none
# Draw without the graphics card: presenting pictures to this server with Vulkan can hang in the driver.
export GSK_RENDERER="${GSK_RENDERER:-cairo}" GDK_DISABLE="${GDK_DISABLE:-gl,vulkan}"
export GIO_USE_VFS=local
# A bus that starts no services, so that there are no portals, wallets etc. of the desktop.
cat >"$dir/bus.conf" <<XML
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$dir/run</listen>
  ${KEEP_AT_SPI:+<standard_session_servicedirs/>}
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
XML
nice -n 10 dbus-run-session --config-file="$dir/bus.conf" -- "$@"
