// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c

pub enum ResetKind {
    Template(&'static [u8]),
    Zero,
    Function,
}

pub struct PgMeta {
    pub pgn: u16,
    pub version: u8,
    pub name: &'static str,
    pub count: u8,
    pub elem_size: u16,
    pub offset: u16,
    pub reset: ResetKind,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BlackboxConfig {
    pub fields_disabled_mask: u32,
    pub sample_rate: u8,
    pub device: u8,
    pub mode: u8,
    pub high_resolution: u8,
    pub blackbox_uart: i8,
    pub blackbox_baud: u8,
    pub _pad10: [u8; 2],
}
const _: () = assert!(core::mem::size_of::<BlackboxConfig>() == 12);
const _: () = assert!(core::mem::offset_of!(BlackboxConfig, fields_disabled_mask) == 0);
const _: () = assert!(core::mem::offset_of!(BlackboxConfig, sample_rate) == 4);
const _: () = assert!(core::mem::offset_of!(BlackboxConfig, device) == 5);
const _: () = assert!(core::mem::offset_of!(BlackboxConfig, mode) == 6);
const _: () = assert!(core::mem::offset_of!(BlackboxConfig, high_resolution) == 7);
const _: () = assert!(core::mem::offset_of!(BlackboxConfig, blackbox_uart) == 8);
const _: () = assert!(core::mem::offset_of!(BlackboxConfig, blackbox_baud) == 9);
const _: () = assert!(core::mem::offset_of!(BlackboxConfig, _pad10) == 10);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct UsbDevConfig {
    pub r#type: u8,
    pub mscButtonPin: u8,
    pub mscButtonUsePullup: u8,
    pub detectPin: u8,
}
const _: () = assert!(core::mem::size_of::<UsbDevConfig>() == 4);
const _: () = assert!(core::mem::offset_of!(UsbDevConfig, r#type) == 0);
const _: () = assert!(core::mem::offset_of!(UsbDevConfig, mscButtonPin) == 1);
const _: () = assert!(core::mem::offset_of!(UsbDevConfig, mscButtonUsePullup) == 2);
const _: () = assert!(core::mem::offset_of!(UsbDevConfig, detectPin) == 3);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SerialPinConfig {
    pub ioTagTx: [u8; 6],
    pub ioTagRx: [u8; 6],
    pub ioTagInverter: [u8; 6],
}
const _: () = assert!(core::mem::size_of::<SerialPinConfig>() == 18);
const _: () = assert!(core::mem::offset_of!(SerialPinConfig, ioTagTx) == 0);
const _: () = assert!(core::mem::offset_of!(SerialPinConfig, ioTagRx) == 6);
const _: () = assert!(core::mem::offset_of!(SerialPinConfig, ioTagInverter) == 12);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpiPinConfig {
    pub ioTagSck: u8,
    pub ioTagMiso: u8,
    pub ioTagMosi: u8,
    pub txDmaopt: i8,
    pub rxDmaopt: i8,
}
const _: () = assert!(core::mem::size_of::<SpiPinConfig>() == 5);
const _: () = assert!(core::mem::offset_of!(SpiPinConfig, ioTagSck) == 0);
const _: () = assert!(core::mem::offset_of!(SpiPinConfig, ioTagMiso) == 1);
const _: () = assert!(core::mem::offset_of!(SpiPinConfig, ioTagMosi) == 2);
const _: () = assert!(core::mem::offset_of!(SpiPinConfig, txDmaopt) == 3);
const _: () = assert!(core::mem::offset_of!(SpiPinConfig, rxDmaopt) == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MotorConfig {
    pub dev_motorPwmRate: u16,
    pub dev_motorProtocol: u8,
    pub dev_motorInversion: u8,
    pub dev_useContinuousUpdate: u8,
    pub dev_useBurstDshot: u8,
    pub dev_useDshotTelemetry: u8,
    pub dev_useDshotEdt: u8,
    pub dev_ioTags: [u8; 8],
    pub dev_motorTransportProtocol: u8,
    pub dev_useDshotBitbang: u8,
    pub dev_useDshotBitbangedTimer: u8,
    pub dev_motorOutputReordering: [u8; 8],
    pub _pad27: [u8; 1],
    pub motorIdle: u16,
    pub maxthrottle: u16,
    pub mincommand: u16,
    pub kv: u16,
    pub motorPoleCount: u8,
    pub _pad37: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<MotorConfig>() == 38);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_motorPwmRate) == 0);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_motorProtocol) == 2);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_motorInversion) == 3);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_useContinuousUpdate) == 4);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_useBurstDshot) == 5);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_useDshotTelemetry) == 6);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_useDshotEdt) == 7);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_ioTags) == 8);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_motorTransportProtocol) == 16);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_useDshotBitbang) == 17);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_useDshotBitbangedTimer) == 18);
const _: () = assert!(core::mem::offset_of!(MotorConfig, dev_motorOutputReordering) == 19);
const _: () = assert!(core::mem::offset_of!(MotorConfig, _pad27) == 27);
const _: () = assert!(core::mem::offset_of!(MotorConfig, motorIdle) == 28);
const _: () = assert!(core::mem::offset_of!(MotorConfig, maxthrottle) == 30);
const _: () = assert!(core::mem::offset_of!(MotorConfig, mincommand) == 32);
const _: () = assert!(core::mem::offset_of!(MotorConfig, kv) == 34);
const _: () = assert!(core::mem::offset_of!(MotorConfig, motorPoleCount) == 36);
const _: () = assert!(core::mem::offset_of!(MotorConfig, _pad37) == 37);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TimerIOConfig {
    pub ioTag: u8,
    pub index: u8,
    pub dmaopt: i8,
}
const _: () = assert!(core::mem::size_of::<TimerIOConfig>() == 3);
const _: () = assert!(core::mem::offset_of!(TimerIOConfig, ioTag) == 0);
const _: () = assert!(core::mem::offset_of!(TimerIOConfig, index) == 1);
const _: () = assert!(core::mem::offset_of!(TimerIOConfig, dmaopt) == 2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CustomServoMixers {
    pub targetChannel: u8,
    pub inputSource: u8,
    pub rate: i8,
    pub speed: u8,
    pub min: i8,
    pub max: i8,
    pub r#box: u8,
}
const _: () = assert!(core::mem::size_of::<CustomServoMixers>() == 7);
const _: () = assert!(core::mem::offset_of!(CustomServoMixers, targetChannel) == 0);
const _: () = assert!(core::mem::offset_of!(CustomServoMixers, inputSource) == 1);
const _: () = assert!(core::mem::offset_of!(CustomServoMixers, rate) == 2);
const _: () = assert!(core::mem::offset_of!(CustomServoMixers, speed) == 3);
const _: () = assert!(core::mem::offset_of!(CustomServoMixers, min) == 4);
const _: () = assert!(core::mem::offset_of!(CustomServoMixers, max) == 5);
const _: () = assert!(core::mem::offset_of!(CustomServoMixers, r#box) == 6);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ServoParams {
    pub reversedSources: u32,
    pub min: i16,
    pub max: i16,
    pub middle: i16,
    pub rate: i8,
    pub forwardFromChannel: i8,
}
const _: () = assert!(core::mem::size_of::<ServoParams>() == 12);
const _: () = assert!(core::mem::offset_of!(ServoParams, reversedSources) == 0);
const _: () = assert!(core::mem::offset_of!(ServoParams, min) == 4);
const _: () = assert!(core::mem::offset_of!(ServoParams, max) == 6);
const _: () = assert!(core::mem::offset_of!(ServoParams, middle) == 8);
const _: () = assert!(core::mem::offset_of!(ServoParams, rate) == 10);
const _: () = assert!(core::mem::offset_of!(ServoParams, forwardFromChannel) == 11);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LedStripStatusModeConfig {
    pub ledConfigs: [u32; 32],
    pub colors_0_h: u16,
    pub colors_0_s: u8,
    pub colors_0_v: u8,
    pub colors_1_h: u16,
    pub colors_1_s: u8,
    pub colors_1_v: u8,
    pub colors_2_h: u16,
    pub colors_2_s: u8,
    pub colors_2_v: u8,
    pub colors_3_h: u16,
    pub colors_3_s: u8,
    pub colors_3_v: u8,
    pub colors_4_h: u16,
    pub colors_4_s: u8,
    pub colors_4_v: u8,
    pub colors_5_h: u16,
    pub colors_5_s: u8,
    pub colors_5_v: u8,
    pub colors_6_h: u16,
    pub colors_6_s: u8,
    pub colors_6_v: u8,
    pub colors_7_h: u16,
    pub colors_7_s: u8,
    pub colors_7_v: u8,
    pub colors_8_h: u16,
    pub colors_8_s: u8,
    pub colors_8_v: u8,
    pub colors_9_h: u16,
    pub colors_9_s: u8,
    pub colors_9_v: u8,
    pub colors_10_h: u16,
    pub colors_10_s: u8,
    pub colors_10_v: u8,
    pub colors_11_h: u16,
    pub colors_11_s: u8,
    pub colors_11_v: u8,
    pub colors_12_h: u16,
    pub colors_12_s: u8,
    pub colors_12_v: u8,
    pub colors_13_h: u16,
    pub colors_13_s: u8,
    pub colors_13_v: u8,
    pub colors_14_h: u16,
    pub colors_14_s: u8,
    pub colors_14_v: u8,
    pub colors_15_h: u16,
    pub colors_15_s: u8,
    pub colors_15_v: u8,
    pub modeColors_0_color: [u8; 6],
    pub modeColors_1_color: [u8; 6],
    pub modeColors_2_color: [u8; 6],
    pub modeColors_3_color: [u8; 6],
    pub modeColors_4_color: [u8; 6],
    pub modeColors_5_color: [u8; 6],
    pub specialColors_color: [u8; 11],
    pub ledstrip_aux_channel: u8,
}
const _: () = assert!(core::mem::size_of::<LedStripStatusModeConfig>() == 240);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, ledConfigs) == 0);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_0_h) == 128);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_0_s) == 130);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_0_v) == 131);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_1_h) == 132);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_1_s) == 134);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_1_v) == 135);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_2_h) == 136);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_2_s) == 138);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_2_v) == 139);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_3_h) == 140);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_3_s) == 142);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_3_v) == 143);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_4_h) == 144);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_4_s) == 146);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_4_v) == 147);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_5_h) == 148);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_5_s) == 150);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_5_v) == 151);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_6_h) == 152);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_6_s) == 154);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_6_v) == 155);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_7_h) == 156);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_7_s) == 158);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_7_v) == 159);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_8_h) == 160);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_8_s) == 162);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_8_v) == 163);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_9_h) == 164);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_9_s) == 166);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_9_v) == 167);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_10_h) == 168);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_10_s) == 170);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_10_v) == 171);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_11_h) == 172);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_11_s) == 174);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_11_v) == 175);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_12_h) == 176);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_12_s) == 178);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_12_v) == 179);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_13_h) == 180);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_13_s) == 182);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_13_v) == 183);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_14_h) == 184);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_14_s) == 186);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_14_v) == 187);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_15_h) == 188);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_15_s) == 190);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, colors_15_v) == 191);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, modeColors_0_color) == 192);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, modeColors_1_color) == 198);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, modeColors_2_color) == 204);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, modeColors_3_color) == 210);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, modeColors_4_color) == 216);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, modeColors_5_color) == 222);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, specialColors_color) == 228);
const _: () = assert!(core::mem::offset_of!(LedStripStatusModeConfig, ledstrip_aux_channel) == 239);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RxChannelRangeConfigs {
    pub min: u16,
    pub max: u16,
}
const _: () = assert!(core::mem::size_of::<RxChannelRangeConfigs>() == 4);
const _: () = assert!(core::mem::offset_of!(RxChannelRangeConfigs, min) == 0);
const _: () = assert!(core::mem::offset_of!(RxChannelRangeConfigs, max) == 2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AdjustmentRanges {
    pub auxChannelIndex: u8,
    pub range_startStep: u8,
    pub range_endStep: u8,
    pub adjustmentConfig: u8,
    pub auxSwitchChannelIndex: u8,
    pub _pad5: [u8; 1],
    pub adjustmentCenter: u16,
    pub adjustmentScale: u16,
}
const _: () = assert!(core::mem::size_of::<AdjustmentRanges>() == 10);
const _: () = assert!(core::mem::offset_of!(AdjustmentRanges, auxChannelIndex) == 0);
const _: () = assert!(core::mem::offset_of!(AdjustmentRanges, range_startStep) == 1);
const _: () = assert!(core::mem::offset_of!(AdjustmentRanges, range_endStep) == 2);
const _: () = assert!(core::mem::offset_of!(AdjustmentRanges, adjustmentConfig) == 3);
const _: () = assert!(core::mem::offset_of!(AdjustmentRanges, auxSwitchChannelIndex) == 4);
const _: () = assert!(core::mem::offset_of!(AdjustmentRanges, _pad5) == 5);
const _: () = assert!(core::mem::offset_of!(AdjustmentRanges, adjustmentCenter) == 6);
const _: () = assert!(core::mem::offset_of!(AdjustmentRanges, adjustmentScale) == 8);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RangefinderConfig {
    pub rangefinder_hardware: u8,
    pub rangefinder_uart: i8,
}
const _: () = assert!(core::mem::size_of::<RangefinderConfig>() == 2);
const _: () = assert!(core::mem::offset_of!(RangefinderConfig, rangefinder_hardware) == 0);
const _: () = assert!(core::mem::offset_of!(RangefinderConfig, rangefinder_uart) == 1);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RcdeviceConfig {
    pub initDeviceAttempts: u8,
    pub _pad1: [u8; 3],
    pub initDeviceAttemptInterval: u32,
    pub feature: u32,
    pub protocolVersion: u8,
    pub rcdevice_uart: i8,
    pub _pad14: [u8; 2],
}
const _: () = assert!(core::mem::size_of::<RcdeviceConfig>() == 16);
const _: () = assert!(core::mem::offset_of!(RcdeviceConfig, initDeviceAttempts) == 0);
const _: () = assert!(core::mem::offset_of!(RcdeviceConfig, _pad1) == 1);
const _: () = assert!(core::mem::offset_of!(RcdeviceConfig, initDeviceAttemptInterval) == 4);
const _: () = assert!(core::mem::offset_of!(RcdeviceConfig, feature) == 8);
const _: () = assert!(core::mem::offset_of!(RcdeviceConfig, protocolVersion) == 12);
const _: () = assert!(core::mem::offset_of!(RcdeviceConfig, rcdevice_uart) == 13);
const _: () = assert!(core::mem::offset_of!(RcdeviceConfig, _pad14) == 14);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RxFailsafeChannelConfigs {
    pub mode: u8,
    pub step: u8,
}
const _: () = assert!(core::mem::size_of::<RxFailsafeChannelConfigs>() == 2);
const _: () = assert!(core::mem::offset_of!(RxFailsafeChannelConfigs, mode) == 0);
const _: () = assert!(core::mem::offset_of!(RxFailsafeChannelConfigs, step) == 1);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ThrottleCorrectionConfig {
    pub throttle_correction_angle: u16,
    pub throttle_correction_value: u8,
    pub _pad3: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<ThrottleCorrectionConfig>() == 4);
const _: () =
    assert!(core::mem::offset_of!(ThrottleCorrectionConfig, throttle_correction_angle) == 0);
const _: () =
    assert!(core::mem::offset_of!(ThrottleCorrectionConfig, throttle_correction_value) == 2);
const _: () = assert!(core::mem::offset_of!(ThrottleCorrectionConfig, _pad3) == 3);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TelemetryConfig {
    pub gpsNoFixLatitude: i16,
    pub gpsNoFixLongitude: i16,
    pub telemetry_inverted: u8,
    pub halfDuplex: u8,
    pub frsky_coordinate_format: u8,
    pub frsky_unit: u8,
    pub frsky_vfas_precision: u8,
    pub hottAlarmSoundInterval: u8,
    pub pidValuesAsTelemetry: u8,
    pub report_cell_voltage: u8,
    pub flysky_sensors: [u8; 15],
    pub _pad27: [u8; 1],
    pub mavlink_mah_as_heading_divisor: u16,
    pub _pad30: [u8; 2],
    pub disabledSensors: u32,
    pub mavlink_min_txbuff: u8,
    pub mavlink_extended_status_rate: u8,
    pub mavlink_rc_channels_rate: u8,
    pub mavlink_position_rate: u8,
    pub mavlink_extra1_rate: u8,
    pub mavlink_extra2_rate: u8,
    pub mavlink_extra3_rate: u8,
    pub crsf_tlm_accgyro: u8,
    pub providers_0_protocol: u8,
    pub providers_0_uart: i8,
    pub providers_0_baud: u8,
    pub providers_1_protocol: u8,
    pub providers_1_uart: i8,
    pub providers_1_baud: u8,
    pub providers_2_protocol: u8,
    pub providers_2_uart: i8,
    pub providers_2_baud: u8,
    pub _pad53: [u8; 3],
}
const _: () = assert!(core::mem::size_of::<TelemetryConfig>() == 56);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, gpsNoFixLatitude) == 0);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, gpsNoFixLongitude) == 2);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, telemetry_inverted) == 4);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, halfDuplex) == 5);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, frsky_coordinate_format) == 6);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, frsky_unit) == 7);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, frsky_vfas_precision) == 8);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, hottAlarmSoundInterval) == 9);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, pidValuesAsTelemetry) == 10);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, report_cell_voltage) == 11);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, flysky_sensors) == 12);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, _pad27) == 27);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, mavlink_mah_as_heading_divisor) == 28);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, _pad30) == 30);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, disabledSensors) == 32);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, mavlink_min_txbuff) == 36);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, mavlink_extended_status_rate) == 37);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, mavlink_rc_channels_rate) == 38);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, mavlink_position_rate) == 39);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, mavlink_extra1_rate) == 40);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, mavlink_extra2_rate) == 41);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, mavlink_extra3_rate) == 42);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, crsf_tlm_accgyro) == 43);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, providers_0_protocol) == 44);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, providers_0_uart) == 45);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, providers_0_baud) == 46);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, providers_1_protocol) == 47);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, providers_1_uart) == 48);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, providers_1_baud) == 49);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, providers_2_protocol) == 50);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, providers_2_uart) == 51);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, providers_2_baud) == 52);
const _: () = assert!(core::mem::offset_of!(TelemetryConfig, _pad53) == 53);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MspConfig {
    pub halfDuplex: u8,
    pub msp_uart: [i8; 3],
    pub msp_baud: [u8; 3],
}
const _: () = assert!(core::mem::size_of::<MspConfig>() == 7);
const _: () = assert!(core::mem::offset_of!(MspConfig, halfDuplex) == 0);
const _: () = assert!(core::mem::offset_of!(MspConfig, msp_uart) == 1);
const _: () = assert!(core::mem::offset_of!(MspConfig, msp_baud) == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ControlRateProfiles {
    pub thrMid8: u8,
    pub thrExpo8: u8,
    pub rates_type: u8,
    pub rcRates: [u8; 3],
    pub rcExpo: [u8; 3],
    pub rates: [u8; 3],
    pub throttle_limit_type: u8,
    pub throttle_limit_percent: u8,
    pub rate_limit: [u16; 3],
    pub profileName: [u8; 9],
    pub quickRatesRcExpo: u8,
    pub thrHover8: u8,
    pub _pad31: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<ControlRateProfiles>() == 32);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, thrMid8) == 0);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, thrExpo8) == 1);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, rates_type) == 2);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, rcRates) == 3);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, rcExpo) == 6);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, rates) == 9);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, throttle_limit_type) == 12);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, throttle_limit_percent) == 13);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, rate_limit) == 14);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, profileName) == 20);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, quickRatesRcExpo) == 29);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, thrHover8) == 30);
