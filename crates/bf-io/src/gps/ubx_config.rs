// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/gps.c, src/main/io/gps.h
//! Einstellungen für u-blox-Empfänger: baut die Meldungen, mit denen die Firmware
//! den Empfänger konfiguriert, samt Vorspann und Prüfsumme. Der Ablauf und die
//! Wartezeiten dazu folgen in `link` (T-1248).

use bf_config::gen_pg::GpsConfig;

/// C: `MAX_VALSET_SIZE` (src/main/io/gps.c:130)
const MAX_VALSET_SIZE: usize = 128;
/// Grösste Nutzdaten: `ubxCfgValSet_t` mit 4 + 128 Bytes (src/main/io/gps.c:226)
const PAYLOAD_MAX: usize = 4 + MAX_VALSET_SIZE;
/// Puffer einer Meldung: 6 Bytes Kopf, 132 Nutzdaten, 2 Prüfsumme
const BUFFER_SIZE: usize = 8 + PAYLOAD_MAX;

/// C: `PREAMBLE1`, `PREAMBLE2` (src/main/io/gps.c:133)
pub const PREAMBLE1: u8 = 0xB5;
pub const PREAMBLE2: u8 = 0x62;
/// C: Klassen aus `ubxProtocolBytes_e` (src/main/io/gps.c:135)
pub const CLASS_NAV: u8 = 0x01;
pub const CLASS_ACK: u8 = 0x05;
pub const CLASS_CFG: u8 = 0x06;
pub const CLASS_MON: u8 = 0x0A;
pub const CLASS_NMEA_STD: u8 = 0xF0;
/// C: Meldungen aus `ubxProtocolBytes_e` (src/main/io/gps.c:140)
pub const MSG_ACK_NACK: u8 = 0x00;
pub const MSG_ACK_ACK: u8 = 0x01;
pub const MSG_NAV_POSLLH: u8 = 0x02;
pub const MSG_NAV_STATUS: u8 = 0x03;
pub const MSG_NAV_DOP: u8 = 0x04;
pub const MSG_NAV_SOL: u8 = 0x06;
pub const MSG_NAV_PVT: u8 = 0x07;
pub const MSG_NAV_VELNED: u8 = 0x12;
pub const MSG_NAV_SVINFO: u8 = 0x30;
pub const MSG_NAV_SAT: u8 = 0x35;
pub const MSG_CFG_VALSET: u8 = 0x8A;
pub const MSG_CFG_VALGET: u8 = 0x8B;
pub const MSG_CFG_MSG: u8 = 0x01;
pub const MSG_CFG_PRT: u8 = 0x00;
pub const MSG_CFG_RATE: u8 = 0x08;
pub const MSG_CFG_SET_RATE: u8 = 0x01;
pub const MSG_CFG_SBAS: u8 = 0x16;
pub const MSG_CFG_NAV_SETTINGS: u8 = 0x24;
pub const MSG_CFG_NAVX_SETTINGS: u8 = 0x23;
pub const MSG_CFG_PMS: u8 = 0x86;
pub const MSG_CFG_GNSS: u8 = 0x3E;
pub const MSG_MON_VER: u8 = 0x04;
pub const MSG_NMEA_GGA: u8 = 0x00;
pub const MSG_NMEA_GLL: u8 = 0x01;
pub const MSG_NMEA_GSA: u8 = 0x02;
pub const MSG_NMEA_GSV: u8 = 0x03;
pub const MSG_NMEA_RMC: u8 = 0x04;
pub const MSG_NMEA_VTG: u8 = 0x05;
/// C: `ubloxPowerMode_e` (src/main/io/gps.c:170)
pub const UBX_POWER_MODE_FULL: u8 = 0x00;
pub const UBX_POWER_MODE_PSMOO: u8 = 0x01;
pub const UBX_POWER_MODE_PSMCT: u8 = 0x02;
/// C: `UBLOX_MODE_ENABLED`, `UBLOX_MODE_TEST` (src/main/io/gps.c:176)
pub const UBLOX_MODE_ENABLED: u8 = 0x1;
pub const UBLOX_MODE_TEST: u8 = 0x2;
/// C: `UBLOX_USAGE_RANGE`, `UBLOX_USAGE_DIFFCORR`, `UBLOX_USAGE_INTEGRITY` (src/main/io/gps.c:179)
pub const UBLOX_USAGE_RANGE: u8 = 0x1;
pub const UBLOX_USAGE_DIFFCORR: u8 = 0x2;
pub const UBLOX_USAGE_INTEGRITY: u8 = 0x4;
/// C: `UBLOX_GNSS_ENABLE`, `UBLOX_GNSS_DEFAULT_SIGCFGMASK` (src/main/io/gps.c:183)
pub const UBLOX_GNSS_ENABLE: u32 = 0x1;
pub const UBLOX_GNSS_DEFAULT_SIGCFGMASK: u32 = 0x10000;
/// C: `UBLOX_GNSS_GPS` bis `UBLOX_GNSS_GLONASS` (src/main/io/gps.c:186)
pub const UBLOX_GNSS_GPS: u8 = 0x00;
pub const UBLOX_GNSS_SBAS: u8 = 0x01;
pub const UBLOX_GNSS_GALILEO: u8 = 0x02;
pub const UBLOX_GNSS_BEIDOU: u8 = 0x03;
pub const UBLOX_GNSS_IMES: u8 = 0x04;
pub const UBLOX_GNSS_QZSS: u8 = 0x05;
pub const UBLOX_GNSS_GLONASS: u8 = 0x06;
/// C: `ubxValGetSetBytes_e` (src/main/io/gps.h:36)
pub const CFG_RATE_MEAS: u32 = 0x30210001;
pub const CFG_RATE_NAV: u32 = 0x30210002;
pub const CFG_RATE_TIMEREF: u32 = 0x20210003;
pub const CFG_NAVSPG_FIXMODE: u32 = 0x20110011;
pub const CFG_NAVSPG_DYNMODEL: u32 = 0x20110021;
pub const CFG_NAVSPG_UTCSTANDARD: u32 = 0x2011001C;
pub const CFG_NAVSPG_CONSTR_ALT: u32 = 0x401100C1;
pub const CFG_NAVSPG_CONSTR_ALTVAR: u32 = 0x401100C2;
pub const CFG_NAVSPG_CONSTR_DGNSSTO: u32 = 0x201100C4;
pub const CFG_NAVSPG_INFIL_MINELEV: u32 = 0x201100A4;
pub const CFG_NAVSPG_INFIL_CNOTHRS: u32 = 0x201100AB;
pub const CFG_NAVSPG_INFIL_NCNOTHRS: u32 = 0x201100AA;
pub const CFG_NAVSPG_OUTFIL_PDOP: u32 = 0x301100B1;
pub const CFG_NAVSPG_OUTFIL_TDOP: u32 = 0x301100B2;
pub const CFG_NAVSPG_OUTFIL_PACC: u32 = 0x301100B3;
pub const CFG_NAVSPG_OUTFIL_TACC: u32 = 0x301100B4;
pub const CFG_MOT_GNSSSPEED_THRS: u32 = 0x20250038;
pub const CFG_MOT_GNSSDIST_THRS: u32 = 0x3025003B;
pub const CFG_ANA_USE_ANA: u32 = 0x10230001;
pub const CFG_MSGOUT_NMEA_ID_VTG_I2C: u32 = 0x209100B0;
pub const CFG_MSGOUT_NMEA_ID_VTG_SPI: u32 = 0x209100B4;
pub const CFG_MSGOUT_NMEA_ID_VTG_UART1: u32 = 0x209100B1;
pub const CFG_MSGOUT_NMEA_ID_GSV_I2C: u32 = 0x209100C4;
pub const CFG_MSGOUT_NMEA_ID_GSV_SPI: u32 = 0x209100C8;
pub const CFG_MSGOUT_NMEA_ID_GSV_UART1: u32 = 0x209100C5;
pub const CFG_MSGOUT_NMEA_ID_GLL_I2C: u32 = 0x209100C9;
pub const CFG_MSGOUT_NMEA_ID_GLL_SPI: u32 = 0x209100CD;
pub const CFG_MSGOUT_NMEA_ID_GLL_UART1: u32 = 0x209100CA;
pub const CFG_MSGOUT_NMEA_ID_GGA_I2C: u32 = 0x209100BA;
pub const CFG_MSGOUT_NMEA_ID_GGA_SPI: u32 = 0x209100BE;
pub const CFG_MSGOUT_NMEA_ID_GGA_UART1: u32 = 0x209100BB;
pub const CFG_MSGOUT_NMEA_ID_GSA_I2C: u32 = 0x209100BF;
pub const CFG_MSGOUT_NMEA_ID_GSA_SPI: u32 = 0x209100C3;
pub const CFG_MSGOUT_NMEA_ID_GSA_UART1: u32 = 0x209100C0;
pub const CFG_MSGOUT_NMEA_ID_RMC_I2C: u32 = 0x209100AB;
pub const CFG_MSGOUT_NMEA_ID_RMC_SPI: u32 = 0x209100AF;
pub const CFG_MSGOUT_NMEA_ID_RMC_UART1: u32 = 0x209100AC;
pub const CFG_MSGOUT_UBX_NAV_PVT_I2C: u32 = 0x20910006;
pub const CFG_MSGOUT_UBX_NAV_PVT_SPI: u32 = 0x2091000A;
pub const CFG_MSGOUT_UBX_NAV_PVT_UART1: u32 = 0x20910007;
pub const CFG_MSGOUT_UBX_NAV_SAT_I2C: u32 = 0x20910015;
pub const CFG_MSGOUT_UBX_NAV_SAT_SPI: u32 = 0x20910019;
pub const CFG_MSGOUT_UBX_NAV_SAT_UART1: u32 = 0x20910016;
pub const CFG_MSGOUT_UBX_NAV_DOP_I2C: u32 = 0x20910038;
pub const CFG_MSGOUT_UBX_NAV_DOP_SPI: u32 = 0x2091003C;
pub const CFG_MSGOUT_UBX_NAV_DOP_UART1: u32 = 0x20910039;
pub const CFG_SBAS_USE_TESTMODE: u32 = 0x10360002;
pub const CFG_SBAS_USE_RANGING: u32 = 0x10360003;
pub const CFG_SBAS_USE_DIFFCORR: u32 = 0x10360004;
pub const CFG_SBAS_USE_INTEGRITY: u32 = 0x10360005;
pub const CFG_SBAS_PRNSCANMASK: u32 = 0x50360006;
pub const CFG_SIGNAL_GPS_ENA: u32 = 0x1031001F;
pub const CFG_SIGNAL_SBAS_ENA: u32 = 0x10310020;
pub const CFG_SIGNAL_GAL_ENA: u32 = 0x10310021;
pub const CFG_SIGNAL_BDS_ENA: u32 = 0x10310022;
pub const CFG_SIGNAL_QZSS_ENA: u32 = 0x10310024;
pub const CFG_SIGNAL_GLO_ENA: u32 = 0x10310025;
pub const CFG_PM_OPERATEMODE: u32 = 0x20D00001;
/// C: `SBAS_SEARCH_ALL` (src/main/io/gps.h:125)
pub const SBAS_SEARCH_ALL: u64 = 0x0;
/// C: `ubloxValLayer_e` (src/main/io/gps.h:128)
pub const UBX_VAL_LAYER_RAM: u8 = 0x01;
pub const UBX_VAL_LAYER_BBR: u8 = 0x02;
pub const UBX_VAL_LAYER_FLASH: u8 = 0x04;
/// C: `ubloxModel_e` (src/main/io/gps.h:137)
pub const UBLOX_MODEL_PORTABLE: u8 = 0;
pub const UBLOX_MODEL_STATIONARY: u8 = 1;
pub const UBLOX_MODEL_PEDESTRIAN: u8 = 2;
pub const UBLOX_MODEL_AUTOMOTIVE: u8 = 3;
pub const UBLOX_MODEL_AT_SEA: u8 = 4;
pub const UBLOX_MODEL_AIRBORNE_1G: u8 = 5;
pub const UBLOX_MODEL_AIRBORNE_2G: u8 = 6;
pub const UBLOX_MODEL_AIRBORNE_4G: u8 = 7;
/// C: `ubloxUtcStandard_e` (src/main/io/gps.h:145)
pub const UBLOX_UTC_STANDARD_AUTO: u8 = 0;
pub const UBLOX_UTC_STANDARD_USNO: u8 = 3;
pub const UBLOX_UTC_STANDARD_EU: u8 = 5;
pub const UBLOX_UTC_STANDARD_SU: u8 = 6;
pub const UBLOX_UTC_STANDARD_NTSC: u8 = 7;
/// C: `sbasMode_e` (src/main/io/gps.h:192)
pub const SBAS_AUTO: u8 = 0;
pub const SBAS_EGNOS: u8 = 1;
pub const SBAS_WAAS: u8 = 2;
pub const SBAS_MSAS: u8 = 3;
pub const SBAS_GAGAN: u8 = 4;
pub const SBAS_NONE: u8 = 5;

