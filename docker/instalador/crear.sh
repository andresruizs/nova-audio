#!/bin/sh
# Crea dist/nova-audio-VERSIÓN-x86_64.run dentro del contenedor de este directorio.
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release --locked --workspace
work=$(mktemp -d)
mkdir -p "$work/compilado" "$work/gui" dist
for file in nova-audio nova-audio-gui nova-audio-tray libnova_fx.so; do
    install -s "$CARGO_TARGET_DIR/release/$file" "$work/compilado/$file"
done
cp -r instalar.sh config.ejemplo.toml systemd udev "$work"
cp gui/local.nova_audio.Ventana.desktop "$work/gui"
out="dist/nova-audio-$version-$(uname -m).run"
cat > "$out" <<'H'
#!/bin/sh
# Instalador de nova-audio. Uso: sh ARCHIVO [--sin-ventana | --quitar]
set -eu
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
sed '1,/^__DATOS__$/d' "$0" | tar -xz -C "$dir"
sh "$dir/instalar.sh" "$@"
exit
__DATOS__
H
tar -cz --owner=0 --group=0 -C "$work" . >> "$out"
chmod +x "$out"
rm -r "$work"
ls -lh "$out"
