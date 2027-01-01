// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des Videosender-Ablaufs (`VtxControl`) mit dem C-Original.
//!
//! Ein nachgebauter Videosender (Tramp oder SmartAudio) nimmt die gesendeten Rahmen
//! entgegen und antwortet wie die Geräte in den Treibertests T-1230 und T-1220;
//! dieselben Antwortbytes gehen an beide Seiten. Nach jedem Durchgang müssen die
//! gesendeten Bytes und die Einstellungen (`vtxSettingsConfig_System`, 12 Byte)
//! übereinstimmen. Getrennte Tests prüfen `apply_switches` gegen
//! `vtxUpdateActivatedChannel`, `step` gegen die Knüppelbefehle (C-FIX(F-071)) und
//! `init_settings` gegen `vtxInit` beim Start.
mod common;

use bf_common::sbuf::Writer;
use bf_config::gen_pg::{VtxConfig, VtxSettingsConfig, VtxTableConfig};
use bf_hal_api::serial::Serial;
use bf_io::data::{arming_flag, mode_box, FlightData};
use bf_io::vtx::control::{
    effective_settings, init_settings, low_power_disarmed, Step, VtxControl, VtxState,
};
use bf_io::vtx::smartaudio::SmartAudio;
use bf_io::vtx::table::VtxTable;
use bf_io::vtx::tramp::Tramp;
use bf_io::vtx::{VtxDevice, VtxInput};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

use common::{apply, assert_bytes, boot_vtx, vtx_table, Pipe, PORT, UART};

/// Einstellungen als die 12 Bytes des C-`vtxSettingsConfig_t` (src/main/io/vtx.h:35).
fn settings_bytes(c: &VtxSettingsConfig) -> [u8; 12] {
    let mut b = [0u8; 12];
    b[0] = c.band;
    b[1] = c.channel;
    b[2] = c.power;
    b[3] = c._pad3[0];
    b[4..6].copy_from_slice(&c.freq.to_le_bytes());
    b[6..8].copy_from_slice(&c.pitModeFreq.to_le_bytes());
    b[8] = c.lowPowerDisarm;
    b[9] = c.softserialAlt;
    b[10] = c.vtx_type;
    b[11] = c.vtx_uart as u8;
    b
}

/// Einstellungen aus ihren 12 Bytes.
fn settings_from_bytes(b: &[u8; 12]) -> VtxSettingsConfig {
    VtxSettingsConfig {
        band: b[0],
        channel: b[1],
        power: b[2],
        _pad3: [b[3]],
        freq: u16::from_le_bytes([b[4], b[5]]),
        pitModeFreq: u16::from_le_bytes([b[6], b[7]]),
        lowPowerDisarm: b[8],
        softserialAlt: b[9],
        vtx_type: b[10],
        vtx_uart: b[11] as i8,
    }
}

/// C: src/main/fc/rc_modes.c:101 (`isRangeActive`); `rc_data` ist C `rcData`.
fn is_range_active(rc_data: &[f32; 18], aux: u8, start: u8, end: u8) -> bool {
    // C: `IS_RANGE_USABLE(range)` (src/main/fc/rc_modes.h:148)
    if start >= end {
        return false;
    }
    // C: `rcGetChannel(auxChannelIndex + NON_AUX_CHANNEL_COUNT)`, vier Kanäle vor AUX1
    let Some(&value) = rc_data.get(usize::from(aux) + 4) else {
        return false;
    };
    // C: `MODE_STEP_TO_NORM(step)` = `rcUsToNorm(900 + 25 * step)` (src/main/fc/rc_modes.h:106)
    let norm = |step: u8| {
        let us = 900 + 25 * i32::from(step);
        (us as f32 - 1500.0) * 2.0 / 1000.0
    };
    // C: `MIN_MODE_RANGE_STEP` 0 und `MAX_MODE_RANGE_STEP` 48 (src/main/fc/rc_modes.h:110-111)
    (start == 0 || value >= norm(start)) && (end == 48 || value < norm(end))
}

/// Ruhiger Grundzustand: Gas in der Mitte, keine Schalter, nicht scharf.
fn base_data() -> FlightData {
    FlightData {
        // Wie die Basis in `random_data` (tests/common): RX_SERIAL | GPS | TELEMETRY
        features: 1 << 3 | 1 << 7 | 1 << 10,
        rc_data: [0.0; 18],
        motor_count: 4,
        channel_count: 16,
        ..Default::default()
    }
}

/// Flugzustand für den Videosender aus den Testdaten.
fn vtx_state(d: &FlightData) -> VtxState {
    VtxState {
        armed: d.arming_flags & arming_flag::ARMED != 0,
        ever_armed: d.arming_flags & arming_flag::WAS_EVER_ARMED != 0,
        failsafe: d.failsafe_active != 0,
        pit_switch: d.boxes & (1 << u64::from(mode_box::VTX_PIT_MODE)) != 0,
    }
}

/// Nachweise, dass die interesanten Fälle tatsächlich vorkamen.
#[derive(Debug, Default)]
struct Coverage {
    sends: u32,
    answers: u32,
    skips: u32,
    bad_crc: u32,
    set_freq: u32,
    set_power: u32,
    set_pit: u32,
    set_chan: u32,
    set_mode: u32,
    armed_cycles: u32,
    /// Scharf und nichts offen: `process` wird nicht gerufen (Vorgabe).
    armed_skips: u32,
    armed_process: u32,
    failsafe_cycles: u32,
    pit_switch_cycles: u32,
    /// Pit-Schalter mit `pitModeFreq`: Band 0 und die Pit-Frequenz gelten.
    pit_override: u32,
    /// `low_power_disarmed` griff.
    lpd_active: u32,
    /// Band 0 mit eigener Frequenz geschrieben.
    band0_freq: u32,
    lpd_seen: [u32; 3],
    /// `pitModeFreq` 0, 4000, 5600.
    pit_seen: [u32; 3],
    /// Durchgänge mit gesendeten Bytes.
    sent: u32,
}

/// Prüfsumme wie im Treiber (C: src/main/io/vtx_tramp.c:143, `trampChecksum`).
fn tramp_checksum(frame: &[u8; 16]) -> u8 {
    frame[1..14].iter().fold(0u8, |sum, &b| sum.wrapping_add(b))
}

