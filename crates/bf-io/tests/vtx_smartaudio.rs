// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des SmartAudio-Treibers mit dem C-Original.
//!
//! Ein nachgebauter Videosender (Version 1, 2 oder 2.1) nimmt die gesendeten
//! Befehle entgegen und antwortet manchmal gar nicht, mit falscher Prüfsumme,
//! falscher Länge oder mit Störbytes davor. Dieselben Antwortbytes gehen an
//! beide Seiten. Nach jedem Durchgang müssen gesendete Bytes, Baudrate,
//! Zähler (`saStat`) und alle Geräteabfragen (`vtxSAGet…`) übereinstimmen.
//!
//! Das Gerät meldet nur Werte bis 48 (dBm-Stufen, Leistung, Modus), damit die
//! mW-Umrechnung `powf(10, stufe/10)` in C definiert bleibt.
mod common;

use std::ffi::c_void;
use std::time::Instant;

use bf_common::sbuf::Writer;
use bf_config::gen_pg::VtxTableConfig;
use bf_io::data::FlightData;
use bf_io::vtx::smartaudio::SmartAudio;
use bf_io::vtx::table::VtxTable;
use bf_io::vtx::{VtxDevice, VtxInput};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

use common::{apply, assert_bytes, boot_vtx, vtx_device, vtx_process, vtx_table, Pipe, PORT};

/// CRC8 wie im Treiber (C: src/main/io/vtx_smartaudio.c:154, `POLYGEN` 0xd5).
fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8; // start with 0 so first byte can be 'xored' in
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
const CMD_GET_SETTINGS: u8 = 1;
const CMD_SET_POWER: u8 = 2;
const CMD_SET_CHAN: u8 = 3;
const CMD_SET_FREQ: u8 = 4;
const CMD_SET_MODE: u8 = 5;

// Modusflags der GET-Seite (C: src/main/io/vtx_smartaudio.h:38-43)
const MODE_FREQ_BY_FREQ: u8 = 1;
const MODE_PITMODE: u8 = 2;
const MODE_IN_RANGE: u8 = 4;
const MODE_OUT_RANGE: u8 = 8;
const MODE_UNLOCK: u8 = 16;

/// Frequenzen der Testtabelle, wie `vtx_table` in `common`.
const FREQ: [[u16; 8]; 5] = [
    [5865, 5845, 5825, 5805, 5785, 5765, 5745, 5725],
    [5733, 5752, 5771, 5790, 5809, 5828, 5847, 5866],
    [5705, 5685, 5665, 0, 5885, 5905, 0, 0],
    [5740, 5760, 5780, 5800, 5820, 5840, 5860, 5880],
    [5658, 5695, 5732, 5769, 5806, 5843, 5880, 5917],
];

/// Nachweise, dass die Auslöser der eingebauten Fehler tatsächlich vorkamen.
/// Ohne sie wäre ein grüner Testlauf wirkungslos.
#[derive(Debug, Default)]
struct Coverage {
    sends: u32,
    set_chan: u32,
    set_power: u32,
    set_freq: u32,
    set_mode: u32,
    switch: u32,
    answers: u32,
    skips: u32,
    bad_crc: u32,
    bad_len: u32,
    len0: u32,
    interfer: u32,
    short_v3: u32,
    pit_only: u32,
    pit_off_v3: u32,
    baud_changed: bool,
    badpre_seen: bool,
    badlen_seen: bool,
    crc_seen: bool,
    ready_seen: bool,
    power_index_seen: bool,
    pit_status_seen: bool,
    orfreq_seen: bool,
    v2_levels_seen: bool,
    v3_levels_seen: bool,
}

/// Nachgebauter Videosender mit SmartAudio 1, 2 oder 2.1.
///
/// Er beantwortet die Befehle des Flugcodes; die Antwortbytes gehen bytegleich
/// an die C- und die Rust-Seite. Damit die mW-Umrechnung in C definiert bleibt,
/// meldet er nur Werte bis 48. Rahmen sind immer vollständig (Längenbyte passt
/// zu den Daten), Störbytes enthalten kein `0xAA 0x55`, und jeder Batch endet
/// mit zwei Nullbytes: So steht der Empfänger beider Seiten am Batch-Ende
/// wieder am Rahmenanfang, und im Empfangspuffer landen hinter Position 9
/// niemals andere Bytes als gemeldete Stufen (<= 48) oder Nullen.
struct Device {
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
    /// Parser für den Befehlsstrom
    parse: Vec<u8>,
    last_setfreq: Option<u16>,
    getsettings_seen: bool,
}

impl Device {
    fn new(version: u8, powers: &[u16; 4], class: u8, rng: &mut Rng) -> Self {
        let channel = (rng.next_u32() % 40) as u8;
        let modes = [
            0,
            MODE_UNLOCK,
            MODE_PITMODE,
            MODE_PITMODE | MODE_IN_RANGE,
            MODE_PITMODE | MODE_OUT_RANGE,
            MODE_PITMODE | MODE_UNLOCK,
            MODE_FREQ_BY_FREQ,
            MODE_FREQ_BY_FREQ | MODE_UNLOCK,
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
            last_setfreq: None,
            getsettings_seen: false,
        }
    }

    /// Frequenz, die das Gerät in den Einstellungen meldet.
    fn reported_freq(&self) -> u16 {
        if self.mode & MODE_FREQ_BY_FREQ != 0 {
            self.freq
        } else {
            FREQ[usize::from(self.channel / 8)][usize::from(self.channel % 8)]
        }
    }

    /// Antwortrahmen: Präambel, Code, Länge, Daten, CRC über Code..Daten
    /// (C: `saReceiveFrame` prüft `CRC8(sa_rbuf, 2 + len)` ohne Präambel).
    fn frame(resp: u8, data: &[u8]) -> Vec<u8> {
        let mut frame = vec![0xAA, 0x55, resp, data.len() as u8];
        frame.extend_from_slice(data);
        let crc = crc8(&frame[2..]);
        frame.push(crc);
        frame
    }