const _: () = assert!(core::mem::offset_of!(ControlRateProfiles, _pad31) == 31);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BatteryProfiles {
    pub vbatmaxcellvoltage: u16,
    pub vbatmincellvoltage: u16,
    pub vbatwarningcellvoltage: u16,
    pub vbatfullcellvoltage: u16,
    pub batteryCapacity: u16,
    pub forceBatteryCellCount: u8,
    pub consumptionWarningPercentage: u8,
    pub profileName: [u8; 9],
    pub _pad21: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<BatteryProfiles>() == 22);
const _: () = assert!(core::mem::offset_of!(BatteryProfiles, vbatmaxcellvoltage) == 0);
const _: () = assert!(core::mem::offset_of!(BatteryProfiles, vbatmincellvoltage) == 2);
const _: () = assert!(core::mem::offset_of!(BatteryProfiles, vbatwarningcellvoltage) == 4);
const _: () = assert!(core::mem::offset_of!(BatteryProfiles, vbatfullcellvoltage) == 6);
const _: () = assert!(core::mem::offset_of!(BatteryProfiles, batteryCapacity) == 8);
const _: () = assert!(core::mem::offset_of!(BatteryProfiles, forceBatteryCellCount) == 10);
const _: () = assert!(core::mem::offset_of!(BatteryProfiles, consumptionWarningPercentage) == 11);
const _: () = assert!(core::mem::offset_of!(BatteryProfiles, profileName) == 12);
const _: () = assert!(core::mem::offset_of!(BatteryProfiles, _pad21) == 21);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VtxTableConfig {
    pub bands: u8,
    pub channels: u8,
    pub frequency: [u16; 64],
    pub bandNames: [u8; 72],
    pub bandLetters: [u8; 8],
    pub channelNames: [u8; 16],
    pub isFactoryBand: [u8; 8],
    pub powerLevels: u8,
    pub _pad235: [u8; 1],
    pub powerValues: [u16; 8],
    pub powerLabels: [u8; 32],
}
const _: () = assert!(core::mem::size_of::<VtxTableConfig>() == 284);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, bands) == 0);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, channels) == 1);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, frequency) == 2);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, bandNames) == 130);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, bandLetters) == 202);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, channelNames) == 210);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, isFactoryBand) == 226);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, powerLevels) == 234);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, _pad235) == 235);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, powerValues) == 236);
const _: () = assert!(core::mem::offset_of!(VtxTableConfig, powerLabels) == 252);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GyroConfig {
    pub gyroMovementCalibrationThreshold: u8,
    pub gyro_hardware_lpf: u8,
    pub gyro_high_fsr: u8,
    pub _pad3: [u8; 1],
    pub gyro_lpf1_static_hz: u16,
    pub gyro_lpf2_static_hz: u16,
    pub gyro_soft_notch_hz_1: u16,
    pub gyro_soft_notch_cutoff_1: u16,
    pub gyro_soft_notch_hz_2: u16,
    pub gyro_soft_notch_cutoff_2: u16,
    pub gyro_offset_yaw: i16,
    pub checkOverflow: u8,
    pub gyro_lpf1_type: u8,
    pub gyro_lpf2_type: u8,
    pub yaw_spin_recovery: u8,
    pub yaw_spin_threshold: i16,
    pub gyroCalibrationDuration: u16,
    pub gyro_lpf1_dyn_min_hz: u16,
    pub gyro_lpf1_dyn_max_hz: u16,
    pub gyro_filter_debug_axis: u8,
    pub gyrosDetected: u8,
    pub gyro_lpf1_dyn_expo: u8,
    pub simplified_gyro_filter: u8,
    pub simplified_gyro_filter_multiplier: u8,
    pub gyro_enabled_bitmask: u8,
}
const _: () = assert!(core::mem::size_of::<GyroConfig>() == 36);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyroMovementCalibrationThreshold) == 0);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_hardware_lpf) == 1);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_high_fsr) == 2);
const _: () = assert!(core::mem::offset_of!(GyroConfig, _pad3) == 3);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_lpf1_static_hz) == 4);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_lpf2_static_hz) == 6);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_soft_notch_hz_1) == 8);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_soft_notch_cutoff_1) == 10);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_soft_notch_hz_2) == 12);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_soft_notch_cutoff_2) == 14);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_offset_yaw) == 16);
const _: () = assert!(core::mem::offset_of!(GyroConfig, checkOverflow) == 18);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_lpf1_type) == 19);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_lpf2_type) == 20);
const _: () = assert!(core::mem::offset_of!(GyroConfig, yaw_spin_recovery) == 21);
const _: () = assert!(core::mem::offset_of!(GyroConfig, yaw_spin_threshold) == 22);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyroCalibrationDuration) == 24);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_lpf1_dyn_min_hz) == 26);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_lpf1_dyn_max_hz) == 28);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_filter_debug_axis) == 30);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyrosDetected) == 31);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_lpf1_dyn_expo) == 32);
const _: () = assert!(core::mem::offset_of!(GyroConfig, simplified_gyro_filter) == 33);
const _: () = assert!(core::mem::offset_of!(GyroConfig, simplified_gyro_filter_multiplier) == 34);
const _: () = assert!(core::mem::offset_of!(GyroConfig, gyro_enabled_bitmask) == 35);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AdcConfig {
    pub vbat_enabled: u8,
    pub vbat_ioTag: u8,
    pub vbat_device: i8,
    pub rssi_enabled: u8,
    pub rssi_ioTag: u8,
    pub rssi_device: i8,
    pub current_enabled: u8,
    pub current_ioTag: u8,
    pub current_device: i8,
    pub external1_enabled: u8,
    pub external1_ioTag: u8,
    pub external1_device: i8,
    pub device: i8,
    pub _pad13: [u8; 1],
    pub vrefIntCalibration: u16,
    pub tempSensorCalibration1: u16,
    pub tempSensorCalibration2: u16,
    pub dmaopt: [i8; 3],
    pub _pad23: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<AdcConfig>() == 24);
const _: () = assert!(core::mem::offset_of!(AdcConfig, vbat_enabled) == 0);
const _: () = assert!(core::mem::offset_of!(AdcConfig, vbat_ioTag) == 1);
const _: () = assert!(core::mem::offset_of!(AdcConfig, vbat_device) == 2);
const _: () = assert!(core::mem::offset_of!(AdcConfig, rssi_enabled) == 3);
const _: () = assert!(core::mem::offset_of!(AdcConfig, rssi_ioTag) == 4);
const _: () = assert!(core::mem::offset_of!(AdcConfig, rssi_device) == 5);
const _: () = assert!(core::mem::offset_of!(AdcConfig, current_enabled) == 6);
const _: () = assert!(core::mem::offset_of!(AdcConfig, current_ioTag) == 7);
const _: () = assert!(core::mem::offset_of!(AdcConfig, current_device) == 8);
const _: () = assert!(core::mem::offset_of!(AdcConfig, external1_enabled) == 9);
const _: () = assert!(core::mem::offset_of!(AdcConfig, external1_ioTag) == 10);
const _: () = assert!(core::mem::offset_of!(AdcConfig, external1_device) == 11);
const _: () = assert!(core::mem::offset_of!(AdcConfig, device) == 12);
const _: () = assert!(core::mem::offset_of!(AdcConfig, _pad13) == 13);
const _: () = assert!(core::mem::offset_of!(AdcConfig, vrefIntCalibration) == 14);
const _: () = assert!(core::mem::offset_of!(AdcConfig, tempSensorCalibration1) == 16);
const _: () = assert!(core::mem::offset_of!(AdcConfig, tempSensorCalibration2) == 18);
const _: () = assert!(core::mem::offset_of!(AdcConfig, dmaopt) == 20);
const _: () = assert!(core::mem::offset_of!(AdcConfig, _pad23) == 23);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModeActivationConditions {
    pub modeId: u8,
    pub auxChannelIndex: u8,
    pub range_startStep: u8,
    pub range_endStep: u8,
    pub modeLogic: u8,
    pub linkedTo: u8,
}
const _: () = assert!(core::mem::size_of::<ModeActivationConditions>() == 6);
const _: () = assert!(core::mem::offset_of!(ModeActivationConditions, modeId) == 0);
const _: () = assert!(core::mem::offset_of!(ModeActivationConditions, auxChannelIndex) == 1);
const _: () = assert!(core::mem::offset_of!(ModeActivationConditions, range_startStep) == 2);
const _: () = assert!(core::mem::offset_of!(ModeActivationConditions, range_endStep) == 3);
const _: () = assert!(core::mem::offset_of!(ModeActivationConditions, modeLogic) == 4);
const _: () = assert!(core::mem::offset_of!(ModeActivationConditions, linkedTo) == 5);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EscSensorConfig {
    pub halfDuplex: u8,
    pub _pad1: [u8; 1],
    pub offset: u16,
    pub esc_sensor_uart: i8,
    pub _pad5: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<EscSensorConfig>() == 6);
const _: () = assert!(core::mem::offset_of!(EscSensorConfig, halfDuplex) == 0);
const _: () = assert!(core::mem::offset_of!(EscSensorConfig, _pad1) == 1);
const _: () = assert!(core::mem::offset_of!(EscSensorConfig, offset) == 2);
const _: () = assert!(core::mem::offset_of!(EscSensorConfig, esc_sensor_uart) == 4);
const _: () = assert!(core::mem::offset_of!(EscSensorConfig, _pad5) == 5);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FailsafeConfig {
    pub failsafe_throttle: u16,
    pub failsafe_throttle_low_delay: u16,
    pub failsafe_delay: u8,
    pub failsafe_landing_time: u8,
    pub failsafe_switch_mode: u8,
    pub failsafe_procedure: u8,
    pub failsafe_recovery_delay: u16,
    pub failsafe_stick_threshold: u8,
    pub _pad11: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<FailsafeConfig>() == 12);
const _: () = assert!(core::mem::offset_of!(FailsafeConfig, failsafe_throttle) == 0);
const _: () = assert!(core::mem::offset_of!(FailsafeConfig, failsafe_throttle_low_delay) == 2);
const _: () = assert!(core::mem::offset_of!(FailsafeConfig, failsafe_delay) == 4);
const _: () = assert!(core::mem::offset_of!(FailsafeConfig, failsafe_landing_time) == 5);
const _: () = assert!(core::mem::offset_of!(FailsafeConfig, failsafe_switch_mode) == 6);
const _: () = assert!(core::mem::offset_of!(FailsafeConfig, failsafe_procedure) == 7);
const _: () = assert!(core::mem::offset_of!(FailsafeConfig, failsafe_recovery_delay) == 8);
const _: () = assert!(core::mem::offset_of!(FailsafeConfig, failsafe_stick_threshold) == 10);
const _: () = assert!(core::mem::offset_of!(FailsafeConfig, _pad11) == 11);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AccelerometerConfig {
    pub acc_lpf_hz: u16,
    pub acc_hardware: u8,
    pub acc_high_fsr: u8,
    pub accZero_values_roll: i16,
    pub accZero_values_pitch: i16,
    pub accZero_values_yaw: i16,
    pub accZero_values_calibrationCompleted: i16,
    pub accelerometerTrims_values_roll: i16,
    pub accelerometerTrims_values_pitch: i16,
}
const _: () = assert!(core::mem::size_of::<AccelerometerConfig>() == 16);
const _: () = assert!(core::mem::offset_of!(AccelerometerConfig, acc_lpf_hz) == 0);
const _: () = assert!(core::mem::offset_of!(AccelerometerConfig, acc_hardware) == 2);
const _: () = assert!(core::mem::offset_of!(AccelerometerConfig, acc_high_fsr) == 3);
const _: () = assert!(core::mem::offset_of!(AccelerometerConfig, accZero_values_roll) == 4);
const _: () = assert!(core::mem::offset_of!(AccelerometerConfig, accZero_values_pitch) == 6);
const _: () = assert!(core::mem::offset_of!(AccelerometerConfig, accZero_values_yaw) == 8);
const _: () =
    assert!(core::mem::offset_of!(AccelerometerConfig, accZero_values_calibrationCompleted) == 10);
const _: () =
    assert!(core::mem::offset_of!(AccelerometerConfig, accelerometerTrims_values_roll) == 12);
const _: () =
    assert!(core::mem::offset_of!(AccelerometerConfig, accelerometerTrims_values_pitch) == 14);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GyroDeviceConfig {
    pub index: i8,
    pub busType: u8,
    pub spiBus: u8,
    pub csnTag: u8,
    pub i2cBus: u8,
    pub i2cAddress: u8,
    pub extiTag: u8,
    pub alignment: u8,
    pub customAlignment_roll: i16,
    pub customAlignment_pitch: i16,
    pub customAlignment_yaw: i16,
    pub clkIn: u8,
    pub _pad15: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<GyroDeviceConfig>() == 16);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, index) == 0);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, busType) == 1);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, spiBus) == 2);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, csnTag) == 3);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, i2cBus) == 4);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, i2cAddress) == 5);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, extiTag) == 6);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, alignment) == 7);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, customAlignment_roll) == 8);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, customAlignment_pitch) == 10);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, customAlignment_yaw) == 12);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, clkIn) == 14);
const _: () = assert!(core::mem::offset_of!(GyroDeviceConfig, _pad15) == 15);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CompassConfig {
    pub mag_alignment: u8,
    pub mag_hardware: u8,
    pub mag_busType: u8,
    pub mag_i2c_device: u8,
    pub mag_i2c_address: u8,
    pub mag_spi_device: u8,
    pub mag_spi_csn: u8,
    pub interruptTag: u8,
    pub magZero_values_roll: i16,
    pub magZero_values_pitch: i16,
    pub magZero_values_yaw: i16,
    pub magZero_values_calibrationCompleted: i16,
    pub mag_customAlignment_roll: i16,
    pub mag_customAlignment_pitch: i16,
    pub mag_customAlignment_yaw: i16,
}
const _: () = assert!(core::mem::size_of::<CompassConfig>() == 22);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_alignment) == 0);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_hardware) == 1);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_busType) == 2);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_i2c_device) == 3);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_i2c_address) == 4);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_spi_device) == 5);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_spi_csn) == 6);
const _: () = assert!(core::mem::offset_of!(CompassConfig, interruptTag) == 7);
const _: () = assert!(core::mem::offset_of!(CompassConfig, magZero_values_roll) == 8);
const _: () = assert!(core::mem::offset_of!(CompassConfig, magZero_values_pitch) == 10);
const _: () = assert!(core::mem::offset_of!(CompassConfig, magZero_values_yaw) == 12);
const _: () =
    assert!(core::mem::offset_of!(CompassConfig, magZero_values_calibrationCompleted) == 14);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_customAlignment_roll) == 16);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_customAlignment_pitch) == 18);
