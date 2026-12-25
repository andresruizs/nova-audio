#!/bin/bash
# Pruebas de extremo a extremo con un PipeWire real y salidas virtuales.
# Uso: prueba.sh presets | ajustes | fallos   (independientes: pueden ir a la vez)
BIN=${CARGO_TARGET_DIR:-target}/release/nova-audio
export XDG_RUNTIME_DIR=$(mktemp -d) HOME=$(mktemp -d)
unset XDG_CONFIG_HOME
T=$(mktemp -d); CONF=$HOME/.config/nova-audio/config.toml; mkdir -p "$(dirname "$CONF")"
AURI=alsa_output.usb-SteelSeries_Arctis_Nova_5-00.analog-stereo
trap 'kill $(jobs -p) 2>/dev/null' EXIT
MAL=0
ok(){ if eval "$2"; then echo "ok     $1"; else echo "FALLO  $1"; MAL=1; fi; }
# Espera hasta 4 s a que se cumpla.
pronto(){ for _ in $(seq 40); do eval "$2" && break; sleep .1; done; ok "$1" "$2"; }
nodos(){ pw-cli ls Node | grep -oE 'node.name = "[^"]*"'; }
unido(){ pw-link -l | awk -v a="$1:" -v b="$2:" '/^[^ ]/{o=index($1,a)==1} /\|->/{if(o && index($2,b)==1) f=1} END{exit !f}'; }
canal(){ $BIN estado | grep -qE "^$1 +$2"; }
crear(){ pactl load-module module-null-sink sink_name=$1 rate=48000; }
servicio(){ $BIN servicio >>$T/log 2>&1 & S=$!; for _ in $(seq 40); do nodos | grep -q nova_media_out && canal media "[^][]+$" && return; sleep .1; done; echo "FALLO  no arranca"; cat $T/log; exit 1; }
filtros(){ pgrep -P $S; }
ticks(){ awk '{print $14+$15}' /proc/$1/stat; }
despertares(){ awk '/^voluntary/{print $2}' /proc/$1/status; }

export DBUS_SESSION_BUS_ADDRESS=$(dbus-daemon --session --fork --print-address)
pipewire 2>$T/pw.log & PW=$!; sleep .7; wireplumber 2>$T/wp.log & pipewire-pulse 2>$T/pulse.log & sleep 1.5
crear hdmi >/dev/null; MOD=$(crear $AURI)
python3 - $T <<'P'
import numpy as np,sys,wave
t=np.arange(48000*40)/48000
for n,a in (('tono',.25),('mudo',0)):
    w=wave.open(f'{sys.argv[1]}/{n}.wav','wb');w.setnchannels(2);w.setsampwidth(2);w.setframerate(48000)
    w.writeframes(np.repeat((a*np.sin(2*np.pi*2000*t)*32767).astype('<i2'),2).tobytes())
P
for a in juego otra; do cp "$(command -v pw-play)" $T/$a; done; cp "$(command -v paplay)" $T/charla
cat > $CONF <<'C'
[channels]
media = "voces"
[[apps]]
app = "exe:juego"
channel = "game"
preset = "pasos"
[[apps]]
app = "exe:charla"
channel = "chat"
preset = "graves"
[presets.voces]
gains = [-3, -2, 0, 0, 1, 3, 3, 2, 0, 0]
C
servicio