/// Nachgebauter Videosender mit IRC Tramp, nach dem Gerät aus dem Test T-1230:
/// er beantwortet `r`, `v` und `s`, übernimmt `F`, `P` und `I` und antwortet je nach
/// Klasse nie, immer sauber oder mit zufälligen Fehlern. Rahmen sind immer vollständig
/// (16 Byte, Prüfsumme an Stelle 14, 0 an Stelle 15). Dieselben Antwortbytes gehen an
/// beide Seiten.
struct TrampDevice {
    /// 0: antwortet nie (taub), 1: antwortet immer sauber, 2: zufällige Fehler
    class: u8,
    freq_min: u16,
    freq_max: u16,
    power_max: u16,
    freq: u16,
    power: u16,
    act_power: u16,
    pit_mode: u8,
    /// Bit 0: Rennen-Sperre
    control_mode: u8,
    temp: i16,
    parse: Vec<u8>,
}

impl TrampDevice {
    fn new(class: u8, powers: &[u16; 4], rng: &mut Rng) -> Self {
        let freq_min = 5000 + (rng.next_u32() % 200) as u16;
        let freq_max = 5600 + (rng.next_u32() % 399) as u16;
        // Startwerte manchmal ausserhalb der eigenen Grenzen, damit der Flugcode nachregeln muss
        let freq = if rng.next_u32().is_multiple_of(3) {
            freq_min + (rng.next_u32() % u32::from(freq_max - freq_min + 1)) as u16
        } else {
            5000 + (rng.next_u32() % 1000) as u16
        };
        let power = powers[(rng.next_u32() % 4) as usize];
        let temp = match rng.next_u32() % 4 {
            0 => 0, // wird vom Flugcode als Echo abgelehnt
            _ => 20 + (rng.next_u32() % 60) as i16,
        };
        Self {
            class,
            freq_min,
            freq_max,
            power_max: [25, 200, 400, 600, 800][(rng.next_u32() % 5) as usize],
            freq,
            power,
            act_power: power,
            pit_mode: (rng.next_u32() % 2) as u8,
            control_mode: (rng.next_u32() % 2) as u8,
            temp,
            parse: Vec::new(),
        }
    }

    /// Antwortrahmen auf eine Anfrage: Kopf, Code, Daten, Prüfsumme, 0.
    fn response(&self, code: u8) -> [u8; 16] {
        let mut f = [0u8; 16];
        f[0] = 0x0F;
        f[1] = code;
        match code {
            b'r' => {
                f[2..4].copy_from_slice(&self.freq_min.to_le_bytes());
                f[4..6].copy_from_slice(&self.freq_max.to_le_bytes());
                f[6..8].copy_from_slice(&self.power_max.to_le_bytes());
            }
            b'v' => {
                f[2..4].copy_from_slice(&self.freq.to_le_bytes());
                f[4..6].copy_from_slice(&self.power.to_le_bytes());
                f[6] = self.control_mode;
                f[7] = self.pit_mode;
                f[8..10].copy_from_slice(&self.act_power.to_le_bytes());
            }
            b's' => {
                f[6..8].copy_from_slice(&self.temp.to_le_bytes());
            }
            _ => {}
        }
        f[14] = tramp_checksum(&f);
        f
    }

    /// Verarbeitet die gesendeten Bytes und liefert die Antwort für beide Seiten.
    fn handle(&mut self, sent: &[u8], rng: &mut Rng, cov: &mut Coverage) -> Vec<u8> {
        self.parse.extend_from_slice(sent);
        let mut out = Vec::new();
        loop {
            let Some(start) = self.parse.iter().position(|&b| b == 0x0F) else {
                self.parse.clear();
                break;
            };
            if start > 0 {
                self.parse.drain(..start);
            }
            if self.parse.len() < 16 {
                break; // auf den ganzen Rahmen warten
            }
            let frame: Vec<u8> = self.parse.drain(..16).collect();
            let mut arr = [0u8; 16];
            arr.copy_from_slice(&frame);
            if arr[15] != 0 || tramp_checksum(&arr) != arr[14] {
                continue; // Gerät verwirft den Rahmen
            }
            let param = u16::from_le_bytes([arr[2], arr[3]]);
            cov.sends += 1;
            match arr[1] {
                b'r' | b'v' | b's' => {
                    if self.class == 0 {
                        continue; // taub: Zustand läuft mit, aber es kommt keine Antwort
                    }
                    let mut frame = self.response(arr[1]);
                    if self.class == 2 {
                        match rng.next_u32() % 100 {
                            0..=11 => {
                                cov.skips += 1;
                                continue; // manchmal gar nicht
                            }
                            12..=19 => {
                                cov.bad_crc += 1;
                                frame[14] ^= 0xFF; // falsche Prüfsumme
                            }
                            _ => {}
                        }
                    }
                    cov.answers += 1;
                    out.extend_from_slice(&frame);
                }
                b'F' => {
                    cov.set_freq += 1;
                    self.freq = param;
                }
                b'P' => {
                    cov.set_power += 1;
                    self.power = param;
                    self.act_power = param;
                }
                b'I' => {
                    cov.set_pit += 1;
                    // Protokoll: 0 = Pit-Modus an, 1 = aus (so sendet der Flugcode)
                    self.pit_mode = u8::from(param == 0);
                }
                _ => {}
            }
        }
        out
    }
}

/// CRC8 wie im Treiber (C: src/main/io/vtx_smartaudio.c:154, `POLYGEN` 0xd5).
fn sa_crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &curr_byte in data {
        crc ^= curr_byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0xd5
            } else {
                crc << 1
            };
        }
    }
    crc
}

// Befehlscodes (C: src/main/io/vtx_smartaudio.c:77-85)
const SA_CMD_GET_SETTINGS: u8 = 1;
const SA_CMD_SET_POWER: u8 = 2;
const SA_CMD_SET_CHAN: u8 = 3;
const SA_CMD_SET_FREQ: u8 = 4;
const SA_CMD_SET_MODE: u8 = 5;

// Modusflags der GET-Seite (C: src/main/io/vtx_smartaudio.h:38-43)
const SA_MODE_FREQ_BY_FREQ: u8 = 1;
const SA_MODE_PITMODE: u8 = 2;
const SA_MODE_IN_RANGE: u8 = 4;
const SA_MODE_OUT_RANGE: u8 = 8;
const SA_MODE_UNLOCK: u8 = 16;

