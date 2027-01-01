// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «LED-Streifen» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn led_page_matches_c() {
    check(
        &Page {
            read: &[46, 48, 127, 12296],
            query: &[],
            set: &[
                (47, Like(46)),
                (
                    49,
                    Small {
                        first: 40,
                        max: 255,
                        len: 5,
                    },
                ),
                (221, Like(127)),
                (
                    221,
                    Small {
                        first: 9,
                        max: 8,
                        len: 3,
                    },
                ),
                (12297, Like(12296)),
            ],
            scramble: &[(545, 255)],
            prepare: |_| {},
        },
        300,
    );
}
