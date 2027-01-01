// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des Tramp-Treibers mit dem C-Original.
//!
//! Ein nachgebauter Videosender nimmt die gesendeten Rahmen entgegen, beantwortet
//! `r`, `v` und `s` und übernimmt `F`, `P` und `I`. Manchmal bleibt eine Antwort
//! aus, die Prüfsumme stimmt nicht, es stehen Störbytes davor, die Frequenz ist 0
//! (gelesenes Echo der eigenen Anfrage) oder die Rennen-Sperre (Bit 0 der
//! Steuerung) ist gesetzt. Dieselben Antwortbytes gehen an beide Seiten. Nach
//! jedem Durchgang müssen gesendete Bytes, Zustand (`trampStatus`), Restversuche
//! (`trampRetryCount`) und alle Geräteabfragen (`vtxTrampGet…`) übereinstimmen.
mod common;

use std::ffi::c_void;

use bf_config::gen_pg::VtxTableConfig;
use bf_io::data::FlightData;
use bf_io::vtx::table::VtxTable;
use bf_io::vtx::tramp::Tramp;
use bf_io::vtx::{VtxDevice, VtxInput};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

use common::{apply, assert_bytes, boot_vtx, vtx_device, vtx_process, vtx_table, Pipe, PORT};

/// Prüfsumme wie im Treiber (C: src/main/io/vtx_tramp.c:143, `trampChecksum`).
fn checksum(frame: &[u8; 16]) -> u8 {
    frame[1..14].iter().fold(0u8, |sum, &b| sum.wrapping_add(b))
}

/// Nachweise, dass die Auslöser der eingebauten Fehler tatsächlich vorkamen.
/// Ohne sie wäre ein grüner Testlauf wirkungslos.
#[derive(Debug, Default)]
struct Coverage {
    sends: u32,
    query_r: u32,
    query_v: u32,
    query_s: u32,
    set_freq: u32,
    set_power: u32,
    set_pit: u32,
    answers: u32,
    skips: u32,
    bad_crc: u32,
    freq0: u32,
    interfer: u32,
    noise: u32,
    ready_seen: bool,
    power_index_seen: bool,
    pit_status_seen: bool,
    lock_seen: bool,
    temp_seen: bool,
    config_seen: bool,
    retry_low_seen: bool,
}

/// Nachgebauter Videosender mit IRC Tramp.
///
/// Er beantwortet die Anfragen des Flugcodes; die Antwortbytes gehen bytegleich
/// an die C- und die Rust-Seite. `I` kehrt die Polarität des Flugcodes um
/// (Protokoll: Parameter 0 = Pit-Modus an, 1 = aus), dadurch konvergieren die
/// Einstellungen. Rahmen sind immer vollständig (16 Byte, Prüfsumme an Stelle 14,
/// 0 an Stelle 15); Störbytes und Rauschrahmen verändern den Gerätezustand nicht.
struct Device {
    /// 0: antwortet nie (taub), 1: antwortet immer sauber, 2: zufällige Fehler
    class: u8,
    freq_min: u16,
    freq_max: u16,
    power_max: u16,
    freq: u16,
    power: u16,
    act_power: u16,
    pit_mode: u8,
    /// Bit 0: Rennen-Sperre, andere Bits ohne Bedeutung
    control_mode: u8,
    temp: i16,
    /// Parser für den Befehlsstrom
    parse: Vec<u8>,
}