/// Fähigkeiten nach Baureihe. C: `ubloxM7orAbove`, `ubloxM8orAbove`, `ubloxM9orAbove`
/// in `gpsData` (src/main/io/gps.h:318)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Module {
    pub m7: bool,
    pub m8: bool,
    pub m9: bool,
}

/// Fertige Meldung samt Vorspann und Prüfsumme. C: `ubxMessage_t` zusammen mit den
/// Seiteneffekten von `ubloxSendMessage` (src/main/io/gps.c:580): `ackWaitingMsgId`
/// und `ackState` in `gpsData`.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    buf: [u8; BUFFER_SIZE],
    len: usize,
    /// C: `skipAck` in `ubloxSendMessage` (src/main/io/gps.c:590)
    skip_ack: bool,
}

impl Message {
    /// Rahmen um die Nutzdaten: Vorspann, Klasse, Kennung, Länge und Prüfsumme über
    /// Klasse, Kennung, Länge und Nutzdaten. Nutzdaten über 132 Bytes werden
    /// abgeschnitten; C würde mit der angegebenen Länge über den Stapelpuffer
    /// hinaus senden (siehe Bericht). C: `ubloxSendMessage` mit
    /// `ubloxSendDataUpdateChecksum` (src/main/io/gps.c:567, 580)
    pub fn new(class: u8, id: u8, payload: &[u8]) -> Self {
        let mut buf = [0u8; BUFFER_SIZE];
        buf[0] = PREAMBLE1;
        buf[1] = PREAMBLE2;
        buf[2] = class;
        buf[3] = id;
        let n = payload.len().min(PAYLOAD_MAX);
        buf[4..6].copy_from_slice(&(n as u16).to_le_bytes());
        buf[6..6 + n].copy_from_slice(&payload[..n]);
        let (mut a, mut b) = (0u8, 0u8);
        for &byte in &buf[2..6 + n] {
            a = a.wrapping_add(byte);
            b = b.wrapping_add(a);
        }
        buf[6 + n] = a;
        buf[7 + n] = b;
        Self {
            buf,
            len: 8 + n,
            skip_ack: false,
        }
    }