    fn settings_frame(&self, short: bool) -> Vec<u8> {
        let freq = self.reported_freq();
        let (fhi, flo) = ((freq >> 8) as u8, freq as u8);
        match self.version {
            1 => Self::frame(0x01, &[self.channel, self.power, self.mode, fhi, flo]),
            2 => Self::frame(0x09, &[self.channel, self.power, self.mode, fhi, flo]),
            _ => {
                // Das erste Stufenbyte ist 0 und wird vom Flugcode übersprungen
                // (C: `buf[9 + i + 1]`); bei `short` fehlen die Stufen, es gelten
                // die alten Bytes dahinter (Vorgabe).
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
                if !short {
                    data.extend_from_slice(&self.levels[..usize::from(self.level_count)]);
                }
                Self::frame(0x11, &data)
            }
        }
    }

    fn set_power(&mut self, v: u8) {
        if self.version == 3 && v & 0x80 != 0 {
            let dbm = v & 0x7F;
            if dbm == 0 {
                // 0 dBm schaltet den Pit-Modus ein; gemeldet wird die bisherige
                // Leistung (C-Kommentar in `saProcessResponse`).
                self.mode |= MODE_PITMODE | MODE_IN_RANGE;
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
            // Befehls-CRC über Präambel, Befehl, Länge und Daten (C: `CRC8(buf, …)`)
            if crc8(&frame[..4 + len]) != frame[4 + len] {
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
            CMD_GET_SETTINGS => {
                self.getsettings_seen = true;
                if self.mode & MODE_PITMODE != 0
                    && self.mode & (MODE_IN_RANGE | MODE_OUT_RANGE) == 0
                {
                    cov.pit_only += 1;
                }
                let short = self.version == 3 && self.class == 2 && rng.next_u32() % 100 < 8;
                if short {
                    cov.short_v3 += 1;
                }
                Some(self.settings_frame(short))
            }
            CMD_SET_POWER => {
                cov.set_power += 1;
                self.set_power(first);
                Some(Self::frame(0x02, &[first]))
            }
            CMD_SET_CHAN => {
                cov.set_chan += 1;
                self.channel = first % 40;
                self.mode &= !MODE_FREQ_BY_FREQ;
                Some(Self::frame(0x03, &[first]))
            }
            CMD_SET_FREQ => {
                cov.set_freq += 1;
                let f = u16::from(first) << 8 | u16::from(data.get(1).copied().unwrap_or(0));
                let answered = if f & 0x4000 != 0 {
                    self.pitfreq | 0x4000 // GETPIT
                } else if f & 0x8000 != 0 {
                    self.pitfreq = f & 0x3FFF; // SETPIT
                    self.pitfreq | 0x8000
                } else {
                    // Umschalt-Frequenz des Flugcodes: SET_FREQ, GET_SETTINGS,
                    // SET_FREQ um 1 daneben (C: Workaround in `saSetFreq`).
                    if self.getsettings_seen
                        && self
                            .last_setfreq
                            .is_some_and(|p| (i32::from(p) - i32::from(f)).abs() == 1)
                    {
                        cov.switch += 1;
                    }
                    self.last_setfreq = Some(f);
                    self.getsettings_seen = false;
                    self.freq = f;
                    self.mode |= MODE_FREQ_BY_FREQ;
                    f
                };
                Some(Self::frame(
                    0x04,
                    &[(answered >> 8) as u8, answered as u8, 0x00],
                ))
            }
            CMD_SET_MODE => {
                cov.set_mode += 1;
                let m = first;
                if m & 4 != 0 {
                    self.mode &= !(MODE_PITMODE | MODE_IN_RANGE | MODE_OUT_RANGE);
                }
                if m & 1 != 0 {
                    self.mode |= MODE_PITMODE | MODE_IN_RANGE;
                }
                if m & 2 != 0 {
                    self.mode |= MODE_PITMODE | MODE_OUT_RANGE;
                }
                if m & 8 != 0 {
                    self.mode |= MODE_UNLOCK;
                } else {
                    self.mode &= !MODE_UNLOCK;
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
                    // falsche Prüfsumme
                    cov.bad_crc += 1;
                    let n = frame.len();
                    frame[n - 1] ^= 0xFF;
                }
                20..=23 => {
                    // falsche Länge: zu groß, der Rahmen bricht nach dem Längenbyte ab
                    cov.bad_len += 1;
                    frame.truncate(4);
                    frame[3] = 20 + (rng.next_u32() % 6) as u8;
                }
                24..=26 => {
                    // Länge 0
                    cov.len0 += 1;
                    frame.truncate(3);
                    frame.push(0);
                    let crc = crc8(&frame[2..]);
                    frame.push(crc);
                }
                _ => {}
            }
            if rng.next_u32() % 100 < 20 {
                // Störbytes davor: 0x00..=0x30 (kein 0xAA, kein 0x55), gelegentlich
                // ein Paar 0xAA 0x00 für den badpre-Zähler.
                cov.interfer += 1;
                for _ in 0..rng.next_u32() % 3 {
                    out.push((rng.next_u32() % 0x31) as u8);
                }
                if rng.next_u32().is_multiple_of(4) {
                    out.extend_from_slice(&[0xAA, 0x00]);
                }
            }
        }
        cov.answers += 1;
        out.extend_from_slice(&frame);
    }
}

/// `sbuf_t`: Schreibstelle und Ende. C: src/main/common/streambuf.h:29
#[repr(C)]
struct CSbuf {
    ptr: *mut u8,
    end: *mut u8,
}

/// C: `smartAudioDevice_t` (src/main/io/vtx_smartaudio.h:72-80)
#[repr(C)]
#[derive(Clone, Copy)]
struct CSdevice {
    version: i8,
    channel: i8,
    power: i8,
    mode: i8,
    freq: u16,
    orfreq: u16,
    will_boot: bool,
}

/// C-Funktionen des SmartAudio-Moduls an einem gebooteten Flugcode.
struct CSide {
    dev: *mut c_void,
    is_ready: extern "C" fn(*const c_void) -> bool,
    kind: extern "C" fn(*const c_void) -> u32,
    get_bc: extern "C" fn(*const c_void, *mut u8, *mut u8) -> bool,
    get_pi: extern "C" fn(*const c_void, *mut u8) -> bool,
    get_f: extern "C" fn(*const c_void, *mut u16) -> bool,
    get_s: extern "C" fn(*const c_void, *mut u32) -> bool,
    get_pl: extern "C" fn(*const c_void, *mut u16, *mut u16) -> u8,
    serialize: extern "C" fn(*const c_void, *mut CSbuf),
    set_bc: extern "C" fn(*mut c_void, u8, u8),
    set_pi: extern "C" fn(*mut c_void, u8),
    set_pm: extern "C" fn(*mut c_void, u8),
    set_f: extern "C" fn(*mut c_void, u16),
}

impl CSide {
    fn new(fc: &Fc) -> Self {
        // SAFETY: Signaturen aus src/main/io/vtx_smartaudio.c; die statischen
        // Funktionen löst das Orakel über seine Symboltabelle auf.
        unsafe {
            Self {
                dev: vtx_device(fc),
                is_ready: fc.func("vtxSAIsReady"),
                kind: fc.func("vtxSAGetDeviceType"),
                get_bc: fc.func("vtxSAGetBandAndChannel"),
                get_pi: fc.func("vtxSAGetPowerIndex"),
                get_f: fc.func("vtxSAGetFreq"),
                get_s: fc.func("vtxSAGetStatus"),
                get_pl: fc.func("vtxSAGetPowerLevels"),
                serialize: fc.func("vtxSASerializeCustomDeviceStatus"),
                set_bc: fc.func("vtxSASetBandAndChannel"),
                set_pi: fc.func("vtxSASetPowerByIndex"),
                set_pm: fc.func("vtxSASetPitMode"),
                set_f: fc.func("vtxSASetFreq"),
            }
        }
    }
}

/// Vergleicht nach einem Durchgang Baudrate, Zähler und alle Geräteabfragen.
fn compare(fc: &Fc, c: &CSide, sa: &SmartAudio, table: &VtxTable, ctx: &str, cov: &mut Coverage) {
    let c_baud = fc.uart_settings(PORT).map(|s| s.0);
    assert_eq!(c_baud, Some(sa.baud()), "{ctx}: Baudrate");
    cov.baud_changed |= sa.baud() != 4800;

    let c_stat: [u16; 7] = fc.read("saStat");
    assert_eq!(c_stat, sa.stats(), "{ctx}: saStat");
    cov.badpre_seen |= c_stat[2] > 0;
    cov.badlen_seen |= c_stat[3] > 0;
    cov.crc_seen |= c_stat[4] > 0;

    assert_eq!((c.is_ready)(c.dev), sa.is_ready(), "{ctx}: isReady");
    assert_eq!((c.kind)(c.dev), u32::from(sa.kind()), "{ctx}: Geraetetyp");
    cov.ready_seen |= sa.is_ready();

    let (mut band, mut channel) = (0u8, 0u8);
    let ok = (c.get_bc)(c.dev, &mut band, &mut channel);
    assert_eq!(
        ok.then_some((band, channel)),
        sa.band_and_channel(table),
        "{ctx}: Band/Kanal"
    );

    let mut index = 0u8;
    let ok = (c.get_pi)(c.dev, &mut index);
    assert_eq!(
        ok.then_some(index),
        sa.power_index(table),
        "{ctx}: Leistungsindex"
    );
    cov.power_index_seen |= ok && index > 0;

    let mut freq = 0u16;
    let ok = (c.get_f)(c.dev, &mut freq);
    assert_eq!(ok.then_some(freq), sa.frequency(table), "{ctx}: Frequenz");

    let mut status = 0u32;
    let ok = (c.get_s)(c.dev, &mut status);
    assert_eq!(ok.then_some(status), sa.status(), "{ctx}: Status");
    cov.pit_status_seen |= ok && status & 1 != 0;

    let (mut c_levels, mut c_powers) = ([0u16; 8], [0u16; 8]);
    let c_count = (c.get_pl)(c.dev, c_levels.as_mut_ptr(), c_powers.as_mut_ptr());
    let (mut r_levels, mut r_powers) = ([0u16; 8], [0u16; 8]);
    let r_count = sa.power_levels(&mut r_levels, &mut r_powers);
    assert_eq!(
        (c_count, &c_levels, &c_powers),
        (r_count, &r_levels, &r_powers),
        "{ctx}: Leistungsstufen"
    );

    let dev: CSdevice = fc.read("saDevice");
    cov.v2_levels_seen |= dev.version == 2 && c_count > 0;
    cov.v3_levels_seen |= dev.version == 3 && c_count > 0;
    cov.orfreq_seen |= dev.orfreq != 0;

    // Eigene Statusbytes (C: `vtxSASerializeCustomDeviceStatus`)
    let mut c_buf = [0u8; 16];
    let mut sbuf = CSbuf {
        ptr: c_buf.as_mut_ptr(),
        // SAFETY: `end` zeigt hinter den Puffer, wie `sbufInit` es setzt.
        end: unsafe { c_buf.as_mut_ptr().add(c_buf.len()) },
    };
    (c.serialize)(c.dev, &mut sbuf);
    // SAFETY: `ptr` steht innerhalb des Puffers, den die C-Seite beschrieben hat.
    let c_len = unsafe { sbuf.ptr.offset_from(c_buf.as_ptr()) } as usize;
    assert!(
        c_len <= c_buf.len(),
        "{ctx}: C hat über den Statuspuffer hinaus geschrieben"
    );
    let mut r_buf = [0u8; 16];
    let mut writer = Writer::new(&mut r_buf);
    sa.custom_status(&mut writer);
    assert!(!writer.overflow(), "{ctx}: Statuspuffer übergelaufen");
    assert_bytes(
        writer.as_slice(),
        &c_buf[..c_len],
        &format!("{ctx}: Statusbytes"),
    );
}

/// Frequenzwahl: oft die aktuell gemeldete (löst die Umschalt-Frequenz aus),
/// manchmal Grenzwerte, sonst zufällig.
fn pick_freq(device: &Device, rng: &mut Rng) -> u16 {
    match rng.next_u32() % 10 {
        0..=3 => device.reported_freq(),
        4 => [0, 4999, 5000, 5999, 6000, u16::MAX][(rng.next_u32() % 6) as usize],
        _ => 5000 + (rng.next_u32() % 1000) as u16,
    }
}

/// Setzt zufällig Band/Kanal, Leistung, Pit-Modus oder Frequenz auf beiden Seiten.
fn random_setter(c: &CSide, sa: &mut SmartAudio, table: &VtxTable, device: &Device, rng: &mut Rng) {
    match rng.next_u32() % 4 {
        0 => {
            let (band, channel) = ((rng.next_u32() % 10) as u8, (rng.next_u32() % 10) as u8);
            (c.set_bc)(c.dev, band, channel);
            sa.set_band_and_channel(table, band, channel);
        }
        1 => {
            let index = (rng.next_u32() % 10) as u8;
            (c.set_pi)(c.dev, index);
            sa.set_power_by_index(table, index);
        }
        2 => {
            let on = (rng.next_u32() % 3) as u8;
            (c.set_pm)(c.dev, on);
            sa.set_pit_mode(on);
        }
        _ => {
            let freq = pick_freq(device, rng);
            (c.set_f)(c.dev, freq);
            sa.set_frequency(freq);
        }
    }
}

#[test]
fn probe() {
    let (fc, cfg) = boot_vtx(3, |t| vtx_table(t, [1; 5], [14, 20, 27, 30]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let dev = vtx_device(&fc);

    // Symbole auflösen
    unsafe {
        let is_ready: extern "C" fn(*const c_void) -> bool = fc.func("vtxSAIsReady");
        let device_type: extern "C" fn(*const c_void) -> u8 = fc.func("vtxSAGetDeviceType");
        let get_bc: extern "C" fn(*const c_void, *mut u8, *mut u8) -> bool =
            fc.func("vtxSAGetBandAndChannel");
        let get_pi: extern "C" fn(*const c_void, *mut u8) -> bool = fc.func("vtxSAGetPowerIndex");
        let get_f: extern "C" fn(*const c_void, *mut u16) -> bool = fc.func("vtxSAGetFreq");
        let get_s: extern "C" fn(*const c_void, *mut u32) -> bool = fc.func("vtxSAGetStatus");
        let get_pl: extern "C" fn(*const c_void, *mut u16, *mut u16) -> u8 =
            fc.func("vtxSAGetPowerLevels");
        let ser: extern "C" fn(*const c_void, *mut CSbuf) =
            fc.func("vtxSASerializeCustomDeviceStatus");

        println!("is_ready={} type={}", is_ready(dev), device_type(dev));
        let (mut b, mut c) = (0u8, 0u8);
        println!("get_bc={} {:?}", get_bc(dev, &mut b, &mut c), (b, c));
        let mut i = 0u8;
        println!("get_pi={} {}", get_pi(dev, &mut i), i);
        let mut f = 0u16;
        println!("get_f={} {}", get_f(dev, &mut f), f);
        let mut s = 0u32;
        println!("get_s={} {}", get_s(dev, &mut s), s);
        let mut levels = [0u16; 8];
        let mut powers = [0u16; 8];
        println!(
            "get_pl={}",
            get_pl(dev, levels.as_mut_ptr(), powers.as_mut_ptr())
        );
        let mut buf = [0u8; 16];
        let mut sbuf = CSbuf {
            ptr: buf.as_mut_ptr(),
            end: buf.as_mut_ptr().wrapping_add(buf.len()),
        };
        ser(dev, &mut sbuf);
        let n = sbuf.ptr.offset_from(buf.as_ptr()) as usize;
        println!("custom={:02x?}", &buf[..n]);
    }

    let stat: [u16; 7] = fc.read("saStat");
    println!("saStat={:?}", stat);
    let baud: u16 = fc.read("sa_smartbaud");
    println!("sa_smartbaud={}", baud);

    // Ein Durchgang auf beiden Seiten; die Setter davor auf beiden Seiten gespiegelt.
    let mut sa = SmartAudio::new();
    let mut pipe = Pipe::default();
    unsafe {
        let set_bc: extern "C" fn(*mut c_void, u8, u8) = fc.func("vtxSASetBandAndChannel");
        let set_pi: extern "C" fn(*mut c_void, u8) = fc.func("vtxSASetPowerByIndex");
        let set_pm: extern "C" fn(*mut c_void, u8) = fc.func("vtxSASetPitMode");
        let set_f: extern "C" fn(*mut c_void, u16) = fc.func("vtxSASetFreq");
        set_bc(dev, 2, 3);
        set_pi(dev, 2);
        set_pm(dev, 1);
        set_f(dev, 5800);
    }
    sa.set_band_and_channel(&table, 2, 3);
    sa.set_power_by_index(&table, 2);
    sa.set_pit_mode(1);
    sa.set_frequency(5800);
    let input = VtxInput {
        now_us: 1_000_000,
        now_ms: 1000,
        control_disabled: false,
        table: &table,
    };
    vtx_process(&fc, 1_000_000);
    sa.process(&input, &mut pipe);
    let c_sent = fc.serial_tx(PORT);
    let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
    println!("c_sent={:02x?} r_sent={:02x?}", c_sent, r_sent);
    assert_bytes(&r_sent, &c_sent, "erster Durchgang");
    println!(
        "baud c={:?} rust={} stats c={:?} rust={:?}",
        fc.uart_settings(PORT).map(|s| s.0),
        sa.baud(),
        fc.read::<[u16; 7]>("saStat"),
        sa.stats()
    );
    println!(
        "ready c={} rust={}",
        unsafe { fc.func::<extern "C" fn(*const c_void) -> bool>("vtxSAIsReady")(dev) },
        sa.is_ready()
    );

    // Boot-Dauer messen
    let start = Instant::now();
    for _ in 0..10 {
        let (fc2, _) = boot_vtx(3, |t| vtx_table(t, [1; 5], [14, 20, 27, 30]));
        vtx_process(&fc2, 1_000_000);
        fc2.serial_tx(PORT);
    }
    println!("10 Boots: {:?}", start.elapsed());
}

/// 300 Abläufe mit je 200 Durchgängen gegen das C-Original, für die
/// Geräteversionen 1, 2 und 2.1.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1220);
    let mut cov = Coverage::default();
    for run in 0..300u32 {
        let version = [1u8, 2, 3][(run % 3) as usize];
        // V2.1: Stufen in dBm; V1/V2: Legacy-Werte, die an das Gerät gehen
        let powers = if version == 3 {
            [14, 20, 27, 30]
        } else {
            [7, 16, 25, 40]
        };
        let (fc, cfg) = boot_vtx(3, |t| vtx_table(t, [1; 5], powers));
        let table = VtxTable::new(cfg.get::<VtxTableConfig>());
        let c = CSide::new(&fc);
        let mut sa = SmartAudio::new();
        let mut pipe = Pipe::default();
        // Jeder zehnte Lauf ein taubes Gerät (Autobaud muss verstellen), jeder
        // zehnte danach eines, das immer sauber antwortet (Zähler-Reset ohne
        // Baudänderung), sonst zufällige Übertragungsfehler.
        let class = match run % 10 {
            0 => 0,
            1 => 1,
            _ => 2,
        };
        let mut device = Device::new(version, &powers, class, &mut rng);
        let mut now_us = 1_000_000u32;
        for cycle in 0..200u32 {
            now_us += 1000 + (rng.next_u32() % 60) * 1000;
            if rng.next_u32().is_multiple_of(3) {
                random_setter(&c, &mut sa, &table, &device, &mut rng);
            }
            let dev: CSdevice = fc.read("saDevice");
            if cycle % 25 == 12 && dev.version == 3 && !dev.will_boot {
                // Pit-Modus bei V2.1 ausschalten, ohne dass das Gerät mit Pit bootet
                (c.set_pm)(c.dev, 0);
                sa.set_pit_mode(0);
                cov.pit_off_v3 += 1;
            }
            if cycle % 25 == 24
                && dev.version != 0
                && dev.mode as u8 & MODE_FREQ_BY_FREQ == 0
                && (5000..=5999).contains(&dev.freq)
            {
                // Gemeldete Frequenz im Kanalbetrieb setzen: löst den
                // Workaround mit der Umschalt-Frequenz in `saSetFreq` aus.
                (c.set_f)(c.dev, dev.freq);
                sa.set_frequency(dev.freq);
            }
            let ctx = format!("Lauf {run} (V{version}, Klasse {class}), Durchgang {cycle}");
            vtx_process(&fc, now_us);
            let input = VtxInput {
                now_us,
                now_ms: now_us / 1000,
                control_disabled: false,
                table: &table,
            };
            sa.process(&input, &mut pipe);
            let c_sent = fc.serial_tx(PORT);
            let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
            assert_bytes(&r_sent, &c_sent, &ctx);
            // Das Gerät antwortet; dieselben Bytes gehen an beide Seiten.
            let resp = device.handle(&c_sent, &mut rng, &mut cov);
            if !resp.is_empty() {
                assert!(fc.serial_rx(PORT, &resp), "{ctx}: UART3 nicht offen");
                pipe.rx.extend(resp.iter().copied());
            }
            compare(&fc, &c, &sa, &table, &ctx, &mut cov);
        }
    }
    // Jeder eingebaute Fehler braucht einen Auslöser; diese Nachweise machen
    // den Testlauf aussagekräftig.
    assert!(cov.sends > 5000, "zu wenige Befehle: {}", cov.sends);
    assert!(cov.set_chan > 0, "SET_CHAN nie gesendet");
    assert!(cov.set_power > 0, "SET_POWER nie gesendet");
    assert!(cov.set_freq > 0, "SET_FREQ nie gesendet");
    assert!(cov.set_mode > 0, "SET_MODE nie gesendet");
    assert!(cov.switch > 0, "Umschalt-Frequenz nie ausgelöst");
    assert!(cov.answers > 1000, "zu wenige Antworten: {}", cov.answers);
    assert!(cov.skips > 0, "nie blieb eine Antwort aus");
    assert!(cov.bad_crc > 0, "nie eine falsche Prüfsumme");
    assert!(cov.bad_len > 0, "nie eine falsche Länge");
    assert!(cov.len0 > 0, "nie eine Länge 0");
    assert!(cov.interfer > 0, "nie Störbytes davor");
    assert!(cov.short_v3 > 0, "nie eine kurze V2.1-Antwort");
    assert!(cov.pit_only > 0, "nie Pit-Modus ohne Pir/Pör gemeldet");
    assert!(cov.pit_off_v3 > 0, "nie Pit-Aus bei V2.1 ohne Boot-Pit");
    assert!(cov.baud_changed, "Autobaud hat nie die Baudrate geändert");
    assert!(cov.badpre_seen, "badpre nie gezählt");
    assert!(cov.badlen_seen, "badlen nie gezählt");
    assert!(cov.crc_seen, "crc nie gezählt");
    assert!(cov.ready_seen, "Gerät nie bereit");
    assert!(cov.power_index_seen, "Leistungsindex nie gefunden");
    assert!(cov.pit_status_seen, "Pit-Status nie gemeldet");
    assert!(cov.orfreq_seen, "Pit-Frequenz nie übernommen");
    assert!(cov.v2_levels_seen, "V2-Leistungsstufen nie abgefragt");
    assert!(cov.v3_levels_seen, "V2.1-Leistungsstufen nie abgefragt");
}

/// BOXVTXCONTROLDISABLE (Bit 42): Bei gesperrter Steuerung darf nichts
/// gesendet werden; nach dem Freischalten müssen beide Seiten wieder
/// übereinstimmen.
#[test]
fn control_disabled() {
    let (fc, cfg) = boot_vtx(3, |t| vtx_table(t, [1; 5], [14, 20, 27, 30]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let c = CSide::new(&fc);
    let mut sa = SmartAudio::new();
    let mut pipe = Pipe::default();
    let mut rng = Rng::new(42);
    let mut cov = Coverage::default();
    let mut device = Device::new(2, &[14, 20, 27, 30], 1, &mut rng);
    let mut now_us = 1_000_000u32;

    let d = FlightData {
        boxes: 1 << 42,
        throttle_low: 1,
        motor_count: 4,
        rc_data: [-1.0; 18],
        ..Default::default()
    };
    apply(&fc, &d);
    // SAFETY: Signatur aus src/main/fc/rc_modes.h.
    assert!(
        unsafe { fc.func::<extern "C" fn(u32) -> bool>("IS_RC_MODE_ACTIVE") }(42),
        "Box 42 ist in C nicht aktiv"
    );

    for cycle in 0..100u32 {
        now_us += 1000 + (rng.next_u32() % 60) * 1000;
        if rng.next_u32().is_multiple_of(3) {
            random_setter(&c, &mut sa, &table, &device, &mut rng);
        }
        let ctx = format!("gesperrt, Durchgang {cycle}");
        vtx_process(&fc, now_us);
        let input = VtxInput {
            now_us,
            now_ms: now_us / 1000,
            control_disabled: true,
            table: &table,
        };
        sa.process(&input, &mut pipe);
        let c_sent = fc.serial_tx(PORT);
        let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
        assert!(
            c_sent.is_empty(),
            "{ctx}: C sendet bei gesperrter Steuerung: {c_sent:02x?}"
        );
        assert!(
            r_sent.is_empty(),
            "{ctx}: Rust sendet bei gesperrter Steuerung: {r_sent:02x?}"
        );
        let resp = device.handle(&c_sent, &mut rng, &mut cov);
        if !resp.is_empty() {
            assert!(fc.serial_rx(PORT, &resp), "{ctx}: UART3 nicht offen");
            pipe.rx.extend(resp.iter().copied());
        }
        compare(&fc, &c, &sa, &table, &ctx, &mut cov);
    }

    // Box ausschalten: beide Seiten müssen wieder gleich senden.
    let d = FlightData { boxes: 0, ..d };
    apply(&fc, &d);
    // SAFETY: wie oben.
    assert!(!unsafe {
        fc.func::<extern "C" fn(u32) -> bool>("IS_RC_MODE_ACTIVE")
    }(42));
    for cycle in 0..100u32 {
        now_us += 1000 + (rng.next_u32() % 60) * 1000;
        if rng.next_u32().is_multiple_of(3) {
            random_setter(&c, &mut sa, &table, &device, &mut rng);
        }
        let ctx = format!("wieder frei, Durchgang {cycle}");
        vtx_process(&fc, now_us);
        let input = VtxInput {
            now_us,
            now_ms: now_us / 1000,
            control_disabled: false,
            table: &table,
        };
        sa.process(&input, &mut pipe);
        let c_sent = fc.serial_tx(PORT);
        let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
        assert_bytes(&r_sent, &c_sent, &ctx);
        let resp = device.handle(&c_sent, &mut rng, &mut cov);
        if !resp.is_empty() {
            assert!(fc.serial_rx(PORT, &resp), "{ctx}: UART3 nicht offen");
            pipe.rx.extend(resp.iter().copied());
        }
        compare(&fc, &c, &sa, &table, &ctx, &mut cov);
    }
    assert!(cov.ready_seen, "nach dem Freischalten nie bereit");
    assert!(cov.answers > 0, "nach dem Freischalten nie eine Antwort");
}

/// Befehlsrahmen SET_FREQ, wie `saSetFreq` ihn aufbaut (C: src/main/io/vtx_smartaudio.c:632).
fn setfreq_frame(freq: u16) -> Vec<u8> {
    let mut frame = vec![0xAA, 0x55, 0x09, 0x02, (freq >> 8) as u8, freq as u8];
    let crc = crc8(&frame);
    frame.push(crc);
    frame
}

/// Ein Durchgang der Gegenprüfung: die Bytes kommen vor dem Durchgang an, danach
/// laufen beide Seiten mit derselben Zeit. Gesendete Bytes und alle Abfragen
/// müssen übereinstimmen; geliefert werden die gesendeten Bytes.
#[allow(clippy::too_many_arguments)]
fn review_cycle(
    fc: &Fc,
    c: &CSide,
    sa: &mut SmartAudio,
    pipe: &mut Pipe,
    table: &VtxTable,
    now_us: u32,
    rx: &[u8],
    control_disabled: bool,
    ctx: &str,
    cov: &mut Coverage,
) -> Vec<u8> {
    if !rx.is_empty() {
        assert!(fc.serial_rx(PORT, rx), "{ctx}: UART3 nicht offen");
        pipe.rx.extend(rx.iter().copied());
    }
    vtx_process(fc, now_us);
    let input = VtxInput {
        now_us,
        now_ms: now_us / 1000,
        control_disabled,
        table,
    };
    sa.process(&input, pipe);
    let c_sent = fc.serial_tx(PORT);
    let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
    assert_bytes(&r_sent, &c_sent, ctx);
    compare(fc, c, sa, table, ctx, cov);
    r_sent
}

/// Gegenprüfung T-5220: Pfade, die der Zufallstest `matches_c` nicht erreicht:
/// unbekannter Antwortcode, zu kurze Einstellungs- und SET_FREQ-Antworten, V2.1
/// mit teilweise fehlenden Stufen (alte Bytes dahinter), Empfang bei gesperrter
/// Steuerung, volle Warteschlange mit der Zeigersemantik der C-Puffer, Antwort
/// ohne offenen Befehl und falsche CRC bei geradem und ungeradem Code. Die
/// Assertions auf Zähler und Rahmen belegen, dass jeder Pfad wirklich
/// durchlaufen wurde.
#[test]
fn review_uncovered_paths() {
    let (fc, cfg) = boot_vtx(3, |t| vtx_table(t, [1; 5], [14, 20, 27, 30]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let c = CSide::new(&fc);
    let mut sa = SmartAudio::new();
    let mut pipe = Pipe::default();
    let mut cov = Coverage::default();
    let mut now_us = 1_000_000u32;

    // V2.1-Einstellungen mit vollen Stufen: Kanal, Leistung, Modus, Frequenz,
    // dBm, Stufenzahl, übersprungenes Byte, Stufen (alle <= 48, in C definiert).
    let mut v3_data = vec![9u8, 20, 0x00, 0x16, 0xA8, 27, 8, 0x00];
    v3_data.extend_from_slice(&[10, 20, 30, 40, 14, 20, 27, 30]);
    let v3_full = Device::frame(0x11, &v3_data);

    // Start: GET_SETTINGS geht heraus.
    now_us += 200_000;
    let sent = review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &[],
        false,
        "Start",
        &mut cov,
    );
    assert_eq!(
        sent,
        vec![0xAA, 0x55, 0x03, 0x00, 0x9F],
        "Start: GET_SETTINGS"
    );

    // V2-Antwort: Kanal 9, Leistung 20, Kanalbetrieb, 5800 MHz; danach GETPIT.
    let v2_settings = Device::frame(0x09, &[9, 20, 0x00, 0x16, 0xA8]);
    now_us += 200_000;
    let sent = review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &v2_settings,
        false,
        "V2-Einstellungen",
        &mut cov,
    );
    assert_eq!(sent, setfreq_frame(0x4000), "V2-Einstellungen: GETPIT");

    // Antwort auf GETPIT mit Pit-Frequenz 5300 MHz; die Initialisierung ist fertig.
    let getpit = Device::frame(0x04, &[0x54, 0xBC, 0x00]);
    now_us += 200_000;
    let sent = review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &getpit,
        false,
        "GETPIT-Antwort",
        &mut cov,
    );
    assert_eq!(
        sent,
        vec![0xAA, 0x55, 0x03, 0x00, 0x9F],
        "GETPIT-Antwort: Polling"
    );

    // Unbekannter Antwortcode 0x07 mit gültiger CRC: badcode und ooopresp zählen,
    // der offene Befehl bleibt bestehen und wird wiederholt.
    let vorher = sa.stats();
    let unknown = Device::frame(0x07, &[0x00]);
    now_us += 200_000;
    review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &unknown,
        false,
        "unbekannter Code",
        &mut cov,
    );
    let nachher = sa.stats();
    assert_eq!(nachher[6], vorher[6] + 1, "badcode nicht gezählt");
    assert_eq!(nachher[5], vorher[5] + 1, "ooopresp nicht gezählt");

    // Zu kurze V2-Antwort (3 Datenbytes, len < 7): der Gerätezustand bleibt
    // unverändert, der offene GET_SETTINGS gilt durch die V2-Sonderregel als
    // beantwortet (kein ooopresp).
    let vorher = sa.stats();
    let short_settings = Device::frame(0x09, &[9, 20, 0x00]);
    now_us += 200_000;
    review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &short_settings,
        false,
        "kurze Einstellungen",
        &mut cov,
    );
    let nachher = sa.stats();
    assert_eq!(
        nachher[1],
        vorher[1] + 1,
        "pktrcvd bei kurzen Einstellungen"
    );
    assert_eq!(nachher[5], vorher[5], "ooopresp bei der V2-Sonderregel");
    let (mut levels, mut powers) = ([0u16; 8], [0u16; 8]);
    assert_eq!(
        sa.power_levels(&mut levels, &mut powers),
        8,
        "Stufenzahl verändert"
    );
    assert_eq!(levels, [1; 8], "Stufen bei kurzen Einstellungen verändert");

    // Zu kurze SET_FREQ-Antwort (2 Datenbytes, len < 5): Frequenz und Pit-Frequenz
    // bleiben unverändert, ooopresp zählt den unerwarteten Code.
    let vorher = sa.stats();
    let short_setfreq = Device::frame(0x04, &[0x16, 0xA8]);
    now_us += 200_000;
    review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &short_setfreq,
        false,
        "kurze SET_FREQ-Antwort",
        &mut cov,
    );
    let nachher = sa.stats();
    assert_eq!(
        nachher[5],
        vorher[5] + 1,
        "ooopresp bei kurzer SET_FREQ-Antwort"
    );
    let mut status_buf = [0u8; 16];
    let mut writer = Writer::new(&mut status_buf);
    sa.custom_status(&mut writer);
    assert_eq!(
        writer.as_slice(),
        &[5, 2, 0, 0xBC, 0x14, 0],
        "Pit-Frequenz nach kurzer SET_FREQ-Antwort"
    );

    // V2.1-Antwort mit allen acht Stufen.
    now_us += 200_000;
    review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &v3_full,
        false,
        "V2.1 vollständig",
        &mut cov,
    );
    let (mut levels, mut powers) = ([0u16; 8], [0u16; 8]);
    assert_eq!(
        sa.power_levels(&mut levels, &mut powers),
        8,
        "V2.1-Stufenzahl"
    );
    assert_eq!(levels, [10, 20, 30, 40, 14, 20, 27, 30], "V2.1-Stufen");