impl Device {
    fn new(class: u8, powers: &[u16; 4], rng: &mut Rng) -> Self {
        let freq_min = 5000 + (rng.next_u32() % 200) as u16;
        let freq_max = 5600 + (rng.next_u32() % 399) as u16;
        // Startwerte manchmal ausserhalb der eigenen Grenzen, damit der
        // Flugcode nachregeln muss
        let freq = if rng.next_u32().is_multiple_of(3) {
            freq_min + (rng.next_u32() % u32::from(freq_max - freq_min + 1)) as u16
        } else {
            5000 + (rng.next_u32() % 1000) as u16
        };
        let power = powers[(rng.next_u32() % 4) as usize];
        let temp = match rng.next_u32() % 8 {
            0 => 0, // wird vom Flugcode als Echo abgelehnt
            1 => -10 + (rng.next_u32() % 20) as i16,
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
            control_mode: ((rng.next_u32() % 2) as u8) | (((rng.next_u32() % 0x80) as u8) & 0xFE),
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
        f[14] = checksum(&f);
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
            if arr[15] != 0 || checksum(&arr) != arr[14] {
                continue; // Gerät verwirft den Rahmen
            }
            let param = u16::from_le_bytes([arr[2], arr[3]]);
            cov.sends += 1;
            match arr[1] {
                b'r' => {
                    cov.query_r += 1;
                    self.answer(b'r', rng, cov, &mut out);
                }
                b'v' => {
                    cov.query_v += 1;
                    self.answer(b'v', rng, cov, &mut out);
                }
                b's' => {
                    cov.query_s += 1;
                    self.answer(b's', rng, cov, &mut out);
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

    /// Antwort auf eine Anfrage, mit den Fehlern der Klasse 2.
    fn answer(&mut self, code: u8, rng: &mut Rng, cov: &mut Coverage, out: &mut Vec<u8>) {
        if self.class == 0 {
            return; // taub: Zustand läuft mit, aber es kommt keine Antwort
        }
        let mut frame = self.response(code);
        if self.class == 2 {
            match rng.next_u32() % 100 {
                0..=11 => {
                    cov.skips += 1;
                    return; // manchmal gar nicht
                }
                12..=19 => {
                    // falsche Prüfsumme
                    cov.bad_crc += 1;
                    frame[14] ^= 0xFF;
                }
                20..=27 => {
                    // Gelesenes der eigenen Anfrage: Frequenz bzw. Temperatur 0,
                    // mit passender Prüfsumme, damit nur der Inhalt ablehnt.
                    cov.freq0 += 1;
                    match code {
                        b's' => {
                            frame[6] = 0;
                            frame[7] = 0;
                        }
                        _ => {
                            frame[2] = 0;
                            frame[3] = 0;
                        }
                    }
                    frame[14] = checksum(&frame);
                }
                28..=31 => {
                    // Rauschrahmen mit gültiger Prüfsumme und zufälligem Inhalt;
                    // der Gerätezustand bleibt unverändert.
                    cov.noise += 1;
                    for byte in frame.iter_mut().take(14).skip(2) {
                        *byte = (rng.next_u32() % 0x100) as u8;
                    }
                    frame[14] = checksum(&frame);
                }
                _ => {}
            }
            if rng.next_u32() % 100 < 20 {
                // Störbytes davor
                cov.interfer += 1;
                for _ in 0..rng.next_u32() % 3 {
                    out.push((rng.next_u32() % 0x40) as u8);
                }
            }
            if rng.next_u32() % 100 < 10 {
                // Rennen-Sperre kippt gelegentlich
                self.control_mode ^= 0x01;
            }
        }
        cov.answers += 1;
        out.extend_from_slice(&frame);
    }
}

/// C-Funktionen des Tramp-Moduls an einem gebooteten Flugcode.
struct CSide {
    dev: *mut c_void,
    is_ready: extern "C" fn(*const c_void) -> bool,
    kind: extern "C" fn(*const c_void) -> u8,
    get_bc: extern "C" fn(*const c_void, *mut u8, *mut u8) -> bool,
    get_pi: extern "C" fn(*const c_void, *mut u8) -> bool,
    get_f: extern "C" fn(*const c_void, *mut u16) -> bool,
    get_s: extern "C" fn(*const c_void, *mut u32) -> bool,
    get_pl: extern "C" fn(*const c_void, *mut u16, *mut u16) -> u8,
    set_pi: extern "C" fn(*mut c_void, u8),
    set_pm: extern "C" fn(*mut c_void, u8),
    set_f: extern "C" fn(*mut c_void, u16),
    act_power: extern "C" fn() -> u16,
    temp: extern "C" fn() -> u16,
}

impl CSide {
    fn new(fc: &Fc) -> Self {
        // SAFETY: Signaturen aus src/main/io/vtx_tramp.c; die statischen
        // Funktionen löst das Orakel über seine Symboltabelle auf.
        unsafe {
            Self {
                dev: vtx_device(fc),
                is_ready: fc.func("vtxTrampIsReady"),
                kind: fc.func("vtxTrampGetDeviceType"),
                get_bc: fc.func("vtxTrampGetBandAndChannel"),
                get_pi: fc.func("vtxTrampGetPowerIndex"),
                get_f: fc.func("vtxTrampGetFreq"),
                get_s: fc.func("vtxTrampGetStatus"),
                get_pl: fc.func("vtxTrampGetPowerLevels"),
                set_pi: fc.func("vtxTrampSetPowerByIndex"),
                set_pm: fc.func("vtxTrampSetPitMode"),
                set_f: fc.func("vtxTrampSetFreq"),
                act_power: fc.func("vtxTrampGetCurrentActualPower"),
                temp: fc.func("vtxTrampGetCurrentTemp"),
            }
        }
    }
}

/// Vergleicht nach einem Durchgang Zustand, Restversuche und alle Geräteabfragen.
fn compare(fc: &Fc, c: &CSide, tramp: &Tramp, table: &VtxTable, ctx: &str, cov: &mut Coverage) {
    // `trampStatus` ist ein Enum; mit `-fshort-enums` ein Byte, little-endian
    // liefert das niederwertige Byte in jedem Fall den Wert.
    let c_status: u8 = fc.read("trampStatus");
    let c_retry: u8 = fc.read("trampRetryCount");
    assert_eq!(c_status, tramp.state(), "{ctx}: trampStatus");
    assert_eq!(c_retry, tramp.retry_count(), "{ctx}: trampRetryCount");
    cov.config_seen |= c_status == 4;
    cov.retry_low_seen |= c_status >= 2 && c_retry < 20;

    assert_eq!((c.is_ready)(c.dev), tramp.is_ready(), "{ctx}: isReady");
    assert_eq!((c.kind)(c.dev), tramp.kind(), "{ctx}: Geraetetyp");
    cov.ready_seen |= tramp.is_ready();

    let (mut band, mut channel) = (0u8, 0u8);
    let ok = (c.get_bc)(c.dev, &mut band, &mut channel);
    assert_eq!(
        ok.then_some((band, channel)),
        tramp.band_and_channel(table),
        "{ctx}: Band/Kanal"
    );

    let mut index = 0u8;
    let ok = (c.get_pi)(c.dev, &mut index);
    assert_eq!(
        ok.then_some(index),
        tramp.power_index(table),
        "{ctx}: Leistungsindex"
    );
    cov.power_index_seen |= ok && index > 0;

    let mut freq = 0u16;
    let ok = (c.get_f)(c.dev, &mut freq);
    assert_eq!(
        ok.then_some(freq),
        tramp.frequency(table),
        "{ctx}: Frequenz"
    );

    let mut status = 0u32;
    let ok = (c.get_s)(c.dev, &mut status);
    assert_eq!(ok.then_some(status), tramp.status(), "{ctx}: Status");
    cov.pit_status_seen |= ok && status & 1 != 0;
    cov.lock_seen |= ok && status & 2 != 0;

    let (mut c_levels, mut c_powers) = ([0u16; 8], [0u16; 8]);
    let c_count = (c.get_pl)(c.dev, c_levels.as_mut_ptr(), c_powers.as_mut_ptr());
    let (mut r_levels, mut r_powers) = ([0u16; 8], [0u16; 8]);
    let r_count = tramp.power_levels(&mut r_levels, &mut r_powers);
    assert_eq!(
        (c_count, &c_levels, &c_powers),
        (r_count, &r_levels, &r_powers),
        "{ctx}: Leistungsstufen"
    );

    assert_eq!(
        (c.act_power)(),
        tramp.actual_power(),
        "{ctx}: tatsaechliche Leistung"
    );
    let c_temp = (c.temp)();
    assert_eq!(c_temp, tramp.temperature() as u16, "{ctx}: Temperatur");
    cov.temp_seen |= c_temp != 0;
}

/// Frequenzwahl: oft die aktuell gemeldete, manchmal Grenzwerte, sonst zufällig.
fn pick_freq(device: &Device, rng: &mut Rng) -> u16 {
    match rng.next_u32() % 10 {
        0..=3 => device.freq,
        4 => [0, 4999, 5000, 5999, 6000, u16::MAX][(rng.next_u32() % 6) as usize],
        _ => 5000 + (rng.next_u32() % 1000) as u16,
    }
}

/// Setzt zufällig Leistung, Pit-Modus oder Frequenz auf beiden Seiten.
fn random_setter(c: &CSide, tramp: &mut Tramp, table: &VtxTable, device: &Device, rng: &mut Rng) {
    match rng.next_u32() % 3 {
        0 => {
            let index = (rng.next_u32() % 10) as u8;
            (c.set_pi)(c.dev, index);
            tramp.set_power_by_index(table, index);
        }
        1 => {
            let on = (rng.next_u32() % 3) as u8;
            (c.set_pm)(c.dev, on);
            tramp.set_pit_mode(on);
        }
        _ => {
            let freq = pick_freq(device, rng);
            (c.set_f)(c.dev, freq);
            tramp.set_frequency(freq);
        }
    }
}

/// Ein Durchgang auf beiden Seiten mit denselben Zeiten und Bytes.
#[allow(clippy::too_many_arguments)]
fn step<'a>(
    fc: &Fc,
    c: &CSide,
    tramp: &mut Tramp,
    pipe: &mut Pipe,
    table: &'a VtxTable<'a>,
    device: &mut Device,
    now_us: u32,
    control_disabled: bool,
    rng: &mut Rng,
    cov: &mut Coverage,
    ctx: &str,
) {
    vtx_process(fc, now_us);
    let input = VtxInput {
        now_us,
        now_ms: now_us / 1000,
        control_disabled,
        table,
    };
    tramp.process(&input, pipe);
    let c_sent = fc.serial_tx(PORT);
    let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
    assert_bytes(&r_sent, &c_sent, ctx);
    if control_disabled {
        // Abfragen (`r`, `v`, `s`) gehen weiter, nur `F`, `P`, `I` sperrt C.
        for frame in c_sent.chunks(16) {
            assert!(
                frame.len() < 2 || !matches!(frame[1], b'F' | b'P' | b'I'),
                "{ctx}: C sendet bei gesperrter Steuerung: {c_sent:02x?}"
            );
        }
    }
    // Das Gerät antwortet; dieselben Bytes gehen an beide Seiten.
    let resp = device.handle(&c_sent, rng, cov);
    if !resp.is_empty() {
        assert!(fc.serial_rx(PORT, &resp), "{ctx}: UART3 nicht offen");
        pipe.rx.extend(resp.iter().copied());
    }
    compare(fc, c, tramp, table, ctx, cov);
}

#[test]
fn probe() {
    let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let c = CSide::new(&fc);

    // Symbole auflösen und Startzustand zeigen; die Aufrufe sind sicher, weil
    // die Funktionstypen in `CSide` den C-Signaturen entsprechen (siehe dort).
    {
        println!("is_ready={} type={}", (c.is_ready)(c.dev), (c.kind)(c.dev));
        let (mut b, mut ch) = (0u8, 0u8);
        println!(
            "get_bc={} {:?}",
            (c.get_bc)(c.dev, &mut b, &mut ch),
            (b, ch)
        );
        let mut i = 0u8;
        println!("get_pi={} {}", (c.get_pi)(c.dev, &mut i), i);
        let mut f = 0u16;
        println!("get_f={} {}", (c.get_f)(c.dev, &mut f), f);
        let mut s = 0u32;
        println!("get_s={} {}", (c.get_s)(c.dev, &mut s), s);
        let mut levels = [0u16; 8];
        let mut powers = [0u16; 8];
        println!(
            "get_pl={}",
            (c.get_pl)(c.dev, levels.as_mut_ptr(), powers.as_mut_ptr())
        );
        println!("act_power={} temp={}", (c.act_power)(), (c.temp)());
    }
    println!(
        "trampStatus={} trampRetryCount={}",
        fc.read::<u8>("trampStatus"),
        fc.read::<u8>("trampRetryCount")
    );

    // Erster Durchgang auf beiden Seiten
    let mut tramp = Tramp::new();
    let mut pipe = Pipe::default();
    let now_us = 1_000_000u32;
    vtx_process(&fc, now_us);
    let input = VtxInput {
        now_us,
        now_ms: now_us / 1000,
        control_disabled: false,
        table: &table,
    };
    tramp.process(&input, &mut pipe);
    let c_sent = fc.serial_tx(PORT);
    let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
    println!("c_sent={:02x?} r_sent={:02x?}", c_sent, r_sent);
    assert_bytes(&r_sent, &c_sent, "erster Durchgang");
    assert_eq!((c_sent.len(), c_sent[0], c_sent[1]), (16, 0x0F, b'r'));
    println!(
        "status c={} rust={} retry c={} rust={}",
        fc.read::<u8>("trampStatus"),
        tramp.state(),
        fc.read::<u8>("trampRetryCount"),
        tramp.retry_count()
    );
}

/// 300 Abläufe mit je 200 Durchgängen gegen das C-Original.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1230);
    let mut cov = Coverage::default();
    for run in 0..300u32 {
        let powers = [25, 200, 400, 600];
        let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, [0; 5], powers));
        let table = VtxTable::new(cfg.get::<VtxTableConfig>());
        let c = CSide::new(&fc);
        let mut tramp = Tramp::new();
        let mut pipe = Pipe::default();
        // Jeder zehnte Lauf ein taubes Gerät, jeder zehnte danach eines, das
        // immer sauber antwortet, sonst zufällige Übertragungsfehler.
        let class = match run % 10 {
            0 => 0,
            1 => 1,
            _ => 2,
        };
        let mut device = Device::new(class, &powers, &mut rng);
        let mut now_us = 1_000_000u32;
        for cycle in 0..200u32 {
            // Abstand 1 bis 400 ms
            now_us = now_us.wrapping_add(1000 + (rng.next_u32() % 400) * 1000);
            if rng.next_u32().is_multiple_of(3) {
                random_setter(&c, &mut tramp, &table, &device, &mut rng);
            }
            let ctx = format!("Lauf {run} (Klasse {class}), Durchgang {cycle}");
            step(
                &fc,
                &c,
                &mut tramp,
                &mut pipe,
                &table,
                &mut device,
                now_us,
                false,
                &mut rng,
                &mut cov,
                &ctx,
            );
        }
    }
    // Jeder eingebaute Fehler braucht einen Auslöser; diese Nachweise machen
    // den Testlauf aussagekräftig.
    assert!(cov.sends > 5000, "zu wenige Rahmen: {}", cov.sends);
    assert!(cov.query_r > 0, "nie eine r-Anfrage");
    assert!(cov.query_v > 0, "nie eine v-Anfrage");
    assert!(cov.query_s > 0, "nie eine s-Anfrage");
    assert!(cov.set_freq > 0, "F nie gesendet");
    assert!(cov.set_power > 0, "P nie gesendet");
    assert!(cov.set_pit > 0, "I nie gesendet");
    assert!(cov.answers > 1000, "zu wenige Antworten: {}", cov.answers);
    assert!(cov.skips > 0, "nie blieb eine Antwort aus");
    assert!(cov.bad_crc > 0, "nie eine falsche Prüfsumme");
    assert!(cov.freq0 > 0, "nie eine Frequenz 0");
    assert!(cov.interfer > 0, "nie Störbytes davor");
    assert!(cov.noise > 0, "nie ein Rauschrahmen");
    assert!(cov.ready_seen, "Gerät nie bereit");
    assert!(cov.power_index_seen, "Leistungsindex nie gefunden");
    assert!(cov.pit_status_seen, "Pit-Status nie gemeldet");
    assert!(cov.lock_seen, "Rennen-Sperre nie gemeldet");
    assert!(cov.temp_seen, "Temperatur nie übernommen");
    assert!(cov.config_seen, "Zustand ONLINE_CONFIG nie erreicht");
    assert!(cov.retry_low_seen, "Restversuche nie unter 20");
}

