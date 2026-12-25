# Compila los paquetes. La base es antigua a propósito: lo compilado aquí
# funciona en distribuciones de la misma época o más nuevas.
FROM ubuntu:24.04
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    ca-certificates curl gcc libc6-dev libclang-dev pkgconf libpipewire-0.3-dev libadwaita-1-dev \
    pipewire pipewire-pulse wireplumber pulseaudio-utils pipewire-bin dbus procps python3 python3-numpy sudo \
 && rm -rf /var/lib/apt/lists/*
RUN curl -fsSLo /tmp/nfpm.deb https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_amd64.deb \
 && echo "e0bdebb4da741c4aa36a807543769fef350f0c9c444e4838b57477162af75456  /tmp/nfpm.deb" | sha256sum -c \
 && dpkg -i /tmp/nfpm.deb && rm /tmp/nfpm.deb
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal
ENV PATH=/root/.cargo/bin:$PATH CARGO_TARGET_DIR=/target
WORKDIR /src
