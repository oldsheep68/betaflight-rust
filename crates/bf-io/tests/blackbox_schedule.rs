// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::BlackboxConfig;
use bf_config::pg::{find, Config};
use bf_config::view::PgView;
use bf_io::blackbox::field;
use bf_io::blackbox::schedule::{event, p_denom, sample_rate, Event, Schedule, SAMPLE_RATE_MAX};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::blackbox::{boot, open, RUNNING};
use common::{assert_bytes, PORT};
use std::ffi::c_void;

/// Schleifenzeiten aus der Aufgabe in µs.
const LOOPTIMES: [u32; 10] = [31, 62, 125, 250, 312, 500, 625, 1000, 2000, 32000];

/// Zufallswert mit häufigen Grenzwerten, wie in `common::random_data`.
fn pick(rng: &mut Rng, lo: i64, hi: i64) -> i64 {
    match rng.next_u32() % 8 {
        0 => lo,
        1 => hi,
        2 if lo <= 0 && hi >= 0 => 0,
        _ => lo + ((u64::from(rng.next_u32()) * (hi - lo + 1) as u64) >> 32) as i64,
    }
}

/// C mit Flugschreiber an UART3 und eingeschalteter Feldgruppe GPS.
/// Startpunkt, `gpsSol` und die GPS-Historie in C bleiben gleich (alles 0), damit bei
/// `blackboxShouldLogGpsHomeFrame` nur der periodische Teil entscheidet.
fn boot_gps() -> (Fc, Config, usize) {
    let (fc, cfg) = boot(|c| {
        c.get_mut::<BlackboxConfig>().fields_disabled_mask &= !(1 << field::GPS);
    });
    let bb = find(BlackboxConfig::PGN).unwrap();
    // gpsLocation_t: drei int32 (lat, lon, altCm); `gpsSol` beginnt mit `llh`,
    // `gpsHistory` mit `GPS_home`.
    fc.write("GPS_home_llh", [0i32; 3]);
    fc.write("gpsSol", [0i32; 3]);
    fc.write("blackbox.c:gpsHistory", [0i32; 3]);
    (fc, cfg, bb)
}

/// Stellt Konfiguration und Schleifenzeit in C ein und ruft `blackboxInit` auf.
fn init_c(fc: &Fc, cfg: &mut Config, bb: usize, looptime: u32, rate: u8) {
    cfg.get_mut::<BlackboxConfig>().sample_rate = rate;
    assert!(fc.set_pg(BlackboxConfig::PGN, cfg.bytes(bb)));
    fc.write("targetPidLooptime", looptime);
    fc.call("blackboxInit");
}

/// C-Seite: Adressen der Zähler und die Abfragen, einmal je `Fc` aufgelöst.
struct CC {
    iteration: *mut u32,
    loop_index: *mut u16,
    p_index: *mut u16,
    i_index: *mut u16,
    slow_timer: *mut i32,
    i_interval: *mut i16,
    p_interval: *mut i8,
    s_interval: *mut i32,
    advance: extern "C" fn(),
    should_i: extern "C" fn() -> bool,
    should_p: extern "C" fn() -> bool,
    only_i: extern "C" fn() -> bool,
    gps_home: extern "C" fn() -> bool,
    get_p_ratio: extern "C" fn() -> u16,
}

impl CC {
    fn new(fc: &Fc) -> Self {
        // SAFETY: Signaturen und Variablentypen aus blackbox.c:450-460 und den genannten
        // Funktionen; Adressen und Funktionen bleiben so lange gültig wie das `Fc`.
        unsafe {
            Self {
                iteration: fc.addr("blackbox.c:blackboxIteration").cast(),
                loop_index: fc.addr("blackbox.c:blackboxLoopIndex").cast(),
                p_index: fc.addr("blackbox.c:blackboxPFrameIndex").cast(),
                i_index: fc.addr("blackbox.c:blackboxIFrameIndex").cast(),
                slow_timer: fc.addr("blackbox.c:blackboxSlowFrameIterationTimer").cast(),
                i_interval: fc.addr("blackbox.c:blackboxIInterval").cast(),
                p_interval: fc.addr("blackbox.c:blackboxPInterval").cast(),
                s_interval: fc.addr("blackbox.c:blackboxSInterval").cast(),
                advance: fc.func("blackbox.c:blackboxAdvanceIterationTimers"),
                should_i: fc.func("blackbox.c:blackboxShouldLogIFrame"),
                should_p: fc.func("blackbox.c:blackboxShouldLogPFrame"),
                only_i: fc.func("blackbox.c:blackboxIsOnlyLoggingIntraframes"),
                gps_home: fc.func("blackbox.c:blackboxShouldLogGpsHomeFrame"),
                get_p_ratio: fc.func("blackboxGetPRatio"),
            }
        }
    }

