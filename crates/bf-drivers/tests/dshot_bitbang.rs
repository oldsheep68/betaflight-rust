// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests für die Dekodierung der DShot-Reglerantwort (T-955, REQ-MOT-003).
//!
//! Der Decoder ist im Orakel nicht enthalten; der Test erzeugt die Signale
//! selbst: 12-Bit-Wert, Prüfsumme (Quersumme der vier Nibbles, umgekehrt), GCR
//! mit der Umkehrung der Tabelle `decode`, Wechsel bei jeder 1 (NRZI), führende
//! 0, jedes Bit drei Abtastwerte, davor 10..40 Abtastwerte Ruhepegel 1. Die
//! übrigen Bits der Register sind zufällig und dürfen nichts ändern.

use bf_drivers::dshot_bitbang::{decode_value, Decoder, INVALID, NO_EDGE};
use bf_oracle::Rng;

/// GCR-Kodierung: Umkehrung der Tabelle `decode` (C: dshot_bitbang_decode.c:83).
const GCR_ENCODE: [u8; 16] = [
    25, 27, 18, 19, 29, 21, 22, 23, 26, 9, 10, 11, 30, 13, 14, 15,
];

/// Die 21 Bits der Antwort: führende 0 (Startbit), dann die GCR-Codes der vier
/// Nibbles, höchstwertiges Nibble zuerst, je Code höchstwertiges Bit zuerst.
fn answer_bits(value: u16) -> [u8; 21] {
    let n1 = (value & 0xf) as u8;
    let n2 = ((value >> 4) & 0xf) as u8;
    let n3 = ((value >> 8) & 0xf) as u8;
    // Quersumme der vier Nibbles umgekehrt: das XOR aller vier Nibbles ist 0xf.
    let n0 = 0xf ^ n1 ^ n2 ^ n3;
    let mut bits = [0u8; 21];
    for (group, nibble) in [n3, n2, n1, n0].iter().enumerate() {
        let code = GCR_ENCODE[*nibble as usize];
        for j in 0..5 {
            bits[1 + group * 5 + j] = (code >> (4 - j)) & 1;
        }
    }
    bits
}

/// Pegel der 21 Bits auf der Leitung: Das Startbit zieht die Leitung auf 0,
/// danach NRZI mit Wechsel bei jeder 1.
fn answer_levels(bits: &[u8; 21]) -> [u8; 21] {
    let mut levels = [0u8; 21];
    let mut level = 0u8;
    for i in 1..21 {
        if bits[i] == 1 {
            level ^= 1;
        }
        levels[i] = level;
    }
    levels
}

/// Registerwert mit zufälligen übrigen Bits und Pegel `level` an `bit`.
fn register(rng: &mut Rng, bit: u8, level: u8) -> u16 {
    let word = rng.next_u32() as u16;
    let mask = 1u16.checked_shl(u32::from(bit)).unwrap_or(0);
    if level == 1 {
        word | mask
    } else {
        word & !mask
    }
}

/// Abtastwerte einer Antwort: `idle` Werte Ruhepegel 1, dann je Bit `cell_len[i]`
/// Werte auf dem Pegel der Zelle.
fn build_samples(
    rng: &mut Rng,
    levels: &[u8; 21],
    cell_len: &[usize; 21],
    idle: usize,
    bit: u8,
) -> Vec<u16> {
    let mut samples = Vec::with_capacity(idle + cell_len.iter().sum::<usize>());
    for _ in 0..idle {
        samples.push(register(rng, bit, 1));
    }
    for i in 0..21 {
        for _ in 0..cell_len[i] {
            samples.push(register(rng, bit, levels[i]));
        }
    }
    samples
}

/// Zusammenhängende Pegelfolgen der 21 Bits als (Startzelle, Zahl Zellen).
fn runs(levels: &[u8; 21]) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < 21 {
        let mut end = start;
        while end + 1 < 21 && levels[end + 1] == levels[start] {
            end += 1;
        }
        runs.push((start, end - start + 1));
        start = end + 1;
    }
    runs
}

