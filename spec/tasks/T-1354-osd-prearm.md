+++
id = "T-1354"
title = "OSD: Seite vor dem Start und Lage der Elemente"
status = "done"
layer = "core"
depends = ["T-1330"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/prearm.rs", "crates/bf-io/tests/osd_prearm.rs"]
context = [
  "ref/betaflight/src/main/osd/osd_elements.c:2662-2748",
  "ref/betaflight/src/main/osd/osd.c:572-617",
  "crates/bf-io/src/osd/mod.rs:384-422",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/src/osd/mod.rs:310-363",
  "ref/betaflight/src/main/osd/osd.h:69-92",
  "crates/bf-io/tests/common/osd.rs:392-451",
]

[[test]]
id = "T-1354-1"
level = "host"
command = 'cargo test -p bf-io --test osd_prearm'
measure = 'Bildschirm nach jedem Schritt gleich C, Lagen gleich C'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Seite vor dem Start und Lage der Elemente

## Ziel
Zwei kleine Teile: die Seite mit Grenzwerten, die Rennpiloten vor dem Start zeigen, und das Zurechtrücken der Elemente auf die Grösse des Bildschirms.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.
Fertig ist auch `format` (T-1330) mit `float` und `battery_symbol`.

## Schnittstelle
```rust
/// Grenzwerte aus Mischer, Motor-, Raten- und PID-Einstellungen
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// `rpm_limit` eingeschaltet und bidirektionales DShot
    pub rpm_active: bool,
    pub rpm: u16,
    pub rpm_pid: [u16; 3],
    pub kv: u16,
    pub poles: u8,
    /// 0 OFF, 1 SCALE, 2 CLIP
    pub throttle_kind: u8,
    pub throttle_percent: u8,
    pub motor_percent: u8,
}
#[derive(Default)]
pub struct Prearm { … }
impl Prearm {
    /// Schreibt eine Zeile; `true`: Die Seite ist fertig. C: osdDrawSpec
    pub fn draw(&mut self, screen: &mut dyn Screen, size: (u8, u8), input: &Input, limits: &Limits, version: &str) -> bool;
}
/// Schiebt Elemente ausserhalb des Bildschirms an den Rand; Darstellung und Profile bleiben. `true`: etwas geändert. C: osdInit
pub fn fit(positions: &mut [u16; item::COUNT], cols: u8, rows: u8) -> bool;
```

## Vorgaben
- `size` ist (Spalten, Zeilen). `currentRow` zählt wie in C über die Schritte.
- `len` ist die Zahl der Zeichen im ganzen Text; bei `tfp_sprintf(buff, "%s %d", buff, …)` also mit dem ersten Teil.
- Bei `size` 0 in einer Richtung ändert `fit` nichts.
- Das erweiterte Bit der x-Lage steht in `OSD_POS`, `OSD_X`; Spalten bis 63.
- Unbekannte `throttle_kind` wie 0.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. Ablauf: `boot_osd`, dann je Runde neue Einstellungen mit `set_osd` und `random_osd_config`, `random_scene` setzt den Zustand in C und liefert ihn für Rust, `osd_input` baut die Eingabe. C-Seite: `osdDrawSpec(zeiger) -> bool` mit dem Zeiger aus `bf_screen_port()`; `TestScreen` gegen `c_cells`.
- 500 Seiten mit zufälligen Grenzen. Einstellungen in C: `MixerConfig`, `MotorConfig` (`fc.set_pg`), `throttle_limit_*` und `motor_output_limit` in den ersten Profilen; vor jeder Seite `osd_elements.c:specState` nicht anfassen, die Seite immer zu Ende zeichnen. `isMotorProtocolBidirDshot` braucht `dev_motorProtocol` 5..7 und `dev_useDshotTelemetry`; hängt der C-Wert erst am Neustart, je Einstellung ein `boot_osd`.
- Version: Text aus C übernehmen (Zeile 10, dahinter Leerzeichen)
- `fit`: zufällige Lagen über `set_elements`, dann `fc.screen_init(spalten, zeilen)` für 30 x 16, 30 x 13, 53 x 20 und Lagen zurücklesen mit `fc.pg(2045)`

## Nicht im Umfang
- wann die Seite erscheint (T-1356)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
