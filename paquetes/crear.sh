#!/bin/sh
# Crea en dist/ los paquetes de los releases, dentro del contenedor de este directorio.
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
WORK=$(mktemp -d)
export VERSION WORK
trap 'rm -rf "$WORK"' EXIT
cargo build --release --locked --workspace
for file in nova-audio nova-audio-gui nova-audio-tray libnova_fx.so; do
    install -s "$CARGO_TARGET_DIR/release/$file" "$WORK/$file"
done
for unit in nova-audio nova-audio-tray; do
    sed 's|%h/.local/bin|/usr/bin|' "systemd/$unit.service" > "$WORK/$unit.service"
done
python3 paquetes/licencias.py > "$WORK/LICENCIAS-DE-TERCEROS.txt"
mkdir -p dist
for format in deb rpm archlinux; do
    nfpm package --config paquetes/nfpm.yaml --packager "$format" --target dist/
done
ls -lh dist
