# Alternativa a SteelSeries GG en Linux para el Arctis Nova 5/5X

Fecha: 2026-12-24. Basado en documentación y código fuente públicos. Falta probarlo con los auriculares; resultados de la fase 1 en la sección 7.

## 1. Conclusión

Es viable. El audio lo procesa PipeWire, el protocolo USB del Nova 5/5X ya está descifrado y la detección de aplicaciones puede ir por eventos, sin sondeo.

Antes de empezar conviene saber que ya existe **Arctis Sound Manager (ASM)**: GPL-3.0, Python, activo, con Nova 5/5X en su lista. Cubre casi todo Sonar e incluye preset automático por juego. Tiene dos diferencias con lo que se busca:

- **No revierte el preset al cerrar el juego.** Su código lo dice expresamente: "The preset is never put back when the game closes".
- Busca el juego cada 5 s y arrastra mucho más de lo necesario: clips, pantallas OLED, Steam Deck, decenas de modelos.

**Recomendación:** app propia y pequeña, usando ASM y HeadsetControl como referencia del protocolo. Probar ASM antes sirve para validar los auriculares en Linux y decidir si basta con proponerle la reversión.

## 2. Comparativa

| Función | GG / Sonar | EasyEffects | ASM | App propia |
|---|---|---|---|---|
| EQ paramétrico de 10 bandas | Sí | Sí | Sí | **v1** |
| Canales Game / Chat / Media / Aux | Sí | No, una cadena de salida | Sí | **v1** (Aux opcional) |
| Preset al abrir una app | Sí (QuickSet) | No, solo por dispositivo | Sí, orientado a juegos | **v1**, cualquier app |
| Volver al anterior al cerrarla | Sí, según su descripción¹ | No | **No** | **v1** |
| Batería, sidetone, volumen de micro, limitador, apagado, LED | Sí | No | Sí | **v1** |
| ChatMix con la rueda (solo 5X) | Sí | No | Sí | **v1** |
| EQ guardado en los auriculares | Sí | No | Sí | **v1**, opcional |
| Reducción de ruido del micro | Sí (ClearCast AI) | Sí (RNNoise, DeepFilterNet) | Sí | v2 |
| Puerta de ruido y compresor de micro | Sin confirmar | Sí | Sí | v2 |
| Sonido espacial 7.1 | Sí | Parcial (convolver) | Sí (HeSuVi) | v2 |
| Volumen inteligente | Sí | Sí (autogain, compresor) | Sí | v2 |
| Mezcla separada para streaming | Sin confirmar | No | Sí | Solo si hace falta |
| Clips, 3D Aim, RGB, otros dispositivos | Sí | No | Clips | **Excluido** |

¹ Soporte de SteelSeries indica que el preset vinculado se aplica mientras el juego o perfil está activo. Su web bloquea la lectura automática, así que los datos de Sonar salen de extractos de búsqueda y del código de ASM.

## 3. Qué permite el hardware

Vendor `0x1038`; productos `0x2232` (Nova 5), `0x2253` (5X) y, según ASM, las variantes 5X `0x2255` y `0x2264`. Mensajes HID de 64 bytes por la interfaz 3; eventos también por la 5.

| Función | Comando | Valores |
|---|---|---|
| Estado | `0xb0` | conexión, batería %, carga, ChatMix |
| Leer EQ y ajustes de audio | `0x20` | 10 bandas, micro, sidetone, limitador |
| EQ paramétrico | `0x33` | 10 bandas, 20 Hz–20 kHz, ±10 dB, Q 0,2–10, 5 tipos de filtro |
| Sidetone | `0x39` | 0–10 |
| Volumen de micro | `0x37` | 0–15 |
| Limitador | `0x27` | 0/1 |
| Apagado por inactividad | `0xa3` | minutos |
| LED de micro silenciado | `0xae` | 0, 1, 4, 10 |
| Fuente de audio (dongle / + Bluetooth) | `0xaa` | 0/1 |
| Guardar | `0x09` | – |

Eventos que envía el dongle sin pedirlos: `0xb7` batería, `0xb9` conexión, `0xbb` carga, `0x45` rueda ChatMix (5X).

Dos consecuencias para el diseño:

- **No sondear el estado.** En ASM, consultar `0xb0` cada 2 s provocaba chasquidos en un Nova 5 real (incidencia 348). Se pregunta una vez al conectar y luego solo se escuchan eventos.
- **El EQ puede ejecutarse en los auriculares, sin CPU del PC**, pero afecta a todo a la vez, también al chat. No conviene guardar en cada cambio automático: podría desgastar la memoria interna (riesgo supuesto, sin confirmar).

El kernel actual ya incluye batería para el 5X (`0x2253`), no para el Nova 5 normal (`0x2232`).