/// Frequenzen der Testtabelle, wie `vtx_table` in `common`.
const FREQ: [[u16; 8]; 5] = [
    [5865, 5845, 5825, 5805, 5785, 5765, 5745, 5725],
    [5733, 5752, 5771, 5790, 5809, 5828, 5847, 5866],
    [5705, 5685, 5665, 0, 5885, 5905, 0, 0],
    [5740, 5760, 5780, 5800, 5820, 5840, 5860, 5880],
    [5658, 5695, 5732, 5769, 5806, 5843, 5880, 5917],
];

/// Nachgebauter Videosender mit SmartAudio 1, 2 oder 2.1, nach dem Gerät aus dem
/// Test T-1220: er beantwortet die Befehle des Flugcodes und antwortet je nach Klasse
/// nie, immer sauber oder mit zufälligen Fehlern. Dass die mW-Umrechnung in C definiert
/// bleibt, meldet er nur Werte bis 48. Rahmen sind immer vollständig, und jeder Batch
/// endet mit zwei Nullbytes, damit beide Empfänger am Batch-Ende am Rahmenanfang stehen.
struct SaDevice {
    version: u8,
    /// 0: antwortet nie (taub), 1: antwortet immer sauber, 2: zufällige Fehler
    class: u8,
    channel: u8,
    power: u8,
    dbm: u8,
    mode: u8,
    freq: u16,
    pitfreq: u16,
    levels: [u8; 8],
    level_count: u8,
    parse: Vec<u8>,
}

impl SaDevice {
    fn new(version: u8, powers: &[u16; 4], class: u8, rng: &mut Rng) -> Self {
        let channel = (rng.next_u32() % 40) as u8;
        let modes = [
            0,
            SA_MODE_UNLOCK,
            SA_MODE_PITMODE,
            SA_MODE_PITMODE | SA_MODE_IN_RANGE,
            SA_MODE_PITMODE | SA_MODE_OUT_RANGE,
            SA_MODE_PITMODE | SA_MODE_UNLOCK,
            SA_MODE_FREQ_BY_FREQ,
            SA_MODE_FREQ_BY_FREQ | SA_MODE_UNLOCK,
        ];
        let mode = modes[(rng.next_u32() % modes.len() as u32) as usize];
        let freq = if rng.next_u32().is_multiple_of(2) {
            FREQ[(rng.next_u32() % 5) as usize][(rng.next_u32() % 8) as usize]
        } else {
            5000 + (rng.next_u32() % 1000) as u16
        };
        let pitfreq = if rng.next_u32().is_multiple_of(4) {
            0
        } else {
            5000 + (rng.next_u32() % 1000) as u16
        };
        let (power, dbm, levels, level_count) = if version == 3 {
            let count = 1 + (rng.next_u32() % 8) as u8;
            let mut levels = [0u8; 8];
            for level in levels.iter_mut().take(usize::from(count)) {
                // 0..=48 dBm; darüber ist das Ergebnis in C undefiniert
                *level = (rng.next_u32() % 49) as u8;
            }
            let dbm = powers[(rng.next_u32() % 4) as usize] as u8;
            let power = levels[..usize::from(count)]
                .iter()
                .position(|&l| l == dbm)
                .map_or(1, |i| i as u8 + 1);
            (power, dbm, levels, count)
        } else {
            (powers[(rng.next_u32() % 4) as usize] as u8, 0, [0; 8], 0)
        };
        Self {
            version,
            class,
            channel,
            power,
            dbm,
            mode,
            freq,
            pitfreq,
            levels,
            level_count,
            parse: Vec::new(),
        }
    }

    /// Frequenz, die das Gerät in den Einstellungen meldet.
    fn reported_freq(&self) -> u16 {
        if self.mode & SA_MODE_FREQ_BY_FREQ != 0 {
            self.freq
        } else {
            FREQ[usize::from(self.channel / 8)][usize::from(self.channel % 8)]
        }
    }

    /// Antwortrahmen: Präambel, Code, Länge, Daten, CRC über Code..Daten.
    fn frame(resp: u8, data: &[u8]) -> Vec<u8> {
        let mut frame = vec![0xAA, 0x55, resp, data.len() as u8];
        frame.extend_from_slice(data);
        let crc = sa_crc8(&frame[2..]);
        frame.push(crc);
        frame
    }

    fn settings_frame(&self) -> Vec<u8> {
        let freq = self.reported_freq();
        let (fhi, flo) = ((freq >> 8) as u8, freq as u8);
        match self.version {
            1 => Self::frame(0x01, &[self.channel, self.power, self.mode, fhi, flo]),
            2 => Self::frame(0x09, &[self.channel, self.power, self.mode, fhi, flo]),
            _ => {
                // Das erste Stufenbyte ist 0 und wird vom Flugcode übersprungen
                let mut data = vec![
                    self.channel,
                    self.power,
                    self.mode,
                    fhi,
                    flo,
                    self.dbm,
                    self.level_count,
                    0x00,
                ];
                data.extend_from_slice(&self.levels[..usize::from(self.level_count)]);
                Self::frame(0x11, &data)
            }
        }
    }

    fn set_power(&mut self, v: u8) {
        if self.version == 3 && v & 0x80 != 0 {
            let dbm = v & 0x7F;
            if dbm == 0 {
                // 0 dBm schaltet den Pit-Modus ein; gemeldet wird die bisherige Leistung
                self.mode |= SA_MODE_PITMODE | SA_MODE_IN_RANGE;
            } else {
                self.dbm = dbm;
                self.power = self.levels[..usize::from(self.level_count)]
                    .iter()
                    .position(|&l| l == dbm)
                    .map_or(1, |i| i as u8 + 1);
            }
        } else {
            self.power = v;
        }
    }