    /// Die ganzen Bytes der Meldung, bereit zum Senden; C schreibt sie mit
    /// `serialWrite` in `ubloxSendMessage` (src/main/io/gps.c:580) auf den Port.
    pub fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    /// Kennung der Meldung. C: `ackWaitingMsgId` (src/main/io/gps.c:589)
    pub fn id(&self) -> u8 {
        self.buf[3]
    }

    /// `true`: Es wird keine Antwort abgewartet. C: `skipAck` (src/main/io/gps.c:590)
    pub fn skip_ack(&self) -> bool {
        self.skip_ack
    }

    /// Setzt, ob auf eine Antwort gewartet wird; nur die Builder dieses Moduls.
    /// C: das `skipAck`-Argument der `ubloxSend…`-Funktionen (src/main/io/gps.c:580)
    fn with_skip_ack(mut self, skip_ack: bool) -> Self {
        self.skip_ack = skip_ack;
        self
    }
}

/// C: `ubloxAddValSet` (src/main/io/gps.c:511): hängt Schlüssel und Wert an `cfgData`
/// ab `offset` an und gibt die belegten Bytes zurück; 0 bei unbekanntem Schlüssel
/// oder wenn die 128 Bytes nicht mehr reichen. `msg` ist die Nutzdatenfläche eines
/// `ubxCfgValSet_t`: Byte 0 Version, Byte 1 Schicht, Bytes 2 und 3 reserviert,
/// ab Byte 4 `cfgData`.
fn add_val_set(msg: &mut [u8; PAYLOAD_MAX], key: u32, value: &[u8], offset: usize) -> usize {
    let len = match (key >> 24) & 0xFF {
        0x10 | 0x20 => 1,
        0x30 => 2,
        0x40 => 4,
        0x50 => 8,
        _ => return 0,
    };
    if offset + 4 + len > MAX_VALSET_SIZE {
        return 0;
    }
    let at = 4 + offset; // offsetof(ubxCfgValSet_t, cfgData)
    msg[at..at + 4].copy_from_slice(&key.to_le_bytes());
    for i in 0..len {
        // C kopiert `len` Bytes aus dem übergebenen Array; ist es kürzer (etwa
        // `ubloxSetMessageRateValSet` mit einem breiten Schlüssel), liesse C über
        // das Array hinaus, hier stehen Nullen (siehe Bericht).
        msg[at + 4 + i] = value.get(i).copied().unwrap_or(0);
    }
    4 + len
}

