// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs_telemetry.c

use crate::{Sender, SenderState, Version, FRAME, MSP};

/// C: `ELRS_TELEMETRY_MAX_MISSED_PACKETS`
const ELRS_TELEMETRY_MAX_MISSED_PACKETS: u32 = 20;
/// C: `ELRS_MSP_BYTES_PER_CALL`
const ELRS_MSP_BYTES_PER_CALL: u8 = 5;
/// C: `ELRS_MSP_MAX_PACKAGES`
const ELRS_MSP_MAX_PACKAGES: u8 = 14;

impl Sender {
    /// C: `setTelemetryDataToTransmit`
    pub fn set(&mut self, data: &[u8]) {
        let len = data.len().min(FRAME);
        self.len = len as u8;
        if let (Some(dst), Some(src)) = (self.data.get_mut(..len), data.get(..len)) {
            dst.copy_from_slice(src);
        }
        self.offset = 0;
        self.package = 1;
        self.waits = 0;
        self.state = if self.state == SenderState::Idle {
            SenderState::Pending
        } else {
            SenderState::ResyncThenSend
        };
    }

    /// C: `isTelemetrySenderActive`
    pub fn active(&self) -> bool {
        self.state != SenderState::Idle
    }

    /// C: `getCurrentTelemetryPayload`
    pub fn next(&mut self, version: Version, out: &mut [u8]) -> u8 {
        self.last = 0;
        match self.state {
            SenderState::Resync | SenderState::ResyncThenSend => {
                return match version {
                    Version::V3 => 255 >> 2,
                    Version::V4 => 255 >> 1,
                };
            }
            SenderState::Pending => self.state = SenderState::Sending,
            _ => {}
        }
        if self.state != SenderState::Sending {
            return 0;
        }
        self.last = self.len.wrapping_sub(self.offset).min(out.len() as u8);
        let index = if self.package > 1
            && u16::from(self.offset) + u16::from(self.last) >= u16::from(self.len)
        {
            0
        } else {
            self.package
        };
        let offset = self.offset as usize;
        let len = self.last as usize;
        if let (Some(src), Some(dst)) = (self.data.get(offset..offset + len), out.get_mut(..len)) {
            dst.copy_from_slice(src);
        }
        index
    }

    /// C: `confirmCurrentTelemetryPayload`
    pub fn confirm(&mut self, value: bool) {
        let mut next_state = self.state;
        match self.state {
            SenderState::Sending => {
                if value != self.confirm {
                    self.waits = self.waits.wrapping_add(1);
                    if self.waits > self.max_waits {
                        self.confirm = !value;
                        next_state = SenderState::Resync;
                    }
                } else {
                    self.offset = self.offset.wrapping_add(self.last);
                    if self.offset >= self.len {
                        next_state = if self.package == 1 {
                            SenderState::WaitConfirm
                        } else {
                            SenderState::Idle
                        };
                    }
                    self.package = self.package.wrapping_add(1);
                    self.confirm = !self.confirm;
                    self.waits = 0;
                }
            }
            SenderState::Resync | SenderState::ResyncThenSend | SenderState::WaitConfirm => {
                if value == self.confirm {
                    next_state = if self.state == SenderState::ResyncThenSend {
                        SenderState::Sending
                    } else {
                        SenderState::Idle
                    };
                    self.confirm = !value;
                } else if self.state == SenderState::WaitConfirm {
                    self.waits = self.waits.wrapping_add(1);
                    if self.waits > self.max_waits {
                        self.confirm = !value;
                        next_state = SenderState::Resync;
                    }
                }
            }
            SenderState::Pending | SenderState::Idle => {}
        }
        self.state = next_state;
    }

    /// C: `updateTelemetryRate`
    pub fn set_rate(&mut self, denominator: u8, burst: u8) {
        if burst == 0 {
            return;
        }
        let packs_between = u32::from(denominator) * (1 + u32::from(burst)) / u32::from(burst);
        self.max_waits = (packs_between * ELRS_TELEMETRY_MAX_MISSED_PACKETS) as u16;
    }
}

impl crate::Receiver {
    /// C: `receiveMspData`
    pub fn receive(&mut self, package: u8, data: &[u8; 5]) {
        if package == ELRS_MSP_MAX_PACKAGES {
            self.confirm = !self.confirm;
            self.package = 1;
            self.offset = 0;
            self.finished = false;
            return;
        }
        if self.finished {
            return;
        }
        let mut accept = false;
        if package == 0 && self.package > 1 {
            accept = true;
            self.finished = true;
        } else if package == self.package {
            accept = true;
        } else if package == 1 && self.package > 1 {
            self.package = 1;
            self.offset = 0;
            accept = true;
        }
        if accept {
            let len = (MSP as u8)
                .wrapping_sub(self.offset)
                .min(ELRS_MSP_BYTES_PER_CALL);
            let offset = self.offset as usize;
            let len_usize = len as usize;
            if let (Some(dst), Some(src)) = (
                self.data.get_mut(offset..offset + len_usize),
                data.get(..len_usize),
            ) {
                dst.copy_from_slice(src);
            }
            self.package = self.package.wrapping_add(1);
            self.offset = self.offset.wrapping_add(len);
            self.confirm = !self.confirm;
        }
    }

    /// C: `mspReceiverUnlock`
    pub fn unlock(&mut self) {
        if self.finished {
            self.package = 1;
            self.offset = 0;
            self.finished = false;
        }
    }
}