/// Gestreckte Bitzellen: jede Zelle 2..=4 Abtastwerte. Die Folgenlängen bleiben
/// im Bereich, in dem C `(n + 1) / 3` richtig rundet, und die Gesamtlänge bleibt
/// im Fenster des Decoders (59..=70 Abtastwerte).
fn stretched_cell_len(rng: &mut Rng, levels: &[u8; 21]) -> [usize; 21] {
    let runs = runs(levels);
    for _ in 0..64 {
        let mut cell_len = [3usize; 21];
        let mut total = 63i32;
        for &(start, k) in &runs {
            let delta = match rng.next_u32() % 3 {
                0 => -1,
                1 => 0,
                _ => 1,
            };
            if delta != 0 {
                let cell = start + (rng.next_u32() as usize % k);
                cell_len[cell] = (cell_len[cell] as i32 + delta) as usize;
                total += delta;
            }
        }
        if !(59..=70).contains(&total) {
            continue;
        }
        let rounds = runs
            .iter()
            .all(|&(start, k)| (cell_len[start..start + k].iter().sum::<usize>() + 1) / 3 == k);
        let in_range = cell_len.iter().all(|&l| (2..=4).contains(&l));
        if rounds && in_range {
            return cell_len;
        }
    }
    [3usize; 21]
}

/// Die 21 Bits als u32 für `decode_value`: Startbit an Bit 20, letztes Bit an Bit 0.
fn gcr_word(bits: &[u8; 21]) -> u32 {
    let mut gcr = 0u32;
    for (i, b) in bits.iter().enumerate() {
        gcr |= u32::from(*b) << (20 - i);
    }
    gcr
}

#[test]
fn alle_4096_werte_mit_drei_verschiebungen() {
    let mut rng = Rng::new(1);
    for value in 0..4096u16 {
        let bits = answer_bits(value);
        let levels = answer_levels(&bits);
        for idle in [10usize, 25, 40] {
            let bit = (rng.next_u32() % 16) as u8;
            let samples = build_samples(&mut rng, &levels, &[3usize; 21], idle, bit);
            let mut decoder = Decoder::default();
            assert_eq!(
                decoder.decode(0, &samples, bit),
                u32::from(value),
                "Wert {value}, Ruhepegel {idle}, Bit {bit}"
            );
        }
    }
}

#[test]
fn gestreckte_bits() {
    let mut rng = Rng::new(2);
    for value in 0..4096u16 {
        let bits = answer_bits(value);
        let levels = answer_levels(&bits);
        let cell_len = stretched_cell_len(&mut rng, &levels);
        for idle in [10usize, 40] {
            let bit = (rng.next_u32() % 16) as u8;
            let samples = build_samples(&mut rng, &levels, &cell_len, idle, bit);
            let mut decoder = Decoder::default();
            assert_eq!(
                decoder.decode(0, &samples, bit),
                u32::from(value),
                "Wert {value}, Ruhepegel {idle}, Bit {bit}, Zellen {cell_len:?}"
            );
        }
    }
}

#[test]
fn stoerungen_werden_erkannt() {
    // Ein einzeln gekipptes Bit (Pegel einer Zelle umgekehrt) muss in mindestens
    // 90 % der Fälle INVALID oder NO_EDGE ergeben; die Prüfsumme hat nur 4 Bit,
    // darum bleibt ein kleiner Rest unerkannt.
    let mut rng = Rng::new(3);
    let mut detected = 0u32;
    let mut total = 0u32;
    for value in 0..4096u16 {
        let bits = answer_bits(value);
        let levels = answer_levels(&bits);
        for cell in 0..21usize {
            let mut flipped = levels;
            flipped[cell] ^= 1;
            let bit = (rng.next_u32() % 16) as u8;
            let samples = build_samples(&mut rng, &flipped, &[3usize; 21], 10, bit);
            let mut decoder = Decoder::default();
            let result = decoder.decode(0, &samples, bit);
            total += 1;
            if result == INVALID || result == NO_EDGE {
                detected += 1;
            }
        }
    }
    assert!(
        detected * 10 >= total * 9,
        "nur {detected} von {total} Störungen erkannt"
    );
}

#[test]
fn fehlende_antwort() {
    let mut rng = Rng::new(4);

    // Keine Antwort: nur Ruhepegel, keine Flanke.
    let mut decoder = Decoder::default();
    let samples: Vec<u16> = (0..100).map(|_| register(&mut rng, 3, 1)).collect();
    assert_eq!(decoder.decode(0, &samples, 3), NO_EDGE);

    // Zu wenige Abtastwerte.
    let mut decoder = Decoder::default();
    let samples: Vec<u16> = (0..56).map(|_| register(&mut rng, 3, 1)).collect();
    assert_eq!(decoder.decode(0, &samples, 3), NO_EDGE);

    // Durchgehend niedriger Pegel: keine positive Flanke.
    let mut decoder = Decoder::default();
    let samples: Vec<u16> = (0..100).map(|_| register(&mut rng, 3, 0)).collect();
    assert_eq!(decoder.decode(0, &samples, 3), NO_EDGE);
}

