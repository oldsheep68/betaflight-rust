#!/usr/bin/env python3
"""MSP- und CLI-Zugriff auf Betaflight, C oder Rust, per TCP (SITL) oder serieller Schnittstelle.

  fcio.py <ziel> msp <messages.toml> <ausgabe.toml>   alle Lesebefehle abfragen
  fcio.py <ziel> cli <ausgabe.txt> <befehl> [...]     CLI-Befehle ausführen (Ende mit 'exit noreboot')
  fcio.py <ziel> raw <cmd> [hex]                      ein MSP-Befehl
<ziel> ist host:port oder ein Gerät wie /dev/ttyACM0 (dann ist pyserial nötig).
Exitcode 0 = Verbindung ok, 3 = Aufbau defekt.
"""
import json
import socket
import sys
import time
import tomllib


class Link:
    def __init__(self, target):
        self.sock = self.ser = None
        if target.startswith("/dev/"):
            import serial
            self.ser = serial.Serial(target, 115200, timeout=0.05)
        else:
            h, p = target.rsplit(":", 1)
            self.sock = socket.create_connection((h, int(p)), 3)
            self.sock.settimeout(0.05)

    def send(self, b):
        self.sock.sendall(b) if self.sock else self.ser.write(b)

    def recv(self):
        if self.ser:
            return self.ser.read(4096)
        try:
            return self.sock.recv(65536)
        except TimeoutError:
            return b""


def crc8(data, crc=0):
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = (crc << 1 ^ 0xD5) & 0xFF if crc & 0x80 else crc << 1
    return crc


def request(link, cmd, payload=b"", timeout=1.5):
    """MSPv2 nativ. Rückgabe: (ok, payload) oder None bei Zeitüberschreitung."""
    body = bytes([0]) + cmd.to_bytes(2, "little") + len(payload).to_bytes(2, "little") + payload
    link.send(b"$X<" + body + bytes([crc8(body)]))
    buf, end = b"", time.monotonic() + timeout
    while time.monotonic() < end:
        buf += link.recv()
        while (i := buf.find(b"$X")) >= 0 and len(buf) >= i + 9:
            n = int.from_bytes(buf[i + 6:i + 8], "little")
            if len(buf) < i + 9 + n:
                break
            frame, buf = buf[i:i + 9 + n], buf[i + 9 + n:]
            if crc8(frame[3:-1]) != frame[-1]:
                raise ValueError(f"CRC falsch bei {cmd}")
            if int.from_bytes(frame[4:6], "little") == cmd:
                return frame[2:3] == b">", frame[8:-1]
    return None


def cli(link, commands):
    def until_quiet(quiet=0.4, limit=20):
        buf, last, end = b"", time.monotonic(), time.monotonic() + limit
        while time.monotonic() < end and time.monotonic() - last < quiet:
            if d := link.recv():
                buf += d
                last = time.monotonic()
        return buf

    link.send(b"#")
    out = until_quiet()
    for c in commands:
        link.send(c.encode() + b"\n")
        out += until_quiet()
    link.send(b"exit noreboot\n")
    until_quiet()
    return out.decode("latin-1").replace("\r\n", "\n")


def main():
    if len(sys.argv) < 4:
        print(__doc__)
        return 2
    try:
        link = Link(sys.argv[1])
    except OSError as e:
        print(f"AUFBAU DEFEKT: {e}", file=sys.stderr)
        return 3
    if sys.argv[2] == "raw":
        print(request(link, int(sys.argv[3]), bytes.fromhex(sys.argv[4]) if len(sys.argv) > 4 else b""))
    elif sys.argv[2] == "cli":
        text = cli(link, sys.argv[4:])
        open(sys.argv[3], "w").write(text)
        print(f"{len(text)} Zeichen")
    else:
        msgs = tomllib.load(open(sys.argv[3], "rb"))["msg"]
        rows, n = [], {"ok": 0, "error": 0, "timeout": 0}
        for m in msgs:
            if not m.get("probe"):
                continue
            r = request(link, m["id"])
            st = "timeout" if r is None else "ok" if r[0] else "error"
            n[st] += 1
            rows.append(f"[[reply]]\nid = {m['id']}\nname = {json.dumps(m['name'])}\nstatus = \"{st}\"\n"
                        f"hex = \"{r[1].hex() if r else ''}\"\n")
        open(sys.argv[4], "w").write("\n".join(rows))
        print(n)
    return 0


if __name__ == "__main__":
    sys.exit(main())
