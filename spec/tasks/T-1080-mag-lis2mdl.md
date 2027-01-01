+++
id = "T-1080"
title = "Kompass LIS2MDL"
status = "done"
layer = "driver"
depends = ["T-580"]
requirements = ["REQ-MAG-001"]
targets = []
paths = ["crates/bf-drivers/src/mag/lis2mdl.rs", "crates/bf-drivers/tests/mag_lis2mdl.rs"]
context = [
  "ref/betaflight/src/main/drivers/compass/compass_lis2mdl.c:22-129",
  "ref/betaflight/src/main/drivers/compass/compass_lis2mdl.h",
  "crates/bf-hal-api/src/device.rs",
  "crates/bf-drivers/src/mag/mod.rs",
  "crates/bf-drivers/src/mag/ist8310.rs",
  "crates/bf-drivers/tests/mag_ist8310.rs",
  "crates/bf-drivers/tests/common/mod.rs",
  "crates/bf-oracle-fc/src/device.rs:10-137",
]

[[test]]
id = "T-1080-1"
level = "host"
command = 'cargo test -p bf-drivers --test mag_lis2mdl'
measure = 'Busprotokoll, Rückgabewerte und Messwerte gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-MAG-001"]
+++

# Kompass LIS2MDL

## Ziel
Portiert den Treiber so, dass er auf der Leitung und im Ergebnis nicht vom C-Original zu unterscheiden ist.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `ist8310.rs` und `mag_ist8310.rs` sind das Muster für Aufbau, Stil und Tests.

## Schnittstelle
```rust
pub struct Lis2mdl { … }
impl MagDriver for Lis2mdl { … }
```

## Vorgaben
- X mit umgekehrtem Vorzeichen (`wrapping_neg`).
- `init` bricht beim ersten fehlgeschlagenen Schreiben ab.
- C-`static` Variablen werden Felder der Struktur. Startwerte wie in C, `detect` legt sie an.
- Zweige mit Interruptpin (`EXTI…`, `IOGetByTag`, `eocTag`, `intExtiTag`) entfallen: Es ist kein Pin angeschlossen. `busDeviceRegister` entfällt.
- `busBusy(dev, NULL)` heisst `bus.busy(&mut false)`. Bytes eines `…Start`-Lesens holt `bus.finish_read(&mut puffer)` unmittelbar vor der ersten Verwendung; liefert es `false`, gilt wie in C der alte Inhalt. Der Puffer muss genau so lang sein wie bei `start_read`.
- Liefert C bei einem Busfehler alte oder vorbelegte Bytes, dann auch hier.
- Kein Panic bei beliebigen Registerinhalten: Wo C überläuft, `wrapping_…`; Division durch 0 mit `checked_div(…).unwrap_or(0)`.

## Tests
Datei beginnt mit `mod common;`. Alles mit `compare_mag`, dazu:
- zufällige Rohwerte an I2C und SPI, mindestens 2000 je Anschluss
- jede Bausteinkennung 0 bis 255
- voreingestellte, falsche und Standardadresse mit `only_address`
- Busfehler: `fail = vec![n]` und `fail_late = vec![n]` für n = 0..40, `busy_polls` 0 bis 3
- Mindestens ein Test prüft über `Seen`, dass der Baustein erkannt wurde und Messwerte kamen.

## Nicht im Umfang
- Reihenfolge der Suche, Kalibrierung, Ausrichtung
- Änderungen an `tests/common`, `bf-oracle-fc` und `mod.rs`

## Fertig wenn
- Alle Tests bestanden
