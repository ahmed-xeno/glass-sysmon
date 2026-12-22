#!/bin/sh
# Adds the app to the app menu of the current user, building it first when run from the source code.
set -eu
cd "$(dirname "$0")"
if [ -f sysmon ]; then
    bin=sysmon # ready-made program from a release download
else
    command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
    cargo build --release
    bin=target/release/sysmon
fi
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm755 "$bin" "$HOME/.local/bin/sysmon"
install -Dm644 assets/sysmon.svg "$data/icons/hicolor/scalable/apps/sysmon.svg"
mkdir -p "$data/applications"
cat > "$data/applications/sysmon.desktop" <<END
[Desktop Entry]
Type=Application
Name=Glass System Monitor
Comment=Temperatures, load, power and processes
Exec="$HOME/.local/bin/sysmon"
Icon=sysmon
Categories=System;Monitor;
Keywords=temperature;cpu;gpu;fan;sensors;processes;
StartupWMClass=sysmon
END
if command -v update-desktop-database >/dev/null; then update-desktop-database "$data/applications"; fi
echo "Installed. Look for \"Glass System Monitor\" in the app menu."
