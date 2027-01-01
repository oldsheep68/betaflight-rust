+++
id = "T-1050"
title = "Barometer 2SMPB-02B"
status = "done"
layer = "driver"
depends = ["T-580"]
requirements = ["REQ-BARO-001"]
targets = []
paths = ["crates/bf-drivers/src/baro/smpb_02b.rs", "crates/bf-drivers/tests/baro_smpb_02b.rs"]
context = [
  "ref/betaflight/src/main/drivers/barometer/barometer_2smpb_02b.c:27-320",
  "crates/bf-hal-api/src/device.rs",
  "crates/bf-drivers/src/baro/mod.rs",
  "crates/bf-drivers/src/baro/bmp280.rs",
  "crates/bf-drivers/tests/baro_bmp280.rs",
  "crates/bf-drivers/tests/common/mod.rs",
  "crates/bf-oracle-fc/src/device.rs:10-137",
]

[[test]]
id = "T-1050-1"
level = "host"
command = 'cargo test -p bf-drivers --test baro_smpb_02b'
measure = 'Busprotokoll, Rückgabewerte und Messwerte gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-BARO-001"]
+++

# Barometer 2SMPB-02B

## Ziel
Portiert den Treiber so, dass er auf der Leitung und im Ergebnis nicht vom C-Original zu unterscheiden ist.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `bmp280.rs` und `baro_bmp280.rs` sind das Muster für Aufbau, Stil und Tests.

## Schnittstelle
```rust
pub struct Smpb02b { … }
impl BaroDriver for Smpb02b { … }
```

## Vorgaben
- `combined_read` setzt C nicht, also `false`. Name in `compare_baro`: `"2smpb_02b"`.
- `// C-FIX(F-039)`: `bp` in `f32` rechnen. C rechnet `(10 * wert) / 32767` ganzzahlig. Im Vergleich mit C darum nur Werte 0 und ±32767 für dieses Register; die Zwischenwerte allein mit `SimChip`: Der Druck mit Registerwert 16384 liegt zwischen denen mit 0 und 32767 und unterscheidet sich von beiden.
- `readSignedRegister` liest in einen nicht vorbelegten Puffer; hier mit 0 vorbelegen. Busfehler während des Lesens der Kalibrierung darum nicht mit C vergleichen.
- `sqrtf` ist `libm::sqrtf` und genau. Negative Werte unter der Wurzel ergeben NaN; NaN nach `i32` ist in C undefiniert, im Test vermeiden: Kalibrierwerte so wählen, dass der Vergleich endliche Drücke zeigt.
- `start_up` schreibt blockierend; `deviceDetect` versucht es mehrmals mit 50 ms Pause.
- C-`static` Variablen werden Felder der Struktur. Startwerte wie in C, `detect` legt sie an.
- Zweige mit Interruptpin (`EXTI…`, `IOGetByTag`, `eocTag`, `intExtiTag`) entfallen: Es ist kein Pin angeschlossen. `busDeviceRegister` entfällt.
- `busBusy(dev, NULL)` heisst `bus.busy(&mut false)`. Bytes eines `…Start`-Lesens holt `bus.finish_read(&mut puffer)` unmittelbar vor der ersten Verwendung; liefert es `false`, gilt wie in C der alte Inhalt. Der Puffer muss genau so lang sein wie bei `start_read`.
- Liefert C bei einem Busfehler alte oder vorbelegte Bytes, dann auch hier.
- Kein Panic bei beliebigen Registerinhalten: Wo C überläuft, `wrapping_…`; Division durch 0 mit `checked_div(…).unwrap_or(0)`.

## Tests
Datei beginnt mit `mod common;`. Alles mit `compare_baro`, dazu:
- zufällige Rohwerte an I2C und SPI, mindestens 2000 je Anschluss
- 50 Kalibrierungen nahe an typischen Werten: a_ptat, b_ptat, a_pr, a_temp, b_temp, c_temp zufällig ±32767, c_ptat und c_pr zufällig ±2^22; Fälle mit nicht endlichem oder über 10^9 grossem Ergebnis vorher aussortieren
- Kennung erscheint erst beim zweiten Versuch (`answer`)
- jede Bausteinkennung 0 bis 255
- voreingestellte, falsche und Standardadresse mit `only_address`
- Busfehler: `fail = vec![n]` und `fail_late = vec![n]` für n = 0..40, `busy_polls` 0 bis 3
- Mindestens ein Test prüft über `Seen`, dass der Baustein erkannt wurde und Messwerte kamen.

## Nicht im Umfang
- Reihenfolge der Suche, Kalibrierung, Ausrichtung
- Änderungen an `tests/common`, `bf-oracle-fc` und `mod.rs`

## Fertig wenn
- Alle Tests bestanden
