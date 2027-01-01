// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/dshot_bitbang_decode.c

//! Dekodierung der Telemetrie-Antwort der Regler bei bidirektionalem DShot.
//!
//! Der Regler antwortet auf derselben Leitung: Die Leitung ruht auf hohem Pegel,
//! das Startbit zieht sie auf niedrigen Pegel, die 20 folgenden Bits sind
//! GCR-kodiert und NRZI übertragen (Wechsel bei jeder 1). Der Port tastet jedes
//! Bit dreifach ab; aus den Abtastwerten entsteht der 12-Bit-Rohwert. Der F405
//! liest dabei über das Bitband (`decode_bb_bitband`); hier steht stattdessen
//! `(samples[i] >> bit) & 1`, der Rest ist gleich. Die Abtastung über DMA ist
//! nicht Teil dieses Moduls.

/// Antwort ohne Flanke: Der Regler hat nicht geantwortet (C: `DSHOT_TELEMETRY_NOEDGE`).
///
/// C: src/main/drivers/dshot.h:39
pub const NO_EDGE: u32 = 0xfffe;

/// Antwort mit ungültigem GCR-Code oder falscher Prüfsumme (C: `DSHOT_TELEMETRY_INVALID`).
///
/// C: src/main/drivers/dshot.h:40
pub const INVALID: u32 = 0xffff;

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

/// Ungültiger GCR-Code (C: `iv` in `decode_bb_value`).
const IV: u32 = 0xffff_ffff;

/// GCR-Tabelle: 5-Bit-Code auf Nibble (C: `decode` in `decode_bb_value`).
///
/// C: src/main/drivers/dshot_bitbang_decode.c:83
#[rustfmt::skip]
const GCR_DECODE: [u32; 32] = [
    IV, IV, IV, IV, IV, IV, IV, IV, IV, 9, 10, 11, IV, 13, 14, 15,
    IV, IV, 2, 3, IV, 5, 6, 7, IV, 0, 8, 1, IV, 4, 12, IV,
];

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

/// Alle Pegelwechsel eines Ports, in einem Durchgang gesammelt. Motoren am selben Port teilen sich die
/// Abtastwerte; C liest sie für jeden Motor neu, das Ergebnis ist dasselbe. `N` Abtastwerte (höchstens 256)
/// finden Platz, weitere zählen nicht.
pub struct Edges<const N: usize> {
    /// Pegel des ersten Abtastwerts
    first: u16,
    count: usize,
    len: usize,
    /// Abtastwert, ab dem der neue Pegel gilt, und die gewechselten Bits
    list: [(u8, u16); N],
}

impl<const N: usize> Edges<N> {
    pub const fn new() -> Self {
        Self {
            first: 0,
            count: 0,
            len: 0,
            list: [(0, 0); N],
        }
    }

    /// Sammelt die Wechsel der Bits in `mask`.
    pub fn scan(&mut self, samples: &[u16], mask: u16) {
        let samples = samples.get(..N.min(256)).unwrap_or(samples);
        self.first = samples.first().copied().unwrap_or(0);
        self.count = samples.len();
        self.len = 0;
        let mut last = self.first;
        for (i, &word) in samples.iter().enumerate() {
            let changed = (word ^ last) & mask;
            if changed != 0 {
                last = word;
                if let Some(slot) = self.list.get_mut(self.len) {
                    *slot = (i as u8, changed);
                    self.len += 1;
                }
            }
        }
    }
}

impl<const N: usize> Default for Edges<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// Ein GCR-Code (5 Bit) auf sein Nibble; ungültige Codes liefern `IV`.
///
/// C: src/main/drivers/dshot_bitbang_decode.c:83
fn gcr_nibble(code: u32) -> u32 {
    GCR_DECODE
        .get((code & 0x1f) as usize)
        .copied()
        .unwrap_or(IV)
}

