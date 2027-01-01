// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Schieberegler für Regler und Filter» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn simplified_page_matches_c() {
    check(
        &Page {
            read: &[140, 145],
            query: &[
                (142, Like(140)),
                (143, Random { first: 2, len: 16 }),
                (144, Random { first: 2, len: 16 }),
            ],
            set: &[(141, Like(140))],
            scramble: &[(10, 255), (14, 2)],
            prepare: |_| {},
        },
        300,
    );
}
