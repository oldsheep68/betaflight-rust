// SPDX-License-Identifier: GPL-3.0-or-later
//! DShot-Paket und Bitmuster gegen das C-Original.
//!
//! `prepareDshotPacket` und `validateAndfixMotorOutputReordering` stehen im Orakel;
//! `loadDmaBufferDshot` ist Plattformcode und dort nicht übersetzt, seine Bitmuster
//! prüfen die Tests gegen die Beschreibung (16 Vergleichswerte, MSB zuerst, zwei Nullen).

use bf_drivers::dshot::{fix_reordering, load_dma, load_dmar, packet, MAX_THROTTLE};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

/// C: src/main/drivers/dshot.h:86 (dshotProtocolControl_t)
#[repr(C)]
struct ProtocolControl {
    value: u16,
    request_telemetry: bool,
}

#[test]
fn packet_matches_c() {
    let fc = Fc::new();
    // SAFETY: Signatur wie in dshot.c:123; der Zeiger zeigt auf ein #[repr(C)]-Protokollkontrollblock
    // wie der C-Typ (value Offset 0, bool Offset 2).
    let prepare =
        unsafe { fc.func::<extern "C" fn(*mut ProtocolControl) -> u16>("prepareDshotPacket") };

    for inverted in [false, true] {
        fc.write("useDshotTelemetry", inverted);
        for value in 0..=MAX_THROTTLE {
            for telemetry in [false, true] {
                let mut pcb = ProtocolControl {
                    value,
                    request_telemetry: telemetry,
                };
                let c = prepare(&mut pcb);
                assert!(
                    !pcb.request_telemetry,
                    "C nimmt die Telemetrie-Anforderung zurück"
                );
                assert_eq!(
                    packet(value, telemetry, inverted),
                    c,
                    "value={value} telemetry={telemetry} inverted={inverted}"
                );
            }
        }
    }
}

#[test]
fn packet_clamps_value() {
    // Über 2047 kann in C nicht vorkommen; Rust begrenzt als letzte Sicherung.
    assert_eq!(
        packet(MAX_THROTTLE + 1, false, false),
        packet(MAX_THROTTLE, false, false)
    );
    assert_eq!(
        packet(u16::MAX, true, true),
        packet(MAX_THROTTLE, true, true)
    );
}

#[test]
fn dma_buffer_bit_pattern() {
    const BIT0: u32 = 0x1111_0000;
    const BIT1: u32 = 0x0000_2222;

    for value in 0..=MAX_THROTTLE {
        for telemetry in [false, true] {
            for inverted in [false, true] {
                let p = packet(value, telemetry, inverted);
                let mut out = [0xFFFF_FFFFu32; 18];
                load_dma(p, BIT0, BIT1, &mut out);
                for (i, &slot) in out.iter().take(16).enumerate() {
                    let expected = if (p >> (15 - i)) & 1 == 1 { BIT1 } else { BIT0 };
                    assert_eq!(
                        slot, expected,
                        "Bit {i} von Paket {p:#06x} (value={value} telemetry={telemetry} inverted={inverted})"
                    );
                }
                assert_eq!(out[16], 0, "17. Eintrag beendet den letzten Puls");
                assert_eq!(out[17], 0, "18. Eintrag beendet den letzten Puls");
            }
        }
    }
}