#[test]
fn preamble_skip_sinkt_bei_verpasster_antwort() {
    let mut rng = Rng::new(5);
    let mut decoder = Decoder::default();
    let samples: Vec<u16> = (0..100).map(|_| register(&mut rng, 0, 1)).collect();

    decoder.preamble_skip = 3;
    assert_eq!(decoder.decode(0, &samples, 0), NO_EDGE);
    assert_eq!(decoder.preamble_skip, 2);
    assert_eq!(decoder.decode(0, &samples, 0), NO_EDGE);
    assert_eq!(decoder.preamble_skip, 1);

    // Bei 0 bleibt es 0.
    decoder.preamble_skip = 0;
    assert_eq!(decoder.decode(0, &samples, 0), NO_EDGE);
    assert_eq!(decoder.preamble_skip, 0);
}

#[test]
fn preamble_skip_ueber_2s_mit_wechselndem_beginn() {
    let mut rng = Rng::new(6);
    let mut decoder = Decoder::default();
    let bit = 5u8;
    for call in 0..2000u32 {
        let now_us = call * 1000;
        let missed = call % 97 == 96;
        // Wechselndem Beginn: der Ruhepegel vor der Antwort wechselt je Aufruf.
        let idle = if call % 2 == 0 { 20usize } else { 40 };
        let value = ((call * 7) % 4096) as u16;
        let samples = if missed {
            (0..100)
                .map(|_| register(&mut rng, bit, 1))
                .collect::<Vec<u16>>()
        } else {
            let bits = answer_bits(value);
            let levels = answer_levels(&bits);
            build_samples(&mut rng, &levels, &[3usize; 21], idle, bit)
        };
        let skip_before = decoder.preamble_skip;
        let result = decoder.decode(now_us, &samples, bit);
        if missed {
            assert_eq!(result, NO_EDGE, "verpasste Antwort bei Aufruf {call}");
            assert_eq!(
                decoder.preamble_skip,
                skip_before.saturating_sub(1),
                "preambleSkip nach verpasster Antwort bei Aufruf {call}"
            );
        } else {
            assert_eq!(
                result,
                u32::from(value),
                "Paket bei Aufruf {call}, Ruhepegel {idle}"
            );
        }
    }
}

#[test]
fn andere_register_bits_und_bitposition_aendern_nichts() {
    let mut rng = Rng::new(7);
    let value = 0x0a5cu16;
    let bits = answer_bits(value);
    let levels = answer_levels(&bits);
    for bit in 0..16u8 {
        let samples_a = build_samples(&mut rng, &levels, &[3usize; 21], 17, bit);
        let samples_b = build_samples(&mut rng, &levels, &[3usize; 21], 17, bit);
        let mut decoder_a = Decoder::default();
        let mut decoder_b = Decoder::default();
        let result_a = decoder_a.decode(0, &samples_a, bit);
        let result_b = decoder_b.decode(0, &samples_b, bit);
        assert_eq!(result_a, u32::from(value), "Bit {bit}");
        assert_eq!(
            result_a, result_b,
            "Bit {bit}: andere Registerbits ändern das Ergebnis"
        );
    }
}

#[test]
fn decode_value_pruefsumme_und_gcr() {
    // Rundreise: 21 Bit (Startbit + 20 GCR-Bits) nach 12 Bit, alle 4096 Werte.
    for value in 0..4096u32 {
        let bits = answer_bits(value as u16);
        let gcr = gcr_word(&bits);
        assert_eq!(decode_value(gcr), value, "Wert {value}");
        // Das Startbit wird verworfen: auch gesetzt bleibt das Ergebnis gleich.
        assert_eq!(
            decode_value(gcr | (1 << 20)),
            value,
            "Wert {value} mit Startbit"
        );
    }

    // Ungültiger GCR-Code in der ersten Gruppe.
    let bits = answer_bits(0x123);
    let gcr = gcr_word(&bits);
    assert_eq!(decode_value(gcr & !(0x1f << 15)), INVALID);

    // Gültiger Code, aber falsche Prüfsumme: letztes Nibble um 1 verändert.
    let n0 = 0xf ^ 0x3 ^ 0x2 ^ 0x1;
    let wrong = GCR_ENCODE[((n0 + 1) % 16) as usize];
    assert_eq!(decode_value((gcr & !0x1f) | u32::from(wrong)), INVALID);

    // Vollständig ungültiges Wort.
    assert_eq!(decode_value(0xffff_ffff), INVALID);
    assert_eq!(decode_value(0), INVALID);
}

