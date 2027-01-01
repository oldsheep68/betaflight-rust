+++
id = "T-1035"
title = "Barometer LPS22DF"
status = "done"
layer = "driver"
depends = ["T-580"]
requirements = ["REQ-BARO-001"]
targets = []
paths = ["crates/bf-drivers/src/baro/lps22df.rs", "crates/bf-drivers/tests/baro_lps22df.rs"]
context = [
  "ref/betaflight/src/main/drivers/barometer/barometer_lps22df.c:22-408",
  "crates/bf-hal-api/src/device.rs",
  "crates/bf-drivers/src/baro/mod.rs",
  "crates/bf-drivers/src/baro/bmp280.rs",
  "crates/bf-drivers/tests/baro_bmp280.rs",
  "crates/bf-drivers/tests/common/mod.rs",
  "crates/bf-oracle-fc/src/device.rs:10-137",
]

[[test]]
id = "T-1035-1"
level = "host"
command = 'cargo test -p bf-drivers --test baro_lps22df'
measure = 'Busprotokoll, Rückgabewerte und Messwerte gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-BARO-001"]
+++

# Barometer LPS22DF

## Ziel
Portiert den Treiber so, dass er auf der Leitung und im Ergebnis nicht vom C-Original zu unterscheiden ist.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `bmp280.rs` und `baro_bmp280.rs` sind das Muster für Aufbau, Stil und Tests.

## Schnittstelle
```rust
pub struct Lps22df { … }
impl BaroDriver for Lps22df { … }
```

## Vorgaben
- `// C-FIX(F-035)`: Temperatur als `i16`. Im Vergleich nur Rohtemperaturen bis 0x7FFF, negative allein mit `SimChip`: 0xFFF0 ergibt -16.
- Nach dem Rücksetzen fragt `detect` das Register ab, bis das Bit gelöscht ist; Grenze mit `now_ms()` wie in C, danach `None` **ohne** Rücksetzen der Adresse und ohne CS-Freigabe.
- `get_up` wertet Busfehler nicht aus.
- Druck: `(adc_P * 100.0f / 16) as u32 / 256` in `f32`.
- C-`static` Variablen werden Felder der Struktur. Startwerte wie in C, `detect` legt sie an.
- Zweige mit Interruptpin (`EXTI…`, `IOGetByTag`, `eocTag`, `intExtiTag`) entfallen: Es ist kein Pin angeschlossen. `busDeviceRegister` entfällt.
- `busBusy(dev, NULL)` heisst `bus.busy(&mut false)`. Bytes eines `…Start`-Lesens holt `bus.finish_read(&mut puffer)` unmittelbar vor der ersten Verwendung; liefert es `false`, gilt wie in C der alte Inhalt. Der Puffer muss genau so lang sein wie bei `start_read`.
- Liefert C bei einem Busfehler alte oder vorbelegte Bytes, dann auch hier.
- Kein Panic bei beliebigen Registerinhalten: Wo C überläuft, `wrapping_…`; Division durch 0 mit `checked_div(…).unwrap_or(0)`.

## Tests
Datei beginnt mit `mod common;`. Alles mit `compare_baro`, dazu:
- zufällige Rohwerte an I2C und SPI, mindestens 2000 je Anschluss
- Rücksetzbit bleibt gesetzt: nicht erkannt
- Rücksetzbit fällt erst nach einigen Abfragen (`answer`)
- jede Bausteinkennung 0 bis 255
- voreingestellte, falsche und Standardadresse mit `only_address`
- Busfehler: `fail = vec![n]` und `fail_late = vec![n]` für n = 0..40, `busy_polls` 0 bis 3
- Mindestens ein Test prüft über `Seen`, dass der Baustein erkannt wurde und Messwerte kamen.

## Nicht im Umfang
- Reihenfolge der Suche, Kalibrierung, Ausrichtung
- Änderungen an `tests/common`, `bf-oracle-fc` und `mod.rs`

## Fertig wenn
- Alle Tests bestanden