## 4. Arquitectura

```
Juego ──► Sink Game  ─► EQ ─┐
Discord ► Sink Chat  ─► EQ ─┼─► Nova 5/5X
Música ─► Sink Media ─► EQ ─┘
             ▲
      demonio (Rust) ◄── eventos PipeWire (apps que abren/cierran)
             ▲       ◄── eventos HID (batería, ChatMix)
             └── socket Unix ── interfaz (se abre solo al usarla) y CLI
```

- **Audio:** `filter-chain` de PipeWire, con sus biquads nativos en C. El demonio no toca muestras; solo cambia parámetros en caliente, sin reiniciar el audio.
- **Demonio:** Rust, servicio systemd de usuario. Sin temporizadores periódicos.
- **Interfaz:** GTK4/libadwaita en proceso aparte; cerrada no consume nada.
- **Permisos:** regla udev para el dongle, sin root.
- **Configuración:** TOML en `~/.config`. Importación de presets de EasyEffects y EqualizerAPO.

### Presets automáticos

1. PipeWire avisa de que ha aparecido un cliente de audio; suele ocurrir al arrancar, antes de que suene.
2. Se identifica una sola vez: AppID de Steam, Lutris, Heroic, ID de Flatpak o ejecutable. Así se distinguen los juegos de Proton, que comparten binario.
3. Si hay regla, se guarda el estado actual y se aplica el preset al canal. Una regla puede cambiar también canal, sidetone o micro.
4. El cierre se vigila con `pidfd`, no con el fin del sonido, para que una pausa no lo desactive.
5. Al cerrar, tras unos 3 s de margen por si se reinicia, se vuelve al estado anterior.

Con varias apps en el mismo canal gana la regla de mayor prioridad y, a igualdad, la más reciente; al cerrarla se aplica la siguiente que siga abierta. Un cambio manual se respeta hasta que se cierre la app.

### Consumo

Objetivos por medir, no resultados: demonio en torno al 0 % de CPU en reposo y menos de 30 MB. Los canales sin sonido se suspenden. El 7.1 y la reducción de ruido, lo más costoso, solo se cargan si están activados.

## 5. Fases

1. **Prueba técnica:** leer batería y eventos, cambiar un EQ en caliente sin cortes y medir CPU. Si algo falla, se replantea aquí.
2. **Núcleo:** canales, EQ, presets automáticos con reversión y CLI. Ya utilizable a diario.
3. **Auriculares:** todos los ajustes y ChatMix.
4. **Interfaz:** curva de EQ, reglas por app, mezclador, icono con batería.
5. **v2:** micro, 7.1 y volumen inteligente.
6. **Paquete** para la distribución usada.

## 6. Riesgos

- **Pruebas:** hace falta Linux con PipeWire y el dongle conectado; en Windows solo se puede compilar y probar parte de la lógica.
- **Apps en Flatpak:** el PID visible puede no ser el real; hay que verificarlo.
- **Latencia:** los canales virtuales pueden añadir algo; se mide en la fase 1.
- **Anticheat:** el diseño no inyecta nada en los juegos; solo lee datos de proceso.
- **Licencia:** ASM es GPL-3.0; si se copia código, la app también debe serlo. Los presets de SteelSeries no se redistribuyen.

## 7. Resultados de la fase 1 (2026-12-25)

Medido en un contenedor Fedora con PipeWire 1.6.12 y una salida virtual, sin auriculares ni juegos reales.

| Comprobación | Resultado |
|---|---|
| Detectar apertura y cierre, nativa y PulseAudio | Correcto; revierte tras 3 s |
| CPU en reposo (10 s) | 0 en los dos procesos; el vigilante no despertó ni una vez |
| CPU del EQ sonando (10 s) | 0,5–0,7 % de un núcleo |
| Memoria | vigilante 6 MB, proceso del EQ 9 MB |
| Cortes al cambiar de preset | Ninguno |
| Salto en la onda al cambiar | Transición de 300 ms, insuficiente con curvas marcadas; resuelto en la fase 2 |

Al conectar `paplay` (cliente PulseAudio) se graba un chasquido de menos de 1 ms, también sin nuestro EQ; con un cliente nativo no aparece. Hay que ver si ocurre en un equipo real.

Pendiente: protocolo USB en los auriculares reales, latencia, juegos con Proton y apps en Flatpak. En PipeWire el tipo de cada filtro queda fijo al crear el canal: importar presets con filtros paso alto o paso bajo exigirá otra solución.

## 8. Resultados de la fase 2 (2026-12-25)

Servicio con canales Game, Chat y Media, rutas por app, presets con reversión, cambios a mano, configuración TOML y órdenes por terminal. Mismo entorno de prueba que la fase 1.

