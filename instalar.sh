#!/bin/sh
# Instala nova-audio para el usuario actual. Se puede repetir para actualizar:
# no toca una configuración existente.
#   sh instalar.sh                 todo
#   sh instalar.sh --sin-ventana   solo el servicio y la terminal
#   sh instalar.sh --quitar        lo desinstala y conserva la configuración
# Usa los programas de compilado/ si están (instalador de un archivo); si no, los compila.
set -eu
cd "$(dirname "$0")"
if [ "$(id -u)" = 0 ]; then
    echo "Ejecútalo con tu usuario, sin sudo: pedirá la contraseña si hace falta." >&2
    exit 1
fi
config="${XDG_CONFIG_HOME:-$HOME/.config}"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
units="$config/systemd/user"
desktop="$data/applications/local.nova_audio.Ventana.desktop"
rule=/etc/udev/rules.d/70-nova5.rules

if [ "${1:-}" = --quitar ]; then
    systemctl --user disable --now nova-audio.service nova-audio-tray.service || true
    rm -f "$bin/nova-audio" "$bin/nova-audio-gui" "$bin/nova-audio-tray" "$desktop" \
        "$units/nova-audio.service" "$units/nova-audio-tray.service" "$HOME/.local/lib/nova-audio/libnova_fx.so"
    rmdir "$HOME/.local/lib/nova-audio" 2>/dev/null || true
    systemctl --user daemon-reload
    if [ -e "$rule" ]; then sudo rm "$rule"; fi
    echo "Desinstalado. La configuración sigue en $config/nova-audio"
    exit
fi
window=1
if [ "${1:-}" = --sin-ventana ]; then window=; fi

if [ -d compilado ]; then
    release=compilado
else
    release="${CARGO_TARGET_DIR:-target}/release"
    cargo build --release --locked
    if [ -n "$window" ]; then
        cargo build --release --locked -p nova-audio-gui -p nova-audio-tray
    fi
fi

# Lo que falta para que funcione, no para compilarlo.
missing() {
    for program in pipewire wireplumber; do
        command -v "$program" >/dev/null || echo "$program"
    done
    ldd "$release/nova-audio" ${window:+"$release/nova-audio-gui"} | awk '/not found/ { print $1 }' | sort -u
}
if [ -n "$(missing)" ]; then
    echo "Faltan componentes del sistema:" $(missing)
    echo "Se instalan con el gestor de paquetes; puede pedir tu contraseña."
    if command -v apt-get >/dev/null; then
        sudo apt-get update
        sudo apt-get install pipewire pipewire-pulse wireplumber ${window:+libadwaita-1-0}
    elif command -v dnf >/dev/null; then
        sudo dnf install pipewire pipewire-pulseaudio wireplumber ${window:+libadwaita}
    elif command -v pacman >/dev/null; then
        sudo pacman -S --needed pipewire pipewire-pulse wireplumber ${window:+libadwaita}
    elif command -v zypper >/dev/null; then
        sudo zypper install pipewire pipewire-pulseaudio wireplumber ${window:+libadwaita-1-0}
    fi
    if [ -n "$(missing)" ]; then
        echo "Sigue faltando:" $(missing) >&2
        echo "Puede que tu distribución sea demasiado antigua. No se ha instalado nada de nova-audio." >&2
        exit 1
    fi
fi

install -Dm755 "$release/nova-audio" "$bin/nova-audio"
install -Dm644 "$release/libnova_fx.so" "$HOME/.local/lib/nova-audio/libnova_fx.so"
install -Dm644 systemd/nova-audio.service "$units/nova-audio.service"
if [ -n "$window" ]; then
    install -Dm755 "$release/nova-audio-gui" "$bin/nova-audio-gui"
    install -Dm755 "$release/nova-audio-tray" "$bin/nova-audio-tray"
    install -Dm644 systemd/nova-audio-tray.service "$units/nova-audio-tray.service"
    # Ruta completa: ~/.local/bin no siempre está en el PATH del escritorio.
    mkdir -p "$data/applications"
    sed "s|^Exec=.*|Exec=\"$bin/nova-audio-gui\"|" gui/local.nova_audio.Ventana.desktop > "$desktop"
fi
if [ ! -e "$config/nova-audio/config.toml" ]; then
    install -Dm644 config.ejemplo.toml "$config/nova-audio/config.toml"
fi

# Sin este permiso funciona todo menos la batería y los ajustes de los auriculares.
if ! cmp -s udev/70-nova5.rules "$rule"; then
    echo "Permiso para usar el dongle de los auriculares; puede pedir tu contraseña."
    if sudo install -Dm644 udev/70-nova5.rules "$rule" && sudo udevadm control --reload; then
        sudo udevadm trigger --subsystem-match=hidraw || true
    else
        echo "No se pudo: la batería y los ajustes no estarán disponibles." >&2
    fi
fi

systemctl --user daemon-reload
systemctl --user enable nova-audio.service
systemctl --user restart nova-audio.service
if [ -n "$window" ]; then
    systemctl --user enable nova-audio-tray.service
    systemctl --user restart nova-audio-tray.service
    echo "Listo. Abre «Nova Audio» desde el menú de aplicaciones."
else
    echo "Listo. Órdenes: $bin/nova-audio ayuda"
fi
