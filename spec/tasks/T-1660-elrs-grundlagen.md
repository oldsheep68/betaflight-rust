+++
id = "T-1660"
title = "ExpressLRS: Prüfsumme, Sprungfolge, Empfangsgüte, Tabellen"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-ELRS-001"]
targets = []
paths = ["crates/bf-elrs/src/base.rs", "crates/bf-elrs/tests/base.rs"]
context = [
  "crates/bf-elrs/src/lib.rs:42-77",
  "crates/bf-elrs/src/lib.rs:110-125",
  "crates/bf-elrs/src/lib.rs:348-365",
  "ref/betaflight/src/main/rx/expresslrs_common.c:62-71",
  "ref/betaflight/src/main/rx/expresslrs_common.c:86-95",
  "ref/betaflight/src/main/rx/expresslrs_common.c:110-113",
  "ref/betaflight/src/main/rx/expresslrs_common.c:121-370",
  "ref/betaflight/src/main/rx/expresslrs_common.c:397-432",
  "ref/betaflight/src/main/rx/expresslrs_common.h:131-147",
  "ref/betaflight/src/main/rx/expresslrs_common.h:154-168",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.h:138-146",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.h:152-169",
  "ref/betaflight/src/main/drivers/rx/rx_sx1280.h:187-211",
]

[[test]]
id = "T-1660-1"
level = "host"
command = 'cargo test -p bf-elrs --test base'
measure = 'Alle Funktionen gegen das C-Original, Version 3 und 4, 1000 Kennungen'
expect = 'gleich'
verifies = ["REQ-ELRS-001"]
+++

# ExpressLRS: Prüfsumme, Sprungfolge, Empfangsgüte, Tabellen

## Ziel
Die Rechnungen des Funkprotokolls ohne Zustand des Empfängers.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Nur 2,4 GHz, Reihenfolge wie in C. C: airRateConfig, rfPerfConfig, rateEnumToHz
pub const RATES: [Rate; 6];
/// Betriebsart beim Koppeln. C: ELRS_BINDING_RATE_24
pub const BINDING_RATE: u8 = 5;

impl Crc {
    /// C: generateCrc14Table
    pub const fn new() -> Self;
    /// C: calcCrc14
    pub fn sum(&self, data: &[u8], init: u16) -> u16;
}
impl Hopper {
    /// Neue Folge, `index` bleibt. C: fhssGenSequence
    pub fn generate(&mut self, version: Version, seed: u32);
    /// C: fhssGetInitialFreq
    pub fn initial(version: Version) -> u32;
    /// Eine Stelle weiter, Registerwert der Frequenz. C: fhssGetNextFreq
    pub fn next(&mut self) -> u32;
    /// C: fhssSetCurrIndex
    pub fn set(&mut self, index: u8);
}
impl Quality {
    pub fn reset(&mut self);
    /// C: lqNewPeriod
    pub fn new_period(&mut self);
    /// C: lqPeriodIsSet
    pub fn is_set(&self) -> bool;
    /// C: lqIncrease
    pub fn increase(&mut self);
}
/// C: elrsUidToSeed
pub fn seed(uid: &[u8; 6], version: Version) -> u32;
/// `ratio`: C-Zahl von elrsTlmRatio_e, 1 bis 8. C: tlmRatioEnumToValue
pub fn telemetry_denominator(ratio: u8) -> u8;
/// C: txPowerIndexToValue
pub fn tx_power_mw(index: u8) -> u16;
pub fn switch_1b(value: u16) -> u16;
pub fn switch_3b(value: u16) -> u16;
pub fn switch_nb(value: u16, max: u16) -> u16;
/// C: hybridWideNonceToSwitchIndex
pub fn wide_switch(nonce: u8) -> u8;
/// Nummer in RATES zur Zahl aus dem Abgleichpaket. C: airRateIndexToIndex24
pub fn rate_from_sync(version: Version, value: u8, current: u8) -> u8;
```

## Vorgaben
- Beide Versionen sind zur Laufzeit wählbar, die C-Zweige mit `USE_ELRSV4` werden zu `match version`. Unterschiede hier: Synchronkanal (`+ 1` nur bei Version 3, also 41 statt 40), `seed` (XOR mit der Version) und `rate_from_sync`.
- `Rate`: `v3` ist `enumRate`, `v4` ist `v4Rate`. Reihenfolge der Spalten in C: Nummer, Funkart, enumRate, v4Rate, bw, sf, cr, interval, tlmInterval (entfällt), fhssHopInterval, preambleLen; in `rfPerfConfig`: Nummer, enumRate, sensitivity, toa, disconnectTimeoutMs, rxLockTimeoutMs, zwei weitere (entfallen).
- Frequenzen als Konstanten: `FREQ_HZ_TO_REG_VAL_24(f)` ist `f / (52000000 / 262144.0)`, abgerundet: 12098927 und 12497080 nachrechnen und mit dem Test gegen C absichern. Die Spreizung (`freqSpread`) ergibt sich daraus mit ganzen Zahlen.
- Der Zufallsgenerator rechnet in 32 Bit mit Überlauf, dann Modulo 2^31. Er lebt nur in `generate`.
- `set` nimmt den Rest durch 240.
- Prüfsumme: `(crc << 8)` läuft in 16 Bit über, erst das Ergebnis wird mit 0x3FFF begrenzt.
- `value` in `Quality` mit `wrapping_add`, `wrapping_sub`. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
C laden: `let c = CElrs::new(v4, false); assert!(c.start(settings, false));` (`bf_oracle_fc::elrs`), danach Funktionen mit `unsafe { c.c.func::<extern "C" fn(u8) -> u16>("txPowerIndexToValue") }(i)`. Für `fhssGenSequence(uint32_t, uint8_t)`: Folge mit `c.c.read::<[u8; 240]>("fhssSequence")`, Spreizung mit `c.c.read::<u32>("freqSpread")`.
- Beide Versionen, je 1000 zufällige Startwerte: Folge gleich, danach 500 Aufrufe von `next` gleich `fhssGetNextFreq(0)`, dazwischen `set` mit allen Werten 0 bis 255
- `initial` gleich `fhssGetInitialFreq(0)`
- Prüfsumme: 10000 zufällige Pakete mit `c.crc(&paket, init)`
- `Quality`: 100000 zufällige Schritte aus `increase` und `new_period`, selten `reset`; Felder gegen `c.c.read::<[u32; 6]>("expresslrs_common.c:lq")` (vier Wörter, dann `value` und `index` in den unteren zwei Bytes, dann `mask`)
- `RATES` gegen den Speicher von C: `airRateConfig` und `rfPerfConfig` sind Felder von Strukturen mit `-fshort-enums`; im Test die Feldgrössen als `#[repr(C)]`-Struktur nachbauen und jedes Feld vergleichen
- Alle übrigen Funktionen über ihren ganzen Wertebereich (`u8`), `switch_nb` mit `max` 15, 63 und 127

## Nicht im Umfang
- Bänder unter 1 GHz und der Baustein SX127x: Kein Board benutzt sie.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-elrs --all-targets -- -D warnings` ohne Meldung
