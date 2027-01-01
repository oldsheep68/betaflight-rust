// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Regler, Knüppelkurven, Profile wählen und kopieren» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn pid_page_matches_c() {
    check(
        &Page {
            read: &[94, 111, 112, 117],
            query: &[],
            set: &[
                (202, Like(112)),
                (95, Like(94)),
                (204, Like(111)),
                (219, Random { first: 2, len: 1 }),
                (
                    210,
                    Small {
                        first: 256,
                        max: 5,
                        len: 1,
                    },
                ),
                (
                    183,
                    Small {
                        first: 3,
                        max: 5,
                        len: 3,
                    },
                ),
            ],
            scramble: &[(14, 255), (12, 255)],
            prepare: |_| {},
        },
        300,
    );
}
