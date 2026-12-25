#!/bin/sh
# Tras instalar o actualizar, como root. Un fallo aquí no debe dejar el paquete a medias.
action=start
# Es una actualización si llega la versión anterior (deb y Arch) o si quedan 2 versiones (rpm).
if [ "${1:-}" = 2 ] || [ -n "${2:-}" ]; then
    action=try-restart
else
    systemctl --global enable nova-audio.service nova-audio-tray.service || :
fi
udevadm control --reload 2>/dev/null && udevadm trigger --subsystem-match=hidraw || :
# Sesiones abiertas. Los usuarios por debajo de 1000 son del sistema.
for dir in /run/user/*; do
    [ -S "$dir/systemd/private" ] && [ "${dir##*/}" -ge 1000 ] || continue
    ctl() { runuser -u "$(id -un "${dir##*/}")" -- env XDG_RUNTIME_DIR="$dir" systemctl --user "$@"; }
    ctl daemon-reload || continue
    ctl "$action" nova-audio.service || :
    # Sin escritorio abierto no hay dónde mostrar el icono.
    if ctl --quiet is-active graphical-session.target; then
        ctl "$action" nova-audio-tray.service || :
    fi
done
exit 0
