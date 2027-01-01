// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «GPS und Rettungsmodus» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn gps_page_matches_c() {
    check(
        &Page {
            read: &[132, 135, 136],
            query: &[],
            set: &[(223, Like(132)), (225, Like(135)), (226, Like(136))],
            scramble: &[(55, 255)],
            prepare: |_| {},
        },
        300,
    );
}
