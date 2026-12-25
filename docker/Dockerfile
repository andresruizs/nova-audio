# Entorno para compilar y probar en Linux desde Windows (sin auriculares).
FROM fedora:latest
RUN dnf install -y --setopt=install_weak_deps=False rust cargo clippy rustfmt clang-devel gcc pkgconf-pkg-config \
    pipewire pipewire-devel pipewire-utils pipewire-pulseaudio wireplumber pulseaudio-utils dbus-daemon procps-ng python3 python3-numpy \
 && dnf clean all
WORKDIR /src
# Interfaz: compilarla y manejarla en una pantalla virtual para hacer capturas.
RUN dnf install -y --setopt=install_weak_deps=False gtk4-devel libadwaita-devel adwaita-icon-theme adwaita-fonts-all \
    xorg-x11-server-Xvfb xdotool ImageMagick mesa-dri-drivers desktop-file-utils openbox \
 && dnf clean all
