+++
id = "T-1015"
title = "Barometer BMP388 und BMP390"
status = "done"
layer = "driver"
depends = ["T-580"]
requirements = ["REQ-BARO-001"]
targets = []
paths = ["crates/bf-drivers/src/baro/bmp388.rs", "crates/bf-drivers/tests/baro_bmp388.rs"]
context = [
  "ref/betaflight/src/main/drivers/barometer/barometer_bmp388.c:23-461",
  "crates/bf-hal-api/src/device.rs",
  "crates/bf-drivers/src/baro/mod.rs",
  "crates/bf-drivers/src/baro/bmp280.rs",
  "crates/bf-drivers/tests/baro_bmp280.rs",
  "crates/bf-drivers/tests/common/mod.rs",
  "crates/bf-oracle-fc/src/device.rs:10-137",
]

[[test]]
id = "T-1015-1"
level = "host"
command = 'cargo test -p bf-drivers --test baro_bmp388'
measure = 'Busprotokoll, Rückgabewerte und Messwerte gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-BARO-001"]
+++

# Barometer BMP388 und BMP390

## Ziel
Portiert den Treiber so, dass er auf der Leitung und im Ergebnis nicht vom C-Original zu unterscheiden ist.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `bmp280.rs` und `baro_bmp280.rs` sind das Muster für Aufbau, Stil und Tests.

## Schnittstelle
```rust
pub struct Bmp388 { … }
impl BaroDriver for Bmp388 { … }
```

## Vorgaben
- `combined_read` setzt C nicht, also `false`.
- An SPI kommt vor den Daten ein bedeutungsloses Byte: Dort ein Byte mehr lesen und das erste verwerfen, bei `detect` und im Betrieb. Im Test dazu `chip.dummy = 1`.
- `detect` wartet am Ende mit `while bus.busy(…) {}`.
- `// C-FIX(F-034)`: Unter 0 °C läuft in C `uncomp_temperature - 256 * T1` in `u32` über. Hier in `i64` rechnen. Ab `256 * T1` ist alles bitgleich.
- `up_delay` als Konstante: 234 + 392 + 2^(OSR_P+1)·2000 + 313 + 2^(OSR_T+1)·2000, Werte der OSR aus dem C-Code.
- Die Druckrechnung benutzt überall `i64`; `(uint64_t)partial_data4 * 25` ist vorzeichenlos. `debug[]` entfällt.
- C-`static` Variablen werden Felder der Struktur. Startwerte wie in C, `detect` legt sie an.
- Zweige mit Interruptpin (`EXTI…`, `IOGetByTag`, `eocTag`, `intExtiTag`) entfallen: Es ist kein Pin angeschlossen. `busDeviceRegister` entfällt.
- `busBusy(dev, NULL)` heisst `bus.busy(&mut false)`. Bytes eines `…Start`-Lesens holt `bus.finish_read(&mut puffer)` unmittelbar vor der ersten Verwendung; liefert es `false`, gilt wie in C der alte Inhalt. Der Puffer muss genau so lang sein wie bei `start_read`.
- Liefert C bei einem Busfehler alte oder vorbelegte Bytes, dann auch hier.
- Kein Panic bei beliebigen Registerinhalten: Wo C überläuft, `wrapping_…`; Division durch 0 mit `checked_div(…).unwrap_or(0)`.

## Tests
Datei beginnt mit `mod common;`. Alles mit `compare_baro`, dazu:
- zufällige Rohwerte an I2C und SPI, mindestens 2000 je Anschluss; Temperaturrohwert nie unter `256 * T1`
- 300 zufällige Kalibrierungen mit je 20 Messungen mit derselben Bedingung (T1 klein genug wählen)
- Kalibrierung aus dem Unittest des Originals: T1 27772, T2 18638, T3 -10, P1 878, P2 -2023, P3 35, P4 0, P5 24476, P6 30501, P7 -13, P8 -10, P9 16545, P10 21, P11 -60; Rohdruck 7323488, Rohtemperatur 9937920 ergibt 101211 Pa und 4880
- F-034 ohne C-Vergleich, direkt mit `SimChip`: mit dieser Kalibrierung und Rohdruck 7323488 ergibt Rohtemperatur 7109632 (genau 0 °C) 90025 ± 2 Pa; bei 7100000, 7000000 und 6500000 sinkt die Temperatur jeweils weiter unter 0, und der Druck ändert sich gegenüber dem Wert bei 0 °C um weniger als 3000 Pa
- jede Bausteinkennung 0 bis 255
- voreingestellte, falsche und Standardadresse mit `only_address`
- Busfehler: `fail = vec![n]` und `fail_late = vec![n]` für n = 0..40, `busy_polls` 0 bis 3
- Mindestens ein Test prüft über `Seen`, dass der Baustein erkannt wurde und Messwerte kamen.

## Nicht im Umfang
- Reihenfolge der Suche, Kalibrierung, Ausrichtung
- Änderungen an `tests/common`, `bf-oracle-fc` und `mod.rs`

## Fertig wenn
- Alle Tests bestanden