const _: () = assert!(core::mem::offset_of!(CompassConfig, mag_customAlignment_yaw) == 20);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BatteryConfig {
    pub vbatnotpresentcellvoltage: u16,
    pub lvcPercentage: u8,
    pub voltageMeterSource: u8,
    pub currentMeterSource: u8,
    pub useVBatAlerts: u8,
    pub useConsumptionAlerts: u8,
    pub vbathysteresis: u8,
    pub vbatDisplayLpfPeriod: u8,
    pub ibatLpfPeriod: u8,
    pub vbatDurationForWarning: u8,
    pub vbatDurationForCritical: u8,
    pub vbatSagLpfPeriod: u8,
    pub isBatteryContinueEnabled: u8,
}
const _: () = assert!(core::mem::size_of::<BatteryConfig>() == 14);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, vbatnotpresentcellvoltage) == 0);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, lvcPercentage) == 2);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, voltageMeterSource) == 3);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, currentMeterSource) == 4);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, useVBatAlerts) == 5);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, useConsumptionAlerts) == 6);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, vbathysteresis) == 7);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, vbatDisplayLpfPeriod) == 8);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, ibatLpfPeriod) == 9);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, vbatDurationForWarning) == 10);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, vbatDurationForCritical) == 11);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, vbatSagLpfPeriod) == 12);
const _: () = assert!(core::mem::offset_of!(BatteryConfig, isBatteryContinueEnabled) == 13);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PidProfiles {
    pub yaw_lowpass_hz: u16,
    pub dterm_lpf1_static_hz: u16,
    pub dterm_notch_hz: u16,
    pub dterm_notch_cutoff: u16,
    pub pid_0_P: u8,
    pub pid_0_I: u8,
    pub pid_0_D: u8,
    pub _pad11: [u8; 1],
    pub pid_0_F: u16,
    pub pid_0_S: u8,
    pub _pad15: [u8; 1],
    pub pid_1_P: u8,
    pub pid_1_I: u8,
    pub pid_1_D: u8,
    pub _pad19: [u8; 1],
    pub pid_1_F: u16,
    pub pid_1_S: u8,
    pub _pad23: [u8; 1],
    pub pid_2_P: u8,
    pub pid_2_I: u8,
    pub pid_2_D: u8,
    pub _pad27: [u8; 1],
    pub pid_2_F: u16,
    pub pid_2_S: u8,
    pub _pad31: [u8; 1],
    pub pid_3_P: u8,
    pub pid_3_I: u8,
    pub pid_3_D: u8,
    pub _pad35: [u8; 1],
    pub pid_3_F: u16,
    pub pid_3_S: u8,
    pub _pad39: [u8; 1],
    pub pid_4_P: u8,
    pub pid_4_I: u8,
    pub pid_4_D: u8,
    pub _pad43: [u8; 1],
    pub pid_4_F: u16,
    pub pid_4_S: u8,
    pub _pad47: [u8; 1],
    pub dterm_lpf1_type: u8,
    pub itermWindup: u8,
    pub pidSumLimit: u16,
    pub pidSumLimitYaw: u16,
    pub pidAtMinThrottle: u8,
    pub angle_limit: u8,
    pub horizon_limit_degrees: u8,
    pub horizon_ignore_sticks: u8,
    pub anti_gravity_gain: u8,
    pub _pad59: [u8; 1],
    pub yawRateAccelLimit: u16,
    pub rateAccelLimit: u16,
    pub crash_dthreshold: u16,
    pub crash_gthreshold: u16,
    pub crash_setpoint_threshold: u16,
    pub crash_time: u16,
    pub crash_delay: u16,
    pub crash_recovery_angle: u8,
    pub crash_recovery_rate: u8,
    pub crash_limit_yaw: u16,
    pub itermLimit: u16,
    pub dterm_lpf2_static_hz: u16,
    pub crash_recovery: u8,
    pub throttle_boost: u8,
    pub throttle_boost_cutoff: u8,
    pub iterm_rotation: u8,
    pub iterm_relax_type: u8,
    pub iterm_relax_cutoff: u8,
    pub iterm_relax: u8,
    pub acro_trainer_angle_limit: u8,
    pub acro_trainer_debug_axis: u8,
    pub acro_trainer_gain: u8,
    pub acro_trainer_lookahead_ms: u16,
    pub dterm_lpf2_type: u8,
    pub _pad95: [u8; 1],
    pub dterm_lpf1_dyn_min_hz: u16,
    pub dterm_lpf1_dyn_max_hz: u16,
    pub launchControlMode: u8,
    pub launchControlThrottlePercent: u8,
    pub launchControlAngleLimit: u8,
    pub launchControlGain: u8,
    pub launchControlAllowTriggerReset: u8,
    pub thrustLinearization: u8,
    pub d_max: [u8; 3],
    pub d_max_gain: u8,
    pub d_max_advance: u8,
    pub motor_output_limit: u8,
    pub auto_profile_cell_count: i8,
    pub profileName: [u8; 9],
    pub dyn_idle_min_rpm: u8,
    pub dyn_idle_p_gain: u8,
    pub dyn_idle_i_gain: u8,
    pub dyn_idle_d_gain: u8,
    pub dyn_idle_max_increase: u8,
    pub feedforward_transition: u8,
    pub feedforward_averaging: u8,
    pub feedforward_smooth_factor: u8,
    pub feedforward_jitter_factor: u8,
    pub feedforward_boost: u8,
    pub feedforward_max_rate_limit: u8,
    pub feedforward_yaw_hold_gain: u8,
    pub feedforward_yaw_hold_time: u8,
    pub dterm_lpf1_dyn_expo: u8,
    pub level_race_mode: u8,
    pub vbat_sag_compensation: u8,
    pub simplified_pids_mode: u8,
    pub simplified_master_multiplier: u8,
    pub simplified_roll_pitch_ratio: u8,
    pub simplified_i_gain: u8,
    pub simplified_d_gain: u8,
    pub simplified_pi_gain: u8,
    pub simplified_d_max_gain: u8,
    pub simplified_feedforward_gain: u8,
    pub simplified_dterm_filter: u8,
    pub simplified_dterm_filter_multiplier: u8,
    pub simplified_pitch_pi_gain: u8,
    pub anti_gravity_cutoff_hz: u8,
    pub anti_gravity_p_gain: u8,
    pub tpa_mode: u8,
    pub tpa_rate: u8,
    pub _pad153: [u8; 1],
    pub tpa_breakpoint: u16,
    pub angle_feedforward_smoothing_ms: u8,
    pub angle_earth_ref: u8,
    pub horizon_delay_ms: u16,
    pub tpa_low_rate: i8,
    pub _pad161: [u8; 1],
    pub tpa_low_breakpoint: u16,
    pub tpa_low_always: u8,
    pub ez_landing_threshold: u8,
    pub ez_landing_limit: u8,
    pub ez_landing_speed: u8,
    pub landing_disarm_threshold: u8,
    pub _pad169: [u8; 1],
    pub spa_center: [u16; 3],
    pub spa_width: [u16; 3],
    pub spa_mode: [u8; 3],
    pub tpa_curve_type: u8,
    pub tpa_curve_stall_throttle: u8,
    pub _pad187: [u8; 1],
    pub tpa_curve_pid_thr0: u16,
    pub tpa_curve_pid_thr100: u16,
    pub tpa_curve_expo: i8,
    pub tpa_speed_type: u8,
    pub tpa_speed_basic_delay: u16,
    pub tpa_speed_basic_gravity: u16,
    pub tpa_speed_adv_prop_pitch: u16,
    pub tpa_speed_adv_mass: u16,
    pub tpa_speed_adv_drag_k: u16,
    pub tpa_speed_adv_thrust: u16,
    pub tpa_speed_max_voltage: u16,
    pub tpa_speed_pitch_offset: i16,
    pub tpa_max_pitot_speed: u8,
    pub yaw_type: u8,
    pub angle_pitch_offset: i16,
    pub speed_curve_vref: u8,
    pub speed_curve_power: u8,
    pub speed_curve_min: u16,
    pub speed_curve_max: u16,
    pub chirp_lag_freq_hz: u8,
    pub chirp_lead_freq_hz: u8,
    pub chirp_amplitude_roll: u16,
    pub chirp_amplitude_pitch: u16,
    pub chirp_amplitude_yaw: u16,
    pub chirp_frequency_start_deci_hz: u16,
    pub chirp_frequency_end_deci_hz: u16,
    pub chirp_time_seconds: u8,
    pub chirp_repeat: u8,
}
const _: () = assert!(core::mem::size_of::<PidProfiles>() == 234);
const _: () = assert!(core::mem::offset_of!(PidProfiles, yaw_lowpass_hz) == 0);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dterm_lpf1_static_hz) == 2);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dterm_notch_hz) == 4);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dterm_notch_cutoff) == 6);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_0_P) == 8);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_0_I) == 9);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_0_D) == 10);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad11) == 11);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_0_F) == 12);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_0_S) == 14);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad15) == 15);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_1_P) == 16);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_1_I) == 17);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_1_D) == 18);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad19) == 19);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_1_F) == 20);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_1_S) == 22);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad23) == 23);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_2_P) == 24);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_2_I) == 25);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_2_D) == 26);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad27) == 27);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_2_F) == 28);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_2_S) == 30);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad31) == 31);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_3_P) == 32);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_3_I) == 33);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_3_D) == 34);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad35) == 35);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_3_F) == 36);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_3_S) == 38);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad39) == 39);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_4_P) == 40);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_4_I) == 41);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_4_D) == 42);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad43) == 43);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_4_F) == 44);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pid_4_S) == 46);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad47) == 47);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dterm_lpf1_type) == 48);
const _: () = assert!(core::mem::offset_of!(PidProfiles, itermWindup) == 49);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pidSumLimit) == 50);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pidSumLimitYaw) == 52);
const _: () = assert!(core::mem::offset_of!(PidProfiles, pidAtMinThrottle) == 54);
const _: () = assert!(core::mem::offset_of!(PidProfiles, angle_limit) == 55);
const _: () = assert!(core::mem::offset_of!(PidProfiles, horizon_limit_degrees) == 56);
const _: () = assert!(core::mem::offset_of!(PidProfiles, horizon_ignore_sticks) == 57);
const _: () = assert!(core::mem::offset_of!(PidProfiles, anti_gravity_gain) == 58);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad59) == 59);
const _: () = assert!(core::mem::offset_of!(PidProfiles, yawRateAccelLimit) == 60);
const _: () = assert!(core::mem::offset_of!(PidProfiles, rateAccelLimit) == 62);
const _: () = assert!(core::mem::offset_of!(PidProfiles, crash_dthreshold) == 64);
const _: () = assert!(core::mem::offset_of!(PidProfiles, crash_gthreshold) == 66);
const _: () = assert!(core::mem::offset_of!(PidProfiles, crash_setpoint_threshold) == 68);
const _: () = assert!(core::mem::offset_of!(PidProfiles, crash_time) == 70);
const _: () = assert!(core::mem::offset_of!(PidProfiles, crash_delay) == 72);
const _: () = assert!(core::mem::offset_of!(PidProfiles, crash_recovery_angle) == 74);
const _: () = assert!(core::mem::offset_of!(PidProfiles, crash_recovery_rate) == 75);
const _: () = assert!(core::mem::offset_of!(PidProfiles, crash_limit_yaw) == 76);
const _: () = assert!(core::mem::offset_of!(PidProfiles, itermLimit) == 78);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dterm_lpf2_static_hz) == 80);
const _: () = assert!(core::mem::offset_of!(PidProfiles, crash_recovery) == 82);
const _: () = assert!(core::mem::offset_of!(PidProfiles, throttle_boost) == 83);
const _: () = assert!(core::mem::offset_of!(PidProfiles, throttle_boost_cutoff) == 84);
const _: () = assert!(core::mem::offset_of!(PidProfiles, iterm_rotation) == 85);
const _: () = assert!(core::mem::offset_of!(PidProfiles, iterm_relax_type) == 86);
const _: () = assert!(core::mem::offset_of!(PidProfiles, iterm_relax_cutoff) == 87);
const _: () = assert!(core::mem::offset_of!(PidProfiles, iterm_relax) == 88);
const _: () = assert!(core::mem::offset_of!(PidProfiles, acro_trainer_angle_limit) == 89);
const _: () = assert!(core::mem::offset_of!(PidProfiles, acro_trainer_debug_axis) == 90);
const _: () = assert!(core::mem::offset_of!(PidProfiles, acro_trainer_gain) == 91);
const _: () = assert!(core::mem::offset_of!(PidProfiles, acro_trainer_lookahead_ms) == 92);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dterm_lpf2_type) == 94);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad95) == 95);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dterm_lpf1_dyn_min_hz) == 96);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dterm_lpf1_dyn_max_hz) == 98);
const _: () = assert!(core::mem::offset_of!(PidProfiles, launchControlMode) == 100);
const _: () = assert!(core::mem::offset_of!(PidProfiles, launchControlThrottlePercent) == 101);
const _: () = assert!(core::mem::offset_of!(PidProfiles, launchControlAngleLimit) == 102);
const _: () = assert!(core::mem::offset_of!(PidProfiles, launchControlGain) == 103);
const _: () = assert!(core::mem::offset_of!(PidProfiles, launchControlAllowTriggerReset) == 104);
const _: () = assert!(core::mem::offset_of!(PidProfiles, thrustLinearization) == 105);
const _: () = assert!(core::mem::offset_of!(PidProfiles, d_max) == 106);
const _: () = assert!(core::mem::offset_of!(PidProfiles, d_max_gain) == 109);
const _: () = assert!(core::mem::offset_of!(PidProfiles, d_max_advance) == 110);
const _: () = assert!(core::mem::offset_of!(PidProfiles, motor_output_limit) == 111);
const _: () = assert!(core::mem::offset_of!(PidProfiles, auto_profile_cell_count) == 112);
const _: () = assert!(core::mem::offset_of!(PidProfiles, profileName) == 113);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dyn_idle_min_rpm) == 122);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dyn_idle_p_gain) == 123);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dyn_idle_i_gain) == 124);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dyn_idle_d_gain) == 125);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dyn_idle_max_increase) == 126);
const _: () = assert!(core::mem::offset_of!(PidProfiles, feedforward_transition) == 127);
const _: () = assert!(core::mem::offset_of!(PidProfiles, feedforward_averaging) == 128);
const _: () = assert!(core::mem::offset_of!(PidProfiles, feedforward_smooth_factor) == 129);
const _: () = assert!(core::mem::offset_of!(PidProfiles, feedforward_jitter_factor) == 130);
const _: () = assert!(core::mem::offset_of!(PidProfiles, feedforward_boost) == 131);
const _: () = assert!(core::mem::offset_of!(PidProfiles, feedforward_max_rate_limit) == 132);
const _: () = assert!(core::mem::offset_of!(PidProfiles, feedforward_yaw_hold_gain) == 133);
const _: () = assert!(core::mem::offset_of!(PidProfiles, feedforward_yaw_hold_time) == 134);
const _: () = assert!(core::mem::offset_of!(PidProfiles, dterm_lpf1_dyn_expo) == 135);
const _: () = assert!(core::mem::offset_of!(PidProfiles, level_race_mode) == 136);
const _: () = assert!(core::mem::offset_of!(PidProfiles, vbat_sag_compensation) == 137);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_pids_mode) == 138);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_master_multiplier) == 139);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_roll_pitch_ratio) == 140);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_i_gain) == 141);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_d_gain) == 142);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_pi_gain) == 143);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_d_max_gain) == 144);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_feedforward_gain) == 145);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_dterm_filter) == 146);
const _: () =
    assert!(core::mem::offset_of!(PidProfiles, simplified_dterm_filter_multiplier) == 147);
