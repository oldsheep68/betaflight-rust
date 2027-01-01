// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c

use crate::board::{BoardDefaults, Patch};

pub static JHEF411: BoardDefaults = BoardDefaults {
    name: "JHEF411",
    patches: &[
        Patch {
            pgn: 5,
            offset: 5,
            bytes: &[0x01],
        },
        Patch {
            pgn: 6,
            offset: 2,
            bytes: &[0x06],
        },
        Patch {
            pgn: 6,
            offset: 5,
            bytes: &[0x01],
        },
        Patch {
            pgn: 6,
            offset: 8,
            bytes: &[0x18, 0x19, 0x1a, 0x20, 0x24],
        },
        Patch {
            pgn: 11,
            offset: 3,
            bytes: &[0x01, 0x01],
        },
        Patch {
            pgn: 18,
            offset: 5,
            bytes: &[0x01],
        },
        Patch {
            pgn: 18,
            offset: 9,
            bytes: &[0x31, 0x31],
        },
        Patch {
            pgn: 18,
            offset: 13,
            bytes: &[0x08],
        },
        Patch {
            pgn: 27,
            offset: 1,
            bytes: &[0x1f],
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
            bytes: &[0xaa, 0x00],
        },
        Patch {
            pgn: 503,
            offset: 0,
            bytes: &[0x3e, 0x01, 0x00],
        },
        Patch {
            pgn: 505,
            offset: 0,
            bytes: &[0x3d],
        },
        Patch {
            pgn: 506,
            offset: 0,
            bytes: &[0x22, 0x02],
        },
        Patch {
            pgn: 507,
            offset: 0,
            bytes: &[0x12],
        },
        Patch {
            pgn: 508,
            offset: 0,
            bytes: &[0x21, 0x13],
        },
        Patch {
            pgn: 509,
            offset: 0,
            bytes: &[0x26, 0x12],
        },
        Patch {
            pgn: 509,
            offset: 6,
            bytes: &[0x27, 0x13],
        },
        Patch {
            pgn: 510,
            offset: 0,
            bytes: &[0x01, 0x10],
        },
        Patch {
            pgn: 510,
            offset: 3,
            bytes: &[0x01, 0x21],
        },
        Patch {
            pgn: 510,
            offset: 6,
            bytes: &[0x01, 0x11],
        },
        Patch {
            pgn: 510,
            offset: 20,
            bytes: &[0x01],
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
            pgn: 524,
            offset: 1,
            bytes: &[0x2c, 0x02],
        },
        Patch {
            pgn: 529,
            offset: 0,
            bytes: &[0x25],
        },
        Patch {
            pgn: 531,
            offset: 3,
            bytes: &[0x3f],
        },
        Patch {
            pgn: 534,
            offset: 0,
            bytes: &[
                0x12, 0x03, 0xff, 0x18, 0x01, 0x01, 0x19, 0x01, 0x01, 0x1a, 0x01, 0x01, 0x20, 0x02,
            ],
        },
        Patch {
            pgn: 534,
            offset: 15,
            bytes: &[0x24, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 18,
            bytes: &[0x21, 0x02],
        },
        Patch {
            pgn: 534,
            offset: 21,
            bytes: &[0x13, 0x02, 0x01, 0x2a, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 27,
            bytes: &[0x1f, 0x01],
        },
        Patch {
            pgn: 538,
            offset: 32,
            bytes: &[0x4a, 0x48, 0x45, 0x46],
        },
        Patch {
            pgn: 538,
            offset: 37,
            bytes: &[0x4a, 0x48, 0x45, 0x46, 0x34, 0x31, 0x31],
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
            bytes: &[0x23, 0x03],
        },
        Patch {
            pgn: 540,
            offset: 12,
            bytes: &[0x08, 0x07],
        },
        Patch {
            pgn: 556,
            offset: 0,
            bytes: &[0x01],
        },
        Patch {
            pgn: 556,
            offset: 2,
            bytes: &[0x01],
        },
    ],
};