/// Prüfsumme und GCR-Tabelle: 21 Bit nach 12 Bit.
///
/// Das höchste Bit ist das Startbit und wird verworfen; die 20 übrigen Bits
/// sind vier GCR-Codes zu je 5 Bit, höchstwertiges Codebit zuerst. Rückgabe:
/// der 12-Bit-Rohwert oder `INVALID` bei ungültigem Code oder falscher
/// Prüfsumme.
///
/// C: src/main/drivers/dshot_bitbang_decode.c:73 (decode_bb_value)
pub fn decode_value(gcr: u32) -> u32 {
    // Erstes Bit ist Startbit, wird verworfen.
    let value = gcr & 0x000f_ffff;

    let mut decoded = gcr_nibble(value);
    decoded |= gcr_nibble(value >> 5) << 4;
    decoded |= gcr_nibble(value >> 10) << 8;
    decoded |= gcr_nibble(value >> 15) << 12;

    let mut csum = decoded;
    csum ^= csum >> 8; // xor bytes
    csum ^= csum >> 4; // xor nibbles

    if (csum & 0xf) != 0xf || decoded > 0xffff {
        INVALID
    } else {
        decoded >> 4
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
        let mut edges = Edges::<256>::new();
        edges.scan(samples, 1u16.checked_shl(u32::from(bit)).unwrap_or(0));
        self.decode_edges(now_us, &edges, bit)
    }

    /// Wie [`Self::decode`], mit den schon gesammelten Pegelwechseln des Ports.
    pub fn decode_edges<const N: usize>(&mut self, now_us: u32, edges: &Edges<N>, bit: u8) -> u32 {
        let list = edges.list.get(..edges.len).unwrap_or(&[]);
        self.decode_list(now_us, edges.first, edges.count, list, bit)
    }

    fn decode_list(
        &mut self,
        now_us: u32,
        first: u16,
        count: usize,
        list: &[(u8, u16)],
        bit: u8,
    ) -> u32 {
        if count < MIN_VALID_BBSAMPLES {
            return NO_EDGE;
        }

        // Führenden hohen Pegel beseitigen: erstes Null-Bit im Datenstrom suchen. Liegt es am Ende des
        // Fensters oder dahinter, gilt die Antwort wie in C als fehlend.
        let mut end_p = count - MIN_VALID_BBSAMPLES;
        let skip = usize::from(self.preamble_skip);
        let mask = 1u16.checked_shl(u32::from(bit)).unwrap_or(0);
        let mut changes = list
            .iter()
            .filter(|(_, changed)| changed & mask != 0)
            .map(|&(at, _)| usize::from(at));
        let mut low = first & mask == 0;
        let mut next_change = changes.next();
        while next_change.is_some_and(|at| at <= skip) {
            low = !low;
            next_change = changes.next();
        }
        let head = if low {
            Some(skip)
        } else {
            let fall = next_change;
            next_change = changes.next();
            fall
        };
        let p = head
            .filter(|&head| head + 1 < end_p)
            .map_or(end_p, |head| head + 1);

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

        // C sucht abwechselnd die nächste Eins und die nächste Null in Vierergruppen; hier stehen die Wechsel
        // schon fest. Eine Flanke zählt nur, wenn danach noch Abtastwerte im Fenster folgen.
        let remaining = (count - p).min(MAX_VALID_BBSAMPLES);
        end_p = p + remaining;
        let mut old_p = p;
        let mut bits: u32 = 0;
        let mut value: u32 = 0;
        while let Some(at) = next_change.filter(|&at| at + 1 < end_p) {
            // Ein Pegel der Länge n wird zu einer Bitfolge der Form 1000
            // mit der Länge (n + 1) / 3 dekodiert (3-fache Überabtastung).
            let next = at + 1;
            let len = ((next - old_p + 1) / 3).max(1) as u32;
            bits += len;
            value <<= len;
            value |= 1 << (len - 1);
            old_p = next;
            next_change = changes.next();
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
