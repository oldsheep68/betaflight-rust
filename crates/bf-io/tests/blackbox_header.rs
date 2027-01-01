// SPDX-License-Identifier: GPL-3.0-or-later
//! T-1360: Bedingungen der Feldaufzeichnung und die Kopfzeilen `H Field …` gegen C.
mod common;

use bf_config::gen_pg::{BatteryConfig, BlackboxConfig, FeatureConfig, GpsConfig, PidProfiles};
use bf_config::pg::{find, Config};
use bf_config::view::PgView;
use bf_io::blackbox::encoding::Sink;
use bf_io::blackbox::fields::{self, Field};
use bf_io::blackbox::header::{FieldSender, Inputs};
use bf_io::blackbox::{field, Budget, Conditions, Device};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::blackbox::{boot, open, state, update};
use common::PORT;
use std::ffi::c_void;

/// C: BLACKBOX_STATE_PREPARE_LOG_FILE (src/main/blackbox/blackbox.c:351)
const PREPARE_LOG_FILE: u8 = 2;
/// C: BLACKBOX_STATE_CACHE_FLUSH (src/main/blackbox/blackbox.c:358)
const CACHE_FLUSH: u8 = 9;

/// Alle Eingaben, die eine Runde variieren kann.
#[derive(Clone, Copy, Debug)]
struct Round {
    mask: u32,
    motor_count: u8,
    dshot: bool,
    sensors: u32,
    voltage_meter: u8,
    current_meter: u8,
    debug_mode: u8,
    pid_d: [u8; 3],
    i_interval: i16,
    p_interval: i8,
    mixer_mode: u8,
    rssi_source: u8,
}

/// D-Anteil: häufig 0, damit NONZERO_PID_D beide Wege oft nimmt.
fn random_d(rng: &mut Rng) -> u8 {
    if rng.next_u32().is_multiple_of(3) {
        0
    } else {
        rng.next_u32() as u8
    }
}

impl Round {
    fn random(rng: &mut Rng) -> Self {
        Self {
            mask: rng.next_u32(),
            motor_count: (rng.next_u32() % 13) as u8,
            dshot: rng.next_u32().is_multiple_of(2),
            sensors: rng.next_u32(),
            voltage_meter: (rng.next_u32() % 4) as u8,
            current_meter: (rng.next_u32() % 6) as u8,
            debug_mode: (rng.next_u32() % 40) as u8,
            pid_d: [random_d(rng), random_d(rng), random_d(rng)],
            i_interval: rng.next_u32() as i16,
            p_interval: rng.next_u32() as i8,
            // 0 bis 27: alle Einträge der Mixertabelle, damit hasServos() variiert
            mixer_mode: (rng.next_u32() % 28) as u8,
            rssi_source: (rng.next_u32() % 8) as u8,
        }
    }
}

/// Überträgt eine Konfigurationsgruppe nach C.
fn set_group<T: PgView>(fc: &Fc, cfg: &Config) {
    let idx = find(T::PGN).expect("Gruppe ist portiert");
    assert!(
        fc.set_pg(T::PGN, cfg.bytes(idx)),
        "Gruppe {} passt nicht zu C",
        T::PGN
    );
}

