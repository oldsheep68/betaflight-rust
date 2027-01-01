+++
id = "T-1396"
title = "OSD über MSP für digitale Brillen"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-OSD-020"]
targets = []
paths = ["crates/bf-io/src/osd/msp_display.rs", "crates/bf-io/tests/osd_msp_display.rs"]
context = [
  "ref/betaflight/src/main/io/displayport_msp.c:43-187",
  "ref/betaflight/src/main/io/displayport_msp.c:219-279",
  "ref/betaflight/src/main/io/displayport_msp.h:29-48",
  "ref/betaflight/src/main/drivers/display.c:34-120",
  "ref/betaflight/src/main/drivers/osd.h:28-50",
  "crates/bf-config/src/gen_pg.rs:2519-2527",
  "crates/bf-config/src/gen_pg.rs:2043-2047",
  "crates/bf-io/src/osd/mod.rs:384-420",
  "crates/bf-hal-api/src/serial.rs:8-26",
  "crates/bf-msp/src/encoder.rs:9-46",
  "crates/bf-msp/src/encoder.rs:73-80",
  "crates/bf-io/tests/common/mod.rs:477-489",
]

[[test]]
id = "T-1396-1"
level = "host"
command = 'cargo test -p bf-io --test osd_msp_display'
measure = 'Gesendete Bytes jeder Funktion gegen displayport_msp.c, 20000 zufällige Aufrufe'
expect = 'gleich'
verifies = ["REQ-OSD-020"]
+++

# OSD über MSP für digitale Brillen

## Ziel
Den Bildschirm einer digitalen Brille über MSP beschreiben wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Zeilen und Spalten nach dem Videosystem. C: displayPortMspInit
pub fn canvas(vcd: &VcdProfile, osd: &OsdConfig, profile: &DisplayPortProfileMsp) -> (u8, u8);   // Spalten, Zeilen
/// Was über einen Aufruf hinaus bleibt
#[derive(Clone, Copy, Debug, Default)]
pub struct MspDisplayState { pub cols: u8, pub rows: u8, /// C: grabCount
    pub grab_count: i8, /// C: useDeviceBlink
    pub device_blink: bool }
/// Bildschirm während eines Durchlaufs
pub struct MspDisplay<'a> { … }
impl<'a> MspDisplay<'a> {
    pub fn new(state: &'a mut MspDisplayState, profile: &'a DisplayPortProfileMsp, port: &'a mut dyn Serial) -> Self;
    /// Grösse, Blinken und die Meldungen beim Start. C: displayPortMspInit mit displayInit
    pub fn init(&mut self, vcd: &VcdProfile, osd: &OsdConfig);
    pub fn grab(&mut self);          // C: displayGrab
    pub fn release(&mut self);       // C: displayRelease
    pub fn release_all(&mut self);   // C: displayReleaseAll
}
impl Screen for MspDisplay<'_> { … }
impl Display for MspDisplay<'_> { … }
```

## Vorgaben
- Jede Meldung geht mit `bf_msp::encoder::encode` als MSP V1, Befehl 182 (`MSP_DISPLAYPORT`, in `src/main/msp/msp_protocol.h` nachsehen), Richtung `>` hinaus: Kopf, Daten, Schluss mit `write_all`. `crates/bf-io/src/vtx/msp.rs` zeigt den Aufruf.
- `write`: leerer Text sendet nichts; höchstens 30 Zeichen; `text` enthält keine 0, ein Zeichen 0 beendet den Text wie in C.
- `fontSelection` mit `attr & 3`, danach mit der Maske aus `displayport_msp.h`; Blinken 0x80 setzt das Blinkbit.
- `busy` ist `false`, `ready` ist `true`, `heartbeat` sendet und liefert `false`, `draw` sendet und liefert `false`, `begin` und `commit` tun nichts, `logo` liefert `false`.
- `grab` sendet Lebenszeichen und Löschen. `clear` sendet unabhängig von `wait`.
- `canvas`: Zeilen und Spalten sind in C `uint8_t`; negative Anpassungen laufen über (`as u8`). Die Anpassung des Videosystems (`USE_OSD_SD`, `USE_OSD_HD`) entfällt, beides ist eingebaut.
- Schriftzeichen übertragen (`USE_MSP_DISPLAYPORT_FONT`) entfällt.

## Tests
`boot_vtx_msp` in `crates/bf-io/tests/common/mod.rs` öffnet eine MSP-Schnittstelle an UART3 (Kennung 52 plus 1 = `UART`). Danach in C `displayPortMspSetSerial(UART)` und `displayPortMspInit()`, das Ergebnis ist der Zeiger für `displayWrite`, `displaySys`, `displayGrab` usw. Zuerst zeigen, dass C überhaupt sendet.
- Start: Bytes und Grösse für alle vier Videosysteme mit Anpassungen -5, 0 und 5 und Leinwänden 53x20, 60x22 und 30x16
- `write` mit Längen 0, 1, 29, 30, 31 und 60, alle Stufen, mit und ohne Blinken, zufällige `fontSelection` 0..=255
- `system` 0 bis 10, `clear`, `draw`, `redraw`, `heartbeat`
- `grab`, `release`, `release_all` verschachtelt, `grabbed` gleich wie `displayIsGrabbed`
- 20000 zufällige Aufrufe in Folge, Bytes nach jedem Aufruf gleich

## Nicht im Umfang
- Wahl der Schnittstelle, `txBytesFree`, CMS

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
