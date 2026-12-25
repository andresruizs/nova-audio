#!/bin/sh
# Antes de desinstalar, como root. En una actualización no hace nada.
case "${1:-}" in upgrade | failed-upgrade | deconfigure | 1) exit 0 ;; esac
for dir in /run/user/*; do
    [ -S "$dir/systemd/private" ] && [ "${dir##*/}" -ge 1000 ] || continue
    runuser -u "$(id -un "${dir##*/}")" -- env XDG_RUNTIME_DIR="$dir" \
        systemctl --user stop nova-audio-tray.service nova-audio.service || :
done
systemctl --global disable nova-audio.service nova-audio-tray.service || :
exit 0