/// Setzt alle Eingaben einer Runde in C und liefert die [`Inputs`] für Rust zurück.
/// `hasServos()` und `isRssiConfigured()` werden aus C gelesen, weil sie aus Mixer
/// und Empfänger entstehen, die die Portierung hier nicht nachbildet.
fn apply(fc: &Fc, cfg: &mut Config, r: &Round) -> Inputs {
    cfg.get_mut::<BlackboxConfig>().fields_disabled_mask = r.mask;
    set_group::<BlackboxConfig>(fc, cfg);
    {
        let b = cfg.get_mut::<BatteryConfig>();
        (b.voltageMeterSource, b.currentMeterSource) = (r.voltage_meter, r.current_meter);
    }
    set_group::<BatteryConfig>(fc, cfg);
    {
        let p = cfg.get_at_mut::<PidProfiles>(0);
        (p.pid_0_D, p.pid_1_D, p.pid_2_D) = (r.pid_d[0], r.pid_d[1], r.pid_d[2]);
    }
    set_group::<PidProfiles>(fc, cfg);
    // Nach dem Start zeigt currentPidProfile auf Element 0; hier sicherheitshalber gesetzt.
    fc.write(
        "currentPidProfile",
        fc.addr("pidProfiles_SystemArray") as usize,
    );
    fc.set_field("mixerRuntime.motorCount", f64::from(r.motor_count));
    fc.write("useDshotTelemetry", r.dshot);
    fc.write("debugMode", r.debug_mode);
    fc.write("runtime_config.c:enabledSensors", r.sensors);
    fc.write("blackbox.c:blackboxIInterval", r.i_interval);
    fc.write("blackbox.c:blackboxPInterval", r.p_interval);
    fc.write("currentMixerMode", r.mixer_mode);
    fc.write("rssiSource", r.rssi_source);
    Inputs {
        disabled_mask: r.mask,
        motor_count: r.motor_count,
        dshot_telemetry: r.dshot,
        // SAFETY: Signaturen aus flight/mixer.h und rx/rx.h.
        servos: unsafe { fc.func::<extern "C" fn() -> bool>("hasServos") }(),
        sensors: r.sensors,
        voltage_meter: r.voltage_meter,
        current_meter: r.current_meter,
        rssi_configured: unsafe { fc.func::<extern "C" fn() -> bool>("isRssiConfigured") }(),
        debug_mode: r.debug_mode,
        pid_d: r.pid_d,
        i_interval: r.i_interval,
        p_interval: r.p_interval,
    }
}

/// Schreibziel der Rust-Seite mit einstellbarem freien Speicher und Takt.
#[derive(Default)]
struct TestDevice {
    free: i32,
    per_iter: u8,
    out: Vec<u8>,
}

impl Sink for TestDevice {
    fn write(&mut self, byte: u8) {
        self.out.push(byte);
    }
}

impl Device for TestDevice {
    fn open(&mut self) -> bool {
        true
    }
    fn begin_log(&mut self) -> bool {
        true
    }
    fn end_log(&mut self, _retain: bool) -> bool {
        true
    }
    fn close(&mut self) {}
    fn flush(&mut self) {}
    fn flush_force(&mut self) -> bool {
        true
    }
    fn is_full(&self) -> bool {
        false
    }
    fn free_space(&mut self) -> i32 {
        self.free
    }
    fn header_bytes_per_iteration(&self) -> u8 {
        self.per_iter
    }
}

/// T-1360-1: Bedingungen von 2000 zufälligen Eingaben gegen C.
#[test]
fn conditions_like_c() {
    let (fc, mut cfg) = boot(|_| {});
    let rng = &mut Rng::new(1360);
    for round in 0..2000 {
        let r = Round::random(rng);
        let inputs = apply(&fc, &mut cfg, &r);
        let rust = inputs.conditions();
        fc.call("blackbox.c:blackboxBuildConditionCache");
        let c: u64 = fc.read("blackbox.c:blackboxConditionCache");
        assert_eq!(rust.0, c, "Runde {round}: {r:?}");
    }
}

/// Nur die Zeilen `H Field …` aus einem Bytestrom, jeweils mit Zeilenende.
fn field_lines(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for line in bytes.split(|&b| b == b'\n') {
        if line.starts_with(b"H Field") {
            out.extend_from_slice(line);
            out.push(b'\n');
        }
    }
    out
}

/// Eine Rahmenart komplett schreiben: je Takt auffüllen, dann einmal senden.
fn send_frame(
    dev: &mut TestDevice,
    budget: &mut Budget,
    cache: Conditions,
    main: u8,
    delta: Option<u8>,
    table: &[Field],
) {
    let mut sender = FieldSender::new();
    for _ in 0..100_000 {
        budget.replenish(dev);
        if !sender.send(main, delta, table, cache, dev, budget) {
            return;
        }
    }
    panic!("sendFieldDefinition kommt nicht zu Ende");
}