    /// Verarbeitet die gesendeten Bytes und liefert die Antwort für beide Seiten.
    fn handle(&mut self, sent: &[u8], rng: &mut Rng, cov: &mut Coverage) -> Vec<u8> {
        self.parse.extend_from_slice(sent);
        let mut out = Vec::new();
        loop {
            let Some(start) = self.parse.windows(2).position(|w| w == [0xAA, 0x55]) else {
                self.parse.clear();
                break;
            };
            if start > 0 {
                self.parse.drain(..start);
            }
            if self.parse.len() < 4 {
                break; // auf Längenbyte und Daten warten
            }
            let len = usize::from(self.parse[3]);
            if self.parse.len() < 5 + len {
                break;
            }
            let frame: Vec<u8> = self.parse.drain(..5 + len).collect();
            // Befehls-CRC über Präambel, Befehl, Länge und Daten
            if sa_crc8(&frame[..4 + len]) != frame[4 + len] {
                continue; // Gerät verwirft den Rahmen
            }
            let cmd = frame[2] >> 1;
            let data = &frame[4..4 + len];
            cov.sends += 1;
            self.command(cmd, data, rng, cov, &mut out);
        }
        if !out.is_empty() {
            // Abschlussbyte-Paar: beide Empfänger stehen danach am Rahmenanfang.
            out.extend_from_slice(&[0x00, 0x00]);
        }
        out
    }

    fn command(
        &mut self,
        cmd: u8,
        data: &[u8],
        rng: &mut Rng,
        cov: &mut Coverage,
        out: &mut Vec<u8>,
    ) {
        let first = data.first().copied().unwrap_or(0);
        let response = match cmd {
            SA_CMD_GET_SETTINGS => Some(self.settings_frame()),
            SA_CMD_SET_POWER => {
                cov.set_power += 1;
                self.set_power(first);
                Some(Self::frame(0x02, &[first]))
            }
            SA_CMD_SET_CHAN => {
                cov.set_chan += 1;
                self.channel = first % 40;
                self.mode &= !SA_MODE_FREQ_BY_FREQ;
                Some(Self::frame(0x03, &[first]))
            }
            SA_CMD_SET_FREQ => {
                cov.set_freq += 1;
                let f = u16::from(first) << 8 | u16::from(data.get(1).copied().unwrap_or(0));
                let answered = if f & 0x4000 != 0 {
                    self.pitfreq | 0x4000 // GETPIT
                } else if f & 0x8000 != 0 {
                    self.pitfreq = f & 0x3FFF; // SETPIT
                    self.pitfreq | 0x8000
                } else {
                    self.freq = f;
                    self.mode |= SA_MODE_FREQ_BY_FREQ;
                    f
                };
                Some(Self::frame(
                    0x04,
                    &[(answered >> 8) as u8, answered as u8, 0x00],
                ))
            }
            SA_CMD_SET_MODE => {
                cov.set_mode += 1;
                let m = first;
                if m & 4 != 0 {
                    self.mode &= !(SA_MODE_PITMODE | SA_MODE_IN_RANGE | SA_MODE_OUT_RANGE);
                }
                if m & 1 != 0 {
                    self.mode |= SA_MODE_PITMODE | SA_MODE_IN_RANGE;
                }
                if m & 2 != 0 {
                    self.mode |= SA_MODE_PITMODE | SA_MODE_OUT_RANGE;
                }
                if m & 8 != 0 {
                    self.mode |= SA_MODE_UNLOCK;
                } else {
                    self.mode &= !SA_MODE_UNLOCK;
                }
                Some(Self::frame(0x05, &[m]))
            }
            _ => None,
        };
        let Some(mut frame) = response else {
            return;
        };
        if self.class == 0 {
            return; // taub: Zustand läuft mit, aber es kommt keine Antwort
        }
        if self.class == 2 {
            match rng.next_u32() % 100 {
                0..=11 => {
                    cov.skips += 1;
                    return; // manchmal gar nicht
                }
                12..=19 => {
                    cov.bad_crc += 1;
                    let n = frame.len();
                    frame[n - 1] ^= 0xFF; // falsche Prüfsumme
                }
                _ => {}
            }
        }
        cov.answers += 1;
        out.extend_from_slice(&frame);
    }
}

/// Das nachgebaute Gerät, je nach Lauf Tramp oder SmartAudio.
enum Mock {
    Tramp(TrampDevice),
    Sa(SaDevice),
}

impl Mock {
    fn handle(&mut self, sent: &[u8], rng: &mut Rng, cov: &mut Coverage) -> Vec<u8> {
        match self {
            Self::Tramp(d) => d.handle(sent, rng, cov),
            Self::Sa(d) => d.handle(sent, rng, cov),
        }
    }
}

/// Zählt die `process`-Aufrufe des Geräts, um nachzuweisen, dass bei scharfem
/// Videosender und ohne offene Änderung kein Durchgang läuft (Vorgabe).
struct Counted<'a> {
    inner: &'a mut dyn VtxDevice,
    process_calls: u32,
}

impl VtxDevice for Counted<'_> {
    fn kind(&self) -> u8 {
        self.inner.kind()
    }
    fn is_ready(&self) -> bool {
        self.inner.is_ready()
    }
    fn process(&mut self, input: &VtxInput, port: &mut dyn Serial) {
        self.process_calls += 1;
        self.inner.process(input, port);
    }
    fn set_band_and_channel(&mut self, table: &VtxTable, band: u8, channel: u8) {
        self.inner.set_band_and_channel(table, band, channel);
    }
    fn set_power_by_index(&mut self, table: &VtxTable, index: u8) {
        self.inner.set_power_by_index(table, index);
    }
    fn set_pit_mode(&mut self, on: u8) {
        self.inner.set_pit_mode(on);
    }
    fn set_frequency(&mut self, freq: u16) {
        self.inner.set_frequency(freq);
    }
    fn band_and_channel(&self, table: &VtxTable) -> Option<(u8, u8)> {
        self.inner.band_and_channel(table)
    }
    fn power_index(&self, table: &VtxTable) -> Option<u8> {
        self.inner.power_index(table)
    }
    fn frequency(&self, table: &VtxTable) -> Option<u16> {
        self.inner.frequency(table)
    }
    fn status(&self) -> Option<u32> {
        self.inner.status()
    }
    fn power_levels(&self, levels: &mut [u16; 8], powers: &mut [u16; 8]) -> u8 {
        self.inner.power_levels(levels, powers)
    }
    fn custom_status(&self, out: &mut Writer) {
        self.inner.custom_status(out);
    }
}