/// BOXVTXCONTROLDISABLE (Bit 42): Bei gesperrter Steuerung dürfen keine
/// `F`/`P`/`I`-Befehle gesendet werden; die Abfragen laufen weiter und der
/// Zustand wechselt trotzdem. Nach dem Freischalten müssen beide Seiten
/// wieder übereinstimmen.
#[test]
fn control_disabled() {
    let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let c = CSide::new(&fc);
    let mut tramp = Tramp::new();
    let mut pipe = Pipe::default();
    let mut rng = Rng::new(42);
    let mut cov = Coverage::default();
    let mut device = Device::new(1, &[25, 200, 400, 600], &mut rng);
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
        now_us = now_us.wrapping_add(1000 + (rng.next_u32() % 400) * 1000);
        if rng.next_u32().is_multiple_of(3) {
            random_setter(&c, &mut tramp, &table, &device, &mut rng);
        }
        let ctx = format!("gesperrt, Durchgang {cycle}");
        step(
            &fc,
            &c,
            &mut tramp,
            &mut pipe,
            &table,
            &mut device,
            now_us,
            true,
            &mut rng,
            &mut cov,
            &ctx,
        );
    }

    // Box ausschalten: beide Seiten müssen wieder gleich senden, jetzt auch
    // mit `F`/`P`/`I`.
    let d = FlightData { boxes: 0, ..d };
    apply(&fc, &d);
    // SAFETY: wie oben.
    assert!(!unsafe {
        fc.func::<extern "C" fn(u32) -> bool>("IS_RC_MODE_ACTIVE")
    }(42));
    let (set_freq_before, set_power_before, set_pit_before) =
        (cov.set_freq, cov.set_power, cov.set_pit);
    for cycle in 0..100u32 {
        now_us = now_us.wrapping_add(1000 + (rng.next_u32() % 400) * 1000);
        if rng.next_u32().is_multiple_of(3) {
            random_setter(&c, &mut tramp, &table, &device, &mut rng);
        }
        let ctx = format!("wieder frei, Durchgang {cycle}");
        step(
            &fc,
            &c,
            &mut tramp,
            &mut pipe,
            &table,
            &mut device,
            now_us,
            false,
            &mut rng,
            &mut cov,
            &ctx,
        );
    }
    assert!(cov.ready_seen, "nach dem Freischalten nie bereit");
    assert!(cov.answers > 0, "nach dem Freischalten nie eine Antwort");
    assert!(
        cov.set_freq > set_freq_before
            || cov.set_power > set_power_before
            || cov.set_pit > set_pit_before,
        "nach dem Freischalten nie ein F/P/I-Befehl"
    );
}

