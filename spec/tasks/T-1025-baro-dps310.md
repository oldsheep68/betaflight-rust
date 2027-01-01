+++
id = "T-1025"
title = "Barometer DPS310, SPL06 und SPL07-003"
status = "done"
layer = "driver"
depends = ["T-580"]
requirements = ["REQ-BARO-001"]
targets = []
paths = ["crates/bf-drivers/src/baro/dps310.rs", "crates/bf-drivers/tests/baro_dps310.rs"]
context = [
  "ref/betaflight/src/main/drivers/barometer/barometer_dps310.c:29-437",
  "crates/bf-hal-api/src/device.rs",
  "crates/bf-drivers/src/baro/mod.rs",
  "crates/bf-drivers/src/baro/bmp280.rs",
  "crates/bf-drivers/tests/baro_bmp280.rs",
  "crates/bf-drivers/tests/common/mod.rs",
  "crates/bf-oracle-fc/src/device.rs:10-137",
]

[[test]]
id = "T-1025-1"
level = "host"
command = 'cargo test -p bf-drivers --test baro_dps310'
measure = 'Busprotokoll, Rückgabewerte und Messwerte gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-BARO-001"]
+++

# Barometer DPS310, SPL06 und SPL07-003

## Ziel
Portiert den Treiber so, dass er auf der Leitung und im Ergebnis nicht vom C-Original zu unterscheiden ist.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `bmp280.rs` und `baro_bmp280.rs` sind das Muster für Aufbau, Stil und Tests.

## Schnittstelle
```rust
pub struct Dps310 { … }
impl BaroDriver for Dps310 { … }
```

## Vorgaben
- Zusätzlich `pub fn is_spl07_003(&self) -> bool`.
- `combined_read` setzt C nicht, also `false`.
- `registerSetBits` schreibt nur, wenn Bits fehlen.
- `// C-FIX(F-040)`: Schlägt die Einrichtung fehl und stammt die Adresse vom Treiber, wieder auf 0 setzen. Diesen Fall allein mit `SimChip` prüfen, nicht mit `compare_baro`.
- `get_up` prüft den Bus nicht. Reihenfolge und Klammern der `f32`-Rechnung genau übernehmen.
- `float` nach `int32_t` ist in C bei Überlauf undefiniert: Kalibrierungen im Test so begrenzen, dass Druck und Temperatur unter 10^9 bleiben (c00, c10 höchstens ±2^19 kommen von selbst zustande).
- C-`static` Variablen werden Felder der Struktur. Startwerte wie in C, `detect` legt sie an.
- Zweige mit Interruptpin (`EXTI…`, `IOGetByTag`, `eocTag`, `intExtiTag`) entfallen: Es ist kein Pin angeschlossen. `busDeviceRegister` entfällt.
- `busBusy(dev, NULL)` heisst `bus.busy(&mut false)`. Bytes eines `…Start`-Lesens holt `bus.finish_read(&mut puffer)` unmittelbar vor der ersten Verwendung; liefert es `false`, gilt wie in C der alte Inhalt. Der Puffer muss genau so lang sein wie bei `start_read`.
- Liefert C bei einem Busfehler alte oder vorbelegte Bytes, dann auch hier.
- Kein Panic bei beliebigen Registerinhalten: Wo C überläuft, `wrapping_…`; Division durch 0 mit `checked_div(…).unwrap_or(0)`.

## Tests
Datei beginnt mit `mod common;`. Alles mit `compare_baro`, dazu:
- zufällige Rohwerte an I2C und SPI, mindestens 2000 je Anschluss, für beide Kennungen
- 300 zufällige Kalibrierungen mit je 20 Messungen für beide Kennungen
- Bereitschaftsbits fehlen einzeln
- jede Bausteinkennung 0 bis 255
- voreingestellte, falsche und Standardadresse mit `only_address`
- Busfehler: `fail = vec![n]` und `fail_late = vec![n]` für n = 0..40, `busy_polls` 0 bis 3
- Mindestens ein Test prüft über `Seen`, dass der Baustein erkannt wurde und Messwerte kamen.

## Nicht im Umfang
- Reihenfolge der Suche, Kalibrierung, Ausrichtung
- Änderungen an `tests/common`, `bf-oracle-fc` und `mod.rs`

## Fertig wenn
- Alle Tests bestanden
