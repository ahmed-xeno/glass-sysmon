# System Monitor

A Linux system monitor in Rust: CPU, NVIDIA and Intel GPUs, memory, disks, network, fans,
battery, every temperature sensor, and processes, in one window. Updates once a second.

![The Overview tab: glass cards with temperatures, load, storage, processes and charts, with colored spheres on the wallpaper showing through](docs/screenshot.png)

## Install

Download `glass-sysmon-*-linux-x86_64.tar.gz` from the
[latest release](https://github.com/ahmed-xeno/glass-sysmon/releases/latest), then:

    tar xf glass-sysmon-*-linux-x86_64.tar.gz
    cd glass-sysmon-*-linux-x86_64
    ./install.sh        # adds "Glass System Monitor" to your app menu, or just run ./sysmon

It needs 64-bit x86 Linux with glibc 2.35 or newer (Ubuntu 22.04 or later). To remove it, delete `~/.local/bin/sysmon`, `~/.local/share/applications/sysmon.desktop` and
`~/.local/share/icons/hicolor/scalable/apps/sysmon.svg`.

## Build from source

    cargo run --release                          # open the window
    ./target/release/sysmon --dump               # print every reading once
    ./target/release/sysmon --screenshot DIR     # save an image (PPM) of each tab; keep the window visible

This needs [Rust](https://rustup.rs). If `cargo` is not found, run `. ~/.cargo/env` first.

To add it to your app menu, run `./install.sh`. It puts the program in `~/.local/bin`, plus a menu entry
and icon in `~/.local/share`. Run it again after changing the code.

Tested on one laptop: Ubuntu 24.04, GNOME on X11, Intel CPU, NVIDIA GPU.

## Tabs

- **Overview**: current values and charts of the last 1, 5 or 10 minutes. Hover a line for exact values.
- **Sensors**: every temperature, fan, voltage and power sensor, with the lowest and highest seen.
- **Hardware**: clocks, power limits, PCIe link, memory breakdown, file systems, addresses, battery health.
- **Processes**: click a column to sort. 100 % CPU is one full thread.

The window has no title bar: drag the heading to move it, double-click the heading to maximize,
and drag any edge to resize.

A red message at the top and a desktop notification appear when a sensor stays within 5 °C of its
hardware limit for 5 seconds. Sensors that report no limit cannot trigger this.

## CPU power in watts

Linux lets only root read the CPU energy counters, because precise power readings can leak
secrets to other programs (the PLATYPUS attack). To allow it until the next reboot:

    sudo chmod a+r /sys/class/powercap/intel-rapl:0/energy_uj /sys/class/powercap/intel-rapl:1/energy_uj

## Notes

- "Intel GPU awake" is the share of time the GPU was not in its sleep state, so it is an upper bound on load.
- Dell does not name its eight board sensors, so they are numbered. The hints next to the
  firmware zones (such as "GPU area") are guesses from their short names.
- Dell and SSD sensors are read every third second, because each read is a slow firmware call.
- Disk use per process is only visible for your own processes.

The window is real frosted glass: `src/backdrop.rs` reads the wallpaper and the windows below, blurs them
and refreshes every two seconds. The pixels are never saved or sent. The half-filled circle at the left
opens a slider from frosted to clear; the choice is kept in `~/.config/sysmon/clarity`. This needs an X11 session; on Wayland the
app shows glossy spheres instead.

Code: `src/collect.rs` reads the data, `src/state.rs` keeps history and alerts, `src/ui.rs` lays out
the screens, `src/glass.rs` holds the frosted-glass look. All colors are at the top of `glass.rs`;
the spheres are only used where the desktop cannot be read. The fonts are Poppins and, for small labels, Barlow (SIL Open Font License, see `assets/`); Poppins has
its line height reduced and Barlow uses its equal-width digits.

## Licence

The code is under the [MIT licence](LICENSE). The fonts in `assets/` are under the SIL Open Font License.
