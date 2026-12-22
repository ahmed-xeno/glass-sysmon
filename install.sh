#!/bin/sh
# Builds the app and adds it to the app menu of the current user. Run again after changing the code.
set -eu
cd "$(dirname "$0")"
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm755 target/release/sysmon "$HOME/.local/bin/sysmon"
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