/// Neue Einstellungen für einen Durchgang. Die Pflichtwerte kommen der Reihe nach
/// dran: `lowPowerDisarm` 0 bis 2, `pitModeFreq` 0, 4000 und 5600, Band 0 mit Frequenz.
/// `vtx_type`, `vtx_uart`, `softserialAlt` und das Füllbyte bleiben unverändert.
fn random_settings(
    rng: &mut Rng,
    cur: &VtxSettingsConfig,
    step: u32,
    cov: &mut Coverage,
) -> [u8; 12] {
    let mut b = settings_bytes(cur);
    match rng.next_u32() % 5 {
        0 => {
            // Band 0 mit eigener Frequenz
            b[0] = 0;
            let freq = 5000 + (rng.next_u32() % 1000) as u16;
            b[4..6].copy_from_slice(&freq.to_le_bytes());
            cov.band0_freq += 1;
        }
        1 => {
            // Auch Werte über der Tabellenzahl kommen vor (direkte Schreibzugriffe)
            b[0] = (rng.next_u32() % 7) as u8;
            b[1] = (rng.next_u32() % 10) as u8;
        }
        _ => {
            b[0] = 1 + (rng.next_u32() % 5) as u8;
            b[1] = 1 + (rng.next_u32() % 8) as u8;
        }
    }
    b[2] = (rng.next_u32() % 6) as u8;
    // pitModeFreq: die drei Pflichtwerte der Reihe nach
    let pit = [0u16, 4000, 5600][(step % 3) as usize];
    b[6..8].copy_from_slice(&pit.to_le_bytes());
    cov.pit_seen[usize::try_from(step % 3).unwrap_or(0)] += 1;
    // lowPowerDisarm: 0 bis 2 der Reihe nach
    let lpd = (step % 3) as u8;
    b[8] = lpd;
    cov.lpd_seen[usize::from(lpd)] += 1;
    b
}

/// 100 Abläufe mit je 400 Durchgängen gegen das C-Original, abwechselnd mit
/// Tramp und SmartAudio.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1235);
    let mut cov = Coverage::default();
    for run in 0..100u32 {
        let tramp = run % 2 == 0;
        let vtx_type = if tramp { 4 } else { 3 };
        let name = if tramp { "Tramp" } else { "SmartAudio" };
        // Werksbänder und Stufen wie in den Treibertests
        let factory = if run % 3 == 0 { [1; 5] } else { [0; 5] };
        let powers = if tramp {
            [25, 200, 400, 600]
        } else {
            [14, 20, 27, 30]
        };
        let (fc, cfg) = boot_vtx(vtx_type, |t| vtx_table(t, factory, powers));
        let table = VtxTable::new(cfg.get::<VtxTableConfig>());
        // SAFETY: Signatur aus src/main/io/vtx.c:253 (`void vtxUpdate(timeUs_t)`).
        let c_update = unsafe { fc.func::<extern "C" fn(u32)>("vtxUpdate") };

        // Rust-Seite: Einstellungen nach dem Start aus C übernehmen (inkl. `vtxInit`)
        let mut rust_cfg = settings_from_bytes(&fc.read::<[u8; 12]>("vtxSettingsConfig_System"));
        let mut control = VtxControl::new();
        let mut pipe = Pipe::default();
        let mut dev: Box<dyn VtxDevice> = if tramp {
            Box::new(Tramp::new())
        } else {
            Box::new(SmartAudio::new())
        };
        let mut counted = Counted {
            inner: &mut *dev,
            process_calls: 0,
        };
        // Jeder zehnte Lauf ein taubes Gerät, jeder zehnte danach eines, das immer
        // sauber antwortet, sonst zufällige Übertragungsfehler.
        let class = match run % 10 {
            0 => 0,
            1 => 1,
            _ => 2,
        };
        let version = [1u8, 2, 3][(run % 3) as usize];
        let mut mock = if tramp {
            Mock::Tramp(TrampDevice::new(class, &powers, &mut rng))
        } else {
            Mock::Sa(SaDevice::new(version, &powers, class, &mut rng))
        };

        let mut d = base_data();
        apply(&fc, &d);
        let mut now_us = 1_000_000u32;
        let mut changes = 0u32;
        for cycle in 0..400u32 {
            // Abstand 1 bis 300 ms
            now_us = now_us.wrapping_add(1000 + (rng.next_u32() % 300) * 1000);
            // Einstellungen ändern sich dazwischen
            if rng.next_u32().is_multiple_of(4) {
                let bytes = random_settings(&mut rng, &rust_cfg, changes, &mut cov);
                changes += 1;
                fc.write("vtxSettingsConfig_System", bytes);
                rust_cfg = settings_from_bytes(&bytes);
            }
            // armingFlags (Bit 0 scharf, Bit 1 schon einmal scharf), Pit-Schalter
            // und Ausfall des Empfängers ändern sich dazwischen
            let mut changed = false;
            if rng.next_u32().is_multiple_of(3) {
                d.arming_flags = (rng.next_u32() % 4) as u8;
                changed = true;
            }
            if rng.next_u32().is_multiple_of(5) {
                d.boxes ^= 1 << u64::from(mode_box::VTX_PIT_MODE);
                changed = true;
            }
            if rng.next_u32().is_multiple_of(7) {
                d.failsafe_active = (rng.next_u32() % 2) as u8;
                changed = true;
            }
            if changed || cycle == 0 {
                apply(&fc, &d);
            }
            let state = vtx_state(&d);
            if state.armed {
                cov.armed_cycles += 1;
            }
            if state.failsafe {
                cov.failsafe_cycles += 1;
            }
            if state.pit_switch {
                cov.pit_switch_cycles += 1;
                if rust_cfg.pitModeFreq != 0 {
                    cov.pit_override += 1;
                }
            }
            if low_power_disarmed(&rust_cfg, &state) {
                cov.lpd_active += 1;
            }
            let _ = effective_settings(&rust_cfg, &state);

            // C-Durchgang
            fc.set_time(u64::from(now_us));
            c_update(now_us);
            // Rust-Durchgang
            let input = VtxInput {
                now_us,
                now_ms: now_us / 1000,
                control_disabled: false,
                table: &table,
            };
            let before = counted.process_calls;
            control.update(&rust_cfg, &state, &input, &mut counted, &mut pipe);
            if state.armed {
                if counted.process_calls == before {
                    cov.armed_skips += 1;
                } else {
                    cov.armed_process += 1;
                }
            }

            // Vergleich: gesendete Bytes und Einstellungen
            let ctx = format!("Lauf {run} ({name}), Durchgang {cycle}");
            let c_sent = fc.serial_tx(PORT);
            let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
            assert_bytes(&r_sent, &c_sent, &ctx);
            if !c_sent.is_empty() {
                cov.sent += 1;
            }
            let c_settings: [u8; 12] = fc.read("vtxSettingsConfig_System");
            assert_eq!(
                settings_bytes(&rust_cfg),
                c_settings,
                "{ctx}: Einstellungen"
            );

            // Das Gerät antwortet; dieselben Bytes gehen an beide Seiten.
            let resp = mock.handle(&c_sent, &mut rng, &mut cov);
            if !resp.is_empty() {
                assert!(fc.serial_rx(PORT, &resp), "{ctx}: UART3 nicht offen");
                pipe.rx.extend(resp.iter().copied());
            }
        }
    }
    // Jeder eingebaute Fall braucht einen Auslöser; diese Nachweise machen den
    // Testlauf aussagekräftig.
    assert!(cov.sends > 1000, "zu wenige Rahmen: {}", cov.sends);
    assert!(cov.answers > 500, "zu wenige Antworten: {}", cov.answers);
    assert!(cov.skips > 0, "nie blieb eine Antwort aus");
    assert!(cov.bad_crc > 0, "nie eine falsche Prüfsumme");
    assert!(cov.set_freq > 0, "nie eine Frequenz gesetzt");
    assert!(cov.set_power > 0, "nie eine Leistung gesetzt");
    assert!(cov.set_pit > 0, "nie ein Pit-Modus gesetzt (Tramp)");
    assert!(cov.set_chan > 0, "nie ein Kanal gesetzt (SmartAudio)");
    assert!(cov.set_mode > 0, "nie ein Modus gesetzt (SmartAudio)");
    assert!(
        cov.sent > 100,
        "zu wenige Durchgänge mit Bytes: {}",
        cov.sent
    );
    assert!(cov.armed_cycles > 0, "nie scharf");
    assert!(
        cov.armed_skips > 0,
        "nie bei Scharf ohne offene Änderung pausiert"
    );
    assert!(
        cov.armed_process > 0,
        "nie bei Scharf mit offener Änderung gesendet"
    );
    assert!(cov.failsafe_cycles > 0, "nie Empfängerausfall");
    assert!(cov.pit_switch_cycles > 0, "nie Pit-Schalter");
    assert!(cov.pit_override > 0, "nie Pit-Schalter mit pitModeFreq");
    assert!(cov.lpd_active > 0, "nie lowPowerDisarm wirksam");
    assert!(cov.band0_freq > 0, "nie Band 0 mit Frequenz");
    assert!(
        cov.lpd_seen.iter().all(|&n| n > 0),
        "nicht alle lowPowerDisarm-Werte: {:?}",
        cov.lpd_seen
    );
    assert!(
        cov.pit_seen.iter().all(|&n| n > 0),
        "nicht alle pitModeFreq-Werte: {:?}",
        cov.pit_seen
    );
}

