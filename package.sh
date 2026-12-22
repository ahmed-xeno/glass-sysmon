#!/bin/sh
# Makes the release download in target/dist: program, installer, icon and all licences.
set -eu
cd "$(dirname "$0")"
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name="glass-sysmon-$version-linux-x86_64"
out="target/dist/$name"
# The remapping keeps the paths of the building computer out of the program.
export RUSTFLAGS="-C strip=symbols --remap-path-prefix=$HOME=home --remap-path-prefix=$PWD=sysmon --remap-path-prefix=$HOME/.cargo/registry/src=crates"
cargo build --release --locked --target-dir target/package
rm -rf "$out"
mkdir -p "$out/assets"
cp target/package/release/sysmon install.sh README.md LICENSE "$out/"
cp assets/sysmon.svg assets/*-OFL.txt "$out/assets/"
cargo metadata --locked --format-version 1 --filter-platform x86_64-unknown-linux-gnu | python3 third_party.py > "$out/THIRD-PARTY-LICENSES.txt"
tar -C target/dist --owner=0 --group=0 --numeric-owner -czf "target/dist/$name.tar.gz" "$name"
(cd target/dist && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
echo "target/dist/$name.tar.gz"