/// C: `ubloxValSet` (src/main/io/gps.c:548): Nutzdaten löschen, Schicht setzen und
/// den ersten Schlüssel anhängen. Gibt die Nutzdaten und die belegten Bytes in
/// `cfgData` zurück.
fn val_set(key: u32, value: &[u8], layer: u8) -> ([u8; PAYLOAD_MAX], usize) {
    let mut msg = [0u8; PAYLOAD_MAX];
    msg[1] = layer; // Version 0, reserviert 0
    let used = add_val_set(&mut msg, key, value, 0);
    (msg, used)
}

/// C: `ubloxUTCStandardConfig_int` (src/main/io/gps.c:493). Ein Index über 4 liesse C
/// hinter der Tabelle lesen; hier gilt dann der erste Eintrag wie bei 0 (Vorgabe).
fn utc_standard(cfg: &GpsConfig) -> u8 {
    const TABLE: [u8; 5] = [
        UBLOX_UTC_STANDARD_AUTO,
        UBLOX_UTC_STANDARD_USNO,
        UBLOX_UTC_STANDARD_EU,
        UBLOX_UTC_STANDARD_SU,
        UBLOX_UTC_STANDARD_NTSC,
    ];
    TABLE
        .get(usize::from(cfg.gps_ublox_utc_standard))
        .copied()
        .unwrap_or(TABLE[0])
}

