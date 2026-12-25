#!/bin/sh
# Compila e instala nova-audio para el usuario actual, sin root.
# Se puede repetir para actualizar: no toca una configuración existente.
# Con --sin-ventana instala solo el servicio y la terminal.
set -eu
cd "$(dirname "$0")"
config="${XDG_CONFIG_HOME:-$HOME/.config}"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
release="${CARGO_TARGET_DIR:-target}/release"

cargo build --release --locked
if [ "${1:-}" != --sin-ventana ]; then
    if ! pkg-config --atleast-version=1.5 libadwaita-1; then
        echo "Falta libadwaita 1.5 o posterior (paquete de desarrollo). Instálala o usa --sin-ventana." >&2
        exit 1
    fi
    cargo build --release --locked -p nova-audio-gui
    install -Dm755 "$release/nova-audio-gui" "$bin/nova-audio-gui"
    # Ruta completa: ~/.local/bin no siempre está en el PATH del escritorio.
    mkdir -p "$data/applications"
    sed "s|^Exec=.*|Exec=\"$bin/nova-audio-gui\"|" gui/local.nova_audio.Ventana.desktop \
        > "$data/applications/local.nova_audio.Ventana.desktop"
fi
install -Dm755 "$release/nova-audio" "$bin/nova-audio"
install -Dm644 systemd/nova-audio.service "$config/systemd/user/nova-audio.service"
if [ ! -e "$config/nova-audio/config.toml" ]; then
    install -Dm644 config.ejemplo.toml "$config/nova-audio/config.toml"
fi
systemctl --user daemon-reload
systemctl --user enable nova-audio.service
systemctl --user restart nova-audio.service
echo "Instalado. Configuración: $config/nova-audio/config.toml"
