// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite Energie und Motoren gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn power_page_matches_c() {
    check(
        &Page {
            read: &[56, 40, 124, 131, 184],
            query: &[],
            set: &[
                (33, Like(32)),
                (37, Like(36)),
                (41, Random { first: 100, len: 5 }),
                (41, Random { first: 11, len: 5 }),
                (57, Random { first: 12, len: 4 }),
                (217, Like(124)),
                (222, Like(131)),
                (185, Like(184)),
            ],
            scramble: &[(256, 255), (257, 255), (258, 255), (26, 255)],
            prepare: |_| {},
        },
        300,
    );
}