const _: () = assert!(core::mem::offset_of!(PidProfiles, simplified_pitch_pi_gain) == 148);
const _: () = assert!(core::mem::offset_of!(PidProfiles, anti_gravity_cutoff_hz) == 149);
const _: () = assert!(core::mem::offset_of!(PidProfiles, anti_gravity_p_gain) == 150);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_mode) == 151);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_rate) == 152);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad153) == 153);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_breakpoint) == 154);
const _: () = assert!(core::mem::offset_of!(PidProfiles, angle_feedforward_smoothing_ms) == 156);
const _: () = assert!(core::mem::offset_of!(PidProfiles, angle_earth_ref) == 157);
const _: () = assert!(core::mem::offset_of!(PidProfiles, horizon_delay_ms) == 158);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_low_rate) == 160);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad161) == 161);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_low_breakpoint) == 162);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_low_always) == 164);
const _: () = assert!(core::mem::offset_of!(PidProfiles, ez_landing_threshold) == 165);
const _: () = assert!(core::mem::offset_of!(PidProfiles, ez_landing_limit) == 166);
const _: () = assert!(core::mem::offset_of!(PidProfiles, ez_landing_speed) == 167);
const _: () = assert!(core::mem::offset_of!(PidProfiles, landing_disarm_threshold) == 168);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad169) == 169);
const _: () = assert!(core::mem::offset_of!(PidProfiles, spa_center) == 170);
const _: () = assert!(core::mem::offset_of!(PidProfiles, spa_width) == 176);
const _: () = assert!(core::mem::offset_of!(PidProfiles, spa_mode) == 182);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_curve_type) == 185);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_curve_stall_throttle) == 186);
const _: () = assert!(core::mem::offset_of!(PidProfiles, _pad187) == 187);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_curve_pid_thr0) == 188);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_curve_pid_thr100) == 190);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_curve_expo) == 192);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_speed_type) == 193);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_speed_basic_delay) == 194);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_speed_basic_gravity) == 196);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_speed_adv_prop_pitch) == 198);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_speed_adv_mass) == 200);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_speed_adv_drag_k) == 202);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_speed_adv_thrust) == 204);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_speed_max_voltage) == 206);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_speed_pitch_offset) == 208);
const _: () = assert!(core::mem::offset_of!(PidProfiles, tpa_max_pitot_speed) == 210);
const _: () = assert!(core::mem::offset_of!(PidProfiles, yaw_type) == 211);
const _: () = assert!(core::mem::offset_of!(PidProfiles, angle_pitch_offset) == 212);
const _: () = assert!(core::mem::offset_of!(PidProfiles, speed_curve_vref) == 214);
const _: () = assert!(core::mem::offset_of!(PidProfiles, speed_curve_power) == 215);
const _: () = assert!(core::mem::offset_of!(PidProfiles, speed_curve_min) == 216);
const _: () = assert!(core::mem::offset_of!(PidProfiles, speed_curve_max) == 218);
const _: () = assert!(core::mem::offset_of!(PidProfiles, chirp_lag_freq_hz) == 220);
const _: () = assert!(core::mem::offset_of!(PidProfiles, chirp_lead_freq_hz) == 221);
const _: () = assert!(core::mem::offset_of!(PidProfiles, chirp_amplitude_roll) == 222);
const _: () = assert!(core::mem::offset_of!(PidProfiles, chirp_amplitude_pitch) == 224);
const _: () = assert!(core::mem::offset_of!(PidProfiles, chirp_amplitude_yaw) == 226);
const _: () = assert!(core::mem::offset_of!(PidProfiles, chirp_frequency_start_deci_hz) == 228);
const _: () = assert!(core::mem::offset_of!(PidProfiles, chirp_frequency_end_deci_hz) == 230);
const _: () = assert!(core::mem::offset_of!(PidProfiles, chirp_time_seconds) == 232);
const _: () = assert!(core::mem::offset_of!(PidProfiles, chirp_repeat) == 233);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GpsConfig {
    pub provider: u8,
    pub sbasMode: u8,
    pub autoConfig: u8,
    pub autoBaud: u8,
    pub gps_ublox_acquire_model: u8,
    pub gps_ublox_flight_model: u8,
    pub gps_update_rate_hz: u8,
    pub gps_ublox_use_galileo: u8,
    pub gps_set_home_point_once: u8,
    pub gps_use_3d_speed: u8,
    pub sbas_integrity: u8,
    pub gps_ublox_utc_standard: u8,
    pub gps_ublox_enable_ana: u8,
    pub nmeaCustomCommands: [u8; 65],
    pub gps_uart: i8,
    pub gps_baud: u8,
}
const _: () = assert!(core::mem::size_of::<GpsConfig>() == 80);
const _: () = assert!(core::mem::offset_of!(GpsConfig, provider) == 0);
const _: () = assert!(core::mem::offset_of!(GpsConfig, sbasMode) == 1);
const _: () = assert!(core::mem::offset_of!(GpsConfig, autoConfig) == 2);
const _: () = assert!(core::mem::offset_of!(GpsConfig, autoBaud) == 3);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_ublox_acquire_model) == 4);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_ublox_flight_model) == 5);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_update_rate_hz) == 6);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_ublox_use_galileo) == 7);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_set_home_point_once) == 8);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_use_3d_speed) == 9);
const _: () = assert!(core::mem::offset_of!(GpsConfig, sbas_integrity) == 10);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_ublox_utc_standard) == 11);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_ublox_enable_ana) == 12);
const _: () = assert!(core::mem::offset_of!(GpsConfig, nmeaCustomCommands) == 13);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_uart) == 78);
const _: () = assert!(core::mem::offset_of!(GpsConfig, gps_baud) == 79);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct McoConfig {
    pub enabled: u8,
    pub source: u8,
    pub divider: u8,
}
const _: () = assert!(core::mem::size_of::<McoConfig>() == 3);
const _: () = assert!(core::mem::offset_of!(McoConfig, enabled) == 0);
const _: () = assert!(core::mem::offset_of!(McoConfig, source) == 1);
const _: () = assert!(core::mem::offset_of!(McoConfig, divider) == 2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CustomMotorMixer {
    pub throttle: f32,
    pub roll: f32,
    pub pitch: f32,
    pub yaw: f32,
}
const _: () = assert!(core::mem::size_of::<CustomMotorMixer>() == 16);
const _: () = assert!(core::mem::offset_of!(CustomMotorMixer, throttle) == 0);
const _: () = assert!(core::mem::offset_of!(CustomMotorMixer, roll) == 4);
const _: () = assert!(core::mem::offset_of!(CustomMotorMixer, pitch) == 8);
const _: () = assert!(core::mem::offset_of!(CustomMotorMixer, yaw) == 12);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BeeperDevConfig {
    pub ioTag: u8,
    pub isInverted: u8,
    pub isOpenDrain: u8,
    pub _pad3: [u8; 1],
    pub frequency: u16,
}
const _: () = assert!(core::mem::size_of::<BeeperDevConfig>() == 6);
const _: () = assert!(core::mem::offset_of!(BeeperDevConfig, ioTag) == 0);
const _: () = assert!(core::mem::offset_of!(BeeperDevConfig, isInverted) == 1);
const _: () = assert!(core::mem::offset_of!(BeeperDevConfig, isOpenDrain) == 2);
const _: () = assert!(core::mem::offset_of!(BeeperDevConfig, _pad3) == 3);
const _: () = assert!(core::mem::offset_of!(BeeperDevConfig, frequency) == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FlashConfig {
    pub csTag: u8,
    pub spiDevice: u8,
    pub quadSpiDevice: u8,
    pub octoSpiDevice: u8,
}
const _: () = assert!(core::mem::size_of::<FlashConfig>() == 4);
const _: () = assert!(core::mem::offset_of!(FlashConfig, csTag) == 0);
const _: () = assert!(core::mem::offset_of!(FlashConfig, spiDevice) == 1);
const _: () = assert!(core::mem::offset_of!(FlashConfig, quadSpiDevice) == 2);
const _: () = assert!(core::mem::offset_of!(FlashConfig, octoSpiDevice) == 3);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RxSpiConfig {
    pub rx_spi_protocol: u8,
    pub _pad1: [u8; 3],
    pub rx_spi_id: u32,
    pub rx_spi_rf_channel_count: u8,
    pub csnTag: u8,
    pub spibus: u8,
    pub bindIoTag: u8,
    pub ledIoTag: u8,
    pub ledInversion: u8,
    pub extiIoTag: u8,
    pub _pad15: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<RxSpiConfig>() == 16);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, rx_spi_protocol) == 0);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, _pad1) == 1);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, rx_spi_id) == 4);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, rx_spi_rf_channel_count) == 8);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, csnTag) == 9);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, spibus) == 10);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, bindIoTag) == 11);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, ledIoTag) == 12);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, ledInversion) == 13);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, extiIoTag) == 14);
const _: () = assert!(core::mem::offset_of!(RxSpiConfig, _pad15) == 15);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Max7456Config {
    pub clockConfig: u8,
    pub csTag: u8,
    pub spiDevice: u8,
    pub preInitOPU: u8,
}
const _: () = assert!(core::mem::size_of::<Max7456Config>() == 4);
const _: () = assert!(core::mem::offset_of!(Max7456Config, clockConfig) == 0);
const _: () = assert!(core::mem::offset_of!(Max7456Config, csTag) == 1);
const _: () = assert!(core::mem::offset_of!(Max7456Config, spiDevice) == 2);
const _: () = assert!(core::mem::offset_of!(Max7456Config, preInitOPU) == 3);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RxConfig {
    pub rcmap: [u8; 8],
    pub serialrx_provider: u8,
    pub serialrx_inverted: u8,
    pub halfDuplex: u8,
    pub spektrum_bind_pin_override_ioTag: u8,
    pub spektrum_bind_plug_ioTag: u8,
    pub spektrum_sat_bind: u8,
    pub spektrum_sat_bind_autoreset: u8,
    pub rssi_channel: u8,
    pub rssi_scale: u8,
    pub rssi_invert: u8,
    pub midrc: u16,
    pub mincheck: u16,
    pub maxcheck: u16,
    pub fpvCamAngleDegrees: u8,
    pub airModeActivateThreshold: u8,
    pub rx_min_usec: u16,
    pub rx_max_usec: u16,
    pub max_aux_channel: u8,
    pub rssi_src_frame_errors: u8,
    pub rssi_offset: i8,
    pub rc_smoothing: u8,
    pub rc_smoothing_setpoint_cutoff: u8,
    pub rc_smoothing_throttle_cutoff: u8,
    pub rc_smoothing_debug_axis: u8,
    pub rc_smoothing_auto_factor_rpy: u8,
    pub rc_smoothing_auto_factor_throttle: u8,
    pub rssi_src_frame_lpf_period: u8,
    pub rssi_smoothing: u8,
    pub srxl2_unit_id: u8,
    pub srxl2_baud_fast: u8,
    pub sbus_baud_fast: u8,
    pub msp_override_channels_mask: u32,
    pub msp_override_failsafe: u8,
    pub crsf_use_negotiated_baud: u8,
    pub rx_uart: i8,
    pub _pad51: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<RxConfig>() == 52);
const _: () = assert!(core::mem::offset_of!(RxConfig, rcmap) == 0);
const _: () = assert!(core::mem::offset_of!(RxConfig, serialrx_provider) == 8);
const _: () = assert!(core::mem::offset_of!(RxConfig, serialrx_inverted) == 9);
const _: () = assert!(core::mem::offset_of!(RxConfig, halfDuplex) == 10);
const _: () = assert!(core::mem::offset_of!(RxConfig, spektrum_bind_pin_override_ioTag) == 11);
const _: () = assert!(core::mem::offset_of!(RxConfig, spektrum_bind_plug_ioTag) == 12);
const _: () = assert!(core::mem::offset_of!(RxConfig, spektrum_sat_bind) == 13);
const _: () = assert!(core::mem::offset_of!(RxConfig, spektrum_sat_bind_autoreset) == 14);
const _: () = assert!(core::mem::offset_of!(RxConfig, rssi_channel) == 15);
const _: () = assert!(core::mem::offset_of!(RxConfig, rssi_scale) == 16);
const _: () = assert!(core::mem::offset_of!(RxConfig, rssi_invert) == 17);
const _: () = assert!(core::mem::offset_of!(RxConfig, midrc) == 18);
const _: () = assert!(core::mem::offset_of!(RxConfig, mincheck) == 20);
const _: () = assert!(core::mem::offset_of!(RxConfig, maxcheck) == 22);
const _: () = assert!(core::mem::offset_of!(RxConfig, fpvCamAngleDegrees) == 24);
const _: () = assert!(core::mem::offset_of!(RxConfig, airModeActivateThreshold) == 25);
const _: () = assert!(core::mem::offset_of!(RxConfig, rx_min_usec) == 26);
const _: () = assert!(core::mem::offset_of!(RxConfig, rx_max_usec) == 28);
const _: () = assert!(core::mem::offset_of!(RxConfig, max_aux_channel) == 30);
const _: () = assert!(core::mem::offset_of!(RxConfig, rssi_src_frame_errors) == 31);
const _: () = assert!(core::mem::offset_of!(RxConfig, rssi_offset) == 32);
const _: () = assert!(core::mem::offset_of!(RxConfig, rc_smoothing) == 33);
const _: () = assert!(core::mem::offset_of!(RxConfig, rc_smoothing_setpoint_cutoff) == 34);
const _: () = assert!(core::mem::offset_of!(RxConfig, rc_smoothing_throttle_cutoff) == 35);
const _: () = assert!(core::mem::offset_of!(RxConfig, rc_smoothing_debug_axis) == 36);
const _: () = assert!(core::mem::offset_of!(RxConfig, rc_smoothing_auto_factor_rpy) == 37);
const _: () = assert!(core::mem::offset_of!(RxConfig, rc_smoothing_auto_factor_throttle) == 38);
const _: () = assert!(core::mem::offset_of!(RxConfig, rssi_src_frame_lpf_period) == 39);
const _: () = assert!(core::mem::offset_of!(RxConfig, rssi_smoothing) == 40);
const _: () = assert!(core::mem::offset_of!(RxConfig, srxl2_unit_id) == 41);
const _: () = assert!(core::mem::offset_of!(RxConfig, srxl2_baud_fast) == 42);
const _: () = assert!(core::mem::offset_of!(RxConfig, sbus_baud_fast) == 43);
const _: () = assert!(core::mem::offset_of!(RxConfig, msp_override_channels_mask) == 44);
const _: () = assert!(core::mem::offset_of!(RxConfig, msp_override_failsafe) == 48);
const _: () = assert!(core::mem::offset_of!(RxConfig, crsf_use_negotiated_baud) == 49);
const _: () = assert!(core::mem::offset_of!(RxConfig, rx_uart) == 50);
const _: () = assert!(core::mem::offset_of!(RxConfig, _pad51) == 51);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VtxIOConfig {
    pub csTag: u8,
    pub powerTag: u8,
    pub dataTag: u8,
    pub clockTag: u8,
    pub spiDevice: u8,
}
const _: () = assert!(core::mem::size_of::<VtxIOConfig>() == 5);
const _: () = assert!(core::mem::offset_of!(VtxIOConfig, csTag) == 0);
const _: () = assert!(core::mem::offset_of!(VtxIOConfig, powerTag) == 1);
const _: () = assert!(core::mem::offset_of!(VtxIOConfig, dataTag) == 2);
const _: () = assert!(core::mem::offset_of!(VtxIOConfig, clockTag) == 3);
const _: () = assert!(core::mem::offset_of!(VtxIOConfig, spiDevice) == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SystemConfig {
    pub pidProfileIndex: u8,
    pub activeRateProfile: u8,
    pub debug_mode: u8,
    pub task_statistics: u8,
    pub rateProfile6PosSwitch: u8,
    pub cpu_overclock: u8,
    pub powerOnArmingGraceTime: u8,
    pub boardIdentifier: [u8; 6],
    pub hseMhz: u8,
    pub configurationState: u8,
    pub enableStickArming: u8,
    pub activeBatteryProfile: u8,
    pub configResetReason: u8,
    pub configResetDetail: u16,
    pub enableStickProfileSwitch: u8,
    pub _pad21: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<SystemConfig>() == 22);
const _: () = assert!(core::mem::offset_of!(SystemConfig, pidProfileIndex) == 0);
const _: () = assert!(core::mem::offset_of!(SystemConfig, activeRateProfile) == 1);
const _: () = assert!(core::mem::offset_of!(SystemConfig, debug_mode) == 2);
const _: () = assert!(core::mem::offset_of!(SystemConfig, task_statistics) == 3);
const _: () = assert!(core::mem::offset_of!(SystemConfig, rateProfile6PosSwitch) == 4);
const _: () = assert!(core::mem::offset_of!(SystemConfig, cpu_overclock) == 5);
const _: () = assert!(core::mem::offset_of!(SystemConfig, powerOnArmingGraceTime) == 6);
const _: () = assert!(core::mem::offset_of!(SystemConfig, boardIdentifier) == 7);
const _: () = assert!(core::mem::offset_of!(SystemConfig, hseMhz) == 13);
const _: () = assert!(core::mem::offset_of!(SystemConfig, configurationState) == 14);
const _: () = assert!(core::mem::offset_of!(SystemConfig, enableStickArming) == 15);
const _: () = assert!(core::mem::offset_of!(SystemConfig, activeBatteryProfile) == 16);
const _: () = assert!(core::mem::offset_of!(SystemConfig, configResetReason) == 17);
const _: () = assert!(core::mem::offset_of!(SystemConfig, configResetDetail) == 18);
const _: () = assert!(core::mem::offset_of!(SystemConfig, enableStickProfileSwitch) == 20);
const _: () = assert!(core::mem::offset_of!(SystemConfig, _pad21) == 21);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TransponderConfig {
    pub provider: u8,
    pub reserved: u8,
    pub data: [u8; 9],
    pub ioTag: u8,
}
const _: () = assert!(core::mem::size_of::<TransponderConfig>() == 12);
const _: () = assert!(core::mem::offset_of!(TransponderConfig, provider) == 0);
const _: () = assert!(core::mem::offset_of!(TransponderConfig, reserved) == 1);
const _: () = assert!(core::mem::offset_of!(TransponderConfig, data) == 2);
const _: () = assert!(core::mem::offset_of!(TransponderConfig, ioTag) == 11);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VtxConfig {
    pub vtxChannelActivationConditions_0_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_0_band: u8,
    pub vtxChannelActivationConditions_0_channel: u8,
    pub vtxChannelActivationConditions_0_power: u8,
    pub vtxChannelActivationConditions_0_range_startStep: u8,
    pub vtxChannelActivationConditions_0_range_endStep: u8,
    pub vtxChannelActivationConditions_1_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_1_band: u8,
    pub vtxChannelActivationConditions_1_channel: u8,
    pub vtxChannelActivationConditions_1_power: u8,
    pub vtxChannelActivationConditions_1_range_startStep: u8,
    pub vtxChannelActivationConditions_1_range_endStep: u8,
    pub vtxChannelActivationConditions_2_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_2_band: u8,
    pub vtxChannelActivationConditions_2_channel: u8,
    pub vtxChannelActivationConditions_2_power: u8,
    pub vtxChannelActivationConditions_2_range_startStep: u8,
    pub vtxChannelActivationConditions_2_range_endStep: u8,
    pub vtxChannelActivationConditions_3_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_3_band: u8,
    pub vtxChannelActivationConditions_3_channel: u8,
    pub vtxChannelActivationConditions_3_power: u8,
    pub vtxChannelActivationConditions_3_range_startStep: u8,
    pub vtxChannelActivationConditions_3_range_endStep: u8,
    pub vtxChannelActivationConditions_4_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_4_band: u8,
    pub vtxChannelActivationConditions_4_channel: u8,
    pub vtxChannelActivationConditions_4_power: u8,
    pub vtxChannelActivationConditions_4_range_startStep: u8,
    pub vtxChannelActivationConditions_4_range_endStep: u8,
    pub vtxChannelActivationConditions_5_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_5_band: u8,
    pub vtxChannelActivationConditions_5_channel: u8,
    pub vtxChannelActivationConditions_5_power: u8,
    pub vtxChannelActivationConditions_5_range_startStep: u8,
    pub vtxChannelActivationConditions_5_range_endStep: u8,
    pub vtxChannelActivationConditions_6_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_6_band: u8,
    pub vtxChannelActivationConditions_6_channel: u8,
    pub vtxChannelActivationConditions_6_power: u8,
    pub vtxChannelActivationConditions_6_range_startStep: u8,
    pub vtxChannelActivationConditions_6_range_endStep: u8,
    pub vtxChannelActivationConditions_7_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_7_band: u8,
    pub vtxChannelActivationConditions_7_channel: u8,
    pub vtxChannelActivationConditions_7_power: u8,
    pub vtxChannelActivationConditions_7_range_startStep: u8,
    pub vtxChannelActivationConditions_7_range_endStep: u8,
    pub vtxChannelActivationConditions_8_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_8_band: u8,
    pub vtxChannelActivationConditions_8_channel: u8,
    pub vtxChannelActivationConditions_8_power: u8,
    pub vtxChannelActivationConditions_8_range_startStep: u8,
    pub vtxChannelActivationConditions_8_range_endStep: u8,
    pub vtxChannelActivationConditions_9_auxChannelIndex: u8,
    pub vtxChannelActivationConditions_9_band: u8,
    pub vtxChannelActivationConditions_9_channel: u8,
    pub vtxChannelActivationConditions_9_power: u8,
    pub vtxChannelActivationConditions_9_range_startStep: u8,
    pub vtxChannelActivationConditions_9_range_endStep: u8,
    pub halfDuplex: u8,
}
const _: () = assert!(core::mem::size_of::<VtxConfig>() == 61);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_0_auxChannelIndex) == 0
);
const _: () = assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_0_band) == 1);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_0_channel) == 2);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_0_power) == 3);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_0_range_startStep) == 4
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_0_range_endStep) == 5);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_1_auxChannelIndex) == 6
);
const _: () = assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_1_band) == 7);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_1_channel) == 8);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_1_power) == 9);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_1_range_startStep) == 10
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_1_range_endStep) == 11);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_2_auxChannelIndex) == 12
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_2_band) == 13);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_2_channel) == 14);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_2_power) == 15);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_2_range_startStep) == 16
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_2_range_endStep) == 17);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_3_auxChannelIndex) == 18
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_3_band) == 19);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_3_channel) == 20);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_3_power) == 21);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_3_range_startStep) == 22
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_3_range_endStep) == 23);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_4_auxChannelIndex) == 24
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_4_band) == 25);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_4_channel) == 26);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_4_power) == 27);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_4_range_startStep) == 28
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_4_range_endStep) == 29);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_5_auxChannelIndex) == 30
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_5_band) == 31);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_5_channel) == 32);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_5_power) == 33);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_5_range_startStep) == 34
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_5_range_endStep) == 35);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_6_auxChannelIndex) == 36
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_6_band) == 37);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_6_channel) == 38);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_6_power) == 39);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_6_range_startStep) == 40
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_6_range_endStep) == 41);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_7_auxChannelIndex) == 42
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_7_band) == 43);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_7_channel) == 44);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_7_power) == 45);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_7_range_startStep) == 46
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_7_range_endStep) == 47);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_8_auxChannelIndex) == 48
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_8_band) == 49);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_8_channel) == 50);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_8_power) == 51);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_8_range_startStep) == 52
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_8_range_endStep) == 53);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_9_auxChannelIndex) == 54
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_9_band) == 55);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_9_channel) == 56);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_9_power) == 57);
const _: () = assert!(
    core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_9_range_startStep) == 58
);
const _: () =
    assert!(core::mem::offset_of!(VtxConfig, vtxChannelActivationConditions_9_range_endStep) == 59);
