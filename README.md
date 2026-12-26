# nova-audio

Canales de audio Game, Chat y Media con ecualizador propio en Linux, y presets que se activan al abrir una app y se revierten al cerrarla. Incluye limpieza del micrófono, volumen inteligente, sonido envolvente y los ajustes de los auriculares. Pensado para el SteelSeries Arctis Nova 5/5X. El diseño y las medidas están en [ANALISIS.md](ANALISIS.md).

> **Experimental.** Probado en contenedores y con un dongle simulado, todavía no con unos auriculares reales. Proyecto independiente, sin relación con SteelSeries ni respaldo suyo; sus marcas pertenecen a sus dueños.

## Instalar

Descarga de [Releases](https://github.com/andresruizs/nova-audio/releases/latest) el paquete de tu sistema y ábrelo, o instálalo desde la terminal en la carpeta de descargas:

| Sistema | Orden |
|---|---|
| Ubuntu 24.04, Debian 13, Mint 22 o posteriores | `sudo apt install ./nova-audio_*_amd64.deb` |
| Fedora | `sudo dnf install ./nova-audio-*.x86_64.rpm` |
| openSUSE Tumbleweed | `sudo zypper install --allow-unsigned-rpm ./nova-audio-*.x86_64.rpm` |
| Arch y derivadas | `sudo pacman -U nova-audio-*-x86_64.pkg.tar.zst` |

El sistema instala también lo que necesita. Después abre «Nova Audio» desde el menú de aplicaciones. Arranca con la sesión.

- **Actualizar:** al abrir la ventana se consulta si hay un release nuevo y aparece el botón «Actualizar». En la terminal, `nova-audio actualizar`. La configuración se conserva.
- **Quitar:** `sudo apt remove nova-audio`, `sudo dnf remove nova-audio`, `sudo zypper remove nova-audio` o `sudo pacman -R nova-audio`. La configuración se queda en `~/.config/nova-audio`.

Hace falta un sistema de 64 bits (x86). En GNOME el icono de bandeja necesita la extensión [AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/). Si ya tenías la versión de `instalar.sh` o del archivo `.run`, quítala antes con `--quitar`.

La batería y los ajustes de los auriculares **aún no se han probado con unos reales**, solo con un dongle simulado. Si la ventana dice «falta la regla udev», reconecta el dongle.

### Compilarlo

`sh instalar.sh` lo instala desde el código en tu carpeta personal; `sh instalar.sh --quitar` lo quita. Esta versión no se actualiza sola. El servicio necesita Rust 1.82 o posterior; la ventana, Rust 1.92 ([rustup](https://rustup.rs)).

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

En KDE Plasma la ventana usa los colores de tu esquema y formas al estilo Breeze.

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

### Publicar una versión

1. Cambia `version` en `Cargo.toml`, compila para que se actualice `Cargo.lock` y haz commit.
2. Sube la etiqueta: `git tag v0.5.0 && git push origin v0.5.0`. También vale crear el release con esa etiqueta en la web de GitHub.

GitHub pasa las pruebas, crea los paquetes y los añade al release. Para crearlos en `dist/` sin publicar:

```sh
docker build -t nova-paquetes paquetes
docker run --rm -v "$PWD:/src" nova-paquetes sh paquetes/crear.sh
```

## Licencia

[GPL-3.0 o posterior](LICENSE). El protocolo USB se documentó a partir de [HeadsetControl](https://github.com/Sapd/HeadsetControl) y [Arctis Sound Manager](https://github.com/loteran/Arctis-Sound-Manager).
