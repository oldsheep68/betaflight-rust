// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Videosender» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn vtx_page_matches_c() {
    check(
        &Page {
            read: &[88],
            query: &[
                (
                    137,
                    Small {
                        first: 10,
                        max: 9,
                        len: 1,
                    },
                ),
                (
                    138,
                    Small {
                        first: 10,
                        max: 9,
                        len: 1,
                    },
                ),
            ],
            set: &[
                (89, Like(88)),
                (
                    89,
                    Small {
                        first: 70,
                        max: 8,
                        len: 15,
                    },
                ),
                (227, Random { first: 10, len: 29 }),
                (
                    227,
                    Small {
                        first: 9,
                        max: 9,
                        len: 29,
                    },
                ),
                (228, Random { first: 10, len: 7 }),
                (
                    228,
                    Small {
                        first: 9,
                        max: 4,
                        len: 7,
                    },
                ),
            ],
            scramble: &[(546, 8)],
            prepare: |_| {},
        },
        300,
    );
}