/// Ein Durchgang mit vorgegebenen Empfangsbytes statt einer Geräteantwort;
/// dieselben Bytes gehen vor dem Durchgang an beide Seiten. Liefert die
/// gesendeten Bytes (vorher mit C verglichen).
#[allow(clippy::too_many_arguments)]
fn step_rx<'a>(
    fc: &Fc,
    c: &CSide,
    tramp: &mut Tramp,
    pipe: &mut Pipe,
    table: &'a VtxTable<'a>,
    now_us: u32,
    rx: &[u8],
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
        control_disabled: false,
        table,
    };
    tramp.process(&input, pipe);
    let c_sent = fc.serial_tx(PORT);
    let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
    assert_bytes(&r_sent, &c_sent, ctx);
    compare(fc, c, tramp, table, ctx, cov);
    r_sent
}

/// Antwortrahmen `r`: Grenzen und maximale Leistung, Abschlussbyte frei wählbar.
fn r_frame(min: u16, max: u16, power: u16, last: u8) -> [u8; 16] {
    let mut f = [0u8; 16];
    f[0] = 0x0F;
    f[1] = b'r';
    f[2..4].copy_from_slice(&min.to_le_bytes());
    f[4..6].copy_from_slice(&max.to_le_bytes());
    f[6..8].copy_from_slice(&power.to_le_bytes());
    f[14] = checksum(&f);
    f[15] = last;
    f
}