/// Die Rust-Seite der Kopfzeilen: MAIN (I/P), bei GPS dazwischen GPS_HOME (H) und
/// GPS (G), dann SLOW (S) — wie die Zustände in C (blackbox.c:2183-2221).
fn rust_field_lines(inputs: &Inputs) -> Vec<u8> {
    let cache = inputs.conditions();
    // Wie die serielle Schnittstelle in C: 1024 Bytes frei, 64 Byte je Takt (BAUD_1000000)
    let mut dev = TestDevice {
        free: 1024,
        per_iter: 64,
        out: Vec::new(),
    };
    let mut budget = Budget(0);
    send_frame(
        &mut dev,
        &mut budget,
        cache,
        b'I',
        Some(b'P'),
        &fields::MAIN,
    );
    if inputs.enabled(field::GPS) {
        // FEATURE_GPS ist in dieser Konfiguration eingeschaltet
        send_frame(&mut dev, &mut budget, cache, b'H', None, &fields::GPS_HOME);
        send_frame(&mut dev, &mut budget, cache, b'G', None, &fields::GPS);
    }
    send_frame(&mut dev, &mut budget, cache, b'S', None, &fields::SLOW);
    dev.out
}

/// Kopfzeilen `H Field …` von 40 verschiedenen Masken gegen den Ablauf in C.
#[test]
fn header_lines_like_c() {
    let (fc, mut cfg) = boot(|cfg| {
        // BAUD_1000000: 64 Kopfzeilen-Bytes je Takt statt der aus der Loopzeit abgeleiteten
        cfg.get_mut::<BlackboxConfig>().blackbox_baud = 12;
        // FEATURE_GPS einschalten. GPS_MSP braucht keine serielle Schnittstelle; mit einem
        // UART-Provider würde validateAndFixConfig FEATURE_GPS beim Start wieder abschalten
        // (config.c:275), weil kein GPS-UART konfiguriert ist, und C die H/G-Zeilen nie
        // senden.
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= 1 << 7;
        cfg.get_mut::<GpsConfig>().provider = 2; // GPS_MSP
    });
    open(&fc);
    let rng = &mut Rng::new(1361);
    // 40 verschiedene Masken: keine, jedes einzelne Feld, dann Zufall
    let mut masks = vec![0u32];
    for bit in 0..16 {
        masks.push(1u32 << bit);
    }
    while masks.len() < 40 {
        let m = rng.next_u32() & 0xFFFF;
        if !masks.contains(&m) {
            masks.push(m);
        }
    }
    for (round, &mask) in masks.iter().enumerate() {
        let mut r = Round::random(rng);
        r.mask = mask;
        let inputs = apply(&fc, &mut cfg, &r);
        // C: Bedingungen cachen, dann die Kopfzeilen über blackboxUpdate schicken
        fc.call("blackbox.c:blackboxBuildConditionCache");
        fc.write("blackbox.c:blackboxState", PREPARE_LOG_FILE);
        let mut now = fc.time();
        let mut c_bytes = Vec::new();
        let mut reached = false;
        for _ in 0..10_000 {
            // Über die Wartezeit von 100 ms in BLACKBOX_STATE_SEND_HEADER hinweg
            now += 200_000;
            c_bytes.extend(update(&fc, now));
            if state(&fc) == CACHE_FLUSH {
                reached = true;
                break;
            }
        }
        assert!(reached, "Runde {round}: C erreicht CACHE_FLUSH nicht");
        let c_lines = field_lines(&c_bytes);
        assert!(
            !c_lines.is_empty(),
            "Runde {round}: C schrieb keine H-Field-Zeilen"
        );
        let rust_lines = rust_field_lines(&inputs);
        assert_eq!(rust_lines, c_lines, "Runde {round}, Maske {mask:#06x}");
    }
}