const _: () = assert!(core::mem::offset_of!(VtxConfig, halfDuplex) == 60);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VtxSettingsConfig {
    pub band: u8,
    pub channel: u8,
    pub power: u8,
    pub _pad3: [u8; 1],
    pub freq: u16,
    pub pitModeFreq: u16,
    pub lowPowerDisarm: u8,
    pub softserialAlt: u8,
    pub vtx_type: u8,
    pub vtx_uart: i8,
}
const _: () = assert!(core::mem::size_of::<VtxSettingsConfig>() == 12);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, band) == 0);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, channel) == 1);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, power) == 2);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, _pad3) == 3);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, freq) == 4);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, pitModeFreq) == 6);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, lowPowerDisarm) == 8);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, softserialAlt) == 9);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, vtx_type) == 10);
const _: () = assert!(core::mem::offset_of!(VtxSettingsConfig, vtx_uart) == 11);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OsdElementConfig {
    pub item_pos: [u16; 89],
}
const _: () = assert!(core::mem::size_of::<OsdElementConfig>() == 178);
const _: () = assert!(core::mem::offset_of!(OsdElementConfig, item_pos) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FeatureConfig {
    pub enabledFeatures: u32,
}
const _: () = assert!(core::mem::size_of::<FeatureConfig>() == 4);
const _: () = assert!(core::mem::offset_of!(FeatureConfig, enabledFeatures) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DashboardConfig {
    pub device: u8,
    pub address: u8,
}
const _: () = assert!(core::mem::size_of::<DashboardConfig>() == 2);
const _: () = assert!(core::mem::offset_of!(DashboardConfig, device) == 0);
const _: () = assert!(core::mem::offset_of!(DashboardConfig, address) == 1);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AltHoldConfig {
    pub climbRate: u8,
    pub deadband: u8,
}
const _: () = assert!(core::mem::size_of::<AltHoldConfig>() == 2);
const _: () = assert!(core::mem::offset_of!(AltHoldConfig, climbRate) == 0);
const _: () = assert!(core::mem::offset_of!(AltHoldConfig, deadband) == 1);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PosHoldConfig {
    pub deadband: u8,
    pub positionSource: u8,
    pub opticalflowQualityMin: u8,
    pub _pad3: [u8; 1],
    pub opticalflowMaxRange: u16,
}
const _: () = assert!(core::mem::size_of::<PosHoldConfig>() == 6);
const _: () = assert!(core::mem::offset_of!(PosHoldConfig, deadband) == 0);
const _: () = assert!(core::mem::offset_of!(PosHoldConfig, positionSource) == 1);
const _: () = assert!(core::mem::offset_of!(PosHoldConfig, opticalflowQualityMin) == 2);
const _: () = assert!(core::mem::offset_of!(PosHoldConfig, _pad3) == 3);
const _: () = assert!(core::mem::offset_of!(PosHoldConfig, opticalflowMaxRange) == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AutopilotConfig {
    pub landingAltitudeM: u8,
    pub _pad1: [u8; 1],
    pub hoverThrottle: u16,
    pub throttleMin: u16,
    pub throttleMax: u16,
    pub altitudeP: u8,
    pub altitudeI: u8,
    pub altitudeD: u8,
    pub altitudeA: u8,
    pub altitudeF: u8,
    pub positionP: u8,
    pub positionI: u8,
    pub positionD: u8,
    pub positionA: u8,
    pub positionF: u8,
    pub positionCutoff: u8,
    pub stopThreshold: u8,
    pub maxAngle: u8,
    pub velocityDragCoeff: u8,
    pub maxVelocity: u16,
    pub waypointArrivalRadius: u16,
    pub waypointHoldRadius: u16,
    pub stickDeadband: u16,
    pub throttleDeadband: u16,
    pub navCornerSpeed: u16,
    pub navCornerDeltaV: u16,
    pub navDecel: u16,
    pub navAccel: u16,
    pub navCarrotLeadTime: u8,
    pub _pad41: [u8; 1],
    pub navCarrotLeadMax: u16,
    pub navPreturnDist: u16,
    pub yawMode: u8,
    pub yawP: u8,
    pub maxYawRate: u8,
    pub _pad49: [u8; 1],
    pub minForwardVelocity: u16,
    pub velocityBuildupMaxPitch: u8,
    pub maxTurnRate: u8,
    pub holdOrbitRadius: u16,
    pub holdFigure8Width: u16,
    pub landingDescentRate: u8,
    pub landingDetectionTime: u8,
    pub landingSpiralEnable: u8,
    pub _pad61: [u8; 1],
    pub landingSpiralRadius: u16,
    pub landingSpiralRate: u8,
    pub landingVelocityThreshold: u8,
    pub landingThrottleThreshold: u16,
    pub l1Enable: u8,
    pub _pad69: [u8; 1],
    pub l1Period: u16,
    pub l1MinLookahead: u16,
    pub l1MaxLookahead: u16,
    pub l1MaxCrossTrackError: u16,
    pub l1TurnRate: u8,
    pub minNavAltitudeM: u8,
    pub rxLossPolicy: u8,
    pub _pad81: [u8; 1],
    pub maxDistanceFromHomeM: u16,
    pub geofenceAction: u8,
    pub _pad85: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<AutopilotConfig>() == 86);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, landingAltitudeM) == 0);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, _pad1) == 1);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, hoverThrottle) == 2);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, throttleMin) == 4);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, throttleMax) == 6);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, altitudeP) == 8);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, altitudeI) == 9);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, altitudeD) == 10);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, altitudeA) == 11);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, altitudeF) == 12);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, positionP) == 13);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, positionI) == 14);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, positionD) == 15);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, positionA) == 16);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, positionF) == 17);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, positionCutoff) == 18);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, stopThreshold) == 19);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, maxAngle) == 20);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, velocityDragCoeff) == 21);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, maxVelocity) == 22);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, waypointArrivalRadius) == 24);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, waypointHoldRadius) == 26);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, stickDeadband) == 28);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, throttleDeadband) == 30);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, navCornerSpeed) == 32);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, navCornerDeltaV) == 34);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, navDecel) == 36);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, navAccel) == 38);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, navCarrotLeadTime) == 40);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, _pad41) == 41);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, navCarrotLeadMax) == 42);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, navPreturnDist) == 44);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, yawMode) == 46);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, yawP) == 47);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, maxYawRate) == 48);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, _pad49) == 49);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, minForwardVelocity) == 50);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, velocityBuildupMaxPitch) == 52);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, maxTurnRate) == 53);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, holdOrbitRadius) == 54);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, holdFigure8Width) == 56);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, landingDescentRate) == 58);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, landingDetectionTime) == 59);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, landingSpiralEnable) == 60);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, _pad61) == 61);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, landingSpiralRadius) == 62);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, landingSpiralRate) == 64);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, landingVelocityThreshold) == 65);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, landingThrottleThreshold) == 66);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, l1Enable) == 68);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, _pad69) == 69);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, l1Period) == 70);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, l1MinLookahead) == 72);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, l1MaxLookahead) == 74);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, l1MaxCrossTrackError) == 76);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, l1TurnRate) == 78);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, minNavAltitudeM) == 79);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, rxLossPolicy) == 80);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, _pad81) == 81);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, maxDistanceFromHomeM) == 82);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, geofenceAction) == 84);
const _: () = assert!(core::mem::offset_of!(AutopilotConfig, _pad85) == 85);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GpsRescueConfig {
    pub minStartDistM: u16,
    pub altitudeMode: u8,
    pub _pad3: [u8; 1],
    pub initialClimbM: u16,
    pub ascendRate: u16,
    pub returnAltitudeM: u16,
    pub groundSpeedCmS: u16,
    pub descentDistanceM: u16,
    pub descendRate: u16,
    pub sanityChecks: u8,
    pub minSats: u8,
    pub allowArmingWithoutFix: u8,
    pub _pad19: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<GpsRescueConfig>() == 20);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, minStartDistM) == 0);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, altitudeMode) == 2);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, _pad3) == 3);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, initialClimbM) == 4);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, ascendRate) == 6);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, returnAltitudeM) == 8);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, groundSpeedCmS) == 10);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, descentDistanceM) == 12);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, descendRate) == 14);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, sanityChecks) == 16);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, minSats) == 17);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, allowArmingWithoutFix) == 18);
