+++
id = "T-898"
title = "Empfänger: Funkstärke und Verbindungsqualität"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RX-002"]
targets = []
paths = ["crates/bf-rx/src/link.rs", "crates/bf-rx/tests/link.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "crates/bf-common/src/filter.rs:120-172",
  "ref/betaflight/src/main/rx/rx.h:196-216",
  "ref/betaflight/src/main/rx/rx.c:497-507",
  "ref/betaflight/src/main/rx/rx.c:515-540",
  "ref/betaflight/src/main/rx/rx.c:884-896",
  "ref/betaflight/src/main/rx/rx.c:912-919",
  "ref/betaflight/src/main/rx/rx.c:940-1007",
  "ref/betaflight/src/main/rx/rx.c:1077-1080",
  "ref/betaflight/src/main/rx/rx.c:415-440",
]

[[test]]
id = "T-898-1"
level = "host"
command = 'cargo test -p bf-rx --test link'
measure = 'alle Quellen über je 20 s, Ausgabe nach jedem Schritt gegen C'
expect = 'gleich'
verifies = ["REQ-RX-002"]
+++

# Empfänger: Funkstärke und Verbindungsqualität

## Ziel
RSSI, Verbindungsqualität und Sendeleistung für OSD, App und CLI.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, PartialEq)] pub enum RssiSource { None, Adc, RxChannel, RxProtocol, Msp, FrameErrors, Crsf, Mavlink }   // 0..=7
#[derive(Clone, Copy, PartialEq)] pub enum LqSource { None, Crsf, Ghst, Mavlink }
pub struct Link { pub rssi_source: RssiSource, pub lq_source: LqSource, pub rf_mode: u8, pub uplink_mw: u16, pub antenna: u8, … }
impl Link {
    pub fn new(rx: &RxConfig, provider: u8, rssi_adc: bool) -> Self;
    pub fn report(&mut self, r: &LinkReport);                                   // Bericht eines Decoders
    pub fn frame(&mut self, valid: bool, delta_us: i32);                        // setLinkQuality
    pub fn msp_rssi(&mut self, now_us: u32, value: u8);
    /// `adc` = 12-Bit-Rohwert, `channel_us` = Wert des RSSI-Kanals
    pub fn update(&mut self, now_us: u32, rx: &RxConfig, adc: Option<u16>, channel_us: f32);
    pub fn rssi(&self, rx: &RxConfig) -> u16;  pub fn rssi_percent(&self, rx: &RxConfig) -> u8;
    pub fn rssi_dbm(&self) -> i16;  pub fn rsnr(&self) -> i16;  pub fn link_quality(&self) -> u16;  pub fn link_quality_percent(&self) -> u16;
}
```

## Vorgaben
- Auswahl der Quelle wie in den `…Init`-Funktionen, danach `rxInit`: CRSF setzt `Crsf` und LQ `Crsf`; GHST `RxProtocol` und LQ `Ghst`; FPORT und SRXL2 `RxProtocol`; SBUS mit `rssi_src_frame_errors` `FrameErrors`; `rssi_adc` gewinnt immer, sonst gewinnt `rssi_channel > 0`.
- Spektrum meldet RSSI mit Quelle `RxProtocol`.
- `report` bei CRSF: Ist `rssi_source` nicht `Crsf`, wird der ganze Bericht verworfen, wie die Bedingung im C-Empfang. `rssi…` wirkt nur, wenn die Quelle zum Protokoll passt.
- `setRssi` glättet nur bei `FrameErrors` mit `frameErrFilter`; `GET_FRAME_ERR_LPF_FREQUENCY` und `FRAME_ERR_RESAMPLE_US` stehen in `rx.h`.
- `rssiSum`, `rssiCount` und die Summe der 16 Werte sind `u16`: mit `wrapping_add`.
- `frame` läuft bei **jeder** Abfrage, auch ohne neuen Rahmen.
- `updateRSSI`: `k2` aus der vergangenen Zeit; bei mehr als 250 ms nur die Zeit merken. Der Filterzustand bleibt.
- `rssi_scale / 100.0 * wert + rssi_offset * 10.24` in dieser Folge, dann `u16`.
- C-Variablen: `rssi`, `rssiRaw`, `linkQuality` (`u16`), `rssiDbm`, `rsnr` (`i16`), `rssiSource`, `linkQualitySource` (`u8`). Die ADC-Quelle fehlt im Orakel: mit festen Beispielen prüfen (4095 → 1023, 2048 → 512).

## Nicht im Umfang
- Statistik `rc_stats`

## Fertig wenn
- Alle Tests bestanden
