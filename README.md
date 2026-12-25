# nova-audio

Canales de audio Game, Chat y Media con ecualizador propio en Linux, y presets que se activan al abrir una app y se revierten al cerrarla. Pensado para el SteelSeries Arctis Nova 5/5X. El diseño y las medidas están en [ANALISIS.md](ANALISIS.md).

## Instalar

Hace falta PipeWire con WirePlumber. El servicio se compila con Rust 1.82 o posterior; la ventana, con Rust 1.92 y libadwaita 1.5 o posterior. Si tu distribución trae un Rust más antiguo, usa [rustup](https://rustup.rs).

- Fedora: `sudo dnf install rust cargo clang-devel pipewire-devel libadwaita-devel`
- Arch: `sudo pacman -S --needed rust clang pipewire libadwaita`
- Debian/Ubuntu: `sudo apt install cargo libclang-dev libpipewire-0.3-dev libadwaita-1-dev`

```sh
sh instalar.sh
```

Con `sh instalar.sh --sin-ventana` se instala solo el servicio y la terminal.

Arranca con la sesión. Para quitarlo:

```sh
systemctl --user disable --now nova-audio
rm ~/.local/bin/nova-audio ~/.local/bin/nova-audio-gui ~/.config/systemd/user/nova-audio.service ~/.local/share/applications/local.nova_audio.Ventana.desktop
```

## Usar

Abre «Nova Audio» desde el menú de aplicaciones:

- **Mezclador:** salida, volumen y preset de cada canal.
- **Ecualizador:** arrastra los puntos, cambia el ancho con la rueda y pon una banda a cero con doble clic. Los cambios se oyen al momento y no se guardan hasta pulsar «Guardar».
- **Aplicaciones:** canal de cada app y preset que activa mientras está abierta. Una app nueva aparece al sonar.

Cerrar la ventana no detiene nada: el trabajo lo hace el servicio.

La ventana escribe en `~/.config/nova-audio/config.toml` y conserva los comentarios. También se puede editar a mano y aplicar con `nova-audio recargar`; el orden de las apps, que decide la prioridad, solo se cambia ahí.

Las apps que no están en la lista siguen saliendo por la salida predeterminada del sistema. Para que pasen por un canal, elige «Nova Media» como salida predeterminada. El volumen también se puede cambiar en el mezclador del sistema.

| Orden | Efecto |
|---|---|
| `nova-audio estado` | Canales, salida y apps que suenan |
| `nova-audio preset game pasos` | Cambio a mano: dura hasta cerrar la app al mando o, si no hay ninguna, hasta reiniciar el servicio |
| `nova-audio auto game` | Vuelve a lo configurado |
| `nova-audio volumen game 80` | Volumen del canal |
| `nova-audio presets` | Lista de presets |
| `nova-audio recargar` | Relee la configuración; si tiene errores, conserva la anterior |

Registro: `journalctl --user -u nova-audio`

## Probar los auriculares por USB

Esta parte todavía no se ha probado con unos reales. Permiso para el dongle:

```sh
sudo cp udev/70-nova5.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

Si después sale «falta la regla udev», reconecta el dongle.

```sh
nova-audio usb estado      # solo lee
nova-audio usb escuchar    # apaga/enciende, conecta el cable, gira ChatMix
nova-audio usb probar-eq   # con música: agudos atenuados 5 s y restaura; no guarda nada
```

## Desarrollo desde Windows con Docker

```sh
docker build -t nova-dev docker
docker run --rm -v "D:/Proyectos/Steelseries:/src" -e CARGO_TARGET_DIR=/tmp/t nova-dev sh -c "cargo test --workspace && cargo build --release && bash docker/prueba.sh presets && bash docker/prueba.sh ajustes && bash docker/prueba.sh fallos"
```
