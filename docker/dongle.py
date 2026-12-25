"""Dongle falso para las pruebas: un árbol /sys y /dev con dos terminales virtuales.

Uso: dongle.py RAIZ REGISTRO. Por la entrada recibe, en hexadecimal, avisos que enviar.
Guarda en REGISTRO los primeros bytes de cada orden recibida.
"""
import os, pty, select, sys, tty

root, log = sys.argv[1], open(sys.argv[2], "a", buffering=1)
fds, links = {}, []
for n, interface in ((1, "05"), (0, "03")):
    master, slave = pty.openpty()
    tty.setraw(slave)
    usb = f"{root}/sys/usb/{interface}"
    os.makedirs(f"{usb}/hid", exist_ok=True)
    open(f"{usb}/bInterfaceNumber", "w").write(interface + "\n")
    open(f"{usb}/hid/uevent", "w").write("HID_ID=0003:00001038:00002253\n")
    os.makedirs(f"{root}/sys/class/hidraw/hidraw{n}", exist_ok=True)
    for path, target in (
        (f"{root}/sys/class/hidraw/hidraw{n}/device", f"{usb}/hid"),
        (f"{root}/dev/hidraw{n}", os.ttyname(slave)),
    ):
        if os.path.lexists(path):
            os.unlink(path)
        os.symlink(target, path)
        links.append(path)
    fds[interface] = master

state = {0x37: 10, 0x39: 2, 0x27: 0}
send = lambda fd, data: os.write(fd, bytes(data).ljust(64, b"\0"))
events = os.fdopen(0, "rb", buffering=0)
while True:
    for ready in select.select([fds["03"], events], [], [])[0]:
        if ready is events:
            line = events.readline()
            if not line:
                sys.exit()
            send(fds["05"], bytes.fromhex(line.decode()))
            continue
        # Un mensaje es el identificador de informe y 64 bytes.
        command = os.read(ready, 65)[1:]
        log.write(command[:2].hex() + "\n")
        if command[0] in state:
            state[command[0]] = command[1]
        if command[0] == 0xB0:
            send(ready, [0xB0, 3, 0, 87, 0, 100, 100])
        if command[0] == 0x20:
            send(ready, [0x20] + [0x21, 0x4E, 1, 20, 0x86, 5] * 10 + [state[0x37], state[0x39], state[0x27]])
