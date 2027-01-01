// SPDX-License-Identifier: GPL-3.0-or-later
//! T-1682: `decode_edges` und `load_proshot` gegen das C-Original (bf-oracle-hw).
//!
//! Jedes Ergebnis wird mit `decodeTelemetryPacket` beziehungsweise
//! `loadDmaBufferProshot` in C verglichen; die Flanken erzeugt
//! `bf_oracle_hw::edges` aus dem Pegelbild der Antwort. Eingaben, bei denen C
//! undefiniert ist (Shift über die Wortbreite ab `len` 32, Lesen von `buffer[0]`
//! bei null Flanken), werden nicht mit C verglichen.

use bf_drivers::dshot_edges::{
    decode_edges, load_proshot, DSHOT_TELEMETRY_INVALID, PROSHOT_BASE_SYMBOL, PROSHOT_BIT_WIDTH,
    PROSHOT_DMA_BUFFER_SIZE,
};
use bf_oracle::Rng;
use bf_oracle_hw::{edges, Chip, Hw};

/// Grösste Startzeit, bei der `edges` noch nicht überläuft: die letzte Flanke
/// liegt höchstens 21 Bits zu 16 Takten nach `start`.
const LAST_START: u32 = u32::MAX - 21 * 16;

#[test]
fn decode_matches_c_and_value() {
    let hw = Hw::new(Chip::F405, 168_000_000);
    // Startzeiten bis kurz vor dem Überlauf von u32.
    for start in [0u32, 1, 1000, u32::MAX - 1000, LAST_START] {
        for value in 0..4096u16 {
            let e = edges(value, start);
            let rust = decode_edges(&e);
            assert_eq!(
                rust,
                hw.decode_edges(&e),
                "C: value={value} start={start:#010x} edges={e:?}"
            );
            assert_eq!(
                rust,
                u32::from(value),
                "Wert: value={value} start={start:#010x} edges={e:?}"
            );
        }
    }
}

#[test]
fn decode_too_few_edges() {
    let hw = Hw::new(Chip::F405, 168_000_000);
    // Null Flanken: C liest buffer[0] ausserhalb, nicht mit C vergleichbar.
    assert_eq!(decode_edges(&[]), DSHOT_TELEMETRY_INVALID);
    // Eine Flanke: C bricht im Padding-Zweig ab (level == 0), ebenfalls 0xFFFF.
    for t in [0u32, 123, u32::MAX] {
        let e = [t];
        assert_eq!(decode_edges(&e), DSHOT_TELEMETRY_INVALID, "t={t:#010x}");
        assert_eq!(decode_edges(&e), hw.decode_edges(&e), "t={t:#010x}");
    }
}

#[test]
fn decode_jitter_matches_c() {
    let hw = Hw::new(Chip::F405, 168_000_000);
    let mut rng = Rng::new(0xD51A_0001);
    // Startzeiten so gewählt, dass auch mit Zittern kein Zeitstempel überläuft.
    for start in [0u32, 1000, u32::MAX - 1000] {
        for value in 0..4096u16 {
            let e = edges(value, start);
            let jittered: Vec<u32> = e
                .iter()
                .map(|&t| t.wrapping_add(((rng.next_u32() % 15) as i32 - 7) as u32))
                .collect();
            assert_eq!(
                decode_edges(&jittered),
                hw.decode_edges(&jittered),
                "value={value} start={start:#010x} edges={jittered:?}"
            );
        }
    }
}

#[test]
fn decode_missing_edge_matches_c() {
    let hw = Hw::new(Chip::F405, 168_000_000);
    for start in [0u32, 1000] {
        for value in 0..4096u16 {
            let e = edges(value, start);
            for skip in 0..e.len() {
                let shortened: Vec<u32> = e
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != skip)
                    .map(|(_, &t)| t)
                    .collect();
                assert_eq!(
                    decode_edges(&shortened),
                    hw.decode_edges(&shortened),
                    "value={value} start={start:#010x} skip={skip} edges={shortened:?}"
                );
            }
        }
    }
}

#[test]
fn decode_extra_edge_matches_c() {
    let hw = Hw::new(Chip::F405, 168_000_000);
    let mut rng = Rng::new(0xD51A_0002);
    for start in [0u32, 1000] {
        for value in 0..4096u16 {
            let e = edges(value, start);
            // Zusätzliche Flanke nach der letzten (z. B. zurückkommender Pullup).
            let last = *e.last().expect("Antwort hat Flanken");
            let mut longer = e.clone();
            longer.push(last.wrapping_add(1 + rng.next_u32() % 80));
            assert_eq!(
                decode_edges(&longer),
                hw.decode_edges(&longer),
                "angehängt: value={value} start={start:#010x} edges={longer:?}"
            );
            // Doppelte Flanke in der Mitte (Abstand 0).
            let k = 1 + (rng.next_u32() as usize) % (e.len() - 1);
            let mut doubled = e.clone();
            doubled.insert(k, e[k - 1]);
            assert_eq!(
                decode_edges(&doubled),
                hw.decode_edges(&doubled),
                "doppelt: value={value} start={start:#010x} k={k} edges={doubled:?}"
            );
        }
    }
}

#[test]
fn decode_random_sequences_match_c() {
    let hw = Hw::new(Chip::F405, 168_000_000);
    let mut rng = Rng::new(0xD51A_0003);
    for _ in 0..100_000 {
        let count = 2 + (rng.next_u32() % 21) as usize; // 2 bis 22 Flanken
        let mut e = Vec::with_capacity(count);
        let mut t = rng.next_u32(); // Startzeit über den ganzen u32-Bereich
        e.push(t);
        for _ in 1..count {
            t = t.wrapping_add(1 + rng.next_u32() % 80); // Abstand 1 bis 80
            e.push(t);
        }
        assert_eq!(decode_edges(&e), hw.decode_edges(&e), "edges={e:?}");
    }
}