    /// Vergleicht Zähler und alle Abfragen; `what` und `tick` benennen die Stelle im Fehlerfall.
    fn compare(&self, s: &Schedule, what: &str, tick: usize) {
        // SAFETY: Die Adressen zeigen auf die `static`-Variablen in blackbox.c des
        // geladenen `Fc`, das den Vergleich überlebt.
        unsafe {
            assert_eq!(
                s.iteration, *self.iteration,
                "{what} Takt {tick}: iteration"
            );
            assert_eq!(
                s.loop_index, *self.loop_index,
                "{what} Takt {tick}: loop_index"
            );
            assert_eq!(s.p_index, *self.p_index, "{what} Takt {tick}: p_index");
            assert_eq!(s.i_index, *self.i_index, "{what} Takt {tick}: i_index");
            assert_eq!(
                s.slow_timer, *self.slow_timer,
                "{what} Takt {tick}: slow_timer"
            );
            assert_eq!(
                s.i_interval, *self.i_interval,
                "{what} Takt {tick}: i_interval"
            );
            assert_eq!(
                s.p_interval, *self.p_interval,
                "{what} Takt {tick}: p_interval"
            );
            assert_eq!(
                s.s_interval, *self.s_interval,
                "{what} Takt {tick}: s_interval"
            );
            assert_eq!(
                s.i_frame(),
                (self.should_i)(),
                "{what} Takt {tick}: i_frame"
            );
            assert_eq!(
                s.p_frame(),
                (self.should_p)(),
                "{what} Takt {tick}: p_frame"
            );
            assert_eq!(
                s.only_i_frames(),
                (self.only_i)(),
                "{what} Takt {tick}: only_i_frames"
            );
            assert_eq!(
                s.repeat_home(),
                (self.gps_home)(),
                "{what} Takt {tick}: repeat_home"
            );
            assert_eq!(
                s.p_ratio(),
                (self.get_p_ratio)(),
                "{what} Takt {tick}: p_ratio"
            );
            assert_eq!(
                s.slow_due(),
                *self.slow_timer >= *self.s_interval,
                "{what} Takt {tick}: slow_due"
            );
        }
    }
}

/// `new` gegen C: alle Schleifenzeiten mit `sample_rate` 0 bis 6, alle Variablen
/// nach `blackboxInit`.
#[test]
fn init_like_c() {
    let (fc, mut cfg, bb) = boot_gps();
    for &looptime in &LOOPTIMES {
        for rate in 0..=6u8 {
            init_c(&fc, &mut cfg, bb, looptime, rate);
            let rust = Schedule::new(looptime, rate);
            let what = format!("looptime {looptime}, sample_rate {rate}");
            assert_eq!(
                rust.iteration,
                fc.read("blackbox.c:blackboxIteration"),
                "{what}: iteration"
            );
            assert_eq!(
                rust.loop_index,
                fc.read("blackbox.c:blackboxLoopIndex"),
                "{what}: loop_index"
            );
            assert_eq!(
                rust.p_index,
                fc.read("blackbox.c:blackboxPFrameIndex"),
                "{what}: p_index"
            );
            assert_eq!(
                rust.i_index,
                fc.read("blackbox.c:blackboxIFrameIndex"),
                "{what}: i_index"
            );
            assert_eq!(
                rust.slow_timer,
                fc.read("blackbox.c:blackboxSlowFrameIterationTimer"),
                "{what}: slow_timer"
            );
            assert_eq!(
                rust.i_interval,
                fc.read("blackbox.c:blackboxIInterval"),
                "{what}: i_interval"
            );
            assert_eq!(
                rust.p_interval,
                fc.read("blackbox.c:blackboxPInterval"),
                "{what}: p_interval"
            );
            assert_eq!(
                rust.s_interval,
                fc.read("blackbox.c:blackboxSInterval"),
                "{what}: s_interval"
            );
            // C berichtigt `sample_rate` über dem Höchstwert in der Konfiguration;
            // Rust zählt ihn als Höchstwert, die Konfiguration berichtigt der Aufrufer.
            let c_cfg: BlackboxConfig = fc.read("blackboxConfig_System");
            assert_eq!(
                c_cfg.sample_rate,
                rate.min(SAMPLE_RATE_MAX),
                "{what}: Konfiguration"
            );
        }
    }
}