/// `apply_switches` gegen C `vtxUpdateActivatedChannel` mit 0 bis 10 Bedingungen;
/// die Schaltkanäle stehen in `rcData`.
#[test]
fn apply_switches_matches_c() {
    let mut rng = Rng::new(1235);
    let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let _ = cfg;
    // SAFETY: Signatur aus src/main/io/vtx_control.c:108 (`void vtxUpdateActivatedChannel(void)`).
    let c_apply = unsafe { fc.func::<extern "C" fn()>("vtxUpdateActivatedChannel") };
    let mut active_conditions = 0u32;
    for case in 0..220u32 {
        let n = (case % 11) as usize; // 0 bis 10 Bedingungen
                                      // Bedingungen zufällig: aux, band, channel, power, start, end
        let mut pg: [u8; 61] = fc.read("vtxConfig_System");
        for slot in pg.chunks_mut(6).take(10) {
            slot.copy_from_slice(&[0; 6]);
        }
        for i in 0..n {
            let cond = [
                // C begrenzt auxChannelIndex in der CLI auf MAX_AUX_CHANNEL_COUNT (14)
                (rng.next_u32() % 14) as u8,
                (rng.next_u32() % 7) as u8,
                (rng.next_u32() % 10) as u8,
                (rng.next_u32() % 6) as u8,
                (rng.next_u32() % 49) as u8,
                (rng.next_u32() % 49) as u8,
            ];
            pg[i * 6..i * 6 + 6].copy_from_slice(&cond);
        }
        fc.write("vtxConfig_System", pg);
        let vtx_cfg: VtxConfig = fc.read("vtxConfig_System");

        // Schaltkanäle über rcData setzen; Gas bleibt in der Mitte
        let mut d = base_data();
        for ch in d.rc_data.iter_mut().skip(4) {
            *ch = rng.f32_range(-1.2, 1.2);
        }
        let armed = rng.next_u32().is_multiple_of(2);
        d.arming_flags = if armed { arming_flag::ARMED } else { 0 };
        apply(&fc, &d);

        // Ausgangs-Einstellungen fest schreiben
        let mut start = settings_bytes(&settings_from_bytes(
            &fc.read::<[u8; 12]>("vtxSettingsConfig_System"),
        ));
        start[0] = 1 + (rng.next_u32() % 5) as u8;
        start[1] = 1 + (rng.next_u32() % 8) as u8;
        start[2] = (rng.next_u32() % 5) as u8;
        fc.write("vtxSettingsConfig_System", start);
        // Sperre zurücksetzen (C: `locked`, src/main/io/vtx_control.c:60)
        fc.write("locked", 0u8);

        c_apply();
        let c_after: [u8; 12] = fc.read("vtxSettingsConfig_System");

        let mut rust_cfg = settings_from_bytes(&start);
        let mut control = VtxControl::new();
        let active = |aux: u8, start: u8, end: u8| is_range_active(&d.rc_data, aux, start, end);
        control.apply_switches(&mut rust_cfg, &vtx_cfg, armed, &active);
        assert_eq!(
            settings_bytes(&rust_cfg),
            c_after,
            "Fall {case} ({n} Bedingungen, armed={armed})"
        );
        if n > 0 {
            active_conditions += 1;
        }
    }
    assert!(active_conditions > 100, "zu wenige Fälle mit Bedingungen");
}

