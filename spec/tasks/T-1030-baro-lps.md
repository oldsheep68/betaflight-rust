+++
id = "T-1030"
title = "Barometer LPS22, LPS25, LPS33 und LPS35 an SPI"
status = "done"
layer = "driver"
depends = ["T-580"]
requirements = ["REQ-BARO-001"]
targets = []
paths = ["crates/bf-drivers/src/baro/lps.rs", "crates/bf-drivers/tests/baro_lps.rs"]
context = [
  "ref/betaflight/src/main/drivers/barometer/barometer_lps.c:21-304",
  "crates/bf-hal-api/src/device.rs",
  "crates/bf-drivers/src/baro/mod.rs",
  "crates/bf-drivers/src/baro/bmp280.rs",
  "crates/bf-drivers/tests/baro_bmp280.rs",
  "crates/bf-drivers/tests/common/mod.rs",
  "crates/bf-oracle-fc/src/device.rs:10-137",
]

[[test]]
id = "T-1030-1"
level = "host"
command = 'cargo test -p bf-drivers --test baro_lps'
measure = 'Busprotokoll, Rückgabewerte und Messwerte gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-BARO-001"]
+++

# Barometer LPS22, LPS25, LPS33 und LPS35 an SPI

## Ziel
Portiert den Treiber so, dass er auf der Leitung und im Ergebnis nicht vom C-Original zu unterscheiden ist.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `bmp280.rs` und `baro_bmp280.rs` sind das Muster für Aufbau, Stil und Tests.

## Schnittstelle
```rust
pub struct Lps { … }
impl BaroDriver for Lps { … }
```

## Vorgaben
- Nur SPI. An I2C liefert `detect` sofort `None`.
- Lesen mit `cmd | 0x80 | 0x40`: `read_regs(cmd | 0x40, …)`. Schreiben mit `raw_write_reg`; `lpsWriteVerify` liest mit `read_reg` zurück.
- Bleibt die Suche erfolglos, wird CS nicht freigegeben.
- `get_up` liest blockierend; `rawP` mit Vorzeichen aus Bit 23 erweitern, die Rechnung `rawP * 100` läuft in `i32` um.
- `// C-FIX(F-036)`: `rawT` als `i16` deuten. Im Vergleich mit C nur Rohtemperaturen bis 0x7FFF, negative allein mit `SimChip`: Rohwert -480 ergibt 4150.
- Die Schleife am Ende von `detect` prüft die Zeit mit `now_ms()` nach jedem Lesen, Grenze 500 ms.
- C-`static` Variablen werden Felder der Struktur. Startwerte wie in C, `detect` legt sie an.
- Zweige mit Interruptpin (`EXTI…`, `IOGetByTag`, `eocTag`, `intExtiTag`) entfallen: Es ist kein Pin angeschlossen. `busDeviceRegister` entfällt.
- `busBusy(dev, NULL)` heisst `bus.busy(&mut false)`. Bytes eines `…Start`-Lesens holt `bus.finish_read(&mut puffer)` unmittelbar vor der ersten Verwendung; liefert es `false`, gilt wie in C der alte Inhalt. Der Puffer muss genau so lang sein wie bei `start_read`.
- Liefert C bei einem Busfehler alte oder vorbelegte Bytes, dann auch hier.
- Kein Panic bei beliebigen Registerinhalten: Wo C überläuft, `wrapping_…`; Division durch 0 mit `checked_div(…).unwrap_or(0)`.

## Tests
Datei beginnt mit `mod common;`. Alles mit `compare_baro`, dazu:
- zufällige Rohwerte an SPI, mindestens 2000, auch mit Status ohne Bit 0 und 1
- Baustein liefert nie Daten: nach 500 ms nicht erkannt
- Rücklesen eines Registers falsch (Schreibregel mit `on_write`)
- jede Bausteinkennung 0 bis 255
- voreingestellte, falsche und Standardadresse mit `only_address`
- Busfehler: `fail = vec![n]` und `fail_late = vec![n]` für n = 0..40, `busy_polls` 0 bis 3
- Mindestens ein Test prüft über `Seen`, dass der Baustein erkannt wurde und Messwerte kamen.

## Nicht im Umfang
- Reihenfolge der Suche, Kalibrierung, Ausrichtung
- Änderungen an `tests/common`, `bf-oracle-fc` und `mod.rs`

## Fertig wenn
- Alle Tests bestanden
