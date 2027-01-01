+++
id = "T-1502"
title = "Abstandssensoren Nooploop TOFSense"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RANGE-001"]
targets = []
paths = ["crates/bf-io/src/range/nooploop.rs", "crates/bf-io/tests/range_nooploop.rs"]
context = [
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_nooploop.c:42-129",
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_nooploop.c:131-265",
  "crates/bf-io/tests/c_side.rs:822-835",
  "crates/bf-io/src/range/mod.rs",
  "crates/bf-hal-api/src/serial.rs:8-26",
  "crates/bf-io/tests/c_side.rs:775-788",
  "crates/bf-io/tests/c_side.rs:791-802",
  "crates/bf-io/tests/common/mod.rs:27-30",
  "crates/bf-io/tests/common/mod.rs:32-55",
]

[[test]]
id = "T-1502-1"
level = "host"
command = 'cargo test -p bf-io --test range_nooploop'
measure = 'Messwert gegen rangefinder_nooploop.c über 300 zufällige Abläufe je Sensor'
expect = 'gleich'
verifies = ["REQ-RANGE-001"]
+++

# Abstandssensoren Nooploop TOFSense

## Ziel
Rahmen der sechs Nooploop-Sensoren lesen, Abstand prüfen und Ausfall melden wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Nooploop { … }
impl Nooploop {
    /// `None`: `hardware` ist kein Nooploop-Sensor. Der Aufrufer hat den Port mit 115200 Baud geöffnet.
    /// C: nooploopDetect und nooploopInit
    pub fn new(hardware: u8) -> Option<Self>;
    /// C: Felder von rangefinderDev_t
    pub fn info(&self) -> DeviceInfo;
    /// C: nooploopUpdate
    pub fn update(&mut self, now_ms: u32, port: &mut dyn Serial);
    /// Neuer Messwert in cm, sonst `NO_NEW_DATA`; jeder Wert kommt nur einmal. C: nooploopGetDistance
    pub fn take_distance(&mut self) -> i32;
}
```

## Vorgaben
- Die drei Zeitpunkte beginnen wie in C bei 0; 0 bedeutet dort auch „noch nie" (`// C-COMPAT`), kein `Option` daraus machen.
- Zeitvergleiche: `a.wrapping_sub(b) as i32`.
- Der Abstand ist eine 24-Bit-Zahl mit Vorzeichen. Reihenfolge der Prüfungen wie in C.
- Der Treiber sendet nichts.

## Tests
`lidar_nooploop_answers` zeigt den C-Aufruf. Rust startet mit derselben Zeit; beide Seiten bekommen dieselben Bytes.
- Alle sechs Sensoren (9 bis 14); alle anderen Nummern 0 bis 20 liefern `None`
- Abstände in mm: -1, 0, 19, 20, 29, sowie je Sensor Höchstwert mal 10 und eins mehr, 8388607; Status 0, 1, 254, 255
- Falsche Prüfsumme, Rahmen in Stücken von 1 bis 16 Bytes, mit Müll und `57 57 00` davor
- Ausfall mit und ohne vorherigen Rahmen: Zeitpunkt von `HARDWARE_FAILURE` über 1 s in Schritten von 10 ms gleich, danach Erholung
- 300 zufällige Abläufe je Sensor zu 100 Schritten aus richtigen, falschen und abgeschnittenen Rahmen und Pausen von 0 bis 600 ms

## Nicht im Umfang
- Öffnen des Ports, Filter in `sensors/rangefinder.c`

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
