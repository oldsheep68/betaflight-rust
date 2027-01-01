// SPDX-License-Identifier: GPL-3.0-or-later
//! MAVLink-Bibliothek des C-Codes: Rahmen packen und zerlegen, je Kanal eigener Zustand. Braucht `Fc::full`.

use crate::Fc;
use std::ffi::c_void;

/// C: `mavlink_message_t`
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Raw {
    checksum: u16,
    magic: u8,
    len: u8,
    incompat_flags: u8,
    compat_flags: u8,
    seq: u8,
    sysid: u32,
    compid: u8,
    msgid: [u8; 3],
    payload: [u8; 264],
    ck: [u8; 2],
    signature: [u8; 13],
    target_sysid: u32,
}

/// Eine empfangene Nachricht. `payload` ist bis zur vollen Länge der Nachricht mit 0 aufgefüllt.
#[derive(Clone, Debug, PartialEq)]
pub struct CMessage {
    pub id: u32,
    pub sysid: u32,
    pub compid: u8,
    pub len: u8,
    pub payload: [u8; 255],
}

/// Packt eine Nachricht auf Kanal `chan` (System 1, Gerät 1) wie `mavlink_msg_…_pack` und `mavlink_msg_to_send_buffer`.
/// `payload` hat die volle Länge, `crc_extra` steht in `MAVLINK_MSG_ID_…_CRC`, `target` ist das Zielsystem.
pub fn pack(fc: &Fc, chan: u8, id: u32, crc_extra: u8, target: u32, payload: &[u8]) -> Vec<u8> {
    // SAFETY: Signaturen aus mavlink_helpers.h; Raw hat den gepackten Aufbau von mavlink_message_t.
    unsafe {
        let mut m: Raw = std::mem::zeroed();
        m.msgid.copy_from_slice(&id.to_le_bytes()[..3]);
        m.payload[..payload.len()].copy_from_slice(payload);
        let len = payload.len() as u8;
        fc.func::<extern "C" fn(*mut Raw, u32, u8, u8, u8, u8, u8, u32) -> u16>(
            "mavlink_finalize_message_chan_target",
        )(&mut m, 1, 1, chan, len, len, crc_extra, target);
        let mut out = [0u8; 300];
        let n = fc.func::<extern "C" fn(*mut u8, *const Raw) -> u16>("mavlink_msg_to_send_buffer")(
            out.as_mut_ptr(),
            &m,
        );
        out[..n.into()].to_vec()
    }
}

/// Zerlegt Bytes auf Kanal `chan`; `Some`, sobald eine gültige Nachricht vollständig ist.
pub struct CParser<'a> {
    fc: &'a Fc,
    chan: u8,
    message: Box<Raw>,
}

impl<'a> CParser<'a> {
    pub fn new(fc: &'a Fc, chan: u8) -> Self {
        // SAFETY: Signatur aus mavlink_helpers.h; Raw besteht nur aus Zahlen.
        unsafe {
            fc.func::<extern "C" fn(u8)>("mavlink_reset_channel_status")(chan);
            let message = Box::new(std::mem::zeroed());
            Self { fc, chan, message }
        }
    }

    pub fn push(&mut self, byte: u8) -> Option<CMessage> {
        // SAFETY: Signatur aus mavlink_helpers.h, der Status darf NULL sein.
        let ok =
            unsafe {
                self.fc
                    .func::<extern "C" fn(u8, u8, *mut Raw, *mut c_void) -> u8>(
                        "mavlink_parse_char",
                    )(self.chan, byte, &mut *self.message, std::ptr::null_mut())
            };
        let m = &*self.message;
        (ok == 1).then(|| CMessage {
            id: u32::from_le_bytes([m.msgid[0], m.msgid[1], m.msgid[2], 0]),
            sysid: m.sysid,
            compid: m.compid,
            len: m.len,
            payload: m.payload[..255].try_into().unwrap(),
        })
    }
}