/// Antwortrahmen `v`: Frequenz, Leistung, Steuerung, Pit-Modus, Ist-Leistung.
fn v_frame(freq: u16, power: u16, control: u8, pit: u8, act: u16) -> [u8; 16] {
    let mut f = [0u8; 16];
    f[0] = 0x0F;
    f[1] = b'v';
    f[2..4].copy_from_slice(&freq.to_le_bytes());
    f[4..6].copy_from_slice(&power.to_le_bytes());
    f[6] = control;
    f[7] = pit;
    f[8..10].copy_from_slice(&act.to_le_bytes());
    f[14] = checksum(&f);
    f
}

/// Antwortrahmen `s`: Temperatur.
fn s_frame(temp: i16) -> [u8; 16] {
    let mut f = [0u8; 16];
    f[0] = 0x0F;
    f[1] = b's';
    f[6..8].copy_from_slice(&temp.to_le_bytes());
    f[14] = checksum(&f);
    f
}

/// Gegenprüfung T-5230: gerichtete Pfade, die `matches_c` nicht erreicht —
/// Restbytes nach einer gültigen Antwort, Abschlussbyte ungleich 0, über zwei
/// Durchgänge verteilter Rahmen, doppelte Kopfbytes und unbekannte Codes sowie
/// der Leistungsindex bei konfigurierter Leistung 0. Jeder Durchgang vergleicht
/// gesendete Bytes, Zustand, Restversuche und alle Geräteabfragen mit C.
#[test]
fn review_uncovered_paths() {
    let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let c = CSide::new(&fc);
    let mut tramp = Tramp::new();
    let mut pipe = Pipe::default();
    let mut cov = Coverage::default();

    let r_ok = r_frame(5000, 5900, 600, 0);
    let r_bad_last = r_frame(5000, 5900, 600, 1);
    let v_ok = v_frame(5800, 200, 0, 0, 200);
    let s_ok = s_frame(-5);

    // Offline fragt an; ein Rahmen mit Abschlussbyte ungleich 0 wird auf
    // beiden Seiten verworfen, obwohl die Prüfsumme stimmt.
    step_rx(
        &fc,
        &c,
        &mut tramp,
        &mut pipe,
        &table,
        1_000_000,
        &[],
        "A1 Anfrage",
        &mut cov,
    );
    step_rx(
        &fc,
        &c,
        &mut tramp,
        &mut pipe,
        &table,
        1_001_000,
        &r_bad_last,
        "A2 Abschlussbyte",
        &mut cov,
    );
    assert_eq!(
        tramp.state(),
        0,
        "A2: Rahmen mit Abschlussbyte 1 angenommen"
    );

    // Zwei Rahmen in einem Schwung: der erste wird verarbeitet, die Bytes des
    // zweiten bleiben für den nächsten Durchgang stehen (Vorgabe T-1230).
    let mut two = Vec::new();
    two.extend_from_slice(&r_ok);
    two.extend_from_slice(&v_ok);
    step_rx(
        &fc,
        &c,
        &mut tramp,
        &mut pipe,
        &table,
        1_002_000,
        &two,
        "A3 zwei Rahmen",
        &mut cov,
    );
    assert_eq!(tramp.state(), 1, "A3: nicht init");
    step_rx(
        &fc,
        &c,
        &mut tramp,
        &mut pipe,
        &table,
        1_003_000,
        &[],
        "A4 Restbytes",
        &mut cov,
    );
    assert_eq!(tramp.state(), 2, "A4: Restbytes nicht verarbeitet");

    // Doppelte Kopfbytes und ein unbekannter Code davor: der folgende Rahmen
    // wird auf beiden Seiten gleich verarbeitet.
    let mut noisy = vec![0x0F, 0x0F, b'x'];
    noisy.extend_from_slice(&v_ok);
    step_rx(
        &fc,
        &c,
        &mut tramp,
        &mut pipe,
        &table,
        1_004_000,
        &noisy,
        "B1 Störbytes",
        &mut cov,
    );
    assert_eq!(
        tramp.state(),
        3,
        "B1: keine Temperaturabfrage nach v-Antwort"
    );

    // Temperaturantwort: C weist in diesem Zustand den eigenen Zustandswert
    // zu (sic), Rust bildet das ab.
    step_rx(
        &fc,
        &c,
        &mut tramp,
        &mut pipe,
        &table,
        1_005_000,
        &s_ok,
        "B2 Temperatur",
        &mut cov,
    );
    assert_eq!(tramp.state(), 3, "B2: Zustandswechsel bei s-Antwort");

    // Zeitüberschreitung zurück zur Frequenzüberwachung.
    step_rx(
        &fc,
        &c,
        &mut tramp,
        &mut pipe,
        &table,
        1_300_000,
        &[],
        "B3 Timeout",
        &mut cov,
    );
    assert_eq!(tramp.state(), 2, "B3: kein Rückwechsel nach Timeout");

    // Über zwei Durchgänge verteilter Rahmen: beide Seiten setzen ihn gleich
    // wieder zusammen.
    step_rx(
        &fc,
        &c,
        &mut tramp,
        &mut pipe,
        &table,
        1_400_000,
        &v_ok[..8],
        "C1 Hälfte",
        &mut cov,
    );
    step_rx(
        &fc,
        &c,
        &mut tramp,
        &mut pipe,
        &table,
        1_401_000,
        &v_ok[8..],
        "C2 Rest",
        &mut cov,
    );
    assert_eq!(tramp.state(), 3, "C2: verteilter Rahmen nicht verarbeitet");

    // Zweiter Aufbau: Leistungsindex bei konfigurierter Leistung 0.
    let (fc2, cfg2) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let table2 = VtxTable::new(cfg2.get::<VtxTableConfig>());
    let c2 = CSide::new(&fc2);
    let mut tramp2 = Tramp::new();
    let mut pipe2 = Pipe::default();
    let v_zero = v_frame(5800, 0, 0, 0, 0);
    step_rx(
        &fc2,
        &c2,
        &mut tramp2,
        &mut pipe2,
        &table2,
        2_000_000,
        &[],
        "D1 Anfrage",
        &mut cov,
    );
    step_rx(
        &fc2,
        &c2,
        &mut tramp2,
        &mut pipe2,
        &table2,
        2_001_000,
        &r_ok,
        "D2 Init",
        &mut cov,
    );
    step_rx(
        &fc2,
        &c2,
        &mut tramp2,
        &mut pipe2,
        &table2,
        2_002_000,
        &v_zero,
        "D3 Leistung 0",
        &mut cov,
    );
    assert_eq!(tramp2.state(), 2, "D3: nicht online");
    assert_eq!(
        tramp2.power_index(&table2),
        Some(0),
        "D3: Index bei Leistung 0"
    );
}