/// C: `SBAS_SEARCH_PRN(i)` (src/main/io/gps.h:126); definiert für PRN 120 bis 183.
fn sbas_search_prn(prn: u8) -> u64 {
    1u64 << (prn.wrapping_sub(120) & 63)
}

/// MON-VER ohne Nutzdaten: fragt die Version des Empfängers ab.
/// C: `ubloxSendClassMessage(CLASS_MON, MSG_MON_VER, 0)` (src/main/io/gps.c:1059, 594)
pub fn poll_version() -> Message {
    Message::new(CLASS_MON, MSG_MON_VER, &[])
}

/// C: `ubloxSendPollMessage(MSG_CFG_GNSS)` (src/main/io/gps.c:615)
pub fn poll_gnss() -> Message {
    Message::new(CLASS_CFG, MSG_CFG_GNSS, &[])
}

/// CFG-GNSS mit den Nutzdaten aus der Antwort des Empfängers; wartet auf eine Antwort.
/// C: Fall `CLSMSG(CLASS_CFG, MSG_CFG_GNSS)` in `UBLOX_parse_gps` mit
/// `ubloxSendConfigMessage(…, MSG_CFG_GNSS, …, false)` (src/main/io/gps.c:2758, 2783)
pub fn gnss(payload: &[u8]) -> Message {
    Message::new(CLASS_CFG, MSG_CFG_GNSS, payload)
}

