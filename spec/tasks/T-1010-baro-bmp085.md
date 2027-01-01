+++
id = "T-1010"
title = "Barometer BMP085 und BMP180"
status = "done"
layer = "driver"
depends = ["T-580"]
requirements = ["REQ-BARO-001"]
targets = []
paths = ["crates/bf-drivers/src/baro/bmp085.rs", "crates/bf-drivers/tests/baro_bmp085.rs"]
context = [
  "ref/betaflight/src/main/drivers/barometer/barometer_bmp085.c:21-407",
  "crates/bf-hal-api/src/device.rs",
  "crates/bf-drivers/src/baro/mod.rs",
  "crates/bf-drivers/src/baro/bmp280.rs",
  "crates/bf-drivers/tests/baro_bmp280.rs",
  "crates/bf-drivers/tests/common/mod.rs",
  "crates/bf-oracle-fc/src/device.rs:10-137",
]

[[test]]
id = "T-1010-1"
level = "host"
command = 'cargo test -p bf-drivers --test baro_bmp085'
measure = 'Busprotokoll, Rückgabewerte und Messwerte gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-BARO-001"]
+++

# Barometer BMP085 und BMP180

## Ziel
Portiert den Treiber so, dass er auf der Leitung und im Ergebnis nicht vom C-Original zu unterscheiden ist.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `bmp280.rs` und `baro_bmp280.rs` sind das Muster für Aufbau, Stil und Tests.

## Schnittstelle
```rust
pub struct Bmp085 { … }
impl BaroDriver for Bmp085 { … }
```

## Vorgaben
- Kein `combined_read`: Alle sechs Schritte kommen vor.
- Nur I2C; an SPI läuft `detect` wie in C einfach durch (Harness nur mit I2C benutzen).
- `bmp085InitDone` entfällt, `detect` wird nur einmal erfolgreich aufgerufen.
- `x1 + md` und `b4` können 0 sein. Die Druckrechnung mischt `int32_t` und `uint32_t`: `b4`, `b7` und die Differenz `up - b3` sind `u32`.
- `isEOCConnected` ist immer `false`.
- C-`static` Variablen werden Felder der Struktur. Startwerte wie in C, `detect` legt sie an.
- Zweige mit Interruptpin (`EXTI…`, `IOGetByTag`, `eocTag`, `intExtiTag`) entfallen: Es ist kein Pin angeschlossen. `busDeviceRegister` entfällt.
- `busBusy(dev, NULL)` heisst `bus.busy(&mut false)`. Bytes eines `…Start`-Lesens holt `bus.finish_read(&mut puffer)` unmittelbar vor der ersten Verwendung; liefert es `false`, gilt wie in C der alte Inhalt. Der Puffer muss genau so lang sein wie bei `start_read`.
- Liefert C bei einem Busfehler alte oder vorbelegte Bytes, dann auch hier.
- Kein Panic bei beliebigen Registerinhalten: Wo C überläuft, `wrapping_…`; Division durch 0 mit `checked_div(…).unwrap_or(0)`.

## Tests
Datei beginnt mit `mod common;`. Alles mit `compare_baro`, dazu:
- zufällige Rohwerte an I2C, mindestens 2000
- 300 zufällige Kalibrierungen mit je 20 Messungen
- Beispiel aus dem Datenblatt: AC1 408, AC2 -72, AC3 -14383, AC4 32741, AC5 32757, AC6 23153, B1 6190, B2 4, MB -32768, MC -8711, MD 2868
- jede Bausteinkennung 0 bis 255
- voreingestellte, falsche und Standardadresse mit `only_address`
- Busfehler: `fail = vec![n]` und `fail_late = vec![n]` für n = 0..40, `busy_polls` 0 bis 3
- Mindestens ein Test prüft über `Seen`, dass der Baustein erkannt wurde und Messwerte kamen.

## Nicht im Umfang
- Reihenfolge der Suche, Kalibrierung, Ausrichtung
- Änderungen an `tests/common`, `bf-oracle-fc` und `mod.rs`

## Fertig wenn
- Alle Tests bestanden
