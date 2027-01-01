+++
id = "T-1620"
title = "Telemetrie für Spektrum-Empfänger (SRXL, SRXL2)"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/srxl.rs", "crates/bf-io/tests/telemetry_srxl.rs"]
context = [
  "ref/betaflight/src/main/telemetry/srxl.c:90-144",
  "ref/betaflight/src/main/telemetry/srxl.c:184-215",
  "ref/betaflight/src/main/telemetry/srxl.c:217-240",
  "ref/betaflight/src/main/telemetry/srxl.c:245-254",
  "ref/betaflight/src/main/telemetry/srxl.c:257-268",
  "ref/betaflight/src/main/telemetry/srxl.c:293-343",
  "ref/betaflight/src/main/telemetry/srxl.c:361-408",
  "ref/betaflight/src/main/telemetry/srxl.c:434-465",
  "ref/betaflight/src/main/telemetry/srxl.c:495-505",
  "ref/betaflight/src/main/telemetry/srxl.c:508-533",
  "ref/betaflight/src/main/telemetry/srxl.c:540-607",
  "ref/betaflight/src/main/telemetry/srxl.c:644-675",
  "ref/betaflight/src/main/telemetry/srxl.c:730-763",
  "ref/betaflight/src/main/io/displayport_srxl.c:68-84",
  "crates/bf-io/src/date_time.rs:28-111",
  "crates/bf-io/tests/common/srxl.rs:13-110",
  "crates/bf-io/tests/common/mod.rs:141-150",
]

[[test]]
id = "T-1620-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_srxl'
measure = 'Rahmen gegen das C-Original über 20000 Aufrufe mit zufälligem Flugzustand'
expect = 'gleich'
verifies = ["REQ-TLM-002"]
+++

# Telemetrie für Spektrum-Empfänger (SRXL, SRXL2)