const _: () = assert!(core::mem::offset_of!(GpsRescueConfig, _pad19) == 19);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SdcardConfig {
    pub device: i8,
    pub cardDetectTag: u8,
    pub chipSelectTag: u8,
    pub cardDetectInverted: u8,
    pub mode: u8,
}
const _: () = assert!(core::mem::size_of::<SdcardConfig>() == 5);
const _: () = assert!(core::mem::offset_of!(SdcardConfig, device) == 0);
const _: () = assert!(core::mem::offset_of!(SdcardConfig, cardDetectTag) == 1);
const _: () = assert!(core::mem::offset_of!(SdcardConfig, chipSelectTag) == 2);
const _: () = assert!(core::mem::offset_of!(SdcardConfig, cardDetectInverted) == 3);
const _: () = assert!(core::mem::offset_of!(SdcardConfig, mode) == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OsdConfig {
    pub cap_alarm: u16,
    pub alt_alarm: u16,
    pub rssi_alarm: u8,
    pub units: u8,
    pub timers: [u16; 2],
    pub _pad10: [u8; 2],
    pub enabledWarnings: u32,
    pub ahMaxPitch: u8,
    pub ahMaxRoll: u8,
    pub _pad18: [u8; 2],
    pub enabled_stats: u32,
    pub esc_temp_alarm: u8,
    pub _pad25: [u8; 1],
    pub esc_rpm_alarm: i16,
    pub esc_current_alarm: i16,
    pub core_temp_alarm: u8,
    pub ahInvert: u8,
    pub osdProfileIndex: u8,
    pub overlay_radio_mode: u8,
    pub profile: [u8; 51],
    pub _pad85: [u8; 1],
    pub link_quality_alarm: u16,
    pub rssi_dbm_alarm: i16,
    pub rsnr_alarm: i16,
    pub gps_sats_show_pdop: u8,
    pub rcChannels: [i8; 4],
    pub displayPortDevice: u8,
    pub distance_alarm: u16,
    pub logo_on_arming: u8,
    pub logo_on_arming_duration: u8,
    pub camera_frame_width: u8,
    pub camera_frame_height: u8,
    pub framerate_hz: u16,
    pub cms_background_type: u8,
    pub stat_show_cell_value: u8,
    pub osd_craftname_msgs: u8,
    pub aux_channel: u8,
    pub aux_scale: u16,
    pub aux_symbol: u8,
    pub canvas_cols: u8,
    pub canvas_rows: u8,
    pub osd_use_quick_menu: u8,
    pub osd_show_spec_prearm: u8,
    pub arming_logo: u8,
    pub osd_uart: i8,
    pub osd_custom_text_uart: i8,
    pub osd_custom_text_baud: u8,
    pub _pad121: [u8; 3],
}
const _: () = assert!(core::mem::size_of::<OsdConfig>() == 124);
const _: () = assert!(core::mem::offset_of!(OsdConfig, cap_alarm) == 0);
const _: () = assert!(core::mem::offset_of!(OsdConfig, alt_alarm) == 2);
const _: () = assert!(core::mem::offset_of!(OsdConfig, rssi_alarm) == 4);
const _: () = assert!(core::mem::offset_of!(OsdConfig, units) == 5);
const _: () = assert!(core::mem::offset_of!(OsdConfig, timers) == 6);
const _: () = assert!(core::mem::offset_of!(OsdConfig, _pad10) == 10);
const _: () = assert!(core::mem::offset_of!(OsdConfig, enabledWarnings) == 12);
const _: () = assert!(core::mem::offset_of!(OsdConfig, ahMaxPitch) == 16);
const _: () = assert!(core::mem::offset_of!(OsdConfig, ahMaxRoll) == 17);
const _: () = assert!(core::mem::offset_of!(OsdConfig, _pad18) == 18);
const _: () = assert!(core::mem::offset_of!(OsdConfig, enabled_stats) == 20);
const _: () = assert!(core::mem::offset_of!(OsdConfig, esc_temp_alarm) == 24);
const _: () = assert!(core::mem::offset_of!(OsdConfig, _pad25) == 25);
const _: () = assert!(core::mem::offset_of!(OsdConfig, esc_rpm_alarm) == 26);
const _: () = assert!(core::mem::offset_of!(OsdConfig, esc_current_alarm) == 28);
const _: () = assert!(core::mem::offset_of!(OsdConfig, core_temp_alarm) == 30);
const _: () = assert!(core::mem::offset_of!(OsdConfig, ahInvert) == 31);
const _: () = assert!(core::mem::offset_of!(OsdConfig, osdProfileIndex) == 32);
const _: () = assert!(core::mem::offset_of!(OsdConfig, overlay_radio_mode) == 33);
const _: () = assert!(core::mem::offset_of!(OsdConfig, profile) == 34);
const _: () = assert!(core::mem::offset_of!(OsdConfig, _pad85) == 85);
const _: () = assert!(core::mem::offset_of!(OsdConfig, link_quality_alarm) == 86);
const _: () = assert!(core::mem::offset_of!(OsdConfig, rssi_dbm_alarm) == 88);
const _: () = assert!(core::mem::offset_of!(OsdConfig, rsnr_alarm) == 90);
const _: () = assert!(core::mem::offset_of!(OsdConfig, gps_sats_show_pdop) == 92);
const _: () = assert!(core::mem::offset_of!(OsdConfig, rcChannels) == 93);
const _: () = assert!(core::mem::offset_of!(OsdConfig, displayPortDevice) == 97);
const _: () = assert!(core::mem::offset_of!(OsdConfig, distance_alarm) == 98);
const _: () = assert!(core::mem::offset_of!(OsdConfig, logo_on_arming) == 100);
const _: () = assert!(core::mem::offset_of!(OsdConfig, logo_on_arming_duration) == 101);
const _: () = assert!(core::mem::offset_of!(OsdConfig, camera_frame_width) == 102);
const _: () = assert!(core::mem::offset_of!(OsdConfig, camera_frame_height) == 103);
const _: () = assert!(core::mem::offset_of!(OsdConfig, framerate_hz) == 104);
const _: () = assert!(core::mem::offset_of!(OsdConfig, cms_background_type) == 106);
const _: () = assert!(core::mem::offset_of!(OsdConfig, stat_show_cell_value) == 107);
const _: () = assert!(core::mem::offset_of!(OsdConfig, osd_craftname_msgs) == 108);
const _: () = assert!(core::mem::offset_of!(OsdConfig, aux_channel) == 109);
const _: () = assert!(core::mem::offset_of!(OsdConfig, aux_scale) == 110);
const _: () = assert!(core::mem::offset_of!(OsdConfig, aux_symbol) == 112);
const _: () = assert!(core::mem::offset_of!(OsdConfig, canvas_cols) == 113);
const _: () = assert!(core::mem::offset_of!(OsdConfig, canvas_rows) == 114);
const _: () = assert!(core::mem::offset_of!(OsdConfig, osd_use_quick_menu) == 115);
const _: () = assert!(core::mem::offset_of!(OsdConfig, osd_show_spec_prearm) == 116);
const _: () = assert!(core::mem::offset_of!(OsdConfig, arming_logo) == 117);
const _: () = assert!(core::mem::offset_of!(OsdConfig, osd_uart) == 118);
const _: () = assert!(core::mem::offset_of!(OsdConfig, osd_custom_text_uart) == 119);
const _: () = assert!(core::mem::offset_of!(OsdConfig, osd_custom_text_baud) == 120);
const _: () = assert!(core::mem::offset_of!(OsdConfig, _pad121) == 121);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BeeperConfig {
    pub beeper_off_flags: u32,
    pub dshotBeaconTone: u8,
    pub _pad5: [u8; 3],
    pub dshotBeaconOffFlags: u32,
}
const _: () = assert!(core::mem::size_of::<BeeperConfig>() == 12);
const _: () = assert!(core::mem::offset_of!(BeeperConfig, beeper_off_flags) == 0);
const _: () = assert!(core::mem::offset_of!(BeeperConfig, dshotBeaconTone) == 4);
const _: () = assert!(core::mem::offset_of!(BeeperConfig, _pad5) == 5);
const _: () = assert!(core::mem::offset_of!(BeeperConfig, dshotBeaconOffFlags) == 8);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VcdProfile {
    pub video_system: u8,
    pub h_offset: i8,
    pub v_offset: i8,
}
const _: () = assert!(core::mem::size_of::<VcdProfile>() == 3);
const _: () = assert!(core::mem::offset_of!(VcdProfile, video_system) == 0);
const _: () = assert!(core::mem::offset_of!(VcdProfile, h_offset) == 1);
const _: () = assert!(core::mem::offset_of!(VcdProfile, v_offset) == 2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PidConfig {
    pub pid_process_denom: u8,
    pub runaway_takeoff_prevention: u8,
    pub runaway_takeoff_deactivate_delay: u16,
    pub runaway_takeoff_deactivate_throttle: u8,
    pub _pad5: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<PidConfig>() == 6);
const _: () = assert!(core::mem::offset_of!(PidConfig, pid_process_denom) == 0);
const _: () = assert!(core::mem::offset_of!(PidConfig, runaway_takeoff_prevention) == 1);
const _: () = assert!(core::mem::offset_of!(PidConfig, runaway_takeoff_deactivate_delay) == 2);
const _: () = assert!(core::mem::offset_of!(PidConfig, runaway_takeoff_deactivate_throttle) == 4);
const _: () = assert!(core::mem::offset_of!(PidConfig, _pad5) == 5);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MixerConfig {
    pub mixerMode: u8,
    pub yaw_motors_reversed: u8,
    pub crashflip_motor_percent: u8,
    pub crashflip_rate: u8,
    pub crashflip_auto_rearm: u8,
    pub mixer_type: u8,
    pub rpm_limit: u8,
    pub _pad7: [u8; 1],
    pub rpm_limit_p: u16,
    pub rpm_limit_i: u16,
    pub rpm_limit_d: u16,
    pub rpm_limit_value: u16,
}
const _: () = assert!(core::mem::size_of::<MixerConfig>() == 16);
const _: () = assert!(core::mem::offset_of!(MixerConfig, mixerMode) == 0);
const _: () = assert!(core::mem::offset_of!(MixerConfig, yaw_motors_reversed) == 1);
const _: () = assert!(core::mem::offset_of!(MixerConfig, crashflip_motor_percent) == 2);
const _: () = assert!(core::mem::offset_of!(MixerConfig, crashflip_rate) == 3);
const _: () = assert!(core::mem::offset_of!(MixerConfig, crashflip_auto_rearm) == 4);
const _: () = assert!(core::mem::offset_of!(MixerConfig, mixer_type) == 5);
const _: () = assert!(core::mem::offset_of!(MixerConfig, rpm_limit) == 6);
const _: () = assert!(core::mem::offset_of!(MixerConfig, _pad7) == 7);
const _: () = assert!(core::mem::offset_of!(MixerConfig, rpm_limit_p) == 8);
const _: () = assert!(core::mem::offset_of!(MixerConfig, rpm_limit_i) == 10);
const _: () = assert!(core::mem::offset_of!(MixerConfig, rpm_limit_d) == 12);
const _: () = assert!(core::mem::offset_of!(MixerConfig, rpm_limit_value) == 14);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct I2cConfig {
    pub ioTagScl: u8,
    pub ioTagSda: u8,
    pub pullUp: u8,
    pub _pad3: [u8; 1],
    pub clockSpeed: u16,
}
const _: () = assert!(core::mem::size_of::<I2cConfig>() == 6);
const _: () = assert!(core::mem::offset_of!(I2cConfig, ioTagScl) == 0);
const _: () = assert!(core::mem::offset_of!(I2cConfig, ioTagSda) == 1);
const _: () = assert!(core::mem::offset_of!(I2cConfig, pullUp) == 2);
const _: () = assert!(core::mem::offset_of!(I2cConfig, _pad3) == 3);
const _: () = assert!(core::mem::offset_of!(I2cConfig, clockSpeed) == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TimeConfig {
    pub tz_offsetMinutes: i16,
}
const _: () = assert!(core::mem::size_of::<TimeConfig>() == 2);
const _: () = assert!(core::mem::offset_of!(TimeConfig, tz_offsetMinutes) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SerialConfig {
    pub serial_update_rate_hz: u16,
    pub reboot_character: u8,
    pub _pad3: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<SerialConfig>() == 4);
const _: () = assert!(core::mem::offset_of!(SerialConfig, serial_update_rate_hz) == 0);
const _: () = assert!(core::mem::offset_of!(SerialConfig, reboot_character) == 2);
const _: () = assert!(core::mem::offset_of!(SerialConfig, _pad3) == 3);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PinPulldownConfig {
    pub ioTag: u8,
}
const _: () = assert!(core::mem::size_of::<PinPulldownConfig>() == 1);
const _: () = assert!(core::mem::offset_of!(PinPulldownConfig, ioTag) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PinPullupConfig {
    pub ioTag: u8,
}
const _: () = assert!(core::mem::size_of::<PinPullupConfig>() == 1);
const _: () = assert!(core::mem::offset_of!(PinPullupConfig, ioTag) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Flight3DConfig {
    pub deadband3d_low: u16,
    pub deadband3d_high: u16,
    pub neutral3d: u16,
    pub deadband3d_throttle: u16,
    pub limit3d_low: u16,
    pub limit3d_high: u16,
    pub switched_mode3d: u8,
    pub _pad13: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<Flight3DConfig>() == 14);
const _: () = assert!(core::mem::offset_of!(Flight3DConfig, deadband3d_low) == 0);
const _: () = assert!(core::mem::offset_of!(Flight3DConfig, deadband3d_high) == 2);
const _: () = assert!(core::mem::offset_of!(Flight3DConfig, neutral3d) == 4);
const _: () = assert!(core::mem::offset_of!(Flight3DConfig, deadband3d_throttle) == 6);
const _: () = assert!(core::mem::offset_of!(Flight3DConfig, limit3d_low) == 8);
const _: () = assert!(core::mem::offset_of!(Flight3DConfig, limit3d_high) == 10);
const _: () = assert!(core::mem::offset_of!(Flight3DConfig, switched_mode3d) == 12);
const _: () = assert!(core::mem::offset_of!(Flight3DConfig, _pad13) == 13);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RpmFilterConfig {
    pub rpm_filter_harmonics: u8,
    pub rpm_filter_weights: [u8; 3],
    pub rpm_filter_min_hz: u8,
    pub _pad5: [u8; 1],
    pub rpm_filter_fade_range_hz: u16,
    pub rpm_filter_q: u16,
    pub rpm_filter_lpf_hz: u16,
}
const _: () = assert!(core::mem::size_of::<RpmFilterConfig>() == 12);
const _: () = assert!(core::mem::offset_of!(RpmFilterConfig, rpm_filter_harmonics) == 0);
const _: () = assert!(core::mem::offset_of!(RpmFilterConfig, rpm_filter_weights) == 1);
const _: () = assert!(core::mem::offset_of!(RpmFilterConfig, rpm_filter_min_hz) == 4);
const _: () = assert!(core::mem::offset_of!(RpmFilterConfig, _pad5) == 5);
const _: () = assert!(core::mem::offset_of!(RpmFilterConfig, rpm_filter_fade_range_hz) == 6);
const _: () = assert!(core::mem::offset_of!(RpmFilterConfig, rpm_filter_q) == 8);
const _: () = assert!(core::mem::offset_of!(RpmFilterConfig, rpm_filter_lpf_hz) == 10);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PilotConfig {
    pub craftName: [u8; 17],
    pub pilotName: [u8; 17],
    pub message: [u8; 68],
}
const _: () = assert!(core::mem::size_of::<PilotConfig>() == 102);
const _: () = assert!(core::mem::offset_of!(PilotConfig, craftName) == 0);
const _: () = assert!(core::mem::offset_of!(PilotConfig, pilotName) == 17);
const _: () = assert!(core::mem::offset_of!(PilotConfig, message) == 34);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BarometerConfig {
    pub baro_busType: u8,
    pub baro_spi_device: u8,
    pub baro_spi_csn: u8,
    pub baro_i2c_device: u8,
    pub baro_i2c_address: u8,
    pub baro_hardware: u8,
    pub baro_eoc_tag: u8,
    pub baro_xclr_tag: u8,
    pub baroTempDriftCmPer10C: i16,
}
const _: () = assert!(core::mem::size_of::<BarometerConfig>() == 10);
const _: () = assert!(core::mem::offset_of!(BarometerConfig, baro_busType) == 0);
const _: () = assert!(core::mem::offset_of!(BarometerConfig, baro_spi_device) == 1);
const _: () = assert!(core::mem::offset_of!(BarometerConfig, baro_spi_csn) == 2);
const _: () = assert!(core::mem::offset_of!(BarometerConfig, baro_i2c_device) == 3);
const _: () = assert!(core::mem::offset_of!(BarometerConfig, baro_i2c_address) == 4);
const _: () = assert!(core::mem::offset_of!(BarometerConfig, baro_hardware) == 5);
const _: () = assert!(core::mem::offset_of!(BarometerConfig, baro_eoc_tag) == 6);
const _: () = assert!(core::mem::offset_of!(BarometerConfig, baro_xclr_tag) == 7);
const _: () = assert!(core::mem::offset_of!(BarometerConfig, baroTempDriftCmPer10C) == 8);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BoardConfig {
    pub signature: [u8; 32],
    pub manufacturerId: [u8; 5],
    pub boardName: [u8; 21],
    pub boardInformationSet: u8,
    pub signatureSet: u8,
}
const _: () = assert!(core::mem::size_of::<BoardConfig>() == 60);
const _: () = assert!(core::mem::offset_of!(BoardConfig, signature) == 0);
const _: () = assert!(core::mem::offset_of!(BoardConfig, manufacturerId) == 32);
const _: () = assert!(core::mem::offset_of!(BoardConfig, boardName) == 37);
const _: () = assert!(core::mem::offset_of!(BoardConfig, boardInformationSet) == 58);
const _: () = assert!(core::mem::offset_of!(BoardConfig, signatureSet) == 59);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StatsConfig {
    pub stats_total_flights: u32,
    pub stats_total_time_s: u32,
    pub stats_total_dist_m: u32,
    pub stats_min_armed_time_s: i8,
    pub _pad13: [u8; 3],
    pub stats_mah_used: u32,
    pub statsSaveMoveLimit: u8,
    pub _pad21: [u8; 3],
}
const _: () = assert!(core::mem::size_of::<StatsConfig>() == 24);
const _: () = assert!(core::mem::offset_of!(StatsConfig, stats_total_flights) == 0);
const _: () = assert!(core::mem::offset_of!(StatsConfig, stats_total_time_s) == 4);
const _: () = assert!(core::mem::offset_of!(StatsConfig, stats_total_dist_m) == 8);
const _: () = assert!(core::mem::offset_of!(StatsConfig, stats_min_armed_time_s) == 12);
const _: () = assert!(core::mem::offset_of!(StatsConfig, _pad13) == 13);
const _: () = assert!(core::mem::offset_of!(StatsConfig, stats_mah_used) == 16);
const _: () = assert!(core::mem::offset_of!(StatsConfig, statsSaveMoveLimit) == 20);
const _: () = assert!(core::mem::offset_of!(StatsConfig, _pad21) == 21);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpticalflowConfig {
    pub opticalflow_hardware: u8,
    pub _pad1: [u8; 1],
    pub rotation: u16,
    pub flip_x: u8,
    pub opticalflow_uart: i8,
}
const _: () = assert!(core::mem::size_of::<OpticalflowConfig>() == 6);
const _: () = assert!(core::mem::offset_of!(OpticalflowConfig, opticalflow_hardware) == 0);
const _: () = assert!(core::mem::offset_of!(OpticalflowConfig, _pad1) == 1);
const _: () = assert!(core::mem::offset_of!(OpticalflowConfig, rotation) == 2);
const _: () = assert!(core::mem::offset_of!(OpticalflowConfig, flip_x) == 4);
const _: () = assert!(core::mem::offset_of!(OpticalflowConfig, opticalflow_uart) == 5);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PositionConfig {
    pub altitude_source: u8,
    pub altitude_prefer_baro: u8,
    pub altitude_lpf: u16,
    pub altitude_d_lpf: u16,
    pub rangefinder_max_range_cm: u16,
}
const _: () = assert!(core::mem::size_of::<PositionConfig>() == 8);
const _: () = assert!(core::mem::offset_of!(PositionConfig, altitude_source) == 0);
const _: () = assert!(core::mem::offset_of!(PositionConfig, altitude_prefer_baro) == 1);
const _: () = assert!(core::mem::offset_of!(PositionConfig, altitude_lpf) == 2);
const _: () = assert!(core::mem::offset_of!(PositionConfig, altitude_d_lpf) == 4);
const _: () = assert!(core::mem::offset_of!(PositionConfig, rangefinder_max_range_cm) == 6);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RcControlsConfig {
    pub deadband: u8,
    pub yaw_deadband: u8,
    pub yaw_control_reversed: u8,
}
const _: () = assert!(core::mem::size_of::<RcControlsConfig>() == 3);
const _: () = assert!(core::mem::offset_of!(RcControlsConfig, deadband) == 0);
const _: () = assert!(core::mem::offset_of!(RcControlsConfig, yaw_deadband) == 1);
const _: () = assert!(core::mem::offset_of!(RcControlsConfig, yaw_control_reversed) == 2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PinioBoxConfig {
    pub permanentId: [u8; 4],
}
const _: () = assert!(core::mem::size_of::<PinioBoxConfig>() == 4);
const _: () = assert!(core::mem::offset_of!(PinioBoxConfig, permanentId) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CurrentSensorVirtualConfig {
    pub scale: i16,
    pub offset: u16,
}
const _: () = assert!(core::mem::size_of::<CurrentSensorVirtualConfig>() == 4);
const _: () = assert!(core::mem::offset_of!(CurrentSensorVirtualConfig, scale) == 0);
const _: () = assert!(core::mem::offset_of!(CurrentSensorVirtualConfig, offset) == 2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CurrentSensorADCConfig {
    pub scale: i16,
    pub offset: i16,
}
const _: () = assert!(core::mem::size_of::<CurrentSensorADCConfig>() == 4);
const _: () = assert!(core::mem::offset_of!(CurrentSensorADCConfig, scale) == 0);
const _: () = assert!(core::mem::offset_of!(CurrentSensorADCConfig, offset) == 2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VoltageSensorADCConfig {
    pub vbatscale: u8,
    pub vbatresdivval: u8,
    pub vbatresdivmultiplier: u8,
}
const _: () = assert!(core::mem::size_of::<VoltageSensorADCConfig>() == 3);
const _: () = assert!(core::mem::offset_of!(VoltageSensorADCConfig, vbatscale) == 0);
const _: () = assert!(core::mem::offset_of!(VoltageSensorADCConfig, vbatresdivval) == 1);
const _: () = assert!(core::mem::offset_of!(VoltageSensorADCConfig, vbatresdivmultiplier) == 2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModeActivationConfig {
    pub box_user_names: [u8; 64],
}
const _: () = assert!(core::mem::size_of::<ModeActivationConfig>() == 64);
const _: () = assert!(core::mem::offset_of!(ModeActivationConfig, box_user_names) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DynNotchConfig {
    pub dyn_notch_min_hz: u16,
    pub dyn_notch_max_hz: u16,
    pub dyn_notch_q: u16,
    pub dyn_notch_count: u8,
    pub _pad7: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<DynNotchConfig>() == 8);
const _: () = assert!(core::mem::offset_of!(DynNotchConfig, dyn_notch_min_hz) == 0);
const _: () = assert!(core::mem::offset_of!(DynNotchConfig, dyn_notch_max_hz) == 2);
const _: () = assert!(core::mem::offset_of!(DynNotchConfig, dyn_notch_q) == 4);
const _: () = assert!(core::mem::offset_of!(DynNotchConfig, dyn_notch_count) == 6);
const _: () = assert!(core::mem::offset_of!(DynNotchConfig, _pad7) == 7);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LedStripConfig {
    pub ledstrip_visual_beeper: u8,
    pub ioTag: u8,
    pub ledstrip_grb_rgb: u8,
    pub ledstrip_profile: u8,
    pub ledstrip_race_color: u8,
    pub ledstrip_beacon_color: u8,
    pub ledstrip_beacon_period_ms: u16,
    pub ledstrip_beacon_percent: u8,
    pub ledstrip_beacon_armed_only: u8,
    pub ledstrip_visual_beeper_color: u8,
    pub ledstrip_brightness: u8,
    pub ledstrip_rainbow_delta: u16,
    pub ledstrip_rainbow_freq: u16,
}
const _: () = assert!(core::mem::size_of::<LedStripConfig>() == 16);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_visual_beeper) == 0);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ioTag) == 1);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_grb_rgb) == 2);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_profile) == 3);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_race_color) == 4);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_beacon_color) == 5);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_beacon_period_ms) == 6);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_beacon_percent) == 8);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_beacon_armed_only) == 9);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_visual_beeper_color) == 10);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_brightness) == 11);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_rainbow_delta) == 12);
const _: () = assert!(core::mem::offset_of!(LedStripConfig, ledstrip_rainbow_freq) == 14);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RxExpressLrsSpiConfig {
    pub resetIoTag: u8,
    pub busyIoTag: u8,
    pub UID: [u8; 6],
    pub domain: u8,
    pub rateIndex: u8,
    pub modelId: u8,
}
const _: () = assert!(core::mem::size_of::<RxExpressLrsSpiConfig>() == 11);
const _: () = assert!(core::mem::offset_of!(RxExpressLrsSpiConfig, resetIoTag) == 0);
const _: () = assert!(core::mem::offset_of!(RxExpressLrsSpiConfig, busyIoTag) == 1);
const _: () = assert!(core::mem::offset_of!(RxExpressLrsSpiConfig, UID) == 2);
const _: () = assert!(core::mem::offset_of!(RxExpressLrsSpiConfig, domain) == 8);
const _: () = assert!(core::mem::offset_of!(RxExpressLrsSpiConfig, rateIndex) == 9);
const _: () = assert!(core::mem::offset_of!(RxExpressLrsSpiConfig, modelId) == 10);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ImuConfig {
    pub imu_dcm_kp: u16,
    pub imu_dcm_ki: u16,
    pub small_angle: u8,
    pub imu_process_denom: u8,
    pub mag_declination: i16,
}
const _: () = assert!(core::mem::size_of::<ImuConfig>() == 8);
const _: () = assert!(core::mem::offset_of!(ImuConfig, imu_dcm_kp) == 0);
const _: () = assert!(core::mem::offset_of!(ImuConfig, imu_dcm_ki) == 2);
const _: () = assert!(core::mem::offset_of!(ImuConfig, small_angle) == 4);
const _: () = assert!(core::mem::offset_of!(ImuConfig, imu_process_denom) == 5);
const _: () = assert!(core::mem::offset_of!(ImuConfig, mag_declination) == 6);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ArmingConfig {
    pub gyro_cal_on_first_arm: u8,
    pub auto_disarm_delay: u8,
    pub prearm_allow_rearm: u8,
}
const _: () = assert!(core::mem::size_of::<ArmingConfig>() == 3);
const _: () = assert!(core::mem::offset_of!(ArmingConfig, gyro_cal_on_first_arm) == 0);
const _: () = assert!(core::mem::offset_of!(ArmingConfig, auto_disarm_delay) == 1);
const _: () = assert!(core::mem::offset_of!(ArmingConfig, prearm_allow_rearm) == 2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BoardAlignment {
    pub rollDegrees: i32,
    pub pitchDegrees: i32,
    pub yawDegrees: i32,
}
const _: () = assert!(core::mem::size_of::<BoardAlignment>() == 12);
const _: () = assert!(core::mem::offset_of!(BoardAlignment, rollDegrees) == 0);
const _: () = assert!(core::mem::offset_of!(BoardAlignment, pitchDegrees) == 4);
const _: () = assert!(core::mem::offset_of!(BoardAlignment, yawDegrees) == 8);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SchedulerConfig {
    pub rxRelaxDeterminism: u16,
    pub osdRelaxDeterminism: u16,
    pub cpuLatePercentageLimit: u16,
    pub debugTask: u8,
    pub _pad7: [u8; 1],
}
const _: () = assert!(core::mem::size_of::<SchedulerConfig>() == 8);
const _: () = assert!(core::mem::offset_of!(SchedulerConfig, rxRelaxDeterminism) == 0);
const _: () = assert!(core::mem::offset_of!(SchedulerConfig, osdRelaxDeterminism) == 2);
const _: () = assert!(core::mem::offset_of!(SchedulerConfig, cpuLatePercentageLimit) == 4);
const _: () = assert!(core::mem::offset_of!(SchedulerConfig, debugTask) == 6);
const _: () = assert!(core::mem::offset_of!(SchedulerConfig, _pad7) == 7);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ServoConfig {
    pub dev_servoCenterPulse: u16,
    pub dev_servoPwmRate: u16,
    pub dev_ioTags: [u8; 8],
    pub servo_lowpass_freq: u16,
    pub tri_unarmed_servo: u8,
    pub channelForwardingStartChannel: u8,
}
const _: () = assert!(core::mem::size_of::<ServoConfig>() == 16);
const _: () = assert!(core::mem::offset_of!(ServoConfig, dev_servoCenterPulse) == 0);
const _: () = assert!(core::mem::offset_of!(ServoConfig, dev_servoPwmRate) == 2);
const _: () = assert!(core::mem::offset_of!(ServoConfig, dev_ioTags) == 4);
const _: () = assert!(core::mem::offset_of!(ServoConfig, servo_lowpass_freq) == 12);
const _: () = assert!(core::mem::offset_of!(ServoConfig, tri_unarmed_servo) == 14);
const _: () = assert!(core::mem::offset_of!(ServoConfig, channelForwardingStartChannel) == 15);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GimbalConfig {
    pub mode: u8,
}
const _: () = assert!(core::mem::size_of::<GimbalConfig>() == 1);
const _: () = assert!(core::mem::offset_of!(GimbalConfig, mode) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SonarConfig {
    pub triggerTag: u8,
    pub echoTag: u8,
}
const _: () = assert!(core::mem::size_of::<SonarConfig>() == 2);
const _: () = assert!(core::mem::offset_of!(SonarConfig, triggerTag) == 0);
const _: () = assert!(core::mem::offset_of!(SonarConfig, echoTag) == 1);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DisplayPortProfileMsp {
    pub colAdjust: i8,
    pub rowAdjust: i8,
    pub invert: u8,
    pub blackBrightness: u8,
    pub whiteBrightness: u8,
    pub fontSelection: [u8; 4],
    pub useDeviceBlink: u8,
}
const _: () = assert!(core::mem::size_of::<DisplayPortProfileMsp>() == 10);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMsp, colAdjust) == 0);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMsp, rowAdjust) == 1);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMsp, invert) == 2);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMsp, blackBrightness) == 3);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMsp, whiteBrightness) == 4);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMsp, fontSelection) == 5);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMsp, useDeviceBlink) == 9);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DisplayPortProfileMax7456 {
    pub colAdjust: i8,
    pub rowAdjust: i8,
    pub invert: u8,
    pub blackBrightness: u8,
    pub whiteBrightness: u8,
    pub fontSelection: [u8; 4],
    pub useDeviceBlink: u8,
}
const _: () = assert!(core::mem::size_of::<DisplayPortProfileMax7456>() == 10);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMax7456, colAdjust) == 0);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMax7456, rowAdjust) == 1);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMax7456, invert) == 2);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMax7456, blackBrightness) == 3);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMax7456, whiteBrightness) == 4);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMax7456, fontSelection) == 5);
const _: () = assert!(core::mem::offset_of!(DisplayPortProfileMax7456, useDeviceBlink) == 9);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OsdCustomTextConfig {
    pub terminator: u8,
}
const _: () = assert!(core::mem::size_of::<OsdCustomTextConfig>() == 1);
const _: () = assert!(core::mem::offset_of!(OsdCustomTextConfig, terminator) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SerialUartConfig {
    pub txDmaopt: i8,
    pub rxDmaopt: i8,
}
const _: () = assert!(core::mem::size_of::<SerialUartConfig>() == 2);
const _: () = assert!(core::mem::offset_of!(SerialUartConfig, txDmaopt) == 0);
const _: () = assert!(core::mem::offset_of!(SerialUartConfig, rxDmaopt) == 1);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PpmConfig {
    pub ioTag: u8,
}
const _: () = assert!(core::mem::size_of::<PpmConfig>() == 1);
const _: () = assert!(core::mem::offset_of!(PpmConfig, ioTag) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PwmConfig {
    pub ioTags: [u8; 8],
    pub inputFilteringMode: u8,
}
const _: () = assert!(core::mem::size_of::<PwmConfig>() == 9);
const _: () = assert!(core::mem::offset_of!(PwmConfig, ioTags) == 0);
const _: () = assert!(core::mem::offset_of!(PwmConfig, inputFilteringMode) == 8);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PinioConfig {
    pub ioTag: [u8; 4],
    pub config: [u8; 4],
}
const _: () = assert!(core::mem::size_of::<PinioConfig>() == 8);
const _: () = assert!(core::mem::offset_of!(PinioConfig, ioTag) == 0);
const _: () = assert!(core::mem::offset_of!(PinioConfig, config) == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpektrumConfig {
    pub protocol: u8,
    pub mfgId: [u8; 4],
    pub numChannels: u8,
}
const _: () = assert!(core::mem::size_of::<SpektrumConfig>() == 6);
const _: () = assert!(core::mem::offset_of!(SpektrumConfig, protocol) == 0);
const _: () = assert!(core::mem::offset_of!(SpektrumConfig, mfgId) == 1);
const _: () = assert!(core::mem::offset_of!(SpektrumConfig, numChannels) == 5);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FlySkyConfig {
    pub txId: u32,
    pub rfChannelMap: [u8; 16],
}
const _: () = assert!(core::mem::size_of::<FlySkyConfig>() == 20);
const _: () = assert!(core::mem::offset_of!(FlySkyConfig, txId) == 0);
const _: () = assert!(core::mem::offset_of!(FlySkyConfig, rfChannelMap) == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RxCc2500SpiConfig {
    pub autoBind: u8,
    pub bindTxId: [u8; 3],
    pub bindOffset: i8,
    pub bindHopData: [u8; 50],
    pub rxNum: u8,
    pub a1Source: u8,
    pub chipDetectEnabled: u8,
    pub txEnIoTag: u8,
    pub lnaEnIoTag: u8,
    pub antSelIoTag: u8,
}
const _: () = assert!(core::mem::size_of::<RxCc2500SpiConfig>() == 61);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, autoBind) == 0);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, bindTxId) == 1);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, bindOffset) == 4);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, bindHopData) == 5);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, rxNum) == 55);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, a1Source) == 56);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, chipDetectEnabled) == 57);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, txEnIoTag) == 58);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, lnaEnIoTag) == 59);
const _: () = assert!(core::mem::offset_of!(RxCc2500SpiConfig, antSelIoTag) == 60);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EscSerialConfig {
    pub ioTag: u8,
}
const _: () = assert!(core::mem::size_of::<EscSerialConfig>() == 1);
const _: () = assert!(core::mem::offset_of!(EscSerialConfig, ioTag) == 0);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StatusLedConfig {
    pub ioTags: [u8; 3],
    pub inversion: u8,
}
const _: () = assert!(core::mem::size_of::<StatusLedConfig>() == 4);
const _: () = assert!(core::mem::offset_of!(StatusLedConfig, ioTags) == 0);
const _: () = assert!(core::mem::offset_of!(StatusLedConfig, inversion) == 3);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TricopterMixerConfig {
    pub dummy: u8,
}
const _: () = assert!(core::mem::size_of::<TricopterMixerConfig>() == 1);
const _: () = assert!(core::mem::offset_of!(TricopterMixerConfig, dummy) == 0);