presets(){
  pactl set-default-sink nova_media; sleep 1
  for c in game chat media; do pronto "$c sale por los auriculares" "unido nova_${c}_out $AURI"; done
  ok "sin canales encadenados" "! unido nova_game_out nova_media && ! unido nova_chat_out nova_media && ! unido nova_media_out nova_media"
  ok "preset habitual de media" "canal media voces,"

  F=$(filtros); a=$(ticks $S); b=$(ticks $F); c=$(despertares $S); sleep 10
  echo "medida reposo 10 s: servicio $(($(ticks $S)-a)) ticks, $(($(despertares $S)-c)) despertares; canales $(($(ticks $F)-b)) ticks"
  echo "medida memoria: servicio $(awk '/VmRSS/{print $2}' /proc/$S/status) kB, canales $(awk '/VmRSS/{print $2}' /proc/$F/status) kB"

  $T/otra -p $T/tono.wav & O=$!; pronto "app sin regla va a la salida predeterminada" "unido otra nova_media"
  $T/charla $T/mudo.wav & C=$!; pronto "app PulseAudio va a chat" "unido charla nova_chat"
  pronto "app PulseAudio activa su preset" "canal chat 'graves .por exe:charla'"
  $BIN estado
  ok "game no cambia por otra app" "canal game plano,"
  kill $C $O

  # Un tono directo al canal; la regla se activa con otro proceso mudo.
  $T/otra -p --target nova_game $T/tono.wav & O=$!; sleep 1
  pw-record --target $AURI -P '{ stream.capture.sink=true }' --rate 48000 --channels 2 $T/rec.wav & R=$!; sleep 1
  b=$(ticks $F); SECONDS=0
  $T/juego -p $T/mudo.wav & J=$!; pronto "app nativa va a game" "unido juego nova_game"
  pronto "preset al abrir" "canal game 'pasos .por exe:juego'"
  $BIN preset game graves >/dev/null; ok "cambio a mano" "canal game 'graves .a mano'"; sleep 1
  $BIN auto game >/dev/null; ok "vuelta a automático" "canal game 'pasos .por'"
  pw-metadata -d $(pw-cli ls Node | awk '/^\tid/{i=$2} /node.name = "juego"/{print i+0}') target.object >/dev/null
  pronto "se respeta mover una app a mano" "unido juego nova_media"
  kill $J; sleep 1; ok "margen al cerrar" "canal game pasos"
  pronto "revierte al cerrar" "canal game plano,"; sleep 1
  echo "medida sonando $SECONDS s: canales $(($(ticks $F)-b)) ticks"
  kill -INT $R; wait $R 2>/dev/null; kill $O
  python3 - $T/rec.wav <<'P'
import numpy as np,sys
d=open(sys.argv[1],'rb').read();i=d.find(b'data')+8
x=(np.frombuffer(d[i:i+(len(d)-i)//4*4],'<i2')/32768).reshape(-1,2)[:,0]
on=np.where(np.abs(x)>.02)[0];y=x[on[0]+4800:on[-1]-480]
r=np.array([np.sqrt(np.mean(y[k:k+480]**2)) for k in range(0,len(y)-480,480)])
e=np.abs(y[2:]-2*np.cos(2*np.pi*2000/48000)*y[1:-1]+y[:-2])
print(f"{'ok    ' if (r<.01).sum()==0 else 'FALLO '} sin cortes en {len(y)/48000:.1f} s; mayor salto {e.max():.3f}")
print(f"{'ok    ' if e.max()<.04 else 'FALLO '} cambios de preset sin clic")
P
  sed -i 's/"pasos"/"voces"/; s/media = "voces"/media = "plano"/' $CONF; $BIN recargar >/dev/null
  ok "recargar aplica cambios" "canal media plano,"
  echo 'game = 3' >> $CONF; ok "recargar rechaza errores" "! $BIN recargar 2>/dev/null"; ok "y conserva lo anterior" "canal media plano,"
  ok "preset inexistente" "! $BIN preset game nada 2>/dev/null"
}

pide(){ python3 -c "import socket,os,sys;s=socket.socket(socket.AF_UNIX);s.connect(os.environ['XDG_RUNTIME_DIR']+'/nova-audio.sock');s.sendall(sys.argv[1].encode()+b'\n');r=s.makefile().read();print(r);sys.exit('\"Ok\"' not in r[:6])" "$1"; }
nivel(){ timeout 1.2 pw-record --target $AURI -P '{ stream.capture.sink=true }' --rate 48000 --channels 2 $T/n.wav; python3 -c "
import numpy as np;d=open('$T/n.wav','rb').read();x=np.frombuffer(d[44:44+(len(d)-44)//4*4],'<i2')/32768;x=x[len(x)//2:];print(round(20*np.log10(max(1e-9,np.sqrt(np.mean(x*x))))))"; }
cerca(){ [ $(($1-$2)) -ge -1 ] && [ $(($1-$2)) -le 1 ]; }
CURVA='{"gains":[0,0,0,0,0,0,-12,0,0,0]}'

ajustes(){
  $T/otra -p --target nova_game $T/tono.wav & O=$!; sleep 1.5
  N=$(nivel); $BIN volumen game 50 >/dev/null; sleep .3; M=$(nivel); ok "volumen al 50 %: $N → $M dB" "cerca $((N-18)) $M"
  pactl set-sink-volume nova_game 80%; pronto "sigue el mezclador del sistema" "canal game 'plano, 80 %'"
  pide '{"mute":{"channel":"game","mute":true}}' >/dev/null; sleep .3; ok "silenciar" "[ $(nivel) -lt -100 ]"
  sleep 2.3; kill -9 $S; wait $S 2>/dev/null; servicio; pronto "recuerda volumen y silencio tras un cierre brusco" "canal game 'plano, silenciado' && grep -q '\"percent\":80' $HOME/.local/state/nova-audio/volumes.json"
  pide '{"mute":{"channel":"game","mute":false}}' >/dev/null; $BIN volumen game 100 >/dev/null; kill $O; $T/otra -p --target nova_game $T/tono.wav & O=$!; sleep 1

  pide '{"preview":{"channel":"game","curve":'$CURVA'}}' >/dev/null; sleep .6; M=$(nivel); ok "vista previa: $N → $M dB" "cerca $((N-12)) $M"
  sleep 5; ok "la vista previa caduca sola" "cerca $N $(nivel)"
  ok "rechaza curvas fuera de rango" "! pide '{\"preview\":{\"channel\":\"game\",\"curve\":{\"gains\":[99,0,0,0,0,0,0,0,0,0]}}}' >/dev/null"
  ok "rechaza basura" "! pide 'hola' >/dev/null"

  $BIN preset chat graves >/dev/null
  sed -i '1i # comentario mío' $CONF
  pide '{"save_preset":{"name":"mi preset","curve":'$CURVA'}}' >/dev/null
  pide '{"set_default":{"channel":"game","preset":"mi preset"}}' >/dev/null
  ok "preset guardado como habitual" "canal game 'mi preset,'"
  ok "conserva comentarios" "grep -q 'comentario mío' $CONF"
  ok "conserva lo elegido a mano" "canal chat 'graves .a mano'"
  ok "no borra un preset en uso" "! pide '{\"remove_preset\":{\"name\":\"mi preset\"}}' >/dev/null"
  pide '{"set_app":{"app":"exe:otra","channel":"chat","preset":null}}' >/dev/null; pronto "asignar una app la mueve al momento" "unido otra nova_chat"
  pide '{"set_output":{"output":"hdmi"}}' >/dev/null; pronto "cambiar la salida" "unido nova_chat_out hdmi"
  kill $O; kill $S; wait $S; servicio; ok "todo sigue tras reiniciar" "canal game 'mi preset,' && $BIN estado | grep -q 'salida hdmi'"
}

fallos(){
  pactl unload-module $MOD; pronto "sin auriculares usa otra salida" "unido nova_game_out hdmi"
  crear $AURI >/dev/null; pronto "al volver, los recupera" "unido nova_game_out $AURI"
  sleep 1; ok "y suelta la otra" "! unido nova_game_out hdmi"
  ok "no arranca dos veces" "! $BIN servicio 2>/dev/null"; ok "el primero sigue" "canal game plano"
  (sleep 3 | timeout 3 python3 -c "import socket,os,time;s=socket.socket(socket.AF_UNIX);s.connect(os.environ['XDG_RUNTIME_DIR']+'/nova-audio.sock');time.sleep(2)") & sleep .3
  ok "un cliente parado no lo bloquea" "timeout 1 $BIN estado >/dev/null"
  F=$(filtros); kill $S; wait $S; ok "parada limpia" "[ $? = 0 ]"; ok "sin procesos sueltos" "! kill -0 $F 2>/dev/null"
  servicio; F=$(filtros); kill -9 $S; wait $S 2>/dev/null; sleep .5; ok "tras kill -9 no quedan canales" "! kill -0 $F 2>/dev/null"
  servicio; ok "arranca con el socket viejo" "canal game plano"
  kill -9 $(filtros); wait $S; ok "si mueren los canales, sale con error" "[ $? = 1 ]"
  servicio; kill -9 $PW; wait $S; ok "si muere PipeWire, sale con error" "[ $? = 1 ]"
  echo 'x = 1' > $CONF; $BIN servicio 2>$T/e; ok "configuración inválida: error claro" "[ $? = 1 ] && grep -q config.toml $T/e"
}
$1
[ $MAL = 0 ] || { echo "== registro"; tail -20 $T/log; }
exit $MAL
