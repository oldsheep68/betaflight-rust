+++
id = "T-865"
title = "Empfänger Spektrum (DSM2, DSMX, SRXL)"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-RX-001"]
targets = []
paths = ["crates/bf-rx/src/spektrum.rs", "crates/bf-rx/tests/spektrum.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-rx/src/frame.rs",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/spektrum.h:25-55",
  "ref/betaflight/src/main/rx/spektrum.c:55-75",
  "ref/betaflight/src/main/rx/spektrum.c:79-188",
  "ref/betaflight/src/main/rx/spektrum.c:342-413",
  "ref/betaflight/src/main/io/spektrum_rssi.c:30-180~",
]

[[test]]
id = "T-865-1"
level = "host"
command = 'cargo test -p bf-rx --test spektrum'
measure = 'Status, Kanäle, Rahmenzeit nach jedem Byte gegen C, 200000 Zufallsbytes'
expect = 'kein Unterschied, kein Panic'
verifies = ["REQ-RX-001"]
+++

# Empfänger Spektrum (DSM2, DSMX, SRXL)

## Ziel
Der Decoder für Spektrum-Satelliten mit 1024 und 2048 Stufen und für SRXL.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Spektrum { … }
impl Spektrum {
    pub const CHANNELS: usize = 12;
    pub fn new(cfg: &RxConfig, provider: u8) -> Self;     // 1 = 2048, 10 = SRXL, 15 = 1024
    pub fn channel_count(&self) -> usize;                 // 12 oder 7
    pub fn settings(cfg: &RxConfig) -> SerialSettings;
    pub fn byte(&mut self, now_us: u32, b: u8);
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8;
    pub fn raw(&self, ch: usize) -> f32;
    pub fn frame_time_us(&self) -> u32;
}
```

## Vorgaben
- `spec/evidence/T-865/entwurf.patch` ist ein Entwurf (mit `git apply` einspielbar), dessen Code alle Tests besteht, dessen Tests aber nur 19 von 39 eingebauten Fehlern bemerken. Code gegen C prüfen, dann die Tests ergänzen: jeder Eintrag der dBm-Tabelle samt Nachbarwerten im Vergleich mit C, alle Systemkennungen, Grenze der Aussetzer je Sekunde, Übergänge an vollen Sekunden, höchste Kanalnummer.
- Schnittstelle aller Decoder: `new`, `byte`, `status`, `raw`, `frame_time_us`, `settings`, wie in `frame.rs` beschrieben. Kein Zugriff auf Hardware.
- `now_us` läuft über: Zeitdifferenzen mit `wrapping_sub(..) as i32`.
- `raw(ch)` liefert für `ch` ausserhalb der Kanäle 0.0 und löst nie einen Panic aus. Beliebige Bytefolgen dürfen nie zu einem Panic führen: Test mit 200000 Zufallsbytes und zufälligen Abständen.
- Pausen: In C steht `microsISR()`; das ist hier `now_us`.
- `rssi_channel` in der Konfiguration zählt ab 1; ergibt der Wert minus 1 (`u8`, Überlauf bei 0) mindestens die Kanalzahl, gilt 0 = aus. Der Kanal `rssi_channel` wird übersprungen.
- `spektrumHandleRSSI` (`io/spektrum_rssi.c`) meldet `rssi` nur, wenn `rssi_channel` passt; genau übernehmen und mit `rssiRaw` in C vergleichen. Die Funktion rechnet in Prozent oder dBm je nach Provider.
- VTX-Steuerung im Rahmen: nur erkennen (die Kanaldaten sind dann 4 Byte kürzer), nicht ausführen.
- SRXL sendet Telemetrie erst später; `status` meldet hier nie `PROCESSING_REQUIRED`.
- Startwert der Kanäle ist 0, `raw` also 988.
- C-Seite: `CReceiver::new(provider, |cfg| …)` aus `bf_oracle_fc::flight`, dann `byte(now_us: u64, b)`, `status()`, `process()`, `channel_count()`, `raw(ch: u8)`, `frame_time()`. Nach jedem Byte Status, alle Kanäle (`to_bits()`) und Rahmenzeit vergleichen.
- Folge: 500 gültige Rahmen mit Zufallskanälen, dazwischen verfälschte, abgeschnittene, doppelte und zeitlich gedehnte Rahmen sowie Müll. Der Test zählt gültige, verworfene und abgebrochene Rahmen; alle Zähler müssen über 0 sein.

## Nicht im Umfang
- Binden des Satelliten, VTX-Steuerung, Telemetrie

## Fertig wenn
- Alle Tests bestanden