/// Die frühere Umsetzung mit den Vierergruppen des C-Codes als Referenz.
mod vierergruppen {
    use super::{decode_value, NO_EDGE};
    /// Kleinste Zahl Abtastwerte für eine auswertbare Antwort (C: `MIN_VALID_BBSAMPLES`).
    ///
    /// C: src/main/drivers/dshot_bitbang_decode.c:36
    const MIN_VALID_BBSAMPLES: usize = 57;

    /// Grösste Zahl Abtastwerte, die der Decoder auswertet (C: `MAX_VALID_BBSAMPLES`).
    ///
    /// C: src/main/drivers/dshot_bitbang_decode.c:37
    const MAX_VALID_BBSAMPLES: usize = 69;

    /// Abstand der Prüfungen der Vorlauflänge (C: `MARGIN_CHECK_INTERVAL_US`).
    ///
    /// C: src/main/drivers/dshot_bitbang_decode.c:53
    const MARGIN_CHECK_INTERVAL_US: u32 = 500_000;

    /// Ziel: 5 Taktzyklen Eingabedaten vor der ersten Flanke (C: `DSHOT_TELEMETRY_START_MARGIN`).
    ///
    /// C: src/main/drivers/dshot_bitbang_decode.c:56
    const DSHOT_TELEMETRY_START_MARGIN: u32 = 5;

    /// Zustand des Decoders; der Aufrufer besitzt ihn (C: die statischen Variablen
    /// `minMargin`, `nextMarginCheckUs` und `preambleSkip`).
    ///
    /// C: src/main/drivers/dshot_bitbang_decode.c:58
    pub struct Decoder {
        /// Kleinster Startabstand seit der letzten Prüfung (C: `minMargin`).
        pub min_margin: u32,
        /// Zeitpunkt der nächsten Prüfung der Vorlauflänge (C: `nextMarginCheckUs`).
        pub next_margin_check_us: u32,
        /// Zahl der Abtastwerte, die am Anfang übersprungen werden (C: `preambleSkip`).
        pub preamble_skip: u8,
    }

    impl Default for Decoder {
        /// `minMargin` startet bei `UINT32_MAX`, darum von Hand statt `derive`.
        ///
        /// C: src/main/drivers/dshot_bitbang_decode.c:58
        fn default() -> Self {
            Self {
                min_margin: u32::MAX,
                next_margin_check_us: 0,
                preamble_skip: 0,
            }
        }
    }

    /// Pegel an Index `i` des Eingaberegisters; ausserhalb der Slice gilt der
    /// Ruhepegel 1. Die Vierergruppen des C-Codes lesen bis zu drei Stellen über
    /// das Fenster hinaus, hier trifft das `get` die Slice-Grenze.
    ///
    /// C: src/main/drivers/dshot_bitbang_decode.c:123 (Bitband-Zugriff)
    fn sample_at(samples: &[u16], bit: u8, i: usize) -> u32 {
        match samples.get(i) {
            // Ab Bit 16 läge das Maskenbit in C ausserhalb des u16, dort ist es 0.
            Some(word) => u32::from(*word).checked_shr(u32::from(bit)).unwrap_or(0) & 1,
            None => 1,
        }
    }

