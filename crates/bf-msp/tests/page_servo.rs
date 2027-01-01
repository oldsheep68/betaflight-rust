// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Servos und Motorreihenfolge» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn servo_page_matches_c() {
    check(
        &Page {
            read: &[120, 241, 12289],
            query: &[],
            set: &[
                (212, Servo),
                (242, Random { first: 18, len: 8 }),
                (
                    242,
                    Small {
                        first: 16,
                        max: 8,
                        len: 8,
                    },
                ),
                (12290, Like(12289)),
            ],
            scramble: &[(42, 255), (21, 255)],
            prepare: |_| {},
        },
        300,
    );
}

/// Jeder Grenzwert genau auf, unter und über der Grenze.
#[test]
fn limits_match_c() {
    let config = |i: u8, min: u16, max: u16, mid: u16, rate: i8| {
        let mut d = vec![i];
        for v in [min, max, mid] {
            d.extend(v.to_le_bytes());
        }
        d.extend([rate as u8, 255, 1, 2, 3, 4]);
        (212, d)
    };
    let rule = |v: [i16; 8]| (242, v.map(|b| b as u8).to_vec());
    let mut cases = vec![];
    for (min, max, mid, rate) in [
        (500, 2500, 1500, 100),
        (499, 2500, 1500, 100),
        (500, 2501, 1500, 100),
        (1000, 2000, 1000, -100),
        (1000, 2000, 999, 0),
        (1000, 2000, 2000, 0),
        (1000, 2000, 2001, 0),
        (1000, 2000, 1500, 101),
        (1000, 2000, 1500, -101),
    ] {
        cases.push(config(7, min, max, mid, rate));
    }
    cases.push(config(8, 1000, 2000, 1500, 0));
    // Regel, Ziel, Quelle, Rate, Tempo, von, bis, Box
    for v in [
        [15, 7, 13, 100, 9, 0, 100, 3],
        [16, 7, 13, 100, 9, 0, 100, 3],
        [1, 8, 13, 100, 9, 0, 100, 3],
        [2, 7, 14, 100, 9, 0, 100, 3],
        [3, 7, 13, 101, 9, 0, 100, 3],
        [4, 7, 13, -100, 9, 0, 100, 3],
        [5, 7, 13, -101, 9, 0, 100, 3],
        [6, 7, 13, 1, 9, -1, 100, 3],
        [7, 7, 13, 1, 9, 0, 101, 3],
        [8, 7, 13, 1, 9, 50, 50, 3],
        [9, 7, 13, 1, 9, 49, 50, 3],
        [10, 7, 13, 0, 9, 50, -1, 3],
        [11, 7, 13, 1, 9, 0, 100, 4],
    ] {
        cases.push(rule(v));
    }
    page::check_exact(&cases);
}