/// C: xmitState (src/main/blackbox/blackbox.c:435)
#[repr(C)]
#[derive(Clone, Copy)]
struct XmitState {
    header_index: u32,
    field_index: i32,
}

/// Budget und Takt: je Takt wechselnde freie Bytes (0 bis 200) und Bytes je Takt
/// (1 bis 64), verglichen mit `sendFieldDefinition` in C an der Original-Feldtabelle.
#[test]
fn budget_like_c() {
    let (fc, _) = boot(|_| {});
    open(&fc);
    let rng = &mut Rng::new(1362);
    let base = fc.addr("blackbox.c:blackboxMainFields") as usize;
    // SAFETY: Signatur aus blackbox.c:1393; die Adressen stammen aus demselben Build.
    let send_c = unsafe {
        fc.func::<
            extern "C" fn(u8, u8, *const c_void, *const c_void, i32, *const u8, *const u8) -> bool,
        >("blackbox.c:sendFieldDefinition")
    };
    let defs = base as *const c_void;
    // Ein Eintrag ist 16 Byte gross (Zeiger, i8, 6 mal u8), die Bedingung an Stelle 14
    let second = (base + 16) as *const c_void;
    let conds = (base + 14) as *const u8;
    let conds2 = (base + 30) as *const u8;
    let field_count = fields::MAIN.len() as i32;
    for round in 0..40u32 {
        // Bedingungen wechselnd
        let cache = match round % 4 {
            0 => u64::MAX,
            1 => 1, // nur ALWAYS
            2 => u64::from(rng.next_u32()) | (u64::from(rng.next_u32()) << 32),
            _ => 0x5555_5555_5555_5555,
        };
        let conditions = Conditions(cache);
        fc.write("blackbox.c:blackboxConditionCache", cache);
        fc.write(
            "blackbox.c:xmitState",
            XmitState {
                header_index: 0,
                field_index: -1,
            },
        );
        fc.write("blackbox.c:needComma", false);
        let mut dev = TestDevice::default();
        let mut budget = Budget(0);
        let mut sender = FieldSender::new();
        let mut tick = 0;
        loop {
            tick += 1;
            assert!(
                tick < 100_000,
                "Runde {round}: sendFieldDefinition kommt nicht zu Ende"
            );
            dev.free = (rng.next_u32() % 201) as i32;
            dev.per_iter = (1 + rng.next_u32() % 64) as u8;
            budget.replenish(&mut dev);
            // Stand nach dem Auffüllen, vor dem Senden: denselben Stand bekommt C.
            let start_budget = budget.0;
            let more = sender.send(
                b'I',
                Some(b'P'),
                &fields::MAIN,
                conditions,
                &mut dev,
                &mut budget,
            );
            let rust_bytes = std::mem::take(&mut dev.out);
            // C mit demselben Budget und Takt
            fc.write("blackboxHeaderBudget", start_budget);
            let c_more = send_c(b'I', b'P', defs, second, field_count, conds, conds2);
            let c_bytes = fc.serial_tx(PORT);
            let c_budget: i32 = fc.read("blackboxHeaderBudget");
            assert_eq!(rust_bytes, c_bytes, "Runde {round} Takt {tick}: Bytes");
            assert_eq!(more, c_more, "Runde {round} Takt {tick}: Rückgabe");
            assert_eq!(budget.0, c_budget, "Runde {round} Takt {tick}: Budget");
            if !more {
                break;
            }
        }
    }
}
// `sendFieldDefinition` für die einfachen Tabellen (H, G, S) Takt für Takt gegen C,
// mit deltaFrameChar 0 und NULL- bzw. Condition-Zeigern wie an den Aufrufstellen
// (blackbox.c:2200, 2208, 2217). Rust übergibt `None` und Felder mit `ALWAYS`.
// Der Cache hat immer Bit 0 gesetzt (so liefert `Inputs::conditions` ihn auch).
#[test]
fn budget_simple_like_c() {
    let (fc, _) = boot(|_| {});
    open(&fc);
    // SAFETY: Signatur aus blackbox.c:1393; die Adressen stammen aus demselben Build.
    let send_c = unsafe {
        fc.func::<
            extern "C" fn(u8, u8, *const c_void, *const c_void, i32, *const u8, *const u8) -> bool,
        >("blackbox.c:sendFieldDefinition")
    };
    // (Tabellen, C-Name, Rahmenzeichen, Feldanzahl, Offset der Bedingung, 0 = NULL)
    let specs: &[(&[Field], &str, u8, u32, usize)] = &[
        (
            &fields::GPS_HOME,
            "blackbox.c:blackboxGpsHFields",
            b'H',
            4,
            0,
        ),
        (&fields::GPS, "blackbox.c:blackboxGpsGFields", b'G', 11, 12),
        (&fields::SLOW, "blackbox.c:blackboxSlowFields", b'S', 5, 0),
    ];
    let mut rng = Rng::new(1363);
    for round in 0..24 {
        let (rust_fields, name, main, field_count, cond_offset) = specs[round % specs.len()];
        let base = fc.addr(name) as usize;
        let second = (base + 16) as *const c_void;
        // Conditional-Struct: Zeiger (8), i8 (1), vier u8, Bedingung an Stelle 12
        let (conds, conds2) = if cond_offset == 0 {
            (std::ptr::null::<u8>(), std::ptr::null::<u8>())
        } else {
            (
                (base + cond_offset) as *const u8,
                (base + 16 + cond_offset) as *const u8,
            )
        };
        let conditions = Conditions(match round % 4 {
            0 => u64::MAX,
            1 => 1,
            2 => rng.next_u32() as u64 | 1,
            _ => 0x5555_5555_5555_5555,
        });
        fc.write("blackbox.c:blackboxConditionCache", conditions.0);
        fc.write(
            "blackbox.c:xmitState",
            XmitState {
                header_index: 0,
                field_index: -1,
            },
        );
        fc.write("blackbox.c:needComma", false);
        let mut sender = FieldSender::new();
        let mut dev = TestDevice {
            free: 1024,
            per_iter: 64,
            out: Vec::new(),
        };
        let mut budget = Budget(0);
        for tick in 0..200 {
            dev.free = (rng.next_u32() % 201) as i32;
            dev.per_iter = (1 + rng.next_u32() % 64) as u8;
            budget.replenish(&mut dev);
            let start_budget = budget.0;
            let more = sender.send(main, None, rust_fields, conditions, &mut dev, &mut budget);
            let rust_bytes = std::mem::take(&mut dev.out);
            fc.write("blackboxHeaderBudget", start_budget);
            let c_more = send_c(
                main,
                0,
                base as *const c_void,
                second,
                field_count as i32,
                conds,
                conds2,
            );
            let c_bytes = fc.serial_tx(PORT);
            let c_budget: i32 = fc.read("blackboxHeaderBudget");
            assert_eq!(rust_bytes, c_bytes, "Runde {round} Takt {tick}: Bytes");
            assert_eq!(more, c_more, "Runde {round} Takt {tick}: Rückgabe");
            assert_eq!(budget.0, c_budget, "Runde {round} Takt {tick}: Budget");
            if !more {
                break;
            }
        }
        // Nach der Vollendung: ein weiterer Aufruf gibt nichts mehr aus und false.
        budget = Budget(64);
        dev.free = 1024;
        let more = sender.send(main, None, rust_fields, conditions, &mut dev, &mut budget);
        let rust_bytes = std::mem::take(&mut dev.out);
        fc.write("blackboxHeaderBudget", 64);
        let c_more = send_c(
            main,
            0,
            base as *const c_void,
            second,
            field_count as i32,
            conds,
            conds2,
        );
        let c_bytes = fc.serial_tx(PORT);
        assert_eq!(rust_bytes, c_bytes, "Runde {round} nach Vollendung: Bytes");
        assert_eq!(more, c_more, "Runde {round} nach Vollendung: Rückgabe");
        assert!(!more, "Runde {round}: nach Vollendung muss false kommen");
        assert_eq!(budget.0, 64, "Runde {round} nach Vollendung: Budget");
    }
}

