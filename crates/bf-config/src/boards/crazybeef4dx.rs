// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c

use crate::board::{BoardDefaults, Patch};

pub static CRAZYBEEF4DX: BoardDefaults = BoardDefaults {
    name: "CRAZYBEEF4DX",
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
            bytes: &[0x02],
        },
        Patch {
            pgn: 6,
            offset: 8,
            bytes: &[0x2a, 0x26, 0x27, 0x28],
        },
        Patch {
            pgn: 6,
            offset: 17,
            bytes: &[0x00],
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
            pgn: 24,
            offset: 50,
            bytes: &[0x34],
        },
        Patch {
            pgn: 27,
            offset: 1,
            bytes: &[0x10],
        },
        Patch {
            pgn: 256,
            offset: 0,
            bytes: &[0xb3, 0x00],
        },
        Patch {
            pgn: 503,
            offset: 0,
            bytes: &[0x3f, 0x01, 0x00],
        },
        Patch {
            pgn: 505,
            offset: 0,
            bytes: &[0x3d],
        },
        Patch {
            pgn: 506,
            offset: 0,
            bytes: &[0x1e, 0x02],
        },
        Patch {
            pgn: 507,
            offset: 0,
            bytes: &[0x13],
        },
        Patch {
            pgn: 508,
            offset: 0,
            bytes: &[0x12, 0x19, 0x1a],
        },
        Patch {
            pgn: 509,
            offset: 0,
            bytes: &[0x19, 0x12],
        },
        Patch {
            pgn: 509,
            offset: 6,
            bytes: &[0x1a, 0x13],
        },
        Patch {
            pgn: 510,
            offset: 0,
            bytes: &[0x01, 0x20],
        },
        Patch {
            pgn: 510,
            offset: 6,
            bytes: &[0x01, 0x21],
        },
        Patch {
            pgn: 510,
            offset: 20,
            bytes: &[0x01],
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
            bytes: &[0x23, 0x24, 0x25],
        },
        Patch {
            pgn: 524,
            offset: 1,
            bytes: &[0x2c, 0x02],
        },
        Patch {
            pgn: 534,
            offset: 0,
            bytes: &[0x13, 0x03, 0xff, 0x2a, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 6,
            bytes: &[0x26, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 9,
            bytes: &[0x27, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 12,
            bytes: &[0x28, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 15,
            bytes: &[0x10, 0x02],
        },
        Patch {
            pgn: 534,
            offset: 18,
            bytes: &[0x12, 0x03, 0xff, 0x19, 0x01],
        },
        Patch {
            pgn: 534,
            offset: 24,
            bytes: &[0x1a, 0x01],
        },
        Patch {
            pgn: 538,
            offset: 32,
            bytes: &[0x48, 0x41, 0x4d, 0x4f],
        },
        Patch {
            pgn: 538,
            offset: 37,
            bytes: &[
                0x43, 0x52, 0x41, 0x5a, 0x59, 0x42, 0x45, 0x45, 0x46, 0x34, 0x44, 0x58,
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
            bytes: &[0x11, 0x02],
        },
        Patch {
            pgn: 540,
            offset: 12,
            bytes: &[0x84, 0x03],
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
