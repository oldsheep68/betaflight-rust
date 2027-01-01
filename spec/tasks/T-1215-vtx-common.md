+++
id = "T-1215"
title = "Videosender: gemeinsame Funktionen"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-VTX-001"]
targets = []
paths = ["crates/bf-io/src/vtx/common.rs", "crates/bf-io/tests/vtx_common.rs"]
context = [
  "ref/betaflight/src/main/drivers/vtx_common.c:43-300",
  "crates/bf-io/src/vtx/mod.rs",
  "crates/bf-io/src/vtx/table.rs:1-90",
  "crates/bf-io/tests/common/mod.rs:14-47",
  "crates/bf-common/src/sbuf.rs:82-180",
]

[[test]]
id = "T-1215-1"
level = "host"
command = 'cargo test -p bf-io --test vtx_common'
measure = 'Aufrufe am Gerät und Statusbytes gegen C'
expect = 'gleich'
verifies = ["REQ-VTX-001"]
+++

# Videosender: gemeinsame Funktionen

## Ziel
Wählt Band, Kanal und Frequenz unabhängig vom Gerät und meldet den Zustand an die App.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Default)]
pub struct VtxCommon { … } // selectedBand, selectedChannel
impl VtxCommon {
    pub fn set_band_and_channel(&mut self, dev: &mut dyn VtxDevice, table: &VtxTable, band: u8, channel: u8);
    pub fn set_power_by_index(&self, dev: &mut dyn VtxDevice, table: &VtxTable, index: u8);
    pub fn set_frequency(&mut self, dev: &mut dyn VtxDevice, freq: u16);
    pub fn band_and_channel(&self, dev: &dyn VtxDevice, table: &VtxTable) -> Option<(u8, u8)>;
    /// Antwort auf MSP2_GET_VTX_DEVICE_STATUS. C: vtxCommonSerializeDeviceStatus
    pub fn serialize_status(&self, dev: &dyn VtxDevice, table: &VtxTable, out: &mut Writer);
}
```

## Vorgaben
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Reine Tabellenabfragen stehen schon in `table.rs`.
- `set_band_and_channel`: SmartAudio (`kind() == 3`) bekommt bei eigenen Bändern nur die Frequenz.
- Leistungsstufen und Zusatzangaben am Ende wie `vtxCommonSerializePowerLevels` und `…CustomDeviceStatus`. Fehlende Werte sind 0, das Gültigkeitsbyte davor sagt es.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- Prüfgerät: C-Struktur mit eigener Funktionstabelle aus `extern "C" fn` in der Reihenfolge von `vtxVTable_t` (process, getDeviceType, isReady, setBandAndChannel, setPowerByIndex, setPitMode, setFrequency, getBandAndChannel, getPowerIndex, getFrequency, getStatus, getPowerLevels, serializeCustomDeviceStatus); `vtxDevice_t` ist ein Zeiger darauf. Rust-Prüfgerät mit denselben Antworten; beide schreiben ihre Aufrufe mit. Antworten und Mitschrift in `thread_local!`.
- Tabelle über `boot_vtx(4, …)` und `vtx_table` einstellen, Gerät mit `vtxCommonSetDevice` austauschen
- 5000 zufällige Folgen aus allen Funktionen mit Band und Kanal 0 bis 9, `kind` 3, 4, 5, mit eigenen und Werksbändern
- Status als Bytes vergleichen (`sbuf_t` sind zwei Zeiger: Schreibstelle, Ende)

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