/// Flugmodell einstellen. C: `ubloxSendNAV5Message` (src/main/io/gps.c:626): ab M9
/// als VALSET mit DynModel und UTC-Standard, darunter als NAV5 (36 Bytes).
pub fn flight_model(m: Module, model: u8, cfg: &GpsConfig) -> Message {
    // Kein Modell mit Wert 1 (src/main/io/gps.c:691)
    let dyn_model = if model == 0 { 0 } else { model.wrapping_add(1) };
    if m.m9 {
        let (mut buf, mut used) = val_set(CFG_NAVSPG_DYNMODEL, &[dyn_model], UBX_VAL_LAYER_RAM);
        used += add_val_set(&mut buf, CFG_NAVSPG_UTCSTANDARD, &[utc_standard(cfg)], used);
        Message::new(CLASS_CFG, MSG_CFG_VALSET, &buf[..4 + used]).with_skip_ack(true)
    } else {
        // C: `ubxCfgNav5_t` (src/main/io/gps.c:265), 36 Bytes ohne Lücken
        let mut p = [0u8; 36];
        p[0..2].copy_from_slice(&0xFFFFu16.to_le_bytes()); // mask
        p[2] = dyn_model;
        p[3] = 3; // fixMode
        p[8..12].copy_from_slice(&10000u32.to_le_bytes()); // fixedAltVar, fixedAlt = 0
        p[12] = 5; // minElev
        p[14..16].copy_from_slice(&250u16.to_le_bytes()); // pDOP
        p[16..18].copy_from_slice(&250u16.to_le_bytes()); // tDOP
        p[18..20].copy_from_slice(&100u16.to_le_bytes()); // pAcc
        p[20..22].copy_from_slice(&300u16.to_le_bytes()); // tAcc
        p[23] = 60; // dgnssTimeout
        p[28..30].copy_from_slice(&200u16.to_le_bytes()); // staticHoldMaxDist
        p[30] = utc_standard(cfg);
        Message::new(CLASS_CFG, MSG_CFG_NAV_SETTINGS, &p)
    }
}

/// AssistNow Autonomous einschalten. C: `ubloxAssistNowAutonomous` (src/main/io/gps.c:715):
/// ab M9 als VALSET, darunter als NAV5X (40 Bytes).
pub fn assist_now(m: Module) -> Message {
    if m.m9 {
        let (buf, used) = val_set(CFG_ANA_USE_ANA, &[1], UBX_VAL_LAYER_RAM);
        Message::new(CLASS_CFG, MSG_CFG_VALSET, &buf[..4 + used]).with_skip_ack(true)
    } else {
        // C: `ubxCfgNav5x_t` (src/main/io/gps.c:287), 40 Bytes inklusive der zwei
        // Füllbytes am Ende, die C mit sendet
        let mut p = [0u8; 40];
        p[0..2].copy_from_slice(&2u16.to_le_bytes()); // version
        p[2..4].copy_from_slice(&0x4000u16.to_le_bytes()); // mask1
        p[27] = 0x1; // aopCfg, Bit 0 = useAOP
        Message::new(CLASS_CFG, MSG_CFG_NAVX_SETTINGS, &p)
    }
}

/// Energiesparmodus. C: `ubloxSendPowerMode` (src/main/io/gps.c:743): ab M9 als
/// VALSET, M8 als PMS (8 Bytes); M7 und älter kennen den Modus nicht (`None`).
pub fn power_mode(m: Module) -> Option<Message> {
    if m.m9 {
        // C: `ubloxSetPowerModeValSet(UBX_POWER_MODE_FULL)` (src/main/io/gps.c:731)
        let (buf, used) = val_set(
            CFG_PM_OPERATEMODE,
            &[UBX_POWER_MODE_FULL],
            UBX_VAL_LAYER_RAM,
        );
        Some(Message::new(CLASS_CFG, MSG_CFG_VALSET, &buf[..4 + used]).with_skip_ack(true))
    } else if m.m8 {
        // C: `ubxCfgPms_t` (src/main/io/gps.c:257), 8 Bytes: Version 0,
        // powerSetupValue FULL (0), period 0, onTime 0, reserviert 0
        Some(Message::new(CLASS_CFG, MSG_CFG_PMS, &[0u8; 8]))
    } else {
        // M7 und älter unterstützen diesen Energiesparmodus nicht (src/main/io/gps.c:757)
        None
    }
}

