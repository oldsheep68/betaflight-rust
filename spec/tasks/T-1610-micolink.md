+++
id = "T-1610"
title = "Abstands- und Flusssensoren MicoAir MTF-01, MTF-02"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RANGE-001"]
targets = []
paths = ["crates/bf-io/src/range/micolink.rs", "crates/bf-io/tests/range_micolink.rs"]
context = [
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_lidarmt.c:62-127",
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_lidarmt.c:153-306",
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_lidarmt.c:336-344",
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_lidarmt.c:370-380",
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_lidarmt.c:395-415",
  "ref/betaflight/src/main/drivers/rangefinder/rangefinder_lidarmt.c:417-457",
  "crates/bf-io/src/range/mod.rs",
  "crates/bf-hal-api/src/serial.rs:8-26",
  "crates/bf-io/tests/common/range.rs:111-211",
  "crates/bf-io/tests/common/mod.rs:28-31",
  "crates/bf-io/tests/common/mod.rs:33-56",
]

[[test]]
id = "T-1610-1"
level = "host"
command = 'cargo test -p bf-io --test range_micolink'
measure = 'Abstand, Flussmessung und gesendete Bytes gegen das C-Original über 400 zufällige Abläufe'
expect = 'gleich'
verifies = ["REQ-RANGE-001"]
+++

# Abstands- und Flusssensoren MicoAir MTF-01, MTF-02

## Ziel
Die vier MicoAir-Module im Micolink-Protokoll lesen, mit Lebenszeichen zum Umschalten auf dieses Protokoll.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Micolink { … }
impl Micolink {
    /// `None`: `hardware` ist keines der vier Module.
    /// C: getMTRangefinderDeviceConf und mtOpenPort
    pub fn new(hardware: u8, now: Now) -> Option<Self>;
    /// C: Felder von rangefinderDev_t
    pub fn info(&self) -> DeviceInfo;
    /// C: Felder von opticalflowDev_t
    pub fn flow_info(&self) -> FlowInfo;
    /// Bytes auswerten, nötigenfalls senden. C: `update` von rangefinderDev_t
    pub fn update(&mut self, now: Now, port: &mut dyn Serial);
    /// Neuer Messwert in cm, sonst `NO_NEW_DATA`; jeder Wert kommt nur einmal. C: `read` von rangefinderDev_t
    pub fn take_distance(&mut self) -> i32;
    /// Fluss von vorn beginnen. C: `init` von opticalflowDev_t
    pub fn start_flow(&mut self, now: Now);
    /// C: `update` und `read` von opticalflowDev_t
    pub fn flow(&mut self, now: Now, port: &mut dyn Serial) -> FlowData;
}
```

## Vorgaben
- Das erste Lebenszeichen geht beim ersten Aufruf ohne vorherigen Rahmen hinaus: `last_frame_ms = now.ms - 1000`. In C wird der Port beim Start geöffnet; der Test gleicht das aus, indem er zuerst auf beiden Seiten einen gültigen Rahmen verarbeitet, danach die Nummer des Lebenszeichens aus C (`"rangefinder_lidarmt.c:mtHeartbeatSeq"`, `u8`) mit der eigenen vergleicht.
- Auch Rahmen mit anderer Nachrichtennummer und gültiger Prüfsumme gelten als Lebenszeichen des Moduls.
- Güte: `(flowQualitySum / flowFrames) * 100 / 255` in `u32`, Rate: `flowSumX as f32 / flowFrames as f32 / 100.0` in dieser Reihenfolge.
- Ein Lebenszeichen je Aufruf, sowohl aus der Abstands- als auch aus der Flussaufgabe.
- `CSensor::new` hat den Fluss in C schon vor `c.now()` gestartet. Der Test startet ihn darum auf beiden Seiten zur selben Zeit neu: in C mit `c.fc.func::<extern "C" fn(*mut c_void)>("rangefinder_lidarmt.c:mtOpticalflowInit")(null_mut())`, in Rust mit `start_flow(c.now())`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32`, Summen mit `wrapping_add`.
- Öffnen des Ports macht der Aufrufer (115200 Baud, senden und empfangen). `sent` in Rust ist `port.tx`.
- Beide Aufgaben (Abstand, Fluss) lesen denselben Port; der Zustand liegt darum in einem Typ.

## Tests
`CSensor` in `tests/common/range.rs` startet C und ruft es über `update_range`, `read_range`, `update_flow`, `read_flow` auf; `tests/range_c_side.rs` zeigt einen Rahmen. Rust startet mit `c.now()`, danach bekommen beide Seiten in jedem Schritt dieselbe Zeit und dieselben Bytes. Nach jedem Schritt vergleichen: Abstand, `FlowData` (Raten als Bitmuster mit `to_bits`), gesendete Bytes.
- `info` und `flow_info` gegen `range_info` und `flow_info`
- Nummern 0 bis 20: nur 4 bis 7 liefern `Some`
- Je Modul Abstand 0, 1, 79, 80, Höchstwert in mm und eins mehr, `u32::MAX`; `dis_status` und `flow_status` 0, 1, 2; Güte 0, 1, 254, 255
- Nutzlast 0, 19, 20, 21, 64, 65 und 255 Bytes; bei mehr als 64 beginnt die Suche neu
- 5 s ohne Bytes in Schritten von 10 ms: gleiche Lebenszeichen, die Laufnummer läuft über 255 hinaus
- 400 zufällige Abläufe zu 200 Schritten: Schrittweite 1 bis 40 ms, selten 0,9 bis 3 s; je Schritt 0 bis 4 Rahmen, richtig, mit falscher Prüfsumme, abgeschnitten oder mit Müll davor, in Stücken an beliebiger Stelle geteilt; in jedem Schritt zufällig nur Abstand, nur Fluss oder beides abholen. Im Test zählen, dass gültige Abstände, `OUT_OF_RANGE`, brauchbarer Fluss und Fluss mit Güte 0 je mindestens 100-mal vorkamen

## Nicht im Umfang
- Filter in `sensors/rangefinder.c` und `sensors/opticalflow.c` (T-1616, T-1618)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