    impl Decoder {
        /// Dekodiert eine Telemetrie-Antwort aus den Abtastwerten eines Ports.
        ///
        /// `samples` sind die Eingaberegister eines Ports, `bit` (0..=15) wählt das
        /// Bit aus; die übrigen Bits der Register dürfen beliebig sein. Rückgabe:
        /// Rohwert 0..=0xfff, `INVALID` oder `NO_EDGE`. Bei weniger als 57
        /// Abtastwerten gibt es `NO_EDGE`; in C liefe `count - 57` dort unsigned
        /// über und das Fenster zeigte hinter den Puffer.
        ///
        /// C: src/main/drivers/dshot_bitbang_decode.c:112 (decode_bb_bitband)
        pub fn decode(&mut self, now_us: u32, samples: &[u16], bit: u8) -> u32 {
            let count = samples.len();
            if count < MIN_VALID_BBSAMPLES {
                return NO_EDGE;
            }

            // Fenster für die Suche nach der ersten Null; p springt um preambleSkip vor.
            let mut end_p = count - MIN_VALID_BBSAMPLES;
            let mut p = usize::from(self.preamble_skip);

            // Führenden hohen Pegel beseitigen: erstes Null-Bit im Datenstrom suchen.
            while p < end_p {
                let mut found = false;
                for _ in 0..4 {
                    let level = sample_at(samples, bit, p);
                    p += 1;
                    if level == 0 {
                        found = true;
                        break;
                    }
                }
                if found {
                    break;
                }
            }

            let start_margin = p as u32;

            if p >= end_p {
                // Keine Antwort ist ok, wenn der Regler-CPU überlastet ist; dann
                // findet sich keine Flanke und NO_EDGE meldet das dem Aufrufer.
                if self.preamble_skip > 0 {
                    // Startabstand vergrössern.
                    self.preamble_skip -= 1;
                }
                return NO_EDGE;
            }

            let remaining = (count - p).min(MAX_VALID_BBSAMPLES);
            let mut old_p = p;
            let mut bits: u32 = 0;
            let mut value: u32 = 0;
            end_p = p + remaining;

            while end_p > p {
                // Nächste positive Flanke suchen. Die do-while-Schleife des C-Codes
                // liest mindestens eine Vierergruppe, auch über das Fenster hinaus.
                loop {
                    let mut found = false;
                    for _ in 0..4 {
                        let level = sample_at(samples, bit, p);
                        p += 1;
                        if level == 1 {
                            found = true;
                            break;
                        }
                    }
                    if found || end_p <= p {
                        break;
                    }
                }

                if end_p > p {
                    // Ein Pegel der Länge n wird zu einer Bitfolge der Form 1000
                    // mit der Länge (n + 1) / 3 dekodiert (3-fache Überabtastung).
                    let len = ((p - old_p + 1) / 3).max(1) as u32;
                    bits += len;
                    value <<= len;
                    value |= 1 << (len - 1);
                    old_p = p;

                    // Nächste Nullflanke suchen.
                    loop {
                        let mut found = false;
                        for _ in 0..4 {
                            let level = sample_at(samples, bit, p);
                            p += 1;
                            if level == 0 {
                                found = true;
                                break;
                            }
                        }
                        if found || end_p <= p {
                            break;
                        }
                    }

                    if end_p > p {
                        // Ein Pegel der Länge n wird zu einer Bitfolge der Form 1000
                        // mit der Länge (n + 1) / 3 dekodiert (3-fache Überabtastung).
                        let len = ((p - old_p + 1) / 3).max(1) as u32;
                        bits += len;
                        value <<= len;
                        value |= 1 << (len - 1);
                        old_p = p;
                    }
                }
            }

            // Die Länge der letzten Folge muss geschätzt werden, da das letzte Bit
            // bei invertiertem DShot hoch ist.
            if bits < 18 {
                return NO_EDGE;
            }

            // Die Länge der letzten Folge muss geschätzt werden, da das letzte Bit
            // bei invertiertem DShot hoch ist.
            let nlen = 21 - bits as i32;
            if nlen < 0 {
                return NO_EDGE;
            }

            // Daten scheinen gültig.
            if start_margin < self.min_margin {
                self.min_margin = start_margin;
            }

            if (now_us.wrapping_sub(self.next_margin_check_us) as i32) >= 0 {
                self.next_margin_check_us = self
                    .next_margin_check_us
                    .wrapping_add(MARGIN_CHECK_INTERVAL_US);

                // Ausgefallene Prüfung nachholen.
                if self.next_margin_check_us < now_us {
                    self.next_margin_check_us = now_us.wrapping_add(DSHOT_TELEMETRY_START_MARGIN);
                }

                if self.min_margin > DSHOT_TELEMETRY_START_MARGIN {
                    self.preamble_skip = (self.min_margin - DSHOT_TELEMETRY_START_MARGIN) as u8;
                } else {
                    self.preamble_skip = 0;
                }

                self.min_margin = u32::MAX;
            }

            // Die erwarteten Flanken wurden beobachtet.
            if nlen > 0 {
                let nlen = nlen as u32;
                value <<= nlen;
                value |= 1 << (nlen - 1);
            }

            decode_value(value)
        }
    }
}

