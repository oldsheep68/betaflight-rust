// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Filter» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn filter_page_matches_c() {
    check(
        &Page {
            read: &[92],
            query: &[],
            set: &[(93, Like(92))],
            scramble: &[(10, 255), (14, 255), (554, 255), (544, 255)],
            prepare: |_| {},
        },
        300,
    );
}