/// Die Sperre nach dem ersten Scharfschalten gilt bis zum Neustart: band und channel
/// ändern sich danach nicht mehr, die Leistung schon (C: src/main/io/vtx_control.c:108).
#[test]
fn lock_persists() {
    let mut rng = Rng::new(1235);
    let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let _ = cfg;
    // SAFETY: Signatur aus src/main/io/vtx_control.c:108.
    let c_apply = unsafe { fc.func::<extern "C" fn()>("vtxUpdateActivatedChannel") };

    // Eine Bedingung, die Band, Kanal und Leistung setzt und immer aktiv ist
    let mut pg: [u8; 61] = fc.read("vtxConfig_System");
    for slot in pg.chunks_mut(6).take(10) {
        slot.copy_from_slice(&[0; 6]);
    }
    // aux 0, band 3, channel 4, power 2, start 0, end 48: bei rcData[AUX1] >= -1 aktiv
    pg[0..6].copy_from_slice(&[0, 3, 4, 2, 0, 48]);
    fc.write("vtxConfig_System", pg);
    let vtx_cfg: VtxConfig = fc.read("vtxConfig_System");

    let mut d = base_data();
    d.rc_data[4] = 0.0; // AUX1 in der Mitte: Bedingung aktiv
    let start_bytes = {
        let mut b = settings_bytes(&settings_from_bytes(
            &fc.read::<[u8; 12]>("vtxSettingsConfig_System"),
        ));
        b[0] = 1;
        b[1] = 1;
        b[2] = 1;
        b
    };

    let mut rust_cfg = settings_from_bytes(&start_bytes);
    let mut control = VtxControl::new();
    let active = |aux: u8, start: u8, end: u8| is_range_active(&d.rc_data, aux, start, end);

    // Erster Aufruf scharf: sperrt, Band/Kanal bleiben, Leistung wird gesetzt
    d.arming_flags = arming_flag::ARMED;
    apply(&fc, &d);
    fc.write("vtxSettingsConfig_System", start_bytes);
    fc.write("locked", 0u8);
    c_apply();
    let c_after_armed: [u8; 12] = fc.read("vtxSettingsConfig_System");
    control.apply_switches(&mut rust_cfg, &vtx_cfg, true, &active);
    assert_eq!(
        settings_bytes(&rust_cfg),
        c_after_armed,
        "scharfer Aufruf: Einstellungen"
    );
    assert_eq!(rust_cfg.band, 1, "scharf: Band unverändert");
    assert_eq!(rust_cfg.channel, 1, "scharf: Kanal unverändert");
    assert_eq!(rust_cfg.power, 2, "scharf: Leistung gesetzt");

    // Zweiter Aufruf unscharf, ohne die Sperre zurückzusetzen: Band/Kanal bleiben
    // weiterhin unverändert, die Leistung folgt weiter der Bedingung.
    d.arming_flags = 0;
    apply(&fc, &d);
    let mut second = start_bytes;
    second[2] = 1;
    fc.write("vtxSettingsConfig_System", second);
    rust_cfg = settings_from_bytes(&second);
    c_apply();
    let c_after_disarmed: [u8; 12] = fc.read("vtxSettingsConfig_System");
    control.apply_switches(&mut rust_cfg, &vtx_cfg, false, &active);
    assert_eq!(
        settings_bytes(&rust_cfg),
        c_after_disarmed,
        "unscharfer Aufruf nach Sperre: Einstellungen"
    );
    assert_eq!(rust_cfg.band, 1, "nach Sperre: Band unverändert");
    assert_eq!(rust_cfg.channel, 1, "nach Sperre: Kanal unverändert");
    assert_eq!(rust_cfg.power, 2, "nach Sperre: Leistung gesetzt");
    let _ = &mut rng;
}

/// `step` innerhalb der Grenzen gegen die C-Knüppelbefehle.
#[test]
fn step_matches_c() {
    let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    // SAFETY: Signaturen aus src/main/io/vtx_control.c:88-106.
    let c_steps: [extern "C" fn(); 4] = unsafe {
        [
            fc.func("vtxIncrementBand"),
            fc.func("vtxDecrementBand"),
            fc.func("vtxIncrementChannel"),
            fc.func("vtxDecrementChannel"),
        ]
    };
    let steps = [
        Step::BandUp,
        Step::BandDown,
        Step::ChannelUp,
        Step::ChannelDown,
    ];
    let bands = table.band_count();
    let channels = table.channel_count();
    for (c_step, step) in c_steps.into_iter().zip(steps) {
        let count = match step {
            Step::BandUp | Step::BandDown => bands,
            Step::ChannelUp | Step::ChannelDown => channels,
        };
        for value in 0..=count + 1 {
            // Nur dort gegen C vergleichen, wo C keine Grenze verletzt:
            // hoch von 0 bis count-1, herunter von 2 bis count+1.
            let inside = match step {
                Step::BandUp | Step::ChannelUp => value < count,
                Step::BandDown | Step::ChannelDown => (2..=count + 1).contains(&value),
            };
            if !inside {
                continue;
            }
            let mut start = settings_bytes(&settings_from_bytes(
                &fc.read::<[u8; 12]>("vtxSettingsConfig_System"),
            ));
            match step {
                Step::BandUp | Step::BandDown => start[0] = value,
                Step::ChannelUp | Step::ChannelDown => start[1] = value,
            }
            fc.write("vtxSettingsConfig_System", start);
            fc.write("locked", 0u8);
            c_step();
            let c_after: [u8; 12] = fc.read("vtxSettingsConfig_System");

            let mut rust_cfg = settings_from_bytes(&start);
            let mut control = VtxControl::new();
            control.step(&mut rust_cfg, &table, false, step);
            assert_eq!(
                settings_bytes(&rust_cfg),
                c_after,
                "{step:?} von {value} (count={count})"
            );
        }
    }
}