## Ziel
Die Rahmen für Spektrum-Sender bauen und in derselben Reihenfolge wie C liefern: QOS, RPM und dazwischen reihum Strom, GPS, Videosender und Text.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Was der Videosender meldet. C: collectVtxTmData
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SrxlVtx {
    /// C: vtxDevType_e: 1 RTC6705, 3 SmartAudio, 4 Tramp, 5 MSP; 0 oder 0xFF: keiner
    pub kind: u8,
    /// Band und Kanal ab 1, Leistungsstufe, Pit-Modus. `None`: mindestens einer der drei Werte fehlt
    pub state: Option<(u8, u8, u8, bool)>,
    /// C: vtxCommonLookupPowerValue, 0 wenn unbekannt
    pub power_value: u16,
}
pub struct SrxlInput<'a> {
    pub now_us: u32,
    pub data: &'a FlightData,
    /// C: telemetryConfig()->report_cell_voltage
    pub report_cell_voltage: bool,
    /// °C, `None` ohne Messung (C ohne USE_ADC_INTERNAL)
    pub core_temperature: Option<i16>,
    /// `None`: DShot-Telemetrie aus. C: getDshotRpmAverage
    pub dshot_rpm: Option<f32>,
    /// `None`: Uhrzeit unbekannt. C: rtcGetDateTime
    pub clock: Option<DateTime>,
    pub vtx: SrxlVtx,
    /// Ein Menü ist auf dem Sender offen. C: cmsInMenu und pCurrentDisplay
    pub menu: bool,
}
#[derive(…Default)]
pub struct Srxl { … }
impl Srxl {
    /// C: spektrumTmTextGenPutChar
    pub fn put(&mut self, col: u8, row: u8, c: u8);
    /// C: srxlClearScreen; `grabbed`: grabCount != 0
    pub fn clear(&mut self, grabbed: bool);
    /// Nächster Rahmen; `None`: in diesem Durchgang nichts. C: processSrxl
    pub fn next(&mut self, input: &SrxlInput) -> Option<[u8; 16]>;
}
/// C: srxlInitializeFrame, srxlFinalize ohne srxl2
pub fn srxl_frame(payload: &[u8; 16]) -> [u8; 21];
/// 0xA6, 0x80, 22, Gerät, Nutzdaten, Prüfsumme. C: srxl2InitializeFrame, srxl2FinalizeFrame
pub fn srxl2_frame(device: u8, payload: &[u8; 16]) -> [u8; 22];
```

## Vorgaben
- `sbufWriteU16` und `sbufWriteU32` schreiben klein zuerst, `sbufWriteU16BigEndian` gross zuerst. `Writer` in `bf_common::sbuf` kann `u8`, `u16`, `u32`, `u16_be`, `data`.
- Prüfsumme in beiden Rahmen: `bf_common::crc::crc16_ccitt_update(0, …)`, gross zuerst. SRXL rechnet ab Byte 3, SRXL2 über alle Bytes davor.
- Drehzahl: `data.esc.combined.rpm` als `i16`, in C über `uint32_t` (negative Werte werden riesig, also 60000000 / 999), nur wenn `data.esc.enabled != 0`. Ist sie 0 und `dshot_rpm` gesetzt: `libm::rintf`.
- Zellspannung und Spannung: `data.battery.average_cell_voltage()`, `data.battery.voltage`. GPS eingeschaltet: Bit 7 in `data.features`; Fix: `data.state(state_flag::GPS_FIX)`; `GPS_MIN_SAT_COUNT` = 4.
- `C-FIX(F-105)`: Kennung für über 99 Grad aus dem Betrag; Höhe unten `(|alt_cm| / 10) % 10000`, oben `|alt_cm| / 100000`.
- `srxl2_frame`: Länge 22 im dritten Byte.
- Bandnummern zu Spektrum: 4 → 0, 5 → 1, 3 → 2, 2 → 3, 1 → 4; andere bleiben. Kanal `wrapping_sub(1)`; ohne `state` sind alle Werte 0, der Kanal also 255.
- Leistung zu Spektrum: erster Index `i` mit `T[i] >= power`, ohne Treffer unverändert. T für RTC6705 `[1,1,1,1,2,2,2,2]`, SmartAudio `[1,1,1,1,2,3,4,2]`, Tramp `[1,1,1,2,3,4,5,3]`; MSP hat keine Tabelle. Region 0xFF.
- Die Texte aus `srxlClearScreen`: `CMS_STARTUP_HELP_TEXT1` = "MENU:THR MID", `…TEXT2` = "+ YAW LEFT", `…TEXT3` = "+ PITCH UP". `put` nimmt 9 Zeilen zu 12 Spalten an, übertragen werden 13 Zeichen (das letzte bleibt 0).
- Felder für zuletzt gesendete Werte und Zeiten liegen in `Srxl`. Zeitdifferenzen mit `wrapping_sub`. no_std, kein `unwrap`, kein `panic`, kein Heap; `DEBUG_SET` entfällt.

## Tests
`CSrxl` startet C; `c.next(us)` liefert die Nutzdaten, `c.frame(us)` und `frame2` den ganzen Rahmen, `c.vtx(…)` setzt den Videosender, `c.menu`, `c.put`, `c.clear` den Text. `apply(&c.fc, &data)` überträgt den Flugzustand; C misst keine Kerntemperatur (`None`).
- 20000 Aufrufe mit `random_data`, Schrittweite 1 bis 40 ms, selten 3 s; Flugzustand nur in jedem fünften Aufruf neu, damit gleiche Werte vorkommen. Vor dem Vergleich `gps.alt_cm` auf 0..=655_350 und `gps.lon` auf -999_999_999..=1_800_000_000 begrenzen (F-105); alle sieben Rahmenarten kommen mindestens 100-mal vor
- Dazwischen zufällig Zeichen schreiben (auch Spalte 12, 13, Zeile 9), löschen, Menü auf und zu
- Videosender 0, 3, 4, 5 mit allen Bändern 0 bis 5, Kanälen 1 bis 8, Stufen 0 bis 4, Pit an und aus
- Uhrzeit: C mit `fc.func::<extern "C" fn(*const i64) -> bool>("rtcSet")` stellen, danach vergleichen
- `report_cell_voltage` 0 und 1; `srxl_frame` und `srxl2_frame` gegen `frame` und `frame2` (Gerät 0xFF)
- Ohne C: Länge -122,5° setzt Bit 2 und nicht Bit 1; 7000 m und -50 m; Kerntemperatur 25 °C ergibt 77, -10 °C ergibt 14

## Nicht im Umfang
- Zeitpunkt der Übertragung im Empfänger (T-1623)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
