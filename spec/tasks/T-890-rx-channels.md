+++
id = "T-890"
title = "Empfänger: Kanalbereiche, Reihenfolge, Startwerte"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RX-002"]
targets = []
paths = ["crates/bf-rx/src/channels.rs", "crates/bf-rx/tests/channels.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "crates/bf-config/src/gen_pg.rs:300-303",
  "crates/bf-config/src/gen_pg.rs:654-661",
  "crates/bf-common/src/maths.rs:203-260",
  "crates/bf-flight/src/shared.rs:405-430",
  "ref/betaflight/src/main/rx/rx.c:234-238",
  "ref/betaflight/src/main/rx/rx.c:321-460",
  "ref/betaflight/src/main/rx/rx.c:710-746",
  "ref/betaflight/src/main/rx/rx.c:864-872",
]

[[test]]
id = "T-890-1"
level = "host"
command = 'cargo test -p bf-rx --test channels'
measure = 'Startwerte, Bereiche, Reihenfolge und Text für 2000 Konfigurationen gegen C'
expect = 'bitgleich'
verifies = ["REQ-RX-002"]
+++

# Empfänger: Kanalbereiche, Reihenfolge, Startwerte

## Ziel
Rohwerte eines Rahmens werden in die richtige Reihenfolge gebracht und auf den eingestellten Bereich gestreckt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Channels { pub raw: [f32; 18], pub count: usize, … }        // raw = rcRaw in µs
impl Channels {
    pub fn new(rx: &RxConfig, ranges: &[RxChannelRangeConfigs; 4], receiver_channels: usize) -> Self;
    /// `sample(rohkanal)` liest den Empfänger
    pub fn read(&mut self, rx: &RxConfig, sample: impl Fn(usize) -> f32);
}
/// Startwerte von rc_data (Teil von rxInit)
pub fn initial_rc_data(rx: &RxConfig, modes: &[ModeActivationConditions; 20], feature_3d: bool) -> [f32; 18];
/// `map AETR1234`; `false`: Text ungültig, Reihenfolge unverändert
pub fn parse_map(text: &str, map: &mut [u8; 8]);
pub fn pulse_valid(rx: &RxConfig, us: f32) -> bool;
```

## Vorgaben
- `parse_map` arbeitet wie `parseRcChannels` ohne Prüfung und ohne Rückgabe; die Prüfung macht der CLI-Befehl.
- `scaleRangefInit`/`scaleRangefApply` stehen in `common/maths.h`; in Rust gibt es `scale_rangef`. Zuerst prüfen, ob die Rechenfolge gleich ist; sonst Faktor und Verschiebung hier vorab berechnen wie C.
- Ein Rohwert von genau 0.0 (`PPM_RCVR_TIMEOUT`) wird nicht umgerechnet.
- `count` ist das kleinere aus `max_aux_channel + 4` und der Kanalzahl des Empfängers.
- `rcmap[channel]` kann in einer beschädigten Konfiguration grösser als 17 sein: dann 0.0 lesen.
- `pulse_valid`: `us` nach `u16` wandeln (Nachkommastellen fallen weg, negativ wird 0), dann vergleichen.
- Startwert des Scharfschalters: ausserhalb des Bereichs, in dem scharf geschaltet wird. Kanalindex prüfen.
- Tests gegen C: `readRxChannelsApplyRanges` mit CRSF-Rahmen und `rcRaw` (`[f32; 18]`); `rcData` direkt nach `fc.boot`; `parseRcChannels(*const u8, *mut u8)` mit Texten wie `TAER1234`, `AETR`, mit unbekannten Zeichen und doppelten Buchstaben.

## Nicht im Umfang
- Signalverlust (T-895), MSP-Übersteuerung

## Fertig wenn
- Alle Tests bestanden
