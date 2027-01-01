+++
id = "T-1500"
title = "Abstandssensoren TFmini, TF02 und TFnova"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RANGE-001"]
targets = []
paths = ["crates/bf-io/src/range/lidar_tf.rs", "crates/bf-io/tests/range_lidar_tf.rs"]
context = [
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_lidartf.c:36-131",
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_lidartf.c:133-320",
  "crates/bf-io/tests/c_side.rs:805-819",
  "crates/bf-io/src/range/mod.rs",
  "crates/bf-hal-api/src/serial.rs:8-26",
  "crates/bf-io/tests/c_side.rs:775-788",
  "crates/bf-io/tests/c_side.rs:791-802",
  "crates/bf-io/tests/common/mod.rs:27-30",
  "crates/bf-io/tests/common/mod.rs:32-55",
]

[[test]]
id = "T-1500-1"
level = "host"
command = 'cargo test -p bf-io --test range_lidar_tf'
measure = 'Messwert und gesendete Bytes gegen rangefinder_lidartf.c über 300 zufällige Abläufe je Sensor'
expect = 'gleich'
verifies = ["REQ-RANGE-001"]
+++

# Abstandssensoren TFmini, TF02 und TFnova

## Ziel
Rahmen der Benewake-Sensoren lesen, Abstand prüfen, Sensor bei Ausfall neu einstellen, wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct LidarTf { … }
impl LidarTf {
    /// `None`: `hardware` ist kein TF-Sensor. Schickt sonst die Einstellung und stellt den Empfänger auf Anfang.
    /// Der Aufrufer hat den Port mit 115200 Baud geöffnet. C: lidarTFDetect und lidarTFInit
    pub fn new(hardware: u8, port: &mut dyn Serial) -> Option<Self>;
    /// Angaben für `sensors/rangefinder`. C: Felder von rangefinderDev_t
    pub fn info(&self) -> DeviceInfo;
    /// C: lidarTFUpdate
    pub fn update(&mut self, now_ms: u32, port: &mut dyn Serial);
    /// Letzter Messwert in cm oder ein Wert aus `range::`. C: lidarTFGetDistance
    pub fn distance(&self) -> i32;
    /// Rahmen mit falscher Prüfsumme. C: lidarTFerrors
    pub fn errors(&self) -> u32;
}
```

## Vorgaben
- Der letzte Messwert bleibt ohne neue Rahmen stehen (`// C-COMPAT`), vor dem ersten Rahmen ist er 0.
- TFmini und TF02 bekommen den Befehl `tfConfigCmd`, der TFnova nichts.
- Zeitvergleiche: `a.wrapping_sub(b) as i32`. Die beiden Zeitpunkte beginnen wie in C bei 0, nicht bei der Startzeit.
- `DEBUG_SET` entfällt. Senden mit `port.write_all`.

## Tests
`lidar_tf_answers` zeigt den C-Aufruf. Rust startet mit derselben Zeit; beide Seiten bekommen dieselben Bytes.
- Alle drei Sensoren (2, 3, 8): Startbytes; alle anderen Nummern 0 bis 20 liefern `None`
- Abstände 0, 9, 10, 39, 40, 1200, 1201, 1400, 1401, 2200, 2201, 65535; Byte 4 und Byte 5 je 0 bis 255
- Falsche Prüfsumme: Messwert bleibt, `errors` gleich `"rangefinder_lidartf.c:lidarTFerrors"` (`u32`)
- Rahmen in Stücken von 1 bis 9 Bytes, mit Müll und einzelnen `0x59` davor
- Ausfall: Zeitpunkte der Neueinstellung über 3 s in Schritten von 10 ms gleich
- 300 zufällige Abläufe je Sensor zu 100 Schritten aus richtigen, falschen und abgeschnittenen Rahmen und Pausen von 0 bis 600 ms

## Nicht im Umfang
- Öffnen des Ports, Filter in `sensors/rangefinder.c`

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