/// Je Paar 20000 Takte `advance`: Zähler und Rahmenwahl nach jedem Takt gegen C.
#[test]
fn advance_like_c() {
    let (fc, mut cfg, bb) = boot_gps();
    let c = CC::new(&fc);
    for &looptime in &LOOPTIMES {
        for rate in 0..=6u8 {
            init_c(&fc, &mut cfg, bb, looptime, rate);
            let mut rust = Schedule::new(looptime, rate);
            let what = format!("looptime {looptime}, sample_rate {rate}");
            c.compare(&rust, &what, 0);
            for tick in 1..=20_000usize {
                rust.advance();
                (c.advance)();
                c.compare(&rust, &what, tick);
            }
        }
    }
}

/// Zähler vor dem Überlauf starten lassen: `iteration` und `i_index` knapp unter dem Maximum.
#[test]
fn wrap_like_c() {
    let (fc, mut cfg, bb) = boot_gps();
    let c = CC::new(&fc);
    init_c(&fc, &mut cfg, bb, 125, 2);
    let mut rust = Schedule::new(125, 2);
    rust.iteration = u32::MAX - 10;
    rust.i_index = u16::MAX - 2;
    fc.write("blackbox.c:blackboxIteration", u32::MAX - 10);
    fc.write("blackbox.c:blackboxIFrameIndex", u16::MAX - 2);
    c.compare(&rust, "Überlauf", 0);
    // i_interval ist 256: nach 3 I-Rahmen (768 Takten) überläuft i_index,
    // iteration überläuft nach 11 Takten.
    for tick in 1..=3000usize {
        rust.advance();
        (c.advance)();
        c.compare(&rust, "Überlauf", tick);
    }
}

