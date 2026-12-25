# nova-audio

Canales de audio Game, Chat y Media con ecualizador propio en Linux, y presets que se activan al abrir una app y se revierten al cerrarla. Incluye limpieza del micrófono, volumen inteligente, sonido envolvente y los ajustes de los auriculares. Pensado para el SteelSeries Arctis Nova 5/5X. El diseño y las medidas están en [ANALISIS.md](ANALISIS.md).

> **Experimental.** Probado en contenedores y con un dongle simulado, todavía no con unos auriculares reales. Proyecto independiente, sin relación con SteelSeries ni respaldo suyo; sus marcas pertenecen a sus dueños.

## Instalar

El instalador es un solo archivo que se crea con los pasos de [Desarrollo](#desarrollo-desde-windows-con-docker). Ejecútalo con tu usuario, sin `sudo`:

```sh
sh nova-audio-0.4.0-x86_64.run
```

Instala lo que falte del sistema, los programas en tu carpeta personal y el permiso para usar el dongle; pide la contraseña solo si la necesita. Al acabar, abre «Nova Audio» desde el menú de aplicaciones. Arranca con la sesión.

- Con `--sin-ventana` instala solo el servicio y la terminal.
- Para actualizar, ejecuta el instalador nuevo: conserva la configuración.
- Para quitarlo, `--quitar`; la configuración se queda en `~/.config/nova-audio`.

Probado en contenedores de Ubuntu 24.04, Debian 13, Fedora y Arch. Hace falta un sistema de 64 bits (x86) con PipeWire 1.0 y libadwaita 1.5 o posteriores. En GNOME el icono de bandeja necesita la extensión [AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/).

La batería y los ajustes de los auriculares **aún no se han probado con unos reales**, solo con un dongle simulado. Si la ventana dice «falta la regla udev», reconecta el dongle.

### Compilarlo

`sh instalar.sh` hace lo mismo desde el código. El servicio necesita Rust 1.82 o posterior; la ventana, Rust 1.92 ([rustup](https://rustup.rs)).

- Fedora: `sudo dnf install rust cargo clang-devel pipewire-devel libadwaita-devel`
- Arch: `sudo pacman -S --needed rust clang pipewire libadwaita`
- Debian/Ubuntu: `sudo apt install gcc pkgconf libclang-dev libpipewire-0.3-dev libadwaita-1-dev`

## Usar

Abre «Nova Audio» desde el menú de aplicaciones:

- **Mezclador:** salida, volumen y preset de cada canal; volumen inteligente, que iguala lo flojo y lo fuerte, y sonido envolvente para juegos en 7.1.
- **Ecualizador:** arrastra los puntos, cambia el ancho con la rueda y pon una banda a cero con doble clic. Los cambios se oyen al momento y no se guardan hasta pulsar «Guardar». Los botones junto al preset importan de EasyEffects, EqualizerAPO o AutoEq y graban la curva en los auriculares.
- **Aplicaciones:** qué canal, preset, sidetone y volumen de micro usa cada app mientras está abierta, y cuál tiene prioridad. Una app nueva aparece al sonar.
- **Micrófono:** reducción de ruido, puerta de ruido y ecualizador. Para que se note, elige «Nova Mic» como micrófono en Discord o en el juego.
- **Auriculares:** batería, sidetone, micro, limitador, apagado automático y luz.

El icono de bandeja muestra la batería y permite cambiar de preset sin abrir la ventana.

Cerrar la ventana no detiene nada: el trabajo lo hace el servicio.

La ventana escribe en `~/.config/nova-audio/config.toml` y conserva los comentarios. También se puede editar a mano y aplicar con `nova-audio recargar`.

Las apps que no están en la lista siguen saliendo por la salida predeterminada del sistema. Para que pasen por un canal, elige «Nova Media» como salida predeterminada. El volumen también se puede cambiar en el mezclador del sistema.

| Orden | Efecto |
|---|---|
| `nova-audio estado` | Canales, salida y apps que suenan |
| `nova-audio preset game pasos` | Cambio a mano: dura hasta cerrar la app al mando o, si no hay ninguna, hasta reiniciar el servicio |
| `nova-audio auto game` | Vuelve a lo configurado |
| `nova-audio volumen game 80` | Volumen del canal |
| `nova-audio inteligente chat si` | Volumen inteligente en un canal |
| `nova-audio envolvente si` | 7.1 en Game |
| `nova-audio ruido si` · `nova-audio puerta -45` | Limpieza del micrófono |
| `nova-audio importar archivo.txt "mi preset"` | Preset de EasyEffects, EqualizerAPO o AutoEq |
| `nova-audio auriculares` | Batería, ChatMix y ajustes |
| `nova-audio auriculares sidetone 3` | También `micro`, `limitador`, `apagado`, `luz` y `grabar-eq` |
| `nova-audio presets` | Lista de presets |
| `nova-audio recargar` | Relee la configuración; si tiene errores, conserva la anterior |

Todas las órdenes: `nova-audio ayuda`. Registro: `journalctl --user -u nova-audio`

## Diagnóstico del dongle

Hablan con él directamente, sin pasar por el servicio:

```sh
nova-audio usb estado      # solo lee
nova-audio usb escuchar    # apaga/enciende, conecta el cable, gira ChatMix
nova-audio usb probar-eq   # con música: agudos atenuados 5 s y restaura; no guarda nada
```

## Desarrollo desde Windows con Docker

```sh
docker build -t nova-dev docker
docker run --rm -v "$PWD:/src" -e CARGO_TARGET_DIR=/tmp/t nova-dev sh -c "cargo test --workspace && cargo build --release && for p in presets ajustes fallos efectos auriculares; do bash docker/prueba.sh $p || exit 1; done"
```

`docker/dongle.py` simula el dongle. La prueba `flatpak` necesita además `--cap-add SYS_ADMIN --security-opt seccomp=unconfined --security-opt apparmor=unconfined`.

Para crear el instalador en `dist/`:

```sh
docker build -t nova-instalador docker/instalador
docker run --rm -v "$PWD:/src" nova-instalador sh docker/instalador/crear.sh
```

## Licencia

[GPL-3.0 o posterior](LICENSE). El protocolo USB se documentó a partir de [HeadsetControl](https://github.com/Sapd/HeadsetControl) y [Arctis Sound Manager](https://github.com/loteran/Arctis-Sound-Manager).