/// Rate einer einzelnen Meldung. C: `ubloxSetMessageRate` (src/main/io/gps.c:760)
pub fn message_rate(class: u8, id: u8, rate: u8) -> Message {
    // C: `ubxCfgMsg_t` (src/main/io/gps.c:215), 3 Bytes
    Message::new(CLASS_CFG, MSG_CFG_MSG, &[class, id, rate])
}

/// Rate einer Meldung über ihren Konfigurationsschlüssel.
/// C: `ubloxSetMessageRateValSet` (src/main/io/gps.c:769)
pub fn message_rate_valset(key: u32, rate: u8) -> Message {
    let (buf, used) = val_set(key, &[rate], UBX_VAL_LAYER_RAM);
    Message::new(CLASS_CFG, MSG_CFG_VALSET, &buf[..4 + used]).with_skip_ack(true)
}

/// NMEA-Sätze am UART1 abschalten. C: `ubloxDisableNMEAValSet` (src/main/io/gps.c:781),
/// Reihenfolge der Schlüssel wie dort.
pub fn disable_nmea() -> Message {
    let zero = [0u8; 1];
    let (mut buf, mut used) = val_set(CFG_MSGOUT_NMEA_ID_GGA_UART1, &zero, UBX_VAL_LAYER_RAM);
    used += add_val_set(&mut buf, CFG_MSGOUT_NMEA_ID_VTG_UART1, &zero, used);
    used += add_val_set(&mut buf, CFG_MSGOUT_NMEA_ID_GSV_UART1, &zero, used);
    used += add_val_set(&mut buf, CFG_MSGOUT_NMEA_ID_GLL_UART1, &zero, used);
    used += add_val_set(&mut buf, CFG_MSGOUT_NMEA_ID_GSA_UART1, &zero, used);
    used += add_val_set(&mut buf, CFG_MSGOUT_NMEA_ID_RMC_UART1, &zero, used);
    Message::new(CLASS_CFG, MSG_CFG_VALSET, &buf[..4 + used]).with_skip_ack(true)
}

/// Navigationsrate. C: `ubloxSetNavRate(rate, 1, 1)` (src/main/io/gps.c:817).
/// 0 Hz gilt wie 1 Hz; C wäre dort eine Division durch 0 (siehe Bericht).
/// C-COMPAT: `skipAck` ist hier gegenüber den anderen Meldungen vertauscht — ab M9
/// wartet C auf die Antwort, darunter nicht (src/main/io/gps.c:843, 846).
pub fn nav_rate(m: Module, rate_hz: u16) -> Message {
    let meas_ms = 1000u16 / rate_hz.max(1);
    if m.m9 {
        let (mut buf, mut used) = val_set(CFG_RATE_MEAS, &meas_ms.to_le_bytes(), UBX_VAL_LAYER_RAM);
        // C übergibt hier die festen Offsets 6 und 12 (src/main/io/gps.c:833, 838)
        used += add_val_set(&mut buf, CFG_RATE_NAV, &1u16.to_le_bytes(), 6);
        used += add_val_set(&mut buf, CFG_RATE_TIMEREF, &[1u8], 12);
        Message::new(CLASS_CFG, MSG_CFG_VALSET, &buf[..4 + used])
    } else {
        // C: `ubxCfgRate_t` (src/main/io/gps.c:221), 6 Bytes
        let mut p = [0u8; 6];
        p[0..2].copy_from_slice(&meas_ms.to_le_bytes());
        p[2..4].copy_from_slice(&1u16.to_le_bytes()); // navRate
        p[4..6].copy_from_slice(&1u16.to_le_bytes()); // timeRef
        Message::new(CLASS_CFG, MSG_CFG_RATE, &p).with_skip_ack(true)
    }
}

