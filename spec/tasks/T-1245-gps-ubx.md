+++
id = "T-1245"
title = "GPS: Protokoll UBX"
status = "done"
layer = "core"
depends = ["T-1242"]
requirements = ["REQ-GPS-001"]
targets = []
paths = ["crates/bf-io/src/gps/ubx.rs", "crates/bf-io/tests/gps_ubx.rs"]
context = [
  "ref/betaflight/src/main/io/gps.c:202-208",
  "ref/betaflight/src/main/io/gps.c:249-255",
  "ref/betaflight/src/main/io/gps.c:1338-1346",
  "ref/betaflight/src/main/io/gps.h:297-301",
  "ref/betaflight/src/main/io/gps.c:2176-2352",
  "ref/betaflight/src/main/io/gps.c:2382-2394",
  "ref/betaflight/src/main/io/gps.c:2582-2810",
  "ref/betaflight/src/main/io/gps.c:390-401",
  "crates/bf-io/src/gps/time.rs:1-60~",
  "crates/bf-io/src/gps/mod.rs",
  "crates/bf-io/src/data.rs:62-104",
  "crates/bf-io/tests/common/mod.rs:348-357",
  "crates/bf-io/tests/common/mod.rs:360-363",
  "crates/bf-io/tests/common/mod.rs:366-430",
  "crates/bf-io/tests/common/mod.rs:439-450",
  "crates/bf-io/tests/c_side.rs:233-249",
]

[[test]]
id = "T-1245-1"
level = "host"
command = 'cargo test -p bf-io --test gps_ubx'
measure = 'Zustand nach jeder Meldung gegen C'
expect = 'gleich'
verifies = ["REQ-GPS-001"]
+++

# GPS: Protokoll UBX

## Ziel
Liest die binären Meldungen der u-blox-Empfänger.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UbxEvent {
    /// Position und Geschwindigkeit sind neu. C: Rückgabewert true
    Solution,
    /// MON-VER: `hwVersion` als Hexzahl gelesen (strtoul)
    Version(u32),
    /// CFG-GNSS: Antwort mit [`Ubx::gnss_reply`] bilden
    Gnss,
    /// ACK-ACK und ACK-NACK mit `ubxAck.msgId`
    Ack { msg_id: u8, accepted: bool },
}
pub struct Ubx { … }            // Zustand, Prüfsummen, Zähler, 392 Bytes Nutzdaten, ubxHaveNew…
impl Ubx {
    pub const fn new() -> Self;
    /// C: gpsNewFrameUBLOX
    pub fn push(&mut self, byte: u8, gps: &mut GpsState) -> Option<UbxEvent>;
    pub fn almost_done(&self) -> bool;                       // C: ubloxParsingAlmostDone
    /// Nutzdaten der Antwort auf CFG-GNSS: SBAS nach `sbasMode`, Galileo nach `gps_ublox_use_galileo`; Länge zurück
    pub fn gnss_reply(&self, cfg: &GpsConfig, out: &mut [u8; 132]) -> usize;
    /// Uhrzeit, sobald `date_valid` gesetzt ist; danach `None` bis zur nächsten Meldung. C: setRtcDateTimeFromGps
    pub fn take_time(&mut self) -> Option<DateTime>;
}
```

## Vorgaben
- Felder aus den Rohbytes lesen: kleine Hilfsfunktionen `u16_at`, `u32_at`, `i32_at` mit `get`, ausserhalb 0. Kein `unsafe`, keine Strukturen über die Bytes legen. Die Lage der Felder aus den C-Strukturen berechnen, sie sind ohne Lücken bis auf die üblichen Ausrichtungen.
- `C-COMPAT`: Ist eine Meldung kürzer als erwartet, stehen dahinter noch die Bytes der vorigen. Der Puffer wird darum nie gelöscht.
- `C-FIX(F-065)`: `numConfigBlocks` auf 16 begrenzen (4 + 8 · 16 = 132 Bytes). C schreibt sonst über das Ende des Stapelpuffers.
- `speed_3d`: `sqrt(gs² + vd²) * 0.1` in `f32`, dann `as u32 as u16`. `(uint16_t)` einer negativen Zahl kürzt: `as u16` auf `i32`.
- NAV-STATUS und NAV-SOL löschen nur den Fix (`gps.fix = false`), sie setzen ihn nicht.
- Datum über `time::with_nanos` und `time::from_week`. Ist es ungültig, ändert sich nur `date_valid`; bei NAV-PVT und NAV-SOL bleiben die alten Zahlen stehen.
- NAV-SAT: übrige Plätze `chn: 255`, sonst 0, `sat_count` immer 32. NAV-SVINFO: übrige Plätze 0, höchstens 16.
- `calculateNavInterval`: `u32` mit `wrapping_…`; die Woche hat 604 800 000 ms.

## Tests
Testdatei beginnt mit `mod common;`. Start mit `boot_gps(1, |_| {})`, Bytes mit `gps_byte`, Vergleich mit `gps_state`.
- 300 Abläufe mit je 200 Meldungen: NAV-PVT, -POSLLH, -STATUS, -DOP, -SOL, -VELNED, -SVINFO (0 bis 40 Kanäle), -SAT (0 bis 64 Satelliten), MON-VER, ACK, unbekannte; Nutzdaten zufällig und mit sinnvollen Werten, Geschwindigkeiten bis 600 m/s, Datum in 1980 bis 2099
- gekürzte Meldungen, falsche Prüfsumme A und B, Länge 0 und über 776, `0xB5` an jeder Stelle, Störbytes dazwischen
- nach jedem Byte `Solution` gleich dem Rückgabewert von C, nach jeder Meldung `GpsState` gleich
- MON-VER: `gpsData.platformVersion` (Byte 44 von `gpsData`) zu den Kennungen 00040005, 00040007, 00070000, 00080000, 00190000, 000A0000 und unbekannten
- `gnss_reply` gegen die von C gesendete Meldung (`fc.serial_tx(PORT)`, Nutzdaten ab Byte 6): 0 bis 7 Blöcke, SBAS und Galileo in allen Einstellungen
- eigener Test: 48 Blöcke ohne Panic, Länge 132 (F-065); beliebige Bytes ohne Panic

## Nicht im Umfang
- Einrichten des Empfängers, Baudraten, Senden, Überwachung der Verbindung

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