#[test]
fn proshot_stride1_matches_c() {
    let hw = Hw::new(Chip::F405, 168_000_000);
    for packet in 0..=u16::MAX {
        let c = hw.encode(true, packet);
        assert_eq!(c.len(), PROSHOT_DMA_BUFFER_SIZE, "packet={packet:#06x}");
        let mut out = [u32::MAX; PROSHOT_DMA_BUFFER_SIZE];
        load_proshot(packet, 1, 0, &mut out);
        assert_eq!(out.as_slice(), c.as_slice(), "packet={packet:#06x}");
    }
}

#[test]
fn proshot_stride4_matches_c() {
    let hw = Hw::new(Chip::F405, 168_000_000);
    const SENTINEL: u32 = 0xDEAD_BEEF;
    /// Platz für Versatz 0 bis 3 hinter den sechs Wörtern im Viererschritt.
    const WORDS: usize = 4 * PROSHOT_DMA_BUFFER_SIZE + 4;
    for packet in 0..=u16::MAX {
        let c = hw.encode(true, packet);
        for offset in 0..4usize {
            let mut out = [SENTINEL; WORDS];
            load_proshot(packet, 4, offset, &mut out);
            for (i, &word) in c.iter().enumerate() {
                assert_eq!(
                    out[offset + 4 * i],
                    word,
                    "packet={packet:#06x} offset={offset} wort={i}"
                );
            }
            for (i, &word) in out.iter().enumerate() {
                let written = i >= offset && (i - offset) % 4 == 0 && i < offset + 4 * c.len();
                if !written {
                    assert_eq!(
                        word, SENTINEL,
                        "unverändert: packet={packet:#06x} offset={offset} platz={i}"
                    );
                }
            }
        }
    }
}

#[test]
fn decode_wide_gaps_match_c() {
    // T-5682: Abstände ausserhalb 1..80. Die bisherigen Zufallstests erzeugen
    // nur len <= 5 ((80+8)/16); hier decken wir len 6..31, negative
    // Differenzen (rückwärts laufende Zeitstempel), Abstand 0 und mehr als
    // 22 Flanken ab. Alle Eingaben sind in C definiert: |diff| <= 503 hält
    // len im Bereich -31..31, damit bleiben alle Verschiebungen unter 32 und
    // diff + 8 überläuft nicht.
    let hw = Hw::new(Chip::F405, 168_000_000);
    let mut rng = Rng::new(0xD51A_0004);
    for _ in 0..100_000 {
        let count = 2 + (rng.next_u32() % 39) as usize; // 2 bis 40 Flanken
        let mut e = Vec::with_capacity(count);
        let mut t = rng.next_u32();
        e.push(t);
        for _ in 1..count {
            let gap = (rng.next_u32() % 1007) as i32 - 503; // -503 bis 503
            t = t.wrapping_add(gap as u32);
            e.push(t);
        }
        assert_eq!(decode_edges(&e), hw.decode_edges(&e), "edges={e:?}");
    }
}

#[test]
fn decode_long_runs_match_c() {
    // T-5682: Gültige 21-Bit-Pakete mit Läufen über 5 Takten (len 6..21).
    // Kein bisheriger Test erreicht die: die Zufallstests bleiben bei
    // Abständen <= 80 (len <= 5), die sauberen Signale haben nur die
    // Lauflängen echter GCR-Daten. Die Abstände wählen wir so, dass jede
    // Flanke genau ihre Lauflänge ergibt: (abstand + 8) / 16 == teil.
    let hw = Hw::new(Chip::F405, 168_000_000);
    let mut rng = Rng::new(0xD51A_0005);
    for _ in 0..100_000 {
        // Zerlege höchstens 21 in zufällige Teile 1..=21; der Rest fehlt
        // entweder (Summe 21) oder wird vom Padding ergänzt (Summe < 21,
        // ungerade Zahl der Teile: level == 1).
        let mut parts: Vec<u32> = Vec::new();
        let mut rest = 21u32;
        while rest > 0 && !rng.next_u32().is_multiple_of(8) {
            let part = 1 + rng.next_u32() % rest.min(21);
            parts.push(part);
            rest -= part;
        }
        let mut e = Vec::with_capacity(parts.len() + 1);
        let mut t = rng.next_u32();
        e.push(t);
        for &part in &parts {
            let gap = 16 * part - 8 + rng.next_u32() % 16; // ergibt len == part
            t = t.wrapping_add(gap);
            e.push(t);
        }
        assert_eq!(decode_edges(&e), hw.decode_edges(&e), "edges={e:?}");
    }
}

#[test]
fn proshot_short_buffer_writes_what_fits() {
    // Zu kleiner Puffer: nur die Plätze im Buffer werden beschrieben (C wäre
    // dort undefiniert), kein Zugriff davor oder dahinter.
    let mut out = [0xAAAA_5555u32; 3];
    load_proshot(0x1234, 4, 0, &mut out);
    // Erstes Nibble von 0x1234 ist 1: PROSHOT_BASE_SYMBOL + 1 * PROSHOT_BIT_WIDTH.
    assert_eq!(out[0], PROSHOT_BASE_SYMBOL + PROSHOT_BIT_WIDTH);
    assert_eq!(out[1], 0xAAAA_5555, "Platz 1 bleibt unverändert");
    assert_eq!(out[2], 0xAAAA_5555, "Platz 2 bleibt unverändert");

    let mut empty: [u32; 0] = [];
    load_proshot(0xFFFF, 1, 0, &mut empty);
}
