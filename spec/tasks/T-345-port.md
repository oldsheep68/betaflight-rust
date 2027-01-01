+++
id = "T-345"
title = "Port: MSP und CLI auf einer Schnittstelle"
status = "done"
layer = "app"
depends = ["T-170", "T-185", "T-210", "T-230"]
requirements = ["REQ-MSP-003"]
targets = []
paths = ["crates/bf-core/src/port.rs", "crates/bf-core/src/app.rs", "crates/bf-core/tests/port.rs"]
context = [
  "ref/betaflight/src/main/msp/msp_serial.c:472-597",
  "ref/betaflight/src/main/msp/msp_serial.c:610-710",
  "ref/betaflight/src/main/msp/msp.c:402-456",
  "ref/betaflight/src/main/msp/msp.c:2536-2600",
]

[[test]]
id = "T-345-T1"
level = "host"
command = 'cargo test -p bf-core --test port'
measure = 'Ablauf: Kennung abfragen, "#" senden, "get", "exit noreboot", erneut Kennung; dazu 100000 Zufallsbytes und danach Kennung; MSP_REBOOT mit Modus 0, 1, 9'
expect = 'alle Kennungen beantwortet; Modus 9 ergibt Fehlerantwort; Modus 1 liefert Request::BootloaderRom erst nach gesendeter Antwort'
verifies = ["REQ-MSP-003"]
+++

# Port: MSP und CLI auf einer Schnittstelle

## Ziel
Ein serieller Port versteht MSP, wechselt auf `#` in die CLI und wieder zurück.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// `Serial` steht in bf-hal-api/src/serial.rs, port.rs exportiert es weiter
pub enum SysRequest { None, Reboot, BootloaderRom, Save { reboot: bool } }
pub struct Port { /* Parser, Shell, Zustand, Antwortpuffer 512 Byte */ }
impl Port { pub fn process(&mut self, io: &mut dyn Serial, app: &mut App, now_ms: u32) -> SysRequest; }
/// app.rs: Zustand der Pilotfirmware ohne Hardware
pub struct App { pub cfg: Config, pub profiles: Profiles, pub status: StatusData, pub board: BoardData }
/// Ein Durchlauf der Hauptschleife. Speichert selbst; `port` lebt zwischen den Aufrufen weiter.
pub fn run_once<S: Storage>(port: &mut Port, app: &mut App, io: &mut dyn Serial, st: &mut S, clk: &impl Clock) -> SysRequest;
```

## Vorgaben
- Auswertung von `#` und `R` nur im Ruhezustand des Parsers, wie `mspSerialProcess`.
- Neustart erst, wenn die Antwort gesendet ist (`is_drained`), höchstens 500 ms nach `now_ms`; dabei nicht blockieren, sondern beim nächsten Aufruf erneut prüfen.
- CLI-Ausgabe über `write_all`, nie Zeichen verwerfen, weil der Sendepuffer voll ist.
- Nicht interaktive CLI: nach mehr als 2000 ms beendet das nächste Byte die Sitzung mit ETX (`cliProcess`).
- `ARMING_DISABLED_CLI` und `ARMING_DISABLED_MSP` setzen wie C.
- Misslingt das Speichern, kein Neustart.
- MSP_EEPROM_WRITE speichert. In der CLI ist Scharfschalten gesperrt; in M1 ohnehin immer.
- Unbekannte MSP-Befehle: Fehlerantwort wie C.
- Sendet nur, wenn Kopf, Daten und Prüfsumme in den Sendepuffer passen; sonst Antwort verwerfen. Ist der Sendepuffer leer, immer senden (`mspSerialSendFrame`).
- Module `port` und `app` sind in `lib.rs` seit T-010 eingetragen; fehlt `app`, darf die Zeile ergänzt werden.
- CLI: `Request::Save { reboot }` immer speichern, bei `reboot` danach neu starten; `Exit { reboot }` ebenso ohne Speichern.

## Nicht im Umfang
- mehrere Ports

## Fertig wenn
- Test bestanden
