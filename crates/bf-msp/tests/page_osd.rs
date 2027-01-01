// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Bildschirmanzeige» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn osd_page_matches_c() {
    check(
        &Page {
            read: &[84, 189],
            query: &[],
            set: &[
                (85, Random { first: 100, len: 4 }),
                (
                    85,
                    Small {
                        first: 30,
                        max: 1,
                        len: 4,
                    },
                ),
                (85, Osd(255)),
                (85, Osd(254)),
                (
                    188,
                    Small {
                        first: 54,
                        max: 20,
                        len: 2,
                    },
                ),
            ],
            scramble: &[(2045, 255)],
            prepare: |_| {},
        },
        300,
    );
}
