// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c

use crate::board::{BoardDefaults, Patch};

pub static BETAFPVF405: BoardDefaults = BoardDefaults {
    name: "BETAFPVF405",
    patches: &[
        Patch {
            pgn: 5,
            offset: 5,
            bytes: &[0x01],
        },
        Patch {
            pgn: 6,
            offset: 5,
            bytes: &[0x02],
        },
        Patch {
            pgn: 6,
            offset: 8,
            bytes: &[0x20, 0x21, 0x13, 0x12, 0x38, 0x18],
        },
        Patch {
            pgn: 11,
            offset: 3,
            bytes: &[0x01, 0x01],
        },
        Patch {
            pgn: 18,
            offset: 13,
            bytes: &[0x08],
        },
        Patch {
            pgn: 27,
            offset: 1,
            bytes: &[0x26],
        },
        Patch {
            pgn: 38,
            offset: 0,
            bytes: &[0x02, 0x03, 0x23],
        },
        Patch {
            pgn: 40,
            offset: 1,
            bytes: &[0x00, 0x01, 0x01],
        },
        Patch {
            pgn: 503,
            offset: 0,
            bytes: &[0x24, 0x01, 0x00],
        },
        Patch {
            pgn: 505,
            offset: 0,
            bytes: &[0x25],
        },
        Patch {
            pgn: 506,
            offset: 0,
            bytes: &[0x2c, 0x02],
        },
        Patch {
            pgn: 507,
            offset: 0,
            bytes: &[0x28],
        },
        Patch {
            pgn: 509,
            offset: 0,
            bytes: &[0x19],
        },
        Patch {
            pgn: 509,
            offset: 2,
            bytes: &[0x2a, 0x10],
        },
        Patch {
            pgn: 509,
            offset: 5,
            bytes: &[0x36, 0x1a],
        },
        Patch {
            pgn: 509,
            offset: 8,
            bytes: &[0x2b, 0x11, 0x42, 0x37],
        },
        Patch {
            pgn: 509,
            offset: 14,
            bytes: &[0x39],
        },
        Patch {
            pgn: 509,
            offset: 17,
            bytes: &[0x38],
        },
        Patch {
            pgn: 510,
            offset: 0,
            bytes: &[0x01, 0x32, 0x02, 0x01, 0x30, 0x02, 0x01, 0x31, 0x02],
        },
        Patch {
            pgn: 510,
            offset: 11,
            bytes: &[0x02, 0x02],
        },
        Patch {
            pgn: 510,
            offset: 21,
            bytes: &[0x01],
        },
        Patch {
            pgn: 511,
            offset: 0,
            bytes: &[0x02, 0x27, 0x2c, 0x01, 0x01],
        },
        Patch {
            pgn: 518,
            offset: 0,
            bytes: &[0x28, 0x29],
        },
        Patch {
            pgn: 520,
            offset: 0,
            bytes: &[0x15, 0x16, 0x17],
        },
        Patch {
            pgn: 520,
            offset: 5,
            bytes: &[0x2d, 0x2e, 0x2f],
        },
        Patch {
            pgn: 520,
            offset: 10,
            bytes: &[0x3a, 0x3b, 0x3c],
        },
        Patch {
            pgn: 521,
            offset: 0,
            bytes: &[0x28],
        },
        Patch {
            pgn: 524,
            offset: 1,
            bytes: &[0x1f, 0x03],
        },
        Patch {
            pgn: 531,
            offset: 3,
            bytes: &[0x35],
        },
        Patch {
            pgn: 534,
            offset: 0,
            bytes: &[0x28, 0x02, 0xff, 0x38, 0x02, 0xff, 0x20, 0x02],
        },
        Patch {
            pgn: 534,
            offset: 9,
            bytes: &[0x21, 0x02],
        },
        Patch {
            pgn: 534,
            offset: 12,
            bytes: &[0x13, 0x01, 0x01, 0x12, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 18,
            bytes: &[0x26, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 21,
            bytes: &[0x18, 0x01, 0xff, 0x19, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 27,
            bytes: &[0x1a, 0x01],
        },
        Patch {
            pgn: 538,
            offset: 32,
            bytes: &[0x42, 0x45, 0x46, 0x48],
        },
        Patch {
            pgn: 538,
            offset: 37,
            bytes: &[
                0x42, 0x45, 0x54, 0x41, 0x46, 0x50, 0x56, 0x46, 0x34, 0x30, 0x35,
            ],
        },
        Patch {
            pgn: 538,
            offset: 58,
            bytes: &[0x01],
        },
        Patch {
            pgn: 540,
            offset: 1,
            bytes: &[0x02, 0x01, 0x14],
        },
        Patch {
            pgn: 540,
            offset: 6,
            bytes: &[0x34, 0x04],
        },
        Patch {
            pgn: 540,
            offset: 12,
            bytes: &[0x8c, 0x0a],
        },
    ],
};