| Comprobación | Resultado |
|---|---|
| CPU en reposo (10 s) | 0 en los dos procesos, sin despertares del servicio |
| CPU con un canal sonando (20 s) | cerca del 1 % de un núcleo |
| Memoria | servicio 6 MB, canales 11 MB |
| Mayor salto en la onda al cambiar de preset | 0,03, frente a 0,17 con el método anterior |
| Desconectar y reconectar la salida, caída de PipeWire o de los canales | Se recupera, o termina con error para que systemd lo reinicie |

Decisiones:

- **Dos cadenas de EQ por canal con fundido.** PipeWire borra la memoria de un filtro al cambiarlo y eso se oye. Se ajusta la cadena en silencio y se funde hacia ella. Cuesta el doble de CPU por canal.
- **Socket Unix en lugar de D-Bus.** Una línea de texto por orden, sin hilos ni dependencias añadidas.

Pendiente: arranque real con systemd, juegos con Proton, apps en Flatpak (el PID que declaran puede no ser válido fuera de su entorno), latencia y todo lo relativo al USB.

## 9. Resultados de la fase 4, interfaz (2026-12-25)

Ventana GTK4/libadwaita con mezclador, ecualizador y aplicaciones. Se hizo antes que la fase 3 porque esta depende de probar el USB. Probada con ratón y teclado en una pantalla virtual, en claro y en oscuro.

- Es otro programa: cerrada no consume. Abierta ocupa unos 130 MB, sobre todo GTK, y su CPU en 10 s sin tocarla no llegó a ser medible.
- El servicio edita la configuración, así que la ventana y la terminal comparten validación. Los mensajes del socket pasan a ser JSON.
- El servicio recuerda el volumen de cada canal en `~/.local/state/nova-audio/volumes.json`.
- La vista previa del ecualizador caduca sola a los 5 s si la ventana se cierra de golpe.

## 10. Resultados del resto de funciones (2026-12-25)

Hecho: ajustes de los auriculares y ChatMix, micrófono, volumen inteligente, envolvente 7.1, importación de presets, prioridades y bandeja.

- **Efectos propios.** Los filtros van en un complemento LADSPA (`fx/`) que carga el `filter-chain` de PipeWire. Sustituye a los de PipeWire porque `bq_raw` exige una configuración fija y pisa los valores al reactivarse, y `noisegate` se queda cerrada si no se le da un nivel. Además, el fundido entre presets ocurre dentro del efecto: el mayor salto baja de 0,03 a menos de 0,001 y solo se calcula una curva en reposo.
- **Reducción de ruido:** RNNoise (`nnnoiseless`), 10 ms de retraso. En un ruido de ventilador, de -34 a -94 dB.
- **Envolvente:** modelo esférico de cabeza (Brown y Duda), sin medidas de terceros ni sus licencias. Es sencillo; con HRTF medidas sonaría más preciso. Con sonido normal en estéreo varía 1 dB, pero colorea algunas frecuencias: es para contenido 7.1.
- **Auriculares sin sondeo:** se escucha el dongle y los cambios de `/dev`. El estado se pide una vez al conectar o encender. Lo que cambia una app no se graba en su memoria.
- **Flatpak:** PipeWire da el proceso real a los clientes nativos; en los de PulseAudio se busca por `NSpid`. Probado con un aislamiento simulado, no con Flatpak.
- **Consumo:** en reposo, 0 despertares del servicio en 10 s, también con el dongle y la bandeja conectados. Servicio 7 MB, canales 10 MB, bandeja 5 MB. Con un canal sonando, alrededor del 1 % de un núcleo.

Sin probar: auriculares reales, systemd real, juegos con Proton, latencia y un escritorio completo.

## Fuentes

- [Arctis Sound Manager](https://github.com/loteran/Arctis-Sound-Manager): `nova_5.yaml`, `game_presets.py`, [incidencia 348](https://github.com/loteran/Arctis-Sound-Manager/issues/348)
- [HeadsetControl, controlador Nova 5](https://github.com/Sapd/HeadsetControl/blob/master/lib/devices/steelseries_arctis_nova_5.hpp)
- [Driver Arctis del kernel](https://github.com/torvalds/linux/blob/master/drivers/hid/hid-steelseries-arctis.c)
- [EasyEffects](https://github.com/wwmm/easyeffects) y su [autocarga de presets](https://wwmm.github.io/easyeffects/user_interface/userpresets.html)
- [PipeWire filter-chain](https://docs.pipewire.org/page_module_filter_chain.html)
- [QuickSet y presets de Sonar](https://support.steelseries.com/hc/en-us/articles/32756857395853-Can-I-edit-Sonar-presets-from-QuickSet), [Sonar](https://steelseries.com/gg/sonar), [Nova 5X](https://steelseries.com/gaming-headsets/arctis-nova-5x)