/// `p_denom` und `sample_rate`: 20000 zufällige Werte gegen C, ohne die Fälle,
/// in denen C durch 0 teilt.
#[test]
fn rates_like_c() {
    let (fc, _cfg, _bb) = boot_gps();
    // SAFETY: Signaturen aus blackbox.c:2350 (`blackboxCalculatePDenom`) und :2374
    // (`blackboxCalculateSampleRate`).
    let (c_p_denom, c_sample_rate) = unsafe {
        (
            fc.func::<extern "C" fn(i32, i32) -> i32>("blackboxCalculatePDenom"),
            fc.func::<extern "C" fn(u16) -> u8>("blackboxCalculateSampleRate"),
        )
    };
    let rng = &mut Rng::new(1364);
    for round in 0..20_000 {
        let i_interval = pick(rng, i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
        let num = pick(rng, i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        let denom = pick(rng, i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        fc.write("blackbox.c:blackboxIInterval", i_interval);
        assert_eq!(
            p_denom(i_interval, num, denom),
            c_p_denom(num, denom),
            "p_denom Runde {round}: i_interval {i_interval}, num {num}, denom {denom}"
        );

        let looptime = pick(rng, 0, i64::from(u32::MAX)) as u32;
        let p_ratio = pick(rng, 0, i64::from(u16::MAX)) as u16;
        // C teilt durch 0, wenn p_ratio != 0 und das Produkt (in C uint32) 0 ist.
        if p_ratio != 0 && looptime.wrapping_mul(u32::from(p_ratio)) == 0 {
            continue;
        }
        fc.write("targetPidLooptime", looptime);
        assert_eq!(
            sample_rate(looptime, p_ratio),
            c_sample_rate(p_ratio),
            "sample_rate Runde {round}: looptime {looptime}, p_ratio {p_ratio}"
        );
    }
}

/// Ruft `blackboxLogEvent` in C auf und holt die Bytes ab; je Ereignis, also nach
/// höchstens 1000 Bytes.
fn c_event(fc: &Fc, log: extern "C" fn(u8, *const c_void), id: u8, data: *const c_void) -> Vec<u8> {
    log(id, data);
    fc.serial_tx(PORT)
}

/// Ereignisse: 5000 zufällige je Art gegen C an der offenen Schnittstelle.
#[test]
fn events_like_c() {
    let (fc, _cfg, _bb) = boot_gps();
    open(&fc);
    fc.write("blackbox.c:blackboxState", RUNNING);
    // SAFETY: Signatur aus blackbox.h; der Vergleichsbuild nutzt -fshort-enums, darum
    // ist `FlightLogEvent` ein u8. `data` zeigt auf die repr(C)-Struktur des Falls,
    // höchstens 12 Byte wie die C-Union.
    let log = unsafe { fc.func::<extern "C" fn(u8, *const c_void)>("blackboxLogEvent") };
    let rng = &mut Rng::new(1364);

    #[repr(C)]
    struct SyncBeep {
        time: u32,
    }
    #[repr(C)]
    struct FlightMode {
        flags: u32,
        last: u32,
    }
    #[repr(C)]
    struct Disarm {
        reason: u32,
    }
    #[repr(C)]
    struct Adjustment {
        new_value: i32,
        new_float_value: f32,
        function: u8,
        float_flag: bool,
    }
    #[repr(C)]
    struct Resume {
        iteration: u32,
        time: u32,
    }

    for round in 0..5000 {
        let time = pick(rng, 0, i64::from(u32::MAX)) as u32;
        let data = SyncBeep { time };
        let c_bytes = c_event(&fc, log, 0, std::ptr::from_ref(&data).cast::<c_void>());
        let mut r_bytes = Vec::new();
        event(&mut |b| r_bytes.push(b), &Event::SyncBeep { time });
        assert_bytes(
            &r_bytes,
            &c_bytes,
            &format!("SyncBeep {round}, time {time}"),
        );

        let flags = pick(rng, 0, i64::from(u32::MAX)) as u32;
        let last = pick(rng, 0, i64::from(u32::MAX)) as u32;
        let data = FlightMode { flags, last };
        let c_bytes = c_event(&fc, log, 30, std::ptr::from_ref(&data).cast::<c_void>());
        let mut r_bytes = Vec::new();
        event(&mut |b| r_bytes.push(b), &Event::FlightMode { flags, last });
        assert_bytes(&r_bytes, &c_bytes, &format!("FlightMode {round}"));

        let reason = pick(rng, 0, i64::from(u32::MAX)) as u32;
        let data = Disarm { reason };
        let c_bytes = c_event(&fc, log, 15, std::ptr::from_ref(&data).cast::<c_void>());
        let mut r_bytes = Vec::new();
        event(&mut |b| r_bytes.push(b), &Event::Disarm { reason });
        assert_bytes(&r_bytes, &c_bytes, &format!("Disarm {round}"));

        // Inflight Adjustment, ganzzahlig; das Float-Feld liest C in diesem Zweig nicht.
        let function = pick(rng, 0, i64::from(u8::MAX)) as u8;
        let value = pick(rng, i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        let data = Adjustment {
            new_value: value,
            new_float_value: f32::from_bits(rng.next_u32()),
            function,
            float_flag: false,
        };
        let c_bytes = c_event(&fc, log, 13, std::ptr::from_ref(&data).cast::<c_void>());
        let mut r_bytes = Vec::new();
        event(
            &mut |b| r_bytes.push(b),
            &Event::Adjustment { function, value },
        );
        assert_bytes(&r_bytes, &c_bytes, &format!("Adjustment {round}"));

        // Inflight Adjustment mit Float-Flag; das Ganzzahlfeld liest C hier nicht.
        let function = pick(rng, 0, i64::from(u8::MAX)) as u8;
        let value = f32::from_bits(rng.next_u32());
        let data = Adjustment {
            new_value: pick(rng, i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            new_float_value: value,
            function,
            float_flag: true,
        };
        let c_bytes = c_event(&fc, log, 13, std::ptr::from_ref(&data).cast::<c_void>());
        let mut r_bytes = Vec::new();
        event(
            &mut |b| r_bytes.push(b),
            &Event::AdjustmentFloat { function, value },
        );
        assert_bytes(&r_bytes, &c_bytes, &format!("AdjustmentFloat {round}"));

        let iteration = pick(rng, 0, i64::from(u32::MAX)) as u32;
        let time = pick(rng, 0, i64::from(u32::MAX)) as u32;
        let data = Resume { iteration, time };
        let c_bytes = c_event(&fc, log, 14, std::ptr::from_ref(&data).cast::<c_void>());
        let mut r_bytes = Vec::new();
        event(&mut |b| r_bytes.push(b), &Event::Resume { iteration, time });
        assert_bytes(&r_bytes, &c_bytes, &format!("Resume {round}"));

        // LogEnd liest die Daten nicht; die Union ist 12 Byte gross.
        let data = [0u8; 12];
        let c_bytes = c_event(&fc, log, 255, data.as_ptr().cast::<c_void>());
        let mut r_bytes = Vec::new();
        event(&mut |b| r_bytes.push(b), &Event::LogEnd);
        assert_bytes(&r_bytes, &c_bytes, &format!("LogEnd {round}"));
    }
}