// Leere Feldliste: C mit fieldCount 0, Rust mit `&[]`. Nur die Zeilenköpfe
// mit Zeilenende, sonst nichts.
#[test]
fn empty_fields_like_c() {
    let (fc, _) = boot(|_| {});
    open(&fc);
    // SAFETY: Signatur aus blackbox.c:1393; die Adressen stammen aus demselben Build.
    let send_c = unsafe {
        fc.func::<
            extern "C" fn(u8, u8, *const c_void, *const c_void, i32, *const u8, *const u8) -> bool,
        >("blackbox.c:sendFieldDefinition")
    };
    let base = fc.addr("blackbox.c:blackboxMainFields") as usize;
    let second = (base + 16) as *const c_void;
    let conds = (base + 14) as *const u8;
    let conds2 = (base + 30) as *const u8;
    fc.write(
        "blackbox.c:xmitState",
        XmitState {
            header_index: 0,
            field_index: -1,
        },
    );
    fc.write("blackbox.c:needComma", false);
    let mut sender = FieldSender::new();
    let mut dev = TestDevice {
        free: 1024,
        per_iter: 64,
        out: Vec::new(),
    };
    let mut budget = Budget(0);
    for tick in 0..32 {
        budget.replenish(&mut dev);
        let start_budget = budget.0;
        let more = sender.send(
            b'I',
            Some(b'P'),
            &[],
            Conditions(u64::MAX),
            &mut dev,
            &mut budget,
        );
        let rust_bytes = std::mem::take(&mut dev.out);
        fc.write("blackboxHeaderBudget", start_budget);
        let c_more = send_c(b'I', b'P', base as *const c_void, second, 0, conds, conds2);
        let c_bytes = fc.serial_tx(PORT);
        let c_budget: i32 = fc.read("blackboxHeaderBudget");
        assert_eq!(rust_bytes, c_bytes, "Takt {tick}: Bytes");
        assert_eq!(more, c_more, "Takt {tick}: Rückgabe");
        assert_eq!(budget.0, c_budget, "Takt {tick}: Budget");
        if !more {
            break;
        }
    }
}

