// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Schalter und Anpassungen» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn modes_page_matches_c() {
    check(
        &Page {
            read: &[34, 52, 238],
            query: &[],
            set: &[
                (
                    35,
                    Small {
                        first: 22,
                        max: 60,
                        len: 7,
                    },
                ),
                (
                    35,
                    Small {
                        first: 20,
                        max: 20,
                        len: 7,
                    },
                ),
                (
                    53,
                    Small {
                        first: 32,
                        max: 34,
                        len: 11,
                    },
                ),
                (53, Random { first: 32, len: 11 }),
            ],
            scramble: &[(41, 50), (37, 255)],
            prepare: |_| {},
        },
        300,
    );
}