/// `step` an den Grenzen und bei leerer Tabelle: C-FIX(F-071). C zählt dort über die
/// Grenze hinaus (aus 5 wird 6, aus 0 wird 255, siehe `vtx_stick_command_has_no_limit`
/// in `c_side.rs`); hier bleibt der Wert zwischen 1 und der Zahl in der Tabelle, am
/// Rand ändert sich nichts.
#[test]
fn step_limits() {
    let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let bands = table.band_count();
    let channels = table.channel_count();
    let mut control = VtxControl::new();
    let base = settings_from_bytes(&fc.read::<[u8; 12]>("vtxSettingsConfig_System"));

    let cfg_at = |band: u8, channel: u8| {
        let mut c = base;
        c.band = band;
        c.channel = channel;
        c
    };

    // Obere Grenze: nichts ändert sich
    let mut c = cfg_at(bands, channels);
    control.step(&mut c, &table, false, Step::BandUp);
    assert_eq!(c.band, bands, "BandUp an der oberen Grenze");
    control.step(&mut c, &table, false, Step::ChannelUp);
    assert_eq!(c.channel, channels, "ChannelUp an der oberen Grenze");

    // Untere Grenze: nichts ändert sich
    let mut c = cfg_at(1, 1);
    control.step(&mut c, &table, false, Step::BandDown);
    assert_eq!(c.band, 1, "BandDown an der unteren Grenze");
    control.step(&mut c, &table, false, Step::ChannelDown);
    assert_eq!(c.channel, 1, "ChannelDown an der unteren Grenze");

    // C-FIX(F-071): aus 0 wird in C 255; hier bleibt der Wert im gültigen Bereich
    let mut c = cfg_at(0, 0);
    control.step(&mut c, &table, false, Step::BandDown);
    assert_eq!(c.band, 1, "BandDown von 0");
    control.step(&mut c, &table, false, Step::ChannelDown);
    assert_eq!(c.channel, 1, "ChannelDown von 0");

    // Leere Tabelle: nichts ändert sich
    let mut empty_cfg = *cfg.get::<VtxTableConfig>();
    empty_cfg.bands = 0;
    empty_cfg.channels = 0;
    let empty = VtxTable::new(&empty_cfg);
    let mut c = cfg_at(3, 4);
    control.step(&mut c, &empty, false, Step::BandUp);
    control.step(&mut c, &empty, false, Step::BandDown);
    control.step(&mut c, &empty, false, Step::ChannelUp);
    control.step(&mut c, &empty, false, Step::ChannelDown);
    assert_eq!((c.band, c.channel), (3, 4), "leere Tabelle");

    // Scharf schaltet die Sperre: danach ändert sich nichts mehr
    let mut c = cfg_at(2, 2);
    control.step(&mut c, &table, true, Step::BandUp);
    assert_eq!(c.band, 2, "scharf: Band unverändert");
    control.step(&mut c, &table, false, Step::BandUp);
    assert_eq!(c.band, 2, "nach Sperre: Band unverändert");
    control.step(&mut c, &table, false, Step::ChannelUp);
    assert_eq!(c.channel, 2, "nach Sperre: Kanal unverändert");
}

/// Startet C mit einem Videosender an [`UART`] und eigenen Einstellungen, wie
/// `boot_vtx` in `common`, zusätzlich mit `change` an den Einstellungen.
fn boot_vtx_settings(
    vtx_type: u8,
    change: impl Fn(&mut VtxSettingsConfig),
    table: impl Fn(&mut VtxTableConfig),
) -> (Fc, bf_config::pg::Config) {
    let mut cfg = test_config();
    let v = cfg.get_mut::<VtxSettingsConfig>();
    (v.vtx_type, v.vtx_uart) = (vtx_type, UART);
    change(v);
    table(cfg.get_mut::<VtxTableConfig>());
    let fc = Fc::full();
    fc.boot(&cfg);
    assert!(
        fc.uart_settings(PORT).is_some(),
        "C hat UART3 nicht geöffnet"
    );
    fc.serial_tx(PORT);
    (fc, cfg)
}

/// `init_settings` gegen C `vtxInit`, das beim Start aus dem Treiber heraus läuft
/// (C: src/main/io/vtx_tramp.c:686). Band, Kanal und Leistung bleiben innerhalb der
/// Tabelle, damit die Konfigurationprüfung in C (src/main/config/config.c:551) nicht
/// eingreift; die gehört nicht zu `vtxInit`.
#[test]
fn init_settings_matches_c() {
    // (band, channel, power, freq, pitModeFreq)
    let cases = [
        (0u8, 0u8, 0u8, 0u16, 0u16), // nichts zu tun
        (5, 3, 2, 0, 0),             // Frequenz aus Band/Kanal ergänzen
        (5, 3, 2, 5732, 0),          // Frequenz stimmt schon
        (2, 1, 1, 1234, 0),          // Frequenz angleichen
        (4, 8, 4, 5000, 4000),       // pitModeFreq anheben
        (0, 0, 0, 5800, 5600),       // pitModeFreq bleibt
        (3, 4, 2, 0, 4999),          // beides
        (1, 1, 1, 5865, 6000),       // pitModeFreq über dem Minimum
        (0, 5, 3, 4999, 0),          // Band 0: Frequenz bleibt
    ];
    for (band, channel, power, freq, pit) in cases {
        let (fc, cfg) = boot_vtx_settings(
            4,
            |v| {
                v.band = band;
                v.channel = channel;
                v.power = power;
                v.freq = freq;
                v.pitModeFreq = pit;
            },
            |t| vtx_table(t, [0; 5], [25, 200, 400, 600]),
        );
        let table = VtxTable::new(cfg.get::<VtxTableConfig>());
        // C hat beim Start `vtxInit` ausgeführt; die Einstellungen davor standen in `cfg`.
        let before = settings_bytes(cfg.get::<VtxSettingsConfig>());
        let c_after: [u8; 12] = fc.read("vtxSettingsConfig_System");

        let mut rust_cfg = settings_from_bytes(&before);
        let updated = init_settings(&mut rust_cfg, &table);
        assert_eq!(
            settings_bytes(&rust_cfg),
            c_after,
            "band={band} channel={channel} power={power} freq={freq} pit={pit}: Einstellungen"
        );
        // C speichert genau dann, wenn es etwas geändert hat.
        assert_eq!(
            updated,
            c_after != before,
            "band={band} channel={channel} power={power} freq={freq} pit={pit}: Speicherflag"
        );
    }
}