/// Gegenprüfung T-5230: Zeitvergleich `cmp32` über den Überlauf der
/// 32-Bit-Uhr (inklusive exakter Grenze) und die Restversuche bis 0. Jeder
/// Durchgang vergleicht gesendete Bytes, Zustand, Restversuche und alle
/// Geräteabfragen mit C.
#[test]
fn review_wrap_and_retry() {
    let mut cov = Coverage::default();

    // Teil 1: taubes Gerät, der Zustand bleibt offline. Erwartet ist je
    // Schritt, ob die r-Anfrage rausgeht: über den Vorzeichenwechsel der
    // Differenz, über den Überlauf von u32 und an der exakten Grenze.
    let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let table = VtxTable::new(cfg.get::<VtxTableConfig>());
    let c = CSide::new(&fc);
    let mut tramp = Tramp::new();
    let mut pipe = Pipe::default();
    let steps = [
        (2_147_418_112u32, true), // 0x7FFF0000: Differenz zu 0 gross positiv
        (2_147_483_648, false),   // 0x80000000: 65536
        (2_147_614_720, false),   // 0x80020000: 196608
        (2_147_618_816, true),    // 0x80021000: 200704, letzte Zeit ab hier
        (4_294_967_040, true),    // 0xFFFFFF00: grosse positive Differenz
        (199_743, false),         // nach Überlauf: 199999
        (199_744, true),          // exakt 200000
        (399_743, false),         // 199999
        (399_744, true),          // exakt 200000
    ];
    for (i, &(now, expect_query)) in steps.iter().enumerate() {
        let ctx = format!("W{i} bei {now}");
        let sent = step_rx(
            &fc,
            &c,
            &mut tramp,
            &mut pipe,
            &table,
            now,
            &[],
            &ctx,
            &mut cov,
        );
        assert_eq!(!sent.is_empty(), expect_query, "{ctx}: Anfrage");
        if expect_query {
            assert_eq!(sent.get(1), Some(&b'r'), "{ctx}: kein r-Rahmen");
        }
        assert_eq!(tramp.state(), 0, "{ctx}: nicht offline");
    }

    // Teil 2: Restversuche laufen bei taubem Gerät von 20 auf 0; danach
    // dürfen keine F/P/I-Befehle mehr rausgehen, nur die Sekundärabfrage.
    let (fc2, cfg2) = boot_vtx(4, |t| vtx_table(t, [0; 5], [25, 200, 400, 600]));
    let table2 = VtxTable::new(cfg2.get::<VtxTableConfig>());
    let c2 = CSide::new(&fc2);
    let mut tramp2 = Tramp::new();
    let mut pipe2 = Pipe::default();

    let r_ok = r_frame(5000, 5900, 600, 0);
    let v_ok = v_frame(5800, 200, 0, 0, 200);
    step_rx(
        &fc2,
        &c2,
        &mut tramp2,
        &mut pipe2,
        &table2,
        1_000_000,
        &[],
        "R1 Anfrage",
        &mut cov,
    );
    step_rx(
        &fc2,
        &c2,
        &mut tramp2,
        &mut pipe2,
        &table2,
        1_001_000,
        &r_ok,
        "R2 Init",
        &mut cov,
    );
    step_rx(
        &fc2,
        &c2,
        &mut tramp2,
        &mut pipe2,
        &table2,
        1_002_000,
        &v_ok,
        "R3 online",
        &mut cov,
    );
    assert_eq!(tramp2.state(), 2, "R3: nicht online");

    // Abweichende Frequenz vorgeben; das Gerät bleibt ab hier taub.
    (c2.set_f)(c2.dev, 5700);
    tramp2.set_frequency(5700);

    let mut now = 1_002_000u32;
    let mut saw_f = false;
    let mut retry_zero = false;
    for i in 0..60 {
        now += 250_000;
        let ctx = format!("R4.{i}");
        let sent = step_rx(
            &fc2,
            &c2,
            &mut tramp2,
            &mut pipe2,
            &table2,
            now,
            &[],
            &ctx,
            &mut cov,
        );
        if sent.get(1) == Some(&b'F') {
            assert!(
                !retry_zero,
                "{ctx}: F-Befehl nach aufgebrauchten Restversuchen"
            );
            assert_eq!(
                sent.get(2..4),
                Some(&5700u16.to_le_bytes()[..]),
                "{ctx}: F-Parameter"
            );
            saw_f = true;
        }
        if tramp2.retry_count() == 0 {
            retry_zero = true;
        }
    }
    assert!(saw_f, "nie ein F-Befehl");
    assert!(retry_zero, "Restversuche nie auf 0 gelaufen");
    assert_eq!(tramp2.retry_count(), 0, "Restversuche am Ende");
}