    // V2.1-Antwort, die acht Stufen ankündigt, aber nur zwei sendet: dahinter
    // gelten die alten Bytes des Empfangspuffers (Vorgabe).
    let mut v3p_data = vec![9u8, 20, 0x00, 0x16, 0xA8, 27, 8, 0x00];
    v3p_data.extend_from_slice(&[5, 6]);
    let v3_partial = Device::frame(0x11, &v3p_data);
    now_us += 200_000;
    review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &v3_partial,
        false,
        "V2.1 teilweise",
        &mut cov,
    );
    let (mut levels, mut powers) = ([0u16; 8], [0u16; 8]);
    assert_eq!(
        sa.power_levels(&mut levels, &mut powers),
        8,
        "V2.1-Stufenzahl teilweise"
    );
    assert_eq!(
        levels,
        [5, 6, 30, 40, 14, 20, 27, 30],
        "alte Bytes hinter der kurzen V2.1-Antwort"
    );

    // Empfang bei gesperrter Steuerung (BOXVTXCONTROLDISABLE): der Rahmen wird
    // gezählt, aber nicht ausgewertet; gesendet wird nichts.
    let d = FlightData {
        boxes: 1 << 42,
        throttle_low: 1,
        motor_count: 4,
        rc_data: [-1.0; 18],
        ..Default::default()
    };
    apply(&fc, &d);
    // SAFETY: Signatur aus src/main/fc/rc_modes.h.
    assert!(
        unsafe { fc.func::<extern "C" fn(u32) -> bool>("IS_RC_MODE_ACTIVE") }(42),
        "Box 42 ist in C nicht aktiv"
    );
    let vorher = sa.stats();
    now_us += 200_000;
    let sent = review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &v3_full,
        true,
        "gesperrt: Empfang",
        &mut cov,
    );
    assert!(sent.is_empty(), "bei gesperrter Steuerung gesendet");
    let nachher = sa.stats();
    assert_eq!(
        nachher[1],
        vorher[1] + 1,
        "pktrcvd bei gesperrter Steuerung"
    );
    assert_eq!(nachher[0], vorher[0], "pktsent bei gesperrter Steuerung");
    let (mut levels, mut powers) = ([0u16; 8], [0u16; 8]);
    sa.power_levels(&mut levels, &mut powers);
    assert_eq!(
        levels,
        [5, 6, 30, 40, 14, 20, 27, 30],
        "Zustand bei gesperrter Steuerung"
    );

    // Steuersperre aufheben.
    let d = FlightData { boxes: 0, ..d };
    apply(&fc, &d);
    // SAFETY: wie oben.
    assert!(!unsafe {
        fc.func::<extern "C" fn(u32) -> bool>("IS_RC_MODE_ACTIVE")
    }(42));
    now_us += 200_000;
    review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &[],
        false,
        "wieder frei",
        &mut cov,
    );

    // Volle Warteschlange: zwölf Frequenzen ohne Durchgang dazwischen. Die
    // Schlange fasst fünf Einträge, der Rest wird verworfen. Wie in C zeigen
    // alle Einträge auf denselben Puffer; gesendet wird der zuletzt
    // geschriebene Wert (5110 MHz).
    for i in 0..12u16 {
        let freq = 5000 + i * 10;
        (c.set_f)(c.dev, freq);
        sa.set_frequency(freq);
    }
    let erwartet = setfreq_frame(5110);
    for schritt in 1..=5u32 {
        // Die Antwort räumt den offenen Befehl aus, damit die Schlange
        // weiterläuft; im ersten Durchgang die V2.1-Sonderregel.
        let rx = if schritt == 1 {
            v3_full.clone()
        } else {
            Device::frame(0x04, &[0x13, 0x8E, 0x00])
        };
        now_us += 200_000;
        let sent = review_cycle(
            &fc,
            &c,
            &mut sa,
            &mut pipe,
            &table,
            now_us,
            &rx,
            false,
            &format!("Schlange {schritt}"),
            &mut cov,
        );
        assert_eq!(sent, erwartet, "Schlange {schritt}: Rahmen");
    }

    // Sechster Durchgang: die Schlange ist leer, es geht GET_SETTINGS heraus.
    now_us += 200_000;
    let sent = review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &Device::frame(0x04, &[0x13, 0x8E, 0x00]),
        false,
        "Schlange leer",
        &mut cov,
    );
    assert_eq!(
        sent,
        vec![0xAA, 0x55, 0x03, 0x00, 0x9F],
        "GET_SETTINGS nach der Schlange"
    );

    // Lange Pause: der offene GET_SETTINGS wird durch eine V2.1-Antwort
    // beantwortet, das Polling-Fenster ist abgelaufen, es geht nichts heraus.
    now_us += 1_500_000;
    let sent = review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &v3_full,
        false,
        "lange Pause",
        &mut cov,
    );
    assert!(sent.is_empty(), "Polling nach abgelaufenem Fenster");

    // Antwort ohne offenen Befehl: ooopresp zählt, gesendet wird nichts.
    let vorher = sa.stats();
    now_us += 200_000;
    let sent = review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &Device::frame(0x02, &[0x05]),
        false,
        "Antwort ohne Befehl",
        &mut cov,
    );
    assert!(sent.is_empty(), "unerwartete Antwort löst kein Senden aus");
    let nachher = sa.stats();
    assert_eq!(
        nachher[5],
        vorher[5] + 1,
        "ooopresp bei Antwort ohne Befehl"
    );
    assert_eq!(nachher[1], vorher[1] + 1, "pktrcvd bei Antwort ohne Befehl");

    // Falsche CRC bei geradem Antwortcode: crc zählt, pktrcvd nicht.
    let vorher = sa.stats();
    let mut bad_crc_even = Device::frame(0x02, &[0x05]);
    let n = bad_crc_even.len();
    bad_crc_even[n - 1] ^= 0xFF;
    now_us += 200_000;
    review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &bad_crc_even,
        false,
        "falsche CRC gerade",
        &mut cov,
    );
    let nachher = sa.stats();
    assert_eq!(nachher[4], vorher[4] + 1, "crc nicht gezählt");
    assert_eq!(nachher[1], vorher[1], "pktrcvd bei falscher CRC");

    // Falsche CRC bei ungeradem Antwortcode: Befehls-Echo, kein Zähler.
    let vorher = sa.stats();
    let mut bad_crc_odd = Device::frame(0x03, &[0x01]);
    let n = bad_crc_odd.len();
    bad_crc_odd[n - 1] ^= 0xFF;
    now_us += 200_000;
    review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &bad_crc_odd,
        false,
        "falsche CRC ungerade",
        &mut cov,
    );
    assert_eq!(sa.stats(), vorher, "Zähler beim Befehls-Echo");

    // Ein Befehl ohne Antwort wird nach der Zeitüberschreitung wiederholt.
    (c.set_f)(c.dev, 5200);
    sa.set_frequency(5200);
    now_us += 200_000;
    let sent = review_cycle(
        &fc,
        &c,
        &mut sa,
        &mut pipe,
        &table,
        now_us,
        &[],
        false,
        "Befehl 5200",
        &mut cov,
    );
    assert_eq!(sent, setfreq_frame(5200), "SET_FREQ 5200");
    for schritt in 1..=3u32 {
        now_us += 200_000;
        let sent = review_cycle(
            &fc,
            &c,
            &mut sa,
            &mut pipe,
            &table,
            now_us,
            &[],
            false,
            &format!("Wiederholung {schritt}"),
            &mut cov,
        );
        assert_eq!(sent, setfreq_frame(5200), "Wiederholung {schritt}");
    }
}

