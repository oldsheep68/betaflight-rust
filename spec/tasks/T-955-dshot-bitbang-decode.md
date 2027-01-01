+++
id = "T-955"
title = "DShot: Antwort der Regler dekodieren"
status = "done"
layer = "driver"
depends = ["T-950"]
requirements = ["REQ-MOT-003"]
targets = []
paths = ["crates/bf-drivers/src/dshot_bitbang.rs", "crates/bf-drivers/tests/dshot_bitbang.rs"]
context = [
  "ref/betaflight/src/main/drivers/dshot_bitbang_decode.c:36-60",
  "ref/betaflight/src/main/drivers/dshot_bitbang_decode.c:73-262",
]

[[test]]
id = "T-955-1"
level = "host"
command = 'cargo test -p bf-drivers --test dshot_bitbang'
measure = 'alle 4096 Werte mit drei Verschiebungen, gestreckte Bits, Störungen, fehlende Antwort'
expect = 'jeder gültige Wert richtig, verfälschte erkannt'
verifies = ["REQ-MOT-003"]
+++

# DShot: Antwort der Regler dekodieren

## Ziel
Die Regler antworten auf derselben Leitung. Der Port tastet dreifach ab; aus den Abtastwerten entsteht der 12-Bit-Rohwert.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const NO_EDGE: u32 = 0xfffe;                         // DSHOT_TELEMETRY_NOEDGE
#[derive(Default)] pub struct Decoder { … }              // minMargin, nextMarginCheckUs, preambleSkip
impl Decoder {
    /// `samples`: Eingaberegister eines Ports, `bit` 0..=15. Rückgabe: Rohwert 0..=0xfff, INVALID oder NO_EDGE
    pub fn decode(&mut self, now_us: u32, samples: &[u16], bit: u8) -> u32;
}
/// Prüfsumme und GCR-Tabelle: 21 Bit nach 12 Bit
pub fn decode_value(gcr: u32) -> u32;
```

## Vorgaben
- Der F405 benutzt `decode_bb_bitband`. Statt der Bitband-Adresse `(samples[i] >> bit) & 1` lesen; der Rest ist gleich.
- `p` und `endP` werden zu Indizes. Die Vierergruppen im C-Code dürfen bis zu drei Stellen über `endP` hinauslesen: `samples.get(i)` benutzen, ausserhalb gilt 1 (Ruhepegel).
- `minMargin` startet bei `u32::MAX`; auch in `Default` (von Hand schreiben). `MIN_VALID_BBSAMPLES` 57, `MAX_VALID_BBSAMPLES` 69.
- `count < 57`: `NO_EDGE`.
- Der Decoder ist im Orakel nicht enthalten. Der Test erzeugt die Signale selbst: 12-Bit-Wert, Prüfsumme (Quersumme der vier Nibbles, umgekehrt), GCR mit der Umkehrung der Tabelle `decode`, dann Wechsel bei jeder 1 (NRZI), führende 0, jedes Bit drei Abtastwerte, davor 10..40 Abtastwerte Ruhepegel 1.
- Bitlängen 2 bis 4 Abtastwerte, solange C `(n + 1) / 3` richtig rundet; einzelne gekippte Bits müssen in mindestens 90 % der Fälle `INVALID` oder `NO_EDGE` ergeben (die Prüfsumme hat nur 4 Bit).
- Andere Bits des Registers sind zufällig und dürfen nichts ändern.
- `preambleSkip`: Test über 2 s mit wechselndem Beginn; nach einer verpassten Antwort sinkt er um 1.

## Nicht im Umfang
- Abtastung über DMA

## Fertig wenn
- Alle Tests bestanden
