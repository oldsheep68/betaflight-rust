// SPDX-License-Identifier: GPL-3.0-or-later
//! Seite «Ausrichtung, Mischer, Sensoren, Takt» gegen das C-Original.
mod page;
use page::{check, Page, Payload::*};

#[test]
fn setup_page_matches_c() {
    check(
        &Page {
            read: &[38, 42, 59, 61, 90, 96, 126, 133, 240],
            query: &[],
            set: &[
                (39, Like(38)),
                (43, Like(42)),
                (60, Like(59)),
                (62, Like(61)),
                (91, Like(90)),
                (97, Like(96)),
                (220, Like(126)),
                (224, Like(133)),
                (239, Like(240)),
            ],
            scramble: &[(10, 255), (22, 255), (16, 255), (40, 255)],
            prepare: |_| {},
        },
        300,
    );
}