/// SBAS einstellen. C: `ubloxSetSbas` (src/main/io/gps.c:848): ab M9 als VALSET mit
/// Testmodus, Ranging, DiffCorr, Integrität und PRN-Suchmaske, darunter als
/// SBAS (8 Bytes).
pub fn sbas(m: Module, cfg: &GpsConfig) -> Message {
    if m.m9 {
        let one = [1u8; 1];
        let (mut buf, mut used) = val_set(
            CFG_SBAS_USE_TESTMODE,
            &[u8::from(cfg.sbasMode != SBAS_NONE)],
            UBX_VAL_LAYER_RAM,
        );
        used += add_val_set(&mut buf, CFG_SBAS_USE_RANGING, &one, used);
        used += add_val_set(&mut buf, CFG_SBAS_USE_DIFFCORR, &one, used);
        if cfg.sbas_integrity != 0 {
            used += add_val_set(&mut buf, CFG_SBAS_USE_INTEGRITY, &one, used);
        }
        let mask = match cfg.sbasMode {
            SBAS_EGNOS => sbas_search_prn(123) | sbas_search_prn(126) | sbas_search_prn(136),
            SBAS_WAAS => {
                sbas_search_prn(131)
                    | sbas_search_prn(133)
                    | sbas_search_prn(135)
                    | sbas_search_prn(138)
            }
            SBAS_MSAS => sbas_search_prn(129) | sbas_search_prn(137),
            SBAS_GAGAN => sbas_search_prn(127) | sbas_search_prn(128) | sbas_search_prn(132),
            // SBAS_AUTO und alle anderen Werte: SBAS_SEARCH_ALL
            _ => SBAS_SEARCH_ALL,
        };
        used += add_val_set(&mut buf, CFG_SBAS_PRNSCANMASK, &mask.to_le_bytes(), used);
        Message::new(CLASS_CFG, MSG_CFG_VALSET, &buf[..4 + used]).with_skip_ack(true)
    } else {
        // C: `ubxCfgSbas_t` (src/main/io/gps.c:241), 8 Bytes
        let mut p = [0u8; 8];
        // Standard ist UBLOX_MODE_ENABLED, Test ist aus (src/main/io/gps.c:898)
        p[0] = UBLOX_MODE_TEST
            | if cfg.sbasMode != SBAS_NONE {
                UBLOX_MODE_ENABLED
            } else {
                0
            };
        // Standard ist RANGE | DIFFCORR, Integrität ist aus (src/main/io/gps.c:904)
        p[1] = UBLOX_USAGE_RANGE
            | UBLOX_USAGE_DIFFCORR
            | if cfg.sbas_integrity != 0 {
                UBLOX_USAGE_INTEGRITY
            } else {
                0
            };
        p[2] = 3; // maxSBAS
        p[3] = 0; // scanmode2
        let scanmode1: u32 = match cfg.sbasMode {
            SBAS_EGNOS => 0x0001_0048, // PRN123, PRN126, PRN136
            SBAS_WAAS => 0x0004_A800,  // PRN131, PRN133, PRN135, PRN138
            SBAS_MSAS => 0x0002_0200,  // PRN129, PRN137
            SBAS_GAGAN => 0x0000_1180, // PRN127, PRN128, PRN132
            // SBAS_AUTO, SBAS_NONE und alle anderen Werte
            _ => 0,
        };
        p[4..8].copy_from_slice(&scanmode1.to_le_bytes());
        Message::new(CLASS_CFG, MSG_CFG_SBAS, &p)
    }
}

/// Rate der Satelliteninformation. C: `setSatInfoMessageRate` (src/main/io/gps.c:936):
/// ab M9 über den ValSet-Schlüssel, M8 über NAV-SAT, darunter über NAV-SVINFO.
pub fn sat_info_rate(m: Module, divisor: u8) -> Message {
    if m.m9 {
        message_rate_valset(CFG_MSGOUT_UBX_NAV_SAT_UART1, divisor)
    } else if m.m8 {
        message_rate(CLASS_NAV, MSG_NAV_SAT, divisor)
    } else {
        message_rate(CLASS_NAV, MSG_NAV_SVINFO, divisor)
    }
}