/// Reihenfolge wie im EEPROM-Abbild (index.toml). offset = Position in PgRam.
pub static PG_META: [PgMeta; 98] = [
    PgMeta {
        pgn: 5,
        version: 4,
        name: "blackboxConfig",
        count: 1,
        elem_size: 12,
        offset: 0,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0xff, 0x05, 0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 531,
        version: 0,
        name: "usbDevConfig",
        count: 1,
        elem_size: 4,
        offset: 12,
        reset: ResetKind::Template(&[0x00, 0x00, 0x01, 0x00]),
    },
    PgMeta {
        pgn: 509,
        version: 0,
        name: "serialPinConfig",
        count: 1,
        elem_size: 18,
        offset: 16,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 520,
        version: 1,
        name: "spiPinConfig",
        count: 3,
        elem_size: 5,
        offset: 36,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 6,
        version: 3,
        name: "motorConfig",
        count: 1,
        elem_size: 38,
        offset: 52,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 534,
        version: 0,
        name: "timerIOConfig",
        count: 21,
        elem_size: 3,
        offset: 92,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 21,
        version: 0,
        name: "customServoMixers",
        count: 16,
        elem_size: 7,
        offset: 156,
        reset: ResetKind::Zero,
    },
    PgMeta {
        pgn: 42,
        version: 0,
        name: "servoParams",
        count: 8,
        elem_size: 12,
        offset: 268,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 545,
        version: 0,
        name: "ledStripStatusModeConfig",
        count: 1,
        elem_size: 240,
        offset: 364,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 44,
        version: 0,
        name: "rxChannelRangeConfigs",
        count: 4,
        elem_size: 4,
        offset: 604,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 37,
        version: 2,
        name: "adjustmentRanges",
        count: 30,
        elem_size: 10,
        offset: 620,
        reset: ResetKind::Zero,
    },
    PgMeta {
        pgn: 527,
        version: 1,
        name: "rangefinderConfig",
        count: 1,
        elem_size: 2,
        offset: 920,
        reset: ResetKind::Template(&[0x00, 0xff]),
    },
    PgMeta {
        pgn: 539,
        version: 0,
        name: "rcdeviceConfig",
        count: 1,
        elem_size: 16,
        offset: 924,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 43,
        version: 0,
        name: "rxFailsafeChannelConfigs",
        count: 18,
        elem_size: 2,
        offset: 940,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 39,
        version: 0,
        name: "throttleCorrectionConfig",
        count: 1,
        elem_size: 4,
        offset: 976,
        reset: ResetKind::Template(&[0x20, 0x03, 0x00, 0x00]),
    },
    PgMeta {
        pgn: 31,
        version: 7,
        name: "telemetryConfig",
        count: 1,
        elem_size: 56,
        offset: 980,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 557,
        version: 0,
        name: "mspConfig",
        count: 1,
        elem_size: 7,
        offset: 1036,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 12,
        version: 7,
        name: "controlRateProfiles",
        count: 4,
        elem_size: 32,
        offset: 1044,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 561,
        version: 1,
        name: "batteryProfiles",
        count: 3,
        elem_size: 22,
        offset: 1172,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 546,
        version: 0,
        name: "vtxTableConfig",
        count: 1,
        elem_size: 284,
        offset: 1240,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 10,
        version: 10,
        name: "gyroConfig",
        count: 1,
        elem_size: 36,
        offset: 1524,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 510,
        version: 0,
        name: "adcConfig",
        count: 1,
        elem_size: 24,
        offset: 1560,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 41,
        version: 5,
        name: "modeActivationConditions",
        count: 20,
        elem_size: 6,
        offset: 1584,
        reset: ResetKind::Zero,
    },
    PgMeta {
        pgn: 517,
        version: 0,
        name: "escSensorConfig",
        count: 1,
        elem_size: 6,
        offset: 1704,
        reset: ResetKind::Template(&[0x00, 0x00, 0x00, 0x00, 0xff, 0x00]),
    },
    PgMeta {
        pgn: 1,
        version: 2,
        name: "failsafeConfig",
        count: 1,
        elem_size: 12,
        offset: 1712,
        reset: ResetKind::Template(&[
            0xe8, 0x03, 0x64, 0x00, 0x0f, 0x3c, 0x00, 0x01, 0x05, 0x00, 0x1e, 0x00,
        ]),
    },
    PgMeta {
        pgn: 35,
        version: 2,
        name: "accelerometerConfig",
        count: 1,
        elem_size: 16,
        offset: 1724,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 540,
        version: 1,
        name: "gyroDeviceConfig",
        count: 1,
        elem_size: 16,
        offset: 1740,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 40,
        version: 4,
        name: "compassConfig",
        count: 1,
        elem_size: 22,
        offset: 1756,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 11,
        version: 4,
        name: "batteryConfig",
        count: 1,
        elem_size: 14,
        offset: 1780,
        reset: ResetKind::Template(&[
            0x2c, 0x01, 0x64, 0x00, 0x02, 0x01, 0x00, 0x01, 0x1e, 0x0a, 0x00, 0x00, 0x02, 0x00,
        ]),
    },
    PgMeta {
        pgn: 14,
        version: 13,
        name: "pidProfiles",
        count: 4,
        elem_size: 234,
        offset: 1796,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 30,
        version: 4,
        name: "gpsConfig",
        count: 1,
        elem_size: 80,
        offset: 2732,
        reset: ResetKind::Template(&[
            0x01, 0x05, 0x01, 0x00, 0x01, 0x07, 0x0a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0x04,
        ]),
    },
    PgMeta {
        pgn: 541,
        version: 0,
        name: "mcoConfig",
        count: 2,
        elem_size: 3,
        offset: 2812,
        reset: ResetKind::Zero,
    },
    PgMeta {
        pgn: 4,
        version: 0,
        name: "customMotorMixer",
        count: 8,
        elem_size: 16,
        offset: 2820,
        reset: ResetKind::Zero,
    },
    PgMeta {
        pgn: 503,
        version: 0,
        name: "beeperDevConfig",
        count: 1,
        elem_size: 6,
        offset: 2948,
        reset: ResetKind::Template(&[0x00, 0x00, 0x01, 0x00, 0x00, 0x00]),
    },
    PgMeta {
        pgn: 506,
        version: 0,
        name: "flashConfig",
        count: 1,
        elem_size: 4,
        offset: 2956,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 537,
        version: 0,
        name: "rxSpiConfig",
        count: 1,
        elem_size: 16,
        offset: 2960,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 524,
        version: 0,
        name: "max7456Config",
        count: 1,
        elem_size: 4,
        offset: 2976,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 24,
        version: 4,
        name: "rxConfig",
        count: 1,
        elem_size: 52,
        offset: 2980,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 57,
        version: 0,
        name: "vtxIOConfig",
        count: 1,
        elem_size: 5,
        offset: 3032,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 18,
        version: 5,
        name: "systemConfig",
        count: 1,
        elem_size: 22,
        offset: 3040,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x05, 0x46, 0x34, 0x30, 0x35, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
        ]),
    },
    PgMeta {
        pgn: 17,
        version: 0,
        name: "transponderConfig",
        count: 1,
        elem_size: 12,
        offset: 3064,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 515,
        version: 1,
        name: "vtxConfig",
        count: 1,
        elem_size: 61,
        offset: 3076,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x01,
        ]),
    },
    PgMeta {
        pgn: 259,
        version: 1,
        name: "vtxSettingsConfig",
        count: 1,
        elem_size: 12,
        offset: 3140,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 2045,
        version: 4,
        name: "osdElementConfig",
        count: 1,
        elem_size: 178,
        offset: 3152,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 19,
        version: 1,
        name: "featureConfig",
        count: 1,
        elem_size: 4,
        offset: 3332,
        reset: ResetKind::Template(&[0x08, 0x00, 0x40, 0x10]),
    },
    PgMeta {
        pgn: 519,
        version: 0,
        name: "dashboardConfig",
        count: 1,
        elem_size: 2,
        offset: 3336,
        reset: ResetKind::Template(&[0x00, 0x3c]),
    },
    PgMeta {
        pgn: 59,
        version: 4,
        name: "altHoldConfig",
        count: 1,
        elem_size: 2,
        offset: 3340,
        reset: ResetKind::Template(&[0x32, 0x14]),
    },
    PgMeta {
        pgn: 61,
        version: 2,
        name: "posHoldConfig",
        count: 1,
        elem_size: 6,
        offset: 3344,
        reset: ResetKind::Template(&[0x05, 0x00, 0x1e, 0x00, 0x90, 0x01]),
    },
    PgMeta {
        pgn: 60,
        version: 13,
        name: "autopilotConfig",
        count: 1,
        elem_size: 86,
        offset: 3352,
        reset: ResetKind::Template(&[
            0x07, 0x00, 0xfb, 0x04, 0x4c, 0x04, 0x6c, 0x07, 0x1e, 0x1e, 0x1e, 0x1e, 0x1e, 0x1e,
            0x1e, 0x1e, 0x1e, 0x1e, 0x1e, 0x0a, 0x32, 0x32, 0xf4, 0x01, 0xf4, 0x01, 0xc8, 0x00,
            0x32, 0x00, 0x32, 0x00, 0xdc, 0x00, 0xb8, 0x01, 0xfa, 0x00, 0xfa, 0x00, 0x0c, 0x00,
            0xc4, 0x09, 0xdc, 0x05, 0x00, 0x1e, 0x96, 0x00, 0x2c, 0x01, 0x08, 0x03, 0xe8, 0x03,
            0xd0, 0x07, 0x32, 0x0a, 0x01, 0x00, 0xc8, 0x00, 0x0a, 0x32, 0x64, 0x00, 0x01, 0x00,
            0x14, 0x00, 0xe8, 0x03, 0x10, 0x27, 0x10, 0x27, 0x08, 0x05, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 55,
        version: 8,
        name: "gpsRescueConfig",
        count: 1,
        elem_size: 20,
        offset: 3440,
        reset: ResetKind::Template(&[
            0x0f, 0x00, 0x00, 0x00, 0x0a, 0x00, 0xee, 0x02, 0x1e, 0x00, 0xee, 0x02, 0x14, 0x00,
            0x96, 0x00, 0x02, 0x08, 0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 511,
        version: 2,
        name: "sdcardConfig",
        count: 1,
        elem_size: 5,
        offset: 3460,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 501,
        version: 13,
        name: "osdConfig",
        count: 1,
        elem_size: 124,
        offset: 3468,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 502,
        version: 3,
        name: "beeperConfig",
        count: 1,
        elem_size: 12,
        offset: 3592,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x02, 0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 514,
        version: 0,
        name: "vcdProfile",
        count: 1,
        elem_size: 3,
        offset: 3604,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 504,
        version: 4,
        name: "pidConfig",
        count: 1,
        elem_size: 6,
        offset: 3608,
        reset: ResetKind::Template(&[0x01, 0x01, 0xf4, 0x01, 0x14, 0x00]),
    },
    PgMeta {
        pgn: 20,
        version: 2,
        name: "mixerConfig",
        count: 1,
        elem_size: 16,
        offset: 3616,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 518,
        version: 1,
        name: "i2cConfig",
        count: 3,
        elem_size: 6,
        offset: 3632,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 526,
        version: 0,
        name: "timeConfig",
        count: 1,
        elem_size: 2,
        offset: 3652,
        reset: ResetKind::Template(&[0x00, 0x00]),
    },
    PgMeta {
        pgn: 13,
        version: 2,
        name: "serialConfig",
        count: 1,
        elem_size: 4,
        offset: 3656,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 552,
        version: 0,
        name: "pinPulldownConfig",
        count: 4,
        elem_size: 1,
        offset: 3660,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 551,
        version: 0,
        name: "pinPullupConfig",
        count: 4,
        elem_size: 1,
        offset: 3664,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 26,
        version: 0,
        name: "flight3DConfig",
        count: 1,
        elem_size: 14,
        offset: 3668,
        reset: ResetKind::Template(&[
            0x7e, 0x05, 0xea, 0x05, 0xb4, 0x05, 0x32, 0x00, 0xe8, 0x03, 0xd0, 0x07, 0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 544,
        version: 6,
        name: "rpmFilterConfig",
        count: 1,
        elem_size: 12,
        offset: 3684,
        reset: ResetKind::Template(&[
            0x03, 0x64, 0x64, 0x64, 0x64, 0x00, 0x32, 0x00, 0xf4, 0x01, 0x96, 0x00,
        ]),
    },
    PgMeta {
        pgn: 47,
        version: 2,
        name: "pilotConfig",
        count: 1,
        elem_size: 102,
        offset: 3696,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 38,
        version: 4,
        name: "barometerConfig",
        count: 1,
        elem_size: 10,
        offset: 3800,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 538,
        version: 0,
        name: "boardConfig",
        count: 1,
        elem_size: 60,
        offset: 3812,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 547,
        version: 4,
        name: "statsConfig",
        count: 1,
        elem_size: 24,
        offset: 3872,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 560,
        version: 3,
        name: "opticalflowConfig",
        count: 1,
        elem_size: 6,
        offset: 3896,
        reset: ResetKind::Template(&[0x00, 0x00, 0x00, 0x00, 0x00, 0xff]),
    },
    PgMeta {
        pgn: 56,
        version: 7,
        name: "positionConfig",
        count: 1,
        elem_size: 8,
        offset: 3904,
        reset: ResetKind::Template(&[0x00, 0x32, 0x2c, 0x01, 0x2c, 0x01, 0x90, 0x01]),
    },
    PgMeta {
        pgn: 25,
        version: 1,
        name: "rcControlsConfig",
        count: 1,
        elem_size: 3,
        offset: 3912,
        reset: ResetKind::Template(&[0x00, 0x00, 0x00]),
    },
    PgMeta {
        pgn: 530,
        version: 1,
        name: "pinioBoxConfig",
        count: 1,
        elem_size: 4,
        offset: 3916,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 257,
        version: 0,
        name: "currentSensorVirtualConfig",
        count: 1,
        elem_size: 4,
        offset: 3920,
        reset: ResetKind::Zero,
    },
    PgMeta {
        pgn: 256,
        version: 0,
        name: "currentSensorADCConfig",
        count: 1,
        elem_size: 4,
        offset: 3924,
        reset: ResetKind::Template(&[0x90, 0x01, 0x00, 0x00]),
    },
    PgMeta {
        pgn: 258,
        version: 0,
        name: "voltageSensorADCConfig",
        count: 1,
        elem_size: 3,
        offset: 3928,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 553,
        version: 0,
        name: "modeActivationConfig",
        count: 1,
        elem_size: 64,
        offset: 3932,
        reset: ResetKind::Zero,
    },
    PgMeta {
        pgn: 554,
        version: 1,
        name: "dynNotchConfig",
        count: 1,
        elem_size: 8,
        offset: 3996,
        reset: ResetKind::Template(&[0x64, 0x00, 0x58, 0x02, 0x2c, 0x01, 0x03, 0x00]),
    },
    PgMeta {
        pgn: 27,
        version: 3,
        name: "ledStripConfig",
        count: 1,
        elem_size: 16,
        offset: 4004,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 555,
        version: 0,
        name: "rxExpressLrsSpiConfig",
        count: 1,
        elem_size: 11,
        offset: 4020,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff,
        ]),
    },
    PgMeta {
        pgn: 22,
        version: 3,
        name: "imuConfig",
        count: 1,
        elem_size: 8,
        offset: 4032,
        reset: ResetKind::Template(&[0xc4, 0x09, 0x00, 0x00, 0x19, 0x02, 0x00, 0x00]),
    },
    PgMeta {
        pgn: 16,
        version: 2,
        name: "armingConfig",
        count: 1,
        elem_size: 3,
        offset: 4040,
        reset: ResetKind::Template(&[0x00, 0x05, 0x00]),
    },
    PgMeta {
        pgn: 2,
        version: 1,
        name: "boardAlignment",
        count: 1,
        elem_size: 12,
        offset: 4044,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 556,
        version: 2,
        name: "schedulerConfig",
        count: 1,
        elem_size: 8,
        offset: 4056,
        reset: ResetKind::Template(&[0x19, 0x00, 0x19, 0x00, 0x0a, 0x00, 0x00, 0x00]),
    },
    PgMeta {
        pgn: 52,
        version: 0,
        name: "servoConfig",
        count: 1,
        elem_size: 16,
        offset: 4064,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 3,
        version: 0,
        name: "gimbalConfig",
        count: 1,
        elem_size: 1,
        offset: 4080,
        reset: ResetKind::Zero,
    },
    PgMeta {
        pgn: 516,
        version: 1,
        name: "sonarConfig",
        count: 1,
        elem_size: 2,
        offset: 4084,
        reset: ResetKind::Template(&[0x00, 0x00]),
    },
    PgMeta {
        pgn: 512,
        version: 1,
        name: "displayPortProfileMsp",
        count: 1,
        elem_size: 10,
        offset: 4088,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 513,
        version: 0,
        name: "displayPortProfileMax7456",
        count: 1,
        elem_size: 10,
        offset: 4100,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 2044,
        version: 0,
        name: "osdCustomTextConfig",
        count: 1,
        elem_size: 1,
        offset: 4112,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 543,
        version: 0,
        name: "serialUartConfig",
        count: 6,
        elem_size: 2,
        offset: 4116,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 507,
        version: 0,
        name: "ppmConfig",
        count: 1,
        elem_size: 1,
        offset: 4128,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 508,
        version: 0,
        name: "pwmConfig",
        count: 1,
        elem_size: 9,
        offset: 4132,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 529,
        version: 0,
        name: "pinioConfig",
        count: 1,
        elem_size: 8,
        offset: 4144,
        reset: ResetKind::Function,
    },
    PgMeta {
        pgn: 542,
        version: 0,
        name: "spektrumConfig",
        count: 1,
        elem_size: 6,
        offset: 4152,
        reset: ResetKind::Template(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
    },
    PgMeta {
        pgn: 525,
        version: 1,
        name: "flySkyConfig",
        count: 1,
        elem_size: 20,
        offset: 4160,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 523,
        version: 2,
        name: "rxCc2500SpiConfig",
        count: 1,
        elem_size: 61,
        offset: 4180,
        reset: ResetKind::Template(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x01, 0x00, 0x00, 0x00,
        ]),
    },
    PgMeta {
        pgn: 521,
        version: 0,
        name: "escSerialConfig",
        count: 1,
        elem_size: 1,
        offset: 4244,
        reset: ResetKind::Template(&[0x00]),
    },
    PgMeta {
        pgn: 505,
        version: 0,
        name: "statusLedConfig",
        count: 1,
        elem_size: 4,
        offset: 4248,
        reset: ResetKind::Template(&[0x00, 0x00, 0x00, 0x00]),
    },
    PgMeta {
        pgn: 528,
        version: 0,
        name: "tricopterMixerConfig",
        count: 1,
        elem_size: 1,
        offset: 4252,
        reset: ResetKind::Template(&[0x00]),
    },
];

pub const PG_RAM_SIZE: usize = 4256;
