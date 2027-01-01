// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c

use crate::board::{BoardDefaults, Patch};

pub static BETAFPVG473: BoardDefaults = BoardDefaults {
    name: "BETAFPVG473",
    patches: &[
        Patch {
            pgn: 5,
            offset: 5,
            bytes: &[0x01],
        },
        Patch {
            pgn: 6,
            offset: 8,
            bytes: &[0x20, 0x21, 0x26, 0x3d],
        },
        Patch {
            pgn: 6,
            offset: 17,
            bytes: &[0x01],
        },
        Patch {
            pgn: 11,
            offset: 3,
            bytes: &[0x01, 0x01],
        },
        Patch {
            pgn: 18,
            offset: 7,
            bytes: &[0x47],
        },
        Patch {
            pgn: 18,
            offset: 9,
            bytes: &[0x37, 0x34],
        },
        Patch {
            pgn: 24,
            offset: 50,
            bytes: &[0x35],
        },
        Patch {
            pgn: 27,
            offset: 1,
            bytes: &[0x22],
        },
        Patch {
            pgn: 38,
            offset: 0,
            bytes: &[0x01],
        },
        Patch {
            pgn: 38,
            offset: 3,
            bytes: &[0x01],
        },
        Patch {
            pgn: 38,
            offset: 5,
            bytes: &[0x00],
        },
        Patch {
            pgn: 40,
            offset: 1,
            bytes: &[0x00, 0x01, 0x01],
        },
        Patch {
            pgn: 256,
            offset: 0,
            bytes: &[0xee, 0x02],
        },
        Patch {
            pgn: 259,
            offset: 10,
            bytes: &[0x03, 0x34],
        },
        Patch {
            pgn: 501,
            offset: 23,
            bytes: &[0x00],
        },
        Patch {
            pgn: 503,
            offset: 0,
            bytes: &[0x18, 0x01, 0x00],
        },
        Patch {
            pgn: 505,
            offset: 0,
            bytes: &[0x3f, 0x3e],
        },
        Patch {
            pgn: 506,
            offset: 0,
            bytes: &[0x29, 0x03],
        },
        Patch {
            pgn: 509,
            offset: 0,
            bytes: &[0x19, 0x12, 0x2a, 0x3a],
        },
        Patch {
            pgn: 509,
            offset: 6,
            bytes: &[0x1a, 0x13, 0x2b, 0x3b],
        },
        Patch {
            pgn: 510,
            offset: 0,
            bytes: &[0x01, 0x10],
        },
        Patch {
            pgn: 510,
            offset: 6,
            bytes: &[0x01, 0x11],
        },
        Patch {
            pgn: 510,
            offset: 20,
            bytes: &[0x06],
        },
        Patch {
            pgn: 518,
            offset: 0,
            bytes: &[0x1f, 0x27],
        },
        Patch {
            pgn: 520,
            offset: 0,
            bytes: &[
                0x15, 0x16, 0x17, 0x0e, 0x0d, 0x2d, 0x2e, 0x2f, 0x0a, 0x0b, 0x23, 0x24, 0x25, 0x09,
                0x08,
            ],
        },
        Patch {
            pgn: 524,
            offset: 1,
            bytes: &[0x2c, 0x02],
        },
        Patch {
            pgn: 534,
            offset: 0,
            bytes: &[
                0x22, 0x01, 0x01, 0x20, 0x01, 0x02, 0x21, 0x01, 0x03, 0x26, 0x03, 0x04, 0x3d, 0x02,
                0x05,
            ],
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
                0x42, 0x45, 0x54, 0x41, 0x46, 0x50, 0x56, 0x47, 0x34, 0x37, 0x33,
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
            bytes: &[0x34, 0x03],
        },
        Patch {
            pgn: 540,
            offset: 12,
            bytes: &[0x08, 0x07],
        },
    ],
};
