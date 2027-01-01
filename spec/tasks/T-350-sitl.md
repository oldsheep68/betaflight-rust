+++
id = "T-350"
title = "Rust-SITL gegen C-SITL"
status = "done"
layer = "system"
depends = ["T-345", "T-050"]
requirements = ["REQ-MSP-002", "REQ-CLI-001"]
targets = []
paths = ["crates/bf-sitl/src/main.rs", "crates/bf-sitl/src/tcp.rs", "hil/sitl_compare.sh"]
context = [
  "spec/tools/fcio.py:1-40",
  "ref/betaflight/src/platform/SIMULATOR/target/SITL/target.h:22-90",
]

[[test]]
id = "T-350-T1"
level = "host"
command = 'sh hil/sitl_compare.sh msp'
measure = 'compare.py msp für die IDs 1, 2, 3, 4, 160 gegen contracts/golden/sitl-msp.toml'
expect = 'gleich 5, abweichend 0'
verifies = ["REQ-MSP-002"]

[[test]]
id = "T-350-T2"
level = "host"
command = 'sh hil/sitl_compare.sh cli'
measure = 'set-Zeilen von dump all gegen contracts/golden/sitl-dump-all.txt für die 49 Gruppen ohne Reset-Funktion'
expect = 'abweichend 0, gleich mindestens 100, jeder Unterschied durch SITL-eigene Standardwerte ist im Skript einzeln mit Fundstelle im C-Code begründet'
verifies = ["REQ-CLI-001"]
+++

# Rust-SITL gegen C-SITL

## Ziel
Das erste lauffähige Programm: Die App kann sich ohne Hardware mit dem Rust-Port verbinden.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
Programm `bf-sitl`, TCP-Port 5761, Konfigurationsdatei `eeprom_rs.bin` (16384 Byte) im aktuellen Ordner. Schalter `--port N` und `--eeprom <datei>`.

## Vorgaben
- `tcp.rs` setzt `Serial` über `std::net::TcpStream` um, nicht blockierend, genau eine Verbindung; neue Verbindung ersetzt die alte. Ein Thread besitzt den Socket (F-004).
- Hauptschleife über `run_once`, damit das SITL denselben Weg prüft wie das Board. `tcp.rs` überträgt Bytes unverändert.
- `BoardData` mit den Werten des C-SITL, damit die Antworten vergleichbar sind.
- `SysRequest::Reboot` baut die Anwendung im selben Prozess neu auf; `BootloaderRom` beendet das Programm mit Exitcode 0.
- Hauptschleife schläft 1 ms, wenn nichts zu tun ist.

## Nicht im Umfang
- Simulation von Sensoren und Motoren

## Fertig wenn
- Beide Tests bestanden
- Betaflight App verbindet sich über `tcp://127.0.0.1:5761` (von Hand geprüft, im Bericht vermerkt)