/// Ein Durchgang über die Pegelfolgen liefert dasselbe wie die Vierergruppen in C,
/// auch bei Störungen, zu kurzen Puffern und Flanken am Rand des Fensters.
#[test]
fn ein_durchgang_wie_die_vierergruppen() {
    let mut rng = Rng::new(0x5eed_d5);
    let (mut neu, mut alt) = (Decoder::default(), vierergruppen::Decoder::default());
    let mut now_us = 0u32;
    let (mut gueltig, mut ungueltig, mut ohne) = (0, 0, 0);
    for round in 0..200_000u32 {
        let bit = (rng.next_u32() % 17) as u8;
        let samples = if round % 4 == 0 {
            // Zufällige Pegelfolgen beliebiger Länge
            let count = (rng.next_u32() % 160) as usize;
            let mut level = (rng.next_u32() & 1) as u8;
            (0..count)
                .map(|_| {
                    if rng.next_u32() % 5 == 0 {
                        level ^= 1;
                    }
                    register(&mut rng, bit, level)
                })
                .collect()
        } else {
            let levels = answer_levels(&answer_bits((rng.next_u32() & 0xfff) as u16));
            let idle = (rng.next_u32() % 60) as usize;
            let cells = if round % 4 == 1 {
                stretched_cell_len(&mut rng, &levels)
            } else {
                [3; 21]
            };
            let mut samples = build_samples(&mut rng, &levels, &cells, idle, bit);
            for _ in 0..rng.next_u32() % 40 {
                samples.push(register(&mut rng, bit, 1));
            }
            if round % 4 == 3 {
                let at = rng.next_u32() as usize % samples.len();
                samples[at] = !samples[at];
            }
            samples
        };
        now_us = now_us.wrapping_add(rng.next_u32() % 2000);
        let value = neu.decode(now_us, &samples, bit);
        assert_eq!(value, alt.decode(now_us, &samples, bit), "Runde {round}");
        assert_eq!(
            (neu.min_margin, neu.next_margin_check_us, neu.preamble_skip),
            (alt.min_margin, alt.next_margin_check_us, alt.preamble_skip),
            "Runde {round}"
        );
        match value {
            NO_EDGE => ohne += 1,
            INVALID => ungueltig += 1,
            _ => gueltig += 1,
        }
    }
    assert!(
        gueltig > 20_000 && ungueltig > 1_000 && ohne > 1_000,
        "{gueltig} {ungueltig} {ohne}"
    );
}

/// Motoren am selben Port: Ein gemeinsamer Durchgang liefert dasselbe wie vier einzelne.
#[test]
fn shared_scan_matches_single_motor() {
    use bf_drivers::dshot_bitbang::Edges;
    let mut rng = Rng::new(0x5ca9);
    let bits = [0u8, 3, 9, 15];
    let mut single: [Decoder; 4] = core::array::from_fn(|_| Decoder::default());
    let mut shared: [Decoder; 4] = core::array::from_fn(|_| Decoder::default());
    let mut edges = Edges::<140>::new();
    let mut valid = 0;
    for round in 0..20_000u32 {
        // Je Motor eigener Wert und eigener Beginn, fremde Leitungen zufällig
        let lines: Vec<Vec<u8>> = bits
            .iter()
            .map(|_| {
                let levels = answer_levels(&answer_bits((rng.next_u32() & 0xfff) as u16));
                let mut line = vec![1u8; (20 + rng.next_u32() % 30) as usize];
                line.extend(levels.iter().flat_map(|l| [*l; 3]));
                line.resize(140, 1);
                line
            })
            .collect();
        let samples: Vec<u16> = (0..140)
            .map(|i| {
                let mut word = rng.next_u32() as u16;
                for (bit, line) in bits.iter().zip(&lines) {
                    word = word & !(1 << bit) | u16::from(line[i]) << bit;
                }
                word
            })
            .collect();
        edges.scan(&samples, bits.iter().fold(0, |m, b| m | 1 << b));
        let now_us = round * 250;
        for (i, &bit) in bits.iter().enumerate() {
            let want = single[i].decode(now_us, &samples, bit);
            assert_eq!(shared[i].decode_edges(now_us, &edges, bit), want);
            valid += u32::from(want != NO_EDGE && want != INVALID);
        }
    }
    assert!(valid > 70_000, "zu wenig gültige Antworten: {valid}");
}
