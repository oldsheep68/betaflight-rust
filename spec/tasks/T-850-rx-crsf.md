+++
id = "T-850"
title = "Empfänger CRSF (Crossfire, ExpressLRS)"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/crsf.rs", "crates/bf-rx/tests/crsf.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-common/src/crc.rs:1-87",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/crsf.c:230-275",
  "ref/betaflight/src/main/rx/crsf.c:280-308",
  "ref/betaflight/src/main/rx/crsf.c:313-343",
  "ref/betaflight/src/main/rx/crsf.c:357-638",
  "ref/betaflight/src/main/rx/crsf_protocol.h:25-157",
]

[[test]]
id = "T-850-1"
level = "host"
command = 'cargo test -p bf-rx --test crsf'
measure = 'Status, Kanäle, Rahmenzeit nach jedem Byte gegen C, 200000 Zufallsbytes'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger CRSF (Crossfire, ExpressLRS)

## Ziel
Der Decoder für CRSF: 16 Kanäle, Teilrahmen und Funkstatistik.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Crsf { … }
impl Crsf {
    pub const CHANNELS: usize = 16;
    pub fn new(cfg: &RxConfig) -> Self;
    pub fn settings(cfg: &RxConfig) -> SerialSettings;
    pub fn byte(&mut self, now_us: u32, b: u8);
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8;
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
}
```

## Vorgaben
- Schnittstelle aller Decoder: `new`, `byte`, `status`, `raw`, `frame_time_us`, `settings`, wie in `frame.rs` beschrieben. Kein Zugriff auf Hardware.
- `now_us` läuft über: Zeitdifferenzen mit `wrapping_sub(..) as i32`.
- `raw(ch)` liefert für `ch` ausserhalb der Kanäle 0.0 und löst nie einen Panic aus. Beliebige Bytefolgen dürfen nie zu einem Panic führen: Test mit 200000 Zufallsbytes und zufälligen Abständen.
- Pausen: In C steht `microsISR()`; das ist hier `now_us`.
- 420000 Baud, sendet auch, `half_duplex` und `push_pull` nach `CRSF_PORT_OPTIONS`: gegen `fc.uart_settings(0)` prüfen (Betriebsart 3 = RXTX, Optionen 16 = Eindraht aus: Bitwerte stehen in `drivers/serial.h`).
- Auf dem F405 ist `USE_CRSF_V3` aktiv, im Orakel nicht. Übernehmen: nur `CRSF_FRAMETYPE_LINK_STATISTICS_TX` (0x1D), geprüft mit festen Beispielen. Baudaushandlung, Befehlsrahmen, MSP und Displayport-Rahmen nicht: solche Rahmen werden mit gültiger Prüfsumme gelesen und ignoriert. Rahmenzeit fest `CRSF_TIME_NEEDED_PER_FRAME_US`.
- Zwei Rahmenpuffer wie C: `crsfFrame` und die Kopie `crsfChannelDataFrame`.
- Statistik: Der Decoder prüft keine Quellen, das tut `link.rs`. Er legt sie beim Eintreffen ab und meldet sie im nächsten `status`: `rssi`, `rssi_dbm`, `rsnr` als `Filtered`, dazu `link_quality`, `rf_mode`, `uplink_mw`, `antenna`. Bei 0x1D nur die Felder, die C dort setzt.
- `crsfCheckRssi`: mehr als 250 ms ohne Statistik (Startzeit 0) meldet bei jedem `status` `rssi = Direct(0)`, `rssi_dbm = Direct(-130)`, `rsnr = Direct(-30)`, `link_quality = Some(0)`. Werte für Minimum aus `crsf_protocol.h` prüfen.
- `rssi` aus dBm: `scaleRangeCrsfRssi` ist eine lineare Umrechnung von `CRSF_RSSI_MIN..CRSF_RSSI_MAX` auf 0..1023 mit der Rechenfolge aus `DEFINE_SCALE_FN` (`bf_common::maths::scale_rangef` nutzen, wenn bitgleich).
- Startwert der Kanäle: `(16 * midrc) / 10 - 1408`, ganzzahlig.
- 0x17 mit zu vielen Kanälen: nur bis Kanal 16 lesen; der Leseindex bleibt im Puffer (64 Byte).
- Statistik gegen C prüfen über die Variablen `rssiRaw` (`u16`), `linkQuality` (`u16`), `rfMode` (`u8`), `uplinkTxPwrMw` (`u16`), `rssiDbmRaw` (`i16`).
- C-Seite: `CReceiver::new(provider, |cfg| …)` aus `bf_oracle_fc::flight`, dann `byte(now_us: u64, b)`, `status()`, `process()`, `channel_count()`, `raw(ch: u8)`, `frame_time()`. Nach jedem Byte Status, alle Kanäle (`to_bits()`) und Rahmenzeit vergleichen.
- Folge: 500 gültige Rahmen mit Zufallskanälen, dazwischen verfälschte, abgeschnittene, doppelte und zeitlich gedehnte Rahmen sowie Müll. Der Test zählt gültige, verworfene und abgebrochene Rahmen; alle Zähler müssen über 0 sein.

## Nicht im Umfang
- Baudaushandlung (CRSF v3), Telemetrie, MSP über CRSF

## Fertig wenn
- Alle Tests bestanden