/// Gegenprüfung T-5220: Autobaud an den Grenzen. Ein taubes Gerät antwortet
/// nie; die Baudrate läuft von 4800 in 50er-Schritten bis 4950, kehrt dort die
/// Richtung um, läuft bis 4800 und kehrt wieder um. Jeder Durchgang vergleicht
/// die Baudrate mit dem C-Original.
#[test]
fn review_autobaud_limits() {
    let (fc, cfg) = boot_vtx(3, |t| vtx_table(t, [1; 5], [14, 20, 27, 30]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let c = CSide::new(&fc);
    let mut sa = SmartAudio::new();
    let mut pipe = Pipe::default();
    let mut cov = Coverage::default();
    let mut now_us = 1_000_000u32;
    let mut baud_history = Vec::new();
    for schritt in 0..80u32 {
        now_us += 200_000;
        review_cycle(
            &fc,
            &c,
            &mut sa,
            &mut pipe,
            &table,
            now_us,
            &[],
            false,
            &format!("Autobaud {schritt}"),
            &mut cov,
        );
        baud_history.push(sa.baud());
    }
    // Beide Richtungsumkehrungen müssen vorgekommen sein.
    let (mut gesehen_max, mut runter, mut gesehen_min, mut rauf) = (false, false, false, false);
    for &b in &baud_history {
        if b == 4950 {
            gesehen_max = true;
        } else if gesehen_max && b < 4950 {
            runter = true;
        }
        if runter && b == 4800 {
            gesehen_min = true;
        } else if gesehen_min && b > 4800 {
            rauf = true;
        }
    }
    assert!(gesehen_max, "4950 nie erreicht: {baud_history:?}");
    assert!(runter, "kein Richtungswechsel bei 4950: {baud_history:?}");
    assert!(gesehen_min, "4800 nach 4950 nie erreicht: {baud_history:?}");
    assert!(rauf, "kein Richtungswechsel bei 4800: {baud_history:?}");
}
