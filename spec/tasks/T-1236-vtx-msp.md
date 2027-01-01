+++
id = "T-1236"
title = "Videosender über MSP"
status = "done"
layer = "core"
depends = ["T-1235"]
requirements = ["REQ-VTX-001"]
targets = []
paths = ["crates/bf-io/src/vtx/msp.rs", "crates/bf-io/tests/vtx_msp.rs"]
context = [
  "ref/betaflight/src/main/io/vtx_msp.c:64-80",
  "ref/betaflight/src/main/io/vtx_msp.c:84-96",
  "ref/betaflight/src/main/io/vtx_msp.c:103-157",
  "ref/betaflight/src/main/io/vtx_msp.c:159-265",
  "ref/betaflight/src/main/io/vtx_msp.c:273-392",
  "crates/bf-io/src/vtx/mod.rs",
  "crates/bf-io/src/vtx/table.rs:1-80",
  "crates/bf-io/src/vtx/control.rs:1-60~",
  "crates/bf-msp/src/encoder.rs:1-52",
  "crates/bf-msp/src/encoder.rs:73-80",
  "crates/bf-common/src/crc.rs:60-62",
  "crates/bf-config/src/gen_pg.rs:1671-1682",
  "crates/bf-io/tests/common/mod.rs:473-485",
  "crates/bf-io/tests/common/mod.rs:296-302",
  "crates/bf-io/tests/c_side.rs:266-279",
]

[[test]]
id = "T-1236-1"
level = "host"
command = 'cargo test -p bf-io --test vtx_msp'
measure = 'gesendete Bytes und gemeldete Werte gegen C'
expect = 'gleich'
verifies = ["REQ-VTX-001"]
+++

# Videosender über MSP

## Ziel
Steuert Videosender, die über MSP angebunden sind, etwa die von HDZero und Walksnail.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Nutzdaten von MSP_VTX_CONFIG. C: prepareMspFrame
pub fn config_frame(cfg: &VtxSettingsConfig, table: &VtxTable, low_power: bool, pit_mode: u8, ready: bool) -> [u8; 15];
/// Rahmen für einen CRSF-Empfänger, der MSP weiterleitet. C: mspCrsfPush
pub fn crsf_frame(command: u8, payload: &[u8; 15]) -> [u8; 28];

pub struct MspVtx { … }        // mspConf…, mspVtxConfigChanged, mspVtxLastTimeUs, prevLowPowerDisarmedState, mspVtxStatus
impl MspVtx {
    /// `crsf`: Der Port gehört einem CRSF-Empfänger. C: isCrsfPort
    pub fn new(crsf: bool) -> Self;
    /// Vor jedem `process`: aktuelle Einstellungen und `control::low_power_disarmed`
    pub fn set_input(&mut self, cfg: &VtxSettingsConfig, low_power: bool);
    /// Der Videosender hat geantwortet; gilt nur mit gefüllter Tabelle. C: setMspVtxDeviceStatusReady
    pub fn set_ready(&mut self, table: &VtxTable);
}
impl VtxDevice for MspVtx { … }
```

## Vorgaben
- Über MSP geht der Rahmen mit `bf_msp::encoder::encode`, `Version::V2Native`, Befehl 88 (`MSP_VTX_CONFIG`), Richtung `>`.
- Die Länge des CRSF-Rahmens folgt aus C: Nutzdaten 15, MSP-Kopf 6, MSP-Prüfsumme 1, dazu 5 Bytes CRSF-Kopf und die CRSF-Prüfsumme. Ergibt die Rechnung etwas anderes als 28, gilt C; dann den Rückgabetyp anpassen und im Kommentar begründen.
- `powf(10, dBm / 10)` mit `libm::powf`, dann `as u16`.
- Höchstens ein Rahmen je 200 ms; die Zeit läuft ab dem letzten Senden, Vergleich wie `cmp32`.
- `status` meldet den gewünschten, nicht den bestätigten Pit-Modus (`C-COMPAT`).
- `frequency` kommt aus Band und Kanal, nicht aus `set_frequency`.

## Tests
Testdatei beginnt mit `mod common;`. Start mit `boot_vtx_msp`, Durchgang mit `vtx_process`, Einstellen in C über `vtxCommonSet…`.
- 200 Abläufe mit je 200 Durchgängen, Abstand 1 bis 400 ms, zufällige Einstellungen, scharf und unscharf, alle Werte von `lowPowerDisarm`; gesendete Bytes gleich
- `band_and_channel`, `power_index`, `frequency`, `status`, `power_levels` gegen `vtxCommonGet…` (die Funktion für die Leistungsstufen steht in der `vTable` des Geräts), bereit und nicht bereit, unbekannte Leistung
- `crsf_frame` gegen C: `rxRuntimeState.serialrxProvider` auf CRSF setzen; gelingt das nicht, gegen einen von Hand gerechneten Rahmen aus dem C-Code
- `set_ready` mit leerer Tabelle ändert nichts

## Nicht im Umfang
- Wahl des Ports, MSP über Telemetrie, Anzeige im Menü (CMS)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