// `NOT_LOGGING_EVERY_FRAME`: die Gleichheit von `blackboxPInterval` und
// `blackboxIInterval` direkt, nicht nur zufällig.
#[test]
fn interval_equality_like_c() {
    let (fc, mut cfg) = boot(|_| {});
    let pairs: &[(i16, i8)] = &[
        (0, 0),
        (5, 5),
        (-1, -1),
        (127, 127),
        (-128, -128),
        (5, 6),
        (0, 1),
        (-128, 127),
        (1000, 3),
    ];
    for (i_interval, p_interval) in pairs {
        let r = Round {
            mask: 0,
            motor_count: 4,
            dshot: true,
            sensors: 0xFFFF,
            voltage_meter: 1,
            current_meter: 3,
            debug_mode: 1,
            pid_d: [1, 0, 2],
            i_interval: *i_interval,
            p_interval: *p_interval,
            mixer_mode: 0,
            rssi_source: 1,
        };
        let inputs = apply(&fc, &mut cfg, &r);
        let rust = inputs.conditions();
        fc.call("blackbox.c:blackboxBuildConditionCache");
        let c: u64 = fc.read("blackbox.c:blackboxConditionCache");
        assert_eq!(
            rust.0, c,
            "i_interval {i_interval}, p_interval {p_interval}: Cache"
        );
        let bit = 1u64 << bf_io::blackbox::condition::NOT_LOGGING_EVERY_FRAME;
        assert_eq!(
            rust.0 & bit,
            if i32::from(*p_interval) != i32::from(*i_interval) {
                bit
            } else {
                0
            },
            "i_interval {i_interval}, p_interval {p_interval}: NOT_LOGGING_EVERY_FRAME"
        );
    }
}