#[test]
fn dmar_buffer_bit_pattern() {
    const BIT0: u32 = 0x1111_0000;
    const BIT1: u32 = 0x0000_2222;
    const SENTINEL: u32 = 0xDEAD_BEEF;

    for value in 0..=MAX_THROTTLE {
        for telemetry in [false, true] {
            for inverted in [false, true] {
                let p = packet(value, telemetry, inverted);
                let mut single = [0u32; 18];
                load_dma(p, BIT0, BIT1, &mut single);

                for channel in 0..4usize {
                    let mut burst = [SENTINEL; 72];
                    load_dmar(p, channel, BIT0, BIT1, &mut burst);
                    for i in 0..18usize {
                        assert_eq!(
                            burst[i * 4 + channel],
                            single[i],
                            "Kanal {channel}, Eintrag {i} von Paket {p:#06x}"
                        );
                        for other in 0..4usize {
                            if other != channel {
                                assert_eq!(
                                    burst[i * 4 + other],
                                    SENTINEL,
                                    "Kanal {other} muss unverändert bleiben (Eintrag {i})"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Nächste Permutation in lexikographischer Ordnung; `false` bei der letzten.
fn next_permutation(a: &mut [u8; 8]) -> bool {
    let mut i = a.len() - 1;
    while i > 0 && a[i - 1] >= a[i] {
        i -= 1;
    }
    if i == 0 {
        return false;
    }
    let mut j = a.len() - 1;
    while a[j] <= a[i - 1] {
        j -= 1;
    }
    a.swap(i - 1, j);
    a[i..].reverse();
    true
}

/// Gültig: alle Werte unter 8 und keiner doppelt.
fn is_valid(order: &[u8; 8]) -> bool {
    let mut seen = 0u16;
    order.iter().all(|&v| {
        if v >= 8 {
            return false;
        }
        let bit = 1u16 << v;
        if seen & bit != 0 {
            return false;
        }
        seen |= bit;
        true
    })
}

#[test]
fn reordering_matches_c() {
    let fc = Fc::new();
    // SAFETY: Signatur wie in dshot.c:443 (uint8_t *array, unsigned size); die Puffer
    // haben 8 Byte wie die übergebene Grösse.
    let fix =
        unsafe { fc.func::<extern "C" fn(*mut u8, u32)>("validateAndfixMotorOutputReordering") };

    // Alle 40320 gültigen Reihenfolgen bleiben auf beiden Seiten unverändert.
    let mut order = [0u8, 1, 2, 3, 4, 5, 6, 7];
    let mut count = 0usize;
    loop {
        let mut c_buf = order;
        let mut rust = order;
        fix(c_buf.as_mut_ptr(), 8);
        fix_reordering(&mut rust);
        assert_eq!(rust, order, "gültige Reihenfolge verändert: {order:?}");
        assert_eq!(rust, c_buf, "C und Rust verschieden bei {order:?}");
        count += 1;
        if !next_permutation(&mut order) {
            break;
        }
    }
    assert_eq!(count, 40320, "alle Permutationen von 0..8");

    // 10000 ungültige Reihenfolgen: C und Rust müssen gleich reagieren.
    let mut rng = Rng::new(1);
    let mut range_invalid = 0usize;
    let mut duplicate_invalid = 0usize;
    let mut tested = 0usize;
    let mut attempts = 0usize;
    while tested < 10_000 {
        attempts += 1;
        assert!(attempts < 100_000, "zu wenige ungültige Kandidaten");
        let mut candidate = [0u8; 8];
        if tested.is_multiple_of(2) {
            rng.bytes(&mut candidate); // volle Byte-Breite, meist Werte ab 8
        } else {
            for b in candidate.iter_mut() {
                *b = (rng.next_u32() & 7) as u8; // Werte 0..7, meist Duplikate
            }
        }
        if is_valid(&candidate) {
            continue;
        }
        let mut c_buf = candidate;
        let mut rust = candidate;
        fix(c_buf.as_mut_ptr(), 8);
        fix_reordering(&mut rust);
        assert_eq!(rust, c_buf, "C und Rust verschieden bei {candidate:?}");
        assert_eq!(
            rust,
            [0, 1, 2, 3, 4, 5, 6, 7],
            "ungültige Reihenfolge nicht zurückgesetzt: {candidate:?}"
        );
        if candidate.iter().any(|&v| v >= 8) {
            range_invalid += 1;
        } else {
            duplicate_invalid += 1;
        }
        tested += 1;
    }
    assert!(range_invalid > 0, "Zweig Wert ab 8 nie getroffen");
    assert!(duplicate_invalid > 0, "Zweig Duplikat nie getroffen");
}

#[test]
fn burst_ignores_channel_out_of_range() {
    for channel in [4usize, 7, 8, 71, usize::MAX] {
        let mut burst = [0xDEAD_BEEFu32; 72];
        load_dmar(0xFFFF, channel, 1, 2, &mut burst);
        assert!(burst.iter().all(|&v| v == 0xDEAD_BEEF), "Kanal {channel}");
    }
}

#[test]
fn dma_buffer_all_u16_packets() {
    // C: dshot_dpwm.c:57-68 mit MOTOR_BIT_0=7, MOTOR_BIT_1=14 (dshot_dpwm.h:34-35).
    // Jedes u16, nicht nur Pakete aus packet(): höchstes Bit zuerst, zwei Nullen.
    for p in 0u16..=u16::MAX {
        let mut out = [0xFFFF_FFFFu32; 18];
        load_dma(p, 7, 14, &mut out);
        for (i, &slot) in out.iter().take(16).enumerate() {
            assert_eq!(
                slot,
                if (p >> (15 - i)) & 1 == 1 { 14 } else { 7 },
                "Paket {p:#06x}, Bit {i}"
            );
        }
        assert_eq!(out[16], 0, "Paket {p:#06x}");
        assert_eq!(out[17], 0, "Paket {p:#06x}");
    }
}

#[test]
fn dmar_buffer_all_u16_packets_and_sequential_channels() {
    // C: dshot_dpwm.c:57 mit stride 4 (pwm_output_dshot_shared.c:135).
    // Jedes u16 über alle Kanäle: nur die Plätze des Kanals, zwei Nullen je Kanal.
    for channel in 0..4usize {
        for p in 0u16..=u16::MAX {
            let mut burst = [0xDEAD_BEEFu32; 72];
            load_dmar(p, channel, 7, 14, &mut burst);
            for i in 0..16 {
                assert_eq!(
                    burst[i * 4 + channel],
                    if (p >> (15 - i)) & 1 == 1 { 14 } else { 7 },
                    "Kanal {channel}, Paket {p:#06x}, Bit {i}"
                );
            }
            assert_eq!(
                burst[16 * 4 + channel],
                0,
                "Kanal {channel}, Paket {p:#06x}"
            );
            assert_eq!(
                burst[17 * 4 + channel],
                0,
                "Kanal {channel}, Paket {p:#06x}"
            );
        }
    }
    // Kanäle nacheinander in denselben Puffer (wie der C-Aufrufer je Motor):
    // spätere Kanäle dürfen frühere nicht überschreiben.
    let mut burst = [0xDEAD_BEEFu32; 72];
    for (channel, p) in [(0usize, 0xFFFFu16), (1, 0x8000), (2, 0x0001), (3, 0x5555)] {
        load_dmar(p, channel, 7, 14, &mut burst);
    }
    for (channel, p) in [(0usize, 0xFFFFu16), (1, 0x8000), (2, 0x0001), (3, 0x5555)] {
        for i in 0..18 {
            let expected = if i < 16 {
                if (p >> (15 - i)) & 1 == 1 {
                    14
                } else {
                    7
                }
            } else {
                0
            };
            assert_eq!(
                burst[i * 4 + channel],
                expected,
                "Kanal {channel}, Paket {p:#06x}, Eintrag {i}"
            );
        }
    }
}

#[test]
fn reordering_boundary_cases_match_c() {
    let fc = Fc::new();
    // SAFETY: Signatur wie in dshot.c:443.
    let fix =
        unsafe { fc.func::<extern "C" fn(*mut u8, u32)>("validateAndfixMotorOutputReordering") };
    let cases: [([u8; 8], bool); 12] = [
        ([7, 6, 5, 4, 3, 2, 1, 0], true),  // gültig, umgekehrt
        ([0, 1, 2, 3, 4, 5, 6, 7], true),  // gültig, Identität
        ([8, 0, 1, 2, 3, 4, 5, 6], false), // Grenze 8 am Anfang
        ([0, 1, 2, 3, 4, 5, 6, 8], false), // Grenze 8 am Ende
        ([255, 0, 1, 2, 3, 4, 5, 6], false),
        ([128, 0, 1, 2, 3, 4, 5, 6], false),
        ([0, 1, 2, 3, 4, 5, 6, 6], false), // Duplikat am Ende, 7 fehlt
        ([0, 1, 2, 3, 4, 5, 6, 0], false), // Duplikat des ersten
        ([7, 7, 0, 1, 2, 3, 4, 5], false), // Duplikat von 7
        ([0, 0, 1, 2, 3, 4, 5, 6], false), // Duplikat von 0
        ([8, 8, 8, 8, 8, 8, 8, 8], false), // alles über der Grenze
        ([0, 1, 2, 3, 4, 5, 6, 255], false),
    ];
    for (input, valid) in cases {
        let mut c_buf = input;
        let mut rust = input;
        fix(c_buf.as_mut_ptr(), 8);
        fix_reordering(&mut rust);
        assert_eq!(rust, c_buf, "C und Rust verschieden bei {input:?}");
        if valid {
            assert_eq!(rust, input, "gültige Reihenfolge verändert: {input:?}");
        } else {
            assert_eq!(
                rust,
                [0, 1, 2, 3, 4, 5, 6, 7],
                "ungültige Reihenfolge nicht zurückgesetzt: {input:?}"
            );
        }
    }
}
