// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Empfänger und Ausfallschutz» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn receiver_page_matches_c() {
    check(
        &Page {
            read: &[44, 50, 64, 75, 77, 125],
            query: &[],
            set: &[
                (45, Like(44)),
                (45, Like(44)),
                (51, Like(50)),
                (65, Like(64)),
                (76, Like(75)),
                (78, Random { first: 20, len: 4 }),
                (218, Like(125)),
            ],
            scramble: &[(43, 255), (1, 255)],
            prepare: |_| {},
        },
        300,
    );
}
