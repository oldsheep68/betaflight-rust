+++
id = "T-1623"
title = "Spektrum- und SRXL2-Empfänger: Telemetrie senden, Videosteuerung melden"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RX-020"]
targets = []
paths = ["crates/bf-rx/src/spektrum.rs", "crates/bf-rx/src/srxl2.rs", "crates/bf-rx/tests/spektrum_telemetry.rs"]
context = [
  "ref/betaflight/src/main/rx/spektrum.c:107-144",
  "ref/betaflight/src/main/rx/spektrum.c:155-173",
  "ref/betaflight/src/main/rx/spektrum.c:312-340",
  "ref/betaflight/src/main/rx/spektrum.c:351-365",
  "ref/betaflight/src/main/rx/spektrum.c:391-399",
  "ref/betaflight/src/main/rx/spektrum.h:20-50",
  "ref/betaflight/src/main/rx/srxl2.c:216-242",
  "ref/betaflight/src/main/rx/srxl2.c:467-476",
  "ref/betaflight/src/main/rx/srxl2.c:531-555",
  "crates/bf-rx/src/spektrum.rs:1-24",
  "crates/bf-rx/src/spektrum.rs:148-185",
  "crates/bf-rx/src/spektrum.rs:195-283",
  "crates/bf-rx/src/spektrum.rs:356-412",
  "crates/bf-rx/src/srxl2.rs:101-150",
  "crates/bf-rx/src/srxl2.rs:344-362",
  "crates/bf-rx/src/srxl2.rs:370-373",
  "crates/bf-rx/src/srxl2.rs:445-464",
  "crates/bf-oracle-fc/src/flight.rs:111-163",
]

[[test]]
id = "T-1623-1"
level = "host"
command = 'cargo test -p bf-rx --test spektrum_telemetry'
measure = 'Zustand, Kanäle, gesendete Bytes und Steuerworte gegen das C-Original'
expect = 'gleich'
verifies = ["REQ-RX-020"]
+++

# Spektrum- und SRXL2-Empfänger: Telemetrie senden, Videosteuerung melden

## Ziel
Die beiden vorhandenen Empfänger geben Telemetrierahmen im richtigen Moment zurück und melden Steuerworte für den Videosender.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
Alles Vorhandene bleibt, auch die Signaturen. Dazu kommt:
```rust
impl Spektrum {
    /// Rückkanal einschalten. Nur für SERIALRX_SRXL mit eingeschalteter Telemetrie an einem eigenen Port. C: srxlEnabled
    pub fn enable_telemetry(&mut self);
    /// Wie `settings`, mit Rückkanal: senden und Eindraht. C: spektrumInit
    pub fn settings_with_telemetry(cfg: &RxConfig) -> SerialSettings;
    /// C: srxlTelemetryBufferEmpty
    pub fn telemetry_empty(&self) -> bool;
    /// Rahmen zum Senden bereitlegen, höchstens 21 Bytes. C: srxlRxWriteTelemetryData
    pub fn write_telemetry(&mut self, frame: &[u8]);
    /// Nach PROCESSING_REQUIRED aufrufen; liefert die Länge. C: spektrumProcessFrame
    pub fn process(&mut self, out: &mut [u8; 21]) -> usize;
    /// Steuerwort für den Videosender, einmal gemeldet. C: spektrumHandleVtxControl
    pub fn take_vtx_control(&mut self) -> Option<u32>;
}
impl Srxl2 {
    /// Der Empfänger hat nach Telemetrie gefragt. C: srxl2TelemetryRequested
    pub fn telemetry_requested(&self) -> bool;
    /// Gerät für den Kopf des Rahmens. C: busMasterDeviceId
    pub fn bus_master(&self) -> u8;
    /// Ganzer Rahmen mit 2 Bytes für die Prüfsumme am Ende. C: srxl2FinalizeFrame
    pub fn write_telemetry(&mut self, frame: &[u8; 22]);
    pub fn take_vtx_control(&mut self) -> Option<u32>;
}
```

## Vorgaben
- Geändert werden `crates/bf-rx/src/spektrum.rs`, `crates/bf-rx/src/srxl2.rs` und der neue Test, sonst nichts. Den veralteten Absatz über `srxlEnabled` im Kopf von `spektrum.rs` anpassen.
- `status` in `Spektrum`: `telemetryFrameRequestedUs` = 0 heisst wie in C "keine Anfrage"; `SPEKTRUM_TELEMETRY_FRAME_DELAY_US` = 1000. Bei PROCESSING_REQUIRED fällt PENDING weg, COMPLETE bleibt. Das gilt auch in Aufrufen ohne neuen Rahmen.
- In `Srxl2` fehlt in `match command` nur der Zweig `CONTROL_COMMAND_VTX_DATA`; Felder ab Byte 5: Band, Kanal, Pit, Leistung, Leistung in mW (2 Bytes), Region. Fehlende Bytes zählen als 0.
- Ein neues Steuerwort ersetzt ein nicht abgeholtes.

## Tests
`CReceiver::full(provider, edit)` startet C mit Telemetrie; `edit` setzt `cfg.get_mut::<FeatureConfig>().enabledFeatures |= 1 << 10`. Telemetrie in C: `fc.func::<extern "C" fn(*const u8, i32)>("srxlRxWriteTelemetryData")`, Senden mit `c.process()`, danach `c.fc.serial_tx(0)`. Steuerwort: `"spektrum_vtx_control.c:vtxControl_ipc"` (`u32`), vor jedem Schritt auf 0 setzen.
- SRXL: 5000 Rahmen mit zufälligen Kanälen, dazwischen `status` alle 0,3 bis 3 ms, Telemetrie zufällig bereit, erstes Kanalbyte mit und ohne 0x80, jeder fünfte Rahmen mit Steuerwort (0xE im oberen Halbbyte von Byte 12 und 14); Zustand, Kanäle, gesendete Bytes, Steuerwort gleich
- RSSI-Kanal gesetzt und Byte 0 von -128 bis 0: Kanalwerte gleich (dieser Zweig lief bisher nie gegen C)
- `settings_with_telemetry` gegen `c.fc.uart_settings(0)`
- SRXL2: Handschlag wie in `tests/srxl2.rs`, dann 2000 Steuerrahmen mit und ohne Anfrage an 0x30, Telemetrie über `srxl2InitializeFrame`-Inhalt `[0xA6, 0x80, 22, Gerät, 16 Bytes, 0, 0]` mit der C-Funktion `srxl2RxWriteData` (`*const c_void, i32`); gesendete Bytes und `telemetryRequested` (`"srxl2.c:telemetryRequested"`) gleich; Steuerrahmen für den Videosender mit allen Feldwerten 0 bis 255 zufällig
- Alle vorhandenen Tests von `bf-rx` bestehen weiter

## Nicht im Umfang
- Bauen der Rahmen (T-1620), Umsetzen des Steuerworts (T-1621)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-rx --all-targets -- -D warnings` ohne Meldung
