// SPDX-License-Identifier: GPL-3.0-or-later
//! DShot-Telemetrie gegen das C-Original (bf-oracle-fc): alle 65536 Rohwerte mit und
//! ohne erweiterte Telemetrie (EDT), 5000 Zyklen mit vier Motoren und die Güte-Statistik
//! über 30 s, alles bitgleich.
//!
//! Die C-Seite wird wie in der Aufgabe beschrieben angesteuert: Konfiguration mit
//! dev_useDshotTelemetry = 1 und dev_motorProtocol = 6, nach dem Boot dshotMotorCount = 4
//! und initDshotTelemetry(looptimeUs); die Rohwerte schreibt der Test direkt in
//! dshotTelemetryState (12 Byte Kopf, je Motor 20 Byte, rawValueState bei Offset 260).

use bf_common::filter::pt1_filter_gain;
use bf_drivers::dshot_telemetry::{
    DSHOT_TELEMETRY_TYPE_eRPM, Quality, Telemetry, DSHOT_EDT_FORCE,
    DSHOT_TELEMETRY_QUALITY_BUCKET_COUNT, DSHOT_TELEMETRY_TYPE_STATE_EVENTS,
};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

const MOTORS: usize = 4;
const LOOPTIME_US: u32 = 125;

/// Offset von motorState in dshotTelemetryState_t (12 Byte Kopf: bool + 2 x u32).
const MOTOR_STATE_OFFSET: usize = 12;
/// Byte-Länge eines dshotTelemetryMotorState_t (rawValue, acht u16, telemetryTypes, maxTemp).
const MOTOR_STATE_SIZE: usize = 20;
/// Offset von rawValueState (nach 8 Motoren und 22 u32 inputBuffer).
const RAW_VALUE_STATE_OFFSET: usize = 260;
/// C: DSHOT_RAW_VALUE_STATE_NOT_PROCESSED (dshot.h:81)
const NOT_PROCESSED: u8 = 1;

/// PGN der Konfigurationsgruppen (C: src/main/pg/pg_ids.h).
const PGN_MOTOR_CONFIG: u16 = 6;
const PGN_RPM_FILTER_CONFIG: u16 = 544;

/// C: src/main/drivers/dshot.h:103 (dshotTelemetryMotorState_t)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MotorStateC {
    raw_value: u16,
    telemetry_data: [u16; 8],
    telemetry_types: u8,
    max_temp: u8,
}

const _: () = assert!(core::mem::size_of::<MotorStateC>() == MOTOR_STATE_SIZE);

/// C: src/main/drivers/dshot.h:53 (dshotTelemetryQuality_t)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct QualityC {
    packet_count_sum: u32,
    invalid_count_sum: u32,
    packet_count_array: [u32; DSHOT_TELEMETRY_QUALITY_BUCKET_COUNT],
    invalid_count_array: [u32; DSHOT_TELEMETRY_QUALITY_BUCKET_COUNT],
    last_bucket_index: u8,
}

const _: () = assert!(core::mem::size_of::<QualityC>() == 92);

struct Rig {
    fc: Fc,
    rust: Telemetry,
}

/// Boot mit DShot-Telemetrie wie in der Aufgabe: dev_useDshotTelemetry = 1,
/// dev_motorProtocol = 6 (DSHOT300); nach dem Boot dshotMotorCount = 4 und
/// initDshotTelemetry(looptimeUs). Wie in tests/dshot_command.rs wird die Motor-Gruppe
/// vor initPhase2 über ihre Bytes gesetzt, damit die Motor-Initialisierung sie schon
/// sieht (dshotPwmDevInit übernimmt dev_useDshotTelemetry in die globale Variable).
fn setup(edt: u8) -> Rig {
    let cfg = test_config();
    let fc = Fc::new();
    fc.call("initPhase1");
    fc.set_config(&cfg);
    let mut motor = fc
        .pg(PGN_MOTOR_CONFIG)
        .expect("motorConfig (PGN 6) bekannt");
    motor[2] = 6; // dev_motorProtocol = MOTOR_PROTOCOL_DSHOT300
    motor[6] = 1; // dev_useDshotTelemetry = 1
    motor[7] = edt; // dev_useDshotEdt
    assert!(fc.set_pg(PGN_MOTOR_CONFIG, &motor), "motorConfig setzen");
    fc.call("writeUnmodifiedConfigToEEPROM");
    // SAFETY: Signatur wie in config/config.h.
    assert!(unsafe { fc.func::<extern "C" fn() -> bool>("readEEPROM") }());
    fc.call("initPhase2");
    fc.call("initPhase3");
    fc.call("bf_acc_scale");

    fc.write("dshotMotorCount", MOTORS as u8);
    // SAFETY: Signatur wie in dshot.c:183 (void initDshotTelemetry(timeUs_t)).
    unsafe { fc.func::<extern "C" fn(u32)>("initDshotTelemetry")(LOOPTIME_US) };

    // Konfigurationswerte nach der Validierung zurücklesen (MotorConfig: motorPoleCount
    // bei Byte 36; RpmFilterConfig: rpm_filter_lpf_hz bei Byte 10, siehe bf-config gen_pg).
    let motor = fc.pg(PGN_MOTOR_CONFIG).expect("motorConfig");
    let pole_count = motor[36];
    let rpm = fc
        .pg(PGN_RPM_FILTER_CONFIG)
        .expect("rpmFilterConfig (PGN 544)");
    let lpf_hz = u16::from_le_bytes([rpm[10], rpm[11]]);

    // Der geprüfte Zweig muss wirklich laufen: Telemetrie aktiviert, Faktor und
    // Filter wie auf der Rust-Seite berechnet.
    assert!(
        fc.read::<bool>("useDshotTelemetry"),
        "C: useDshotTelemetry nicht gesetzt"
    );
    let expected_hz = 100.0f32 / 60.0f32 / (f32::from(pole_count) / 2.0);
    assert_eq!(
        fc.read::<f32>("erpmToHz").to_bits(),
        expected_hz.to_bits(),
        "C: erpmToHz aus initDshotTelemetry"
    );
    assert_eq!(
        fc.read::<bool>("edtAlwaysDecode"),
        edt == DSHOT_EDT_FORCE,
        "C: edtAlwaysDecode"
    );
    // C: static pt1Filter_t motorFreqLpf[8] = { state, k } (dshot.c:157, filter.h:37).
    let c_lpf = fc.read::<[[f32; 2]; 8]>("motorFreqLpf");
    let expected_k = pt1_filter_gain(f32::from(lpf_hz), LOOPTIME_US as f32 * 1e-6);
    assert_eq!(
        c_lpf[0][0].to_bits(),
        0.0f32.to_bits(),
        "C: Filterzustand frisch"
    );
    assert_eq!(
        c_lpf[0][1].to_bits(),
        expected_k.to_bits(),
        "C: Filterverstärkung aus initDshotTelemetry"
    );
    assert_eq!(
        c_lpf[MOTORS][1].to_bits(),
        0.0f32.to_bits(),
        "C: Filter ab Motor 4 uninitialisiert"
    );

    let rust = Telemetry::new(MOTORS, pole_count, edt, lpf_hz, LOOPTIME_US);
    Rig { fc, rust }
}

/// Schreibt die Rohwerte auf beiden Seiten und meldet den Rahmen als unverarbeitet.
fn feed(rig: &mut Rig, raws: [u16; MOTORS]) {
    let base = rig.fc.addr("dshotTelemetryState") as *mut u8;
    for (i, &raw) in raws.iter().enumerate() {
        // SAFETY: motorState[i] bei Offset 12 + i*20 laut dshotTelemetryState_t; i < 4 < 8.
        unsafe {
            base.add(MOTOR_STATE_OFFSET + i * MOTOR_STATE_SIZE)
                .cast::<u16>()
                .write_unaligned(raw)
        };
        rig.rust.motors[i].raw = raw;
    }
    // SAFETY: rawValueState bei Offset 260; NOT_PROCESSED = 1 (dshot.h:81). Ein Byte
    // genügt, weil die Zustände 0..2 in das niedrigste Byte passen (-fshort-enums).
    unsafe { base.add(RAW_VALUE_STATE_OFFSET).write(NOT_PROCESSED) };
    rig.rust.pending = true;
}

/// Setzt die Typ-Bits aller Motoren auf beiden Seiten auf 0 (nur für die Zählung
/// der Dekodierzweige pro Rahmen; die übrige Dynamik bleibt unverändert).
fn reset_types(rig: &mut Rig) {
    let base = rig.fc.addr("dshotTelemetryState") as *mut u8;
    for i in 0..MOTORS {
        // SAFETY: telemetryTypes bei Offset 12 + i*20 + 18; i < 4 < 8.
        unsafe {
            base.add(MOTOR_STATE_OFFSET + i * MOTOR_STATE_SIZE + 18)
                .write(0)
        };
        rig.rust.motors[i].types = 0;
    }
}

/// Setzt die Typ-Bits eines Motors auf der C-Seite (z. B. die EDT-Freigabe, die der
/// Interrupt in C setzt: pwm_output_dshot_shared.c:317).
fn set_types_c(fc: &Fc, motor: usize, types: u8) {
    let base = fc.addr("dshotTelemetryState") as *mut u8;
    // SAFETY: telemetryTypes bei Offset 12 + motor*20 + 18; motor < 8.
    unsafe {
        base.add(MOTOR_STATE_OFFSET + motor * MOTOR_STATE_SIZE + 18)
            .write(types)
    };
}

/// Wertet auf der C-Seite aus (updateDshotTelemetry).
fn update_c(fc: &Fc) {
    fc.call("updateDshotTelemetry");
}

/// Liest den Motorzustand aus dshotTelemetryState.
fn c_motor(fc: &Fc, i: usize) -> MotorStateC {
    let base = fc.addr("dshotTelemetryState") as *const u8;
    // SAFETY: motorState[i] bei Offset 12 + i*20; MotorStateC ist #[repr(C)] wie der
    // C-Typ (20 Byte, siehe size_of-Assert).
    unsafe {
        base.add(MOTOR_STATE_OFFSET + i * MOTOR_STATE_SIZE)
            .cast::<MotorStateC>()
            .read_unaligned()
    }
}

/// Vergleicht den vollständigen Zustand beider Seiten bitgleich.
fn compare(rig: &Rig, ctx: &str) {
    let fc = &rig.fc;
    let rust = &rig.rust;
    let c_freq = fc.read::<[f32; 8]>("motorFrequencyHz");
    let c_rpm = fc.read::<[f32; 8]>("dshotRpm");
    assert_eq!(
        rust.min_frequency_hz.to_bits(),
        fc.read::<f32>("minMotorFrequencyHz").to_bits(),
        "min_frequency_hz ({ctx})"
    );
    assert_eq!(
        rust.rpm_average.to_bits(),
        fc.read::<f32>("dshotRpmAverage").to_bits(),
        "rpm_average ({ctx})"
    );
    for i in 0..8usize {
        let c = c_motor(fc, i);
        let m = &rust.motors[i];
        assert_eq!(m.raw, c.raw_value, "raw[{i}] ({ctx})");
        assert_eq!(m.data, c.telemetry_data, "data[{i}] ({ctx})");
        assert_eq!(m.types, c.telemetry_types, "types[{i}] ({ctx})");
        assert_eq!(m.max_temp, c.max_temp, "max_temp[{i}] ({ctx})");
        assert_eq!(m.rpm.to_bits(), c_rpm[i].to_bits(), "rpm[{i}] ({ctx})");
        assert_eq!(
            m.frequency_hz.to_bits(),
            c_freq[i].to_bits(),
            "frequency_hz[{i}] ({ctx})"
        );
        assert_eq!(rust.erpm(i), c.telemetry_data[0], "erpm[{i}] ({ctx})");
    }
    assert!(!rust.pending, "pending nach update ({ctx})");
    // SAFETY: Signatur wie in dshot.c:347 (bool isDshotTelemetryActive(void)).
    let c_active = unsafe { fc.func::<extern "C" fn() -> bool>("isDshotTelemetryActive") }();
    assert_eq!(rust.all_active(), c_active, "all_active ({ctx})");
}

/// Alle 65536 Rohwerte, ohne EDT (alles eRPM) und mit EDT (FORCE), dazu der Pfad,
/// der die EDT-Freigabe aus den Typ-Bits liest (useDshotEdt = ON mit gesetztem Bit,
/// wie der Interrupt sie in C setzt).
#[test]
fn raw_values_match_c() {
    // Ohne EDT: jedes Rahmenbild wird als eRPM dekodiert.
    sweep(0, true, 0x10000, "ohne EDT");
    // Mit EDT (FORCE): gerade Typ-Nibbles ab 2 liefern erweiterte Typen.
    sweep(DSHOT_EDT_FORCE, true, 0x10000, "EDT FORCE");
    // EDT über die Typ-Bits (ON): wie der Interrupt nach der EDT-Freigabe.
    sweep(1, false, 0x2000, "EDT über Typ-Bits");
}

/// Ein Sweep über `len` Rohwerte. `reset` nullt die Typ-Bits vor jedem Rahmen, damit
/// die Dekodierzweige pro Rahmen zählbar sind; ohne Reset bleibt die Dynamik wie in C.
fn sweep(edt: u8, reset: bool, len: u32, mode: &str) {
    let mut rig = setup(edt);
    if !reset {
        // EDT-Freigabe wie der Interrupt: telemetryTypes = 1 << STATE_EVENTS
        // (C: pwm_output_dshot_shared.c:317), auf beiden Seiten.
        for i in 0..MOTORS {
            set_types_c(&rig.fc, i, 1 << DSHOT_TELEMETRY_TYPE_STATE_EVENTS);
            rig.rust.motors[i].types = 1 << DSHOT_TELEMETRY_TYPE_STATE_EVENTS;
        }
    }

    let mut n_erpm = 0usize;
    let mut n_edt = 0usize;
    let mut n_invalid = 0usize;
    let mut edt_bits = 0u8;
    let mut n_zero = 0usize;

    for raw in 0..len {
        let raw = raw as u16;
        if reset {
            reset_types(&mut rig);
        }
        feed(&mut rig, [raw; MOTORS]);
        update_c(&rig.fc);
        rig.rust.update();
        compare(&rig, &format!("raw={raw:#06x} mode={mode}"));

        let types = rig.rust.motors[0].types;
        if reset {
            // Ein Rahmen setzt höchstens ein Typ-Bit.
            match types {
                0 => n_invalid += 1,
                t if t == 1 << DSHOT_TELEMETRY_TYPE_eRPM => {
                    n_erpm += 1;
                    if raw == 0x0fff {
                        n_zero += 1;
                        assert_eq!(rig.rust.motors[0].data[0], 0, "0x0fff ergibt 0 ({mode})");
                    }
                }
                t => {
                    n_edt += 1;
                    edt_bits |= t;
                }
            }
        } else {
            // Ohne Reset zählt nur, was über die voreingestellte Freigabe
            // (Bit 7) hinaus dekodiert wurde.
            edt_bits |= types;
            if types & (1 << DSHOT_TELEMETRY_TYPE_eRPM) != 0 {
                n_erpm += 1;
            }
        }
    }

    if reset {
        assert_eq!(
            n_erpm + n_edt + n_invalid,
            len as usize,
            "Zweigzähler ({mode})"
        );
        assert!(n_erpm > 0, "eRPM-Zweig nie getroffen ({mode})");
        assert!(n_invalid > 0, "INVALID-Zweig nie getroffen ({mode})");
        assert!(n_zero > 0, "0x0fff nie getroffen ({mode})");
        if edt == DSHOT_EDT_FORCE {
            assert!(n_edt > 0, "EDT-Zweig nie getroffen ({mode})");
            assert_eq!(edt_bits, 0xfe, "alle erweiterten Typen getroffen ({mode})");
        } else {
            assert_eq!(n_edt, 0, "ohne EDT nie ein erweiterter Typ ({mode})");
        }
    } else {
        // Ohne Reset: die Freigabe aus den Typ-Bits muss wirken (edtAlwaysDecode ist
        // hier falsch, setup prüft das). Bits 1..6 können nur durch dekodierte
        // EDT-Rahmen gesetzt werden, Bit 7 ist die voreingestellte Freigabe.
        assert!(n_erpm > 0, "eRPM-Zweig nie getroffen ({mode})");
        assert_ne!(
            edt_bits & 0x7e,
            0,
            "keine erweiterten Typen dekodiert ({mode})"
        );
        assert!(
            rig.rust.motors[0].data.iter().any(|&v| v != 0),
            "keine Daten dekodiert ({mode})"
        );
    }
}

/// 5000 Zyklen mit vier Motoren und zufälligen Rohwerten; alle 1000 Zyklen wird
/// auf beiden Seiten aufgeräumt (dshotCleanTelemetryData), wobei Drehzahl, Frequenz
/// und Mittelwert wie in C erhalten bleiben.
#[test]
fn cycles_match_c() {
    let mut rig = setup(DSHOT_EDT_FORCE);
    let mut rng = Rng::new(1);

    let mut n_erpm = 0usize;
    let mut n_edt = 0usize;
    let mut n_invalid = 0usize;
    let mut n_average = 0usize;
    let mut n_active = 0usize;
    let mut n_inactive = 0usize;
    let mut n_cleans = 0usize;

    for cycle in 0..5000usize {
        reset_types(&mut rig);
        let mut raws = [0u16; MOTORS];
        for raw in raws.iter_mut() {
            *raw = rng.next_u32() as u16;
        }
        // Feste Muster garantieren alle Zweige: gültiges eRPM, EDT-Temperatur,
        // ungültiger Rahmen, eRPM mit Wert 0 (0x0fff).
        if cycle.is_multiple_of(64) {
            raws = [0x0001, 0x0200, 0x0000, 0x0fff];
        }
        feed(&mut rig, raws);
        update_c(&rig.fc);
        rig.rust.update();
        // Zweiter Aufruf ohne neue Rohwerte: beide Seiten dürfen nichts tun
        // (C: rawValueState == PROCESSED, Rust: pending falsch).
        update_c(&rig.fc);
        rig.rust.update();
        compare(&rig, &format!("cycle={cycle}"));

        let mut cycle_erpm = 0usize;
        for m in rig.rust.motors.iter().take(MOTORS) {
            match m.types {
                0 => n_invalid += 1,
                t if t == 1 << DSHOT_TELEMETRY_TYPE_eRPM => {
                    n_erpm += 1;
                    cycle_erpm += 1;
                }
                _ => n_edt += 1,
            }
        }
        if cycle_erpm > 0 {
            n_average += 1;
        }
        if rig.rust.all_active() {
            n_active += 1;
        } else {
            n_inactive += 1;
        }

        if cycle % 1000 == 999 {
            rig.fc.call("dshotCleanTelemetryData");
            rig.rust.clean();
            compare(&rig, &format!("clean cycle={cycle}"));
            assert!(
                rig.rust
                    .motors
                    .iter()
                    .all(|m| m.raw == 0 && m.data == [0; 8] && m.types == 0 && m.max_temp == 0),
                "clean nullt die Rohdaten (cycle={cycle})"
            );
            assert!(!rig.rust.pending, "clean setzt pending zurück");
            n_cleans += 1;
        }
    }

    assert!(n_erpm > 0, "eRPM-Zweig nie getroffen");
    assert!(n_edt > 0, "EDT-Zweig nie getroffen");
    assert!(n_invalid > 0, "INVALID-Zweig nie getroffen");
    assert!(n_average > 0, "Mittelwert-Zweig nie getroffen");
    assert!(n_active > 0, "all_active nie wahr");
    assert!(n_inactive > 0, "all_active nie falsch");
    assert_eq!(n_cleans, 5, "clean-Zyklen");
}

/// Güte-Statistik über 30 s gegen C: updateDshotTelemetryQuality und
/// getDshotTelemetryMotorInvalidPercent für einen aktiven und einen inaktiven Motor,
/// mit einer Pause von 1,5 s ohne Pakete.
#[test]
fn quality_matches_c() {
    let rig = setup(0);
    let fc = &rig.fc;
    // SAFETY: Signaturen wie in dshot.c:421 und dshot.c:405.
    let c_update = unsafe {
        fc.func::<extern "C" fn(*mut QualityC, bool, u32)>("updateDshotTelemetryQuality")
    };
    let c_percent =
        unsafe { fc.func::<extern "C" fn(u8) -> i16>("getDshotTelemetryMotorInvalidPercent") };
    let quality_base = fc.addr("dshotTelemetryQuality") as *mut QualityC;

    // Motor 0 meldet eRPM (aktiv), Motor 1 nicht (inaktiv).
    set_types_c(fc, 0, 1 << DSHOT_TELEMETRY_TYPE_eRPM);

    let mut rust = [Quality::default(), Quality::default()];

    // Vor dem ersten Paket: aktiv ohne Pakete ergibt 0, inaktiv ergibt 10000.
    assert_eq!(c_percent(0), rust[0].invalid_percent(true), "leer, aktiv");
    assert_eq!(
        c_percent(1),
        rust[1].invalid_percent(false),
        "leer, inaktiv"
    );
    assert_eq!(rust[0].invalid_percent(true), 0);
    assert_eq!(rust[1].invalid_percent(false), 10000);

    let mut rng = Rng::new(7);
    let mut n_steps = 0usize;
    let mut n_invalid = 0usize;
    let mut n_rollovers = 0usize;

    for now_ms in 0..30_000u32 {
        // 1,5 s Pause ohne Pakete: die Abschnitte davor bleiben stehen, bis der
        // Index sie wieder erreicht (rollendes Fenster wie in C).
        if (10_000..11_500).contains(&now_ms) {
            continue;
        }
        let valid = !rng.next_u32().is_multiple_of(8);
        let prev_index = rust[0].last_bucket_index;
        for (slot, r) in rust.iter_mut().enumerate() {
            // SAFETY: quality_base + slot*92 liegt im Array dshotTelemetryQuality[8].
            unsafe { c_update(quality_base.add(slot), valid, now_ms) };
            r.update(valid, now_ms);
        }
        if !valid {
            n_invalid += 1;
        }
        n_steps += 1;

        for (slot, r) in rust.iter().enumerate() {
            // SAFETY: wie oben; QualityC ist #[repr(C)] wie der C-Typ (92 Byte).
            let c = unsafe { quality_base.add(slot).read_unaligned() };
            let ctx = format!("now_ms={now_ms} slot={slot}");
            assert_eq!(
                c.packet_count_sum, r.packet_count_sum,
                "packetCountSum ({ctx})"
            );
            assert_eq!(
                c.invalid_count_sum, r.invalid_count_sum,
                "invalidCountSum ({ctx})"
            );
            assert_eq!(
                c.packet_count_array, r.packet_count_array,
                "packetCountArray ({ctx})"
            );
            assert_eq!(
                c.invalid_count_array, r.invalid_count_array,
                "invalidCountArray ({ctx})"
            );
            assert_eq!(
                c.last_bucket_index, r.last_bucket_index,
                "lastBucketIndex ({ctx})"
            );
        }
        if rust[0].last_bucket_index != prev_index {
            n_rollovers += 1;
        }
        assert_eq!(
            c_percent(0),
            rust[0].invalid_percent(true),
            "invalid_percent aktiv (now_ms={now_ms})"
        );
        assert_eq!(
            c_percent(1),
            rust[1].invalid_percent(false),
            "invalid_percent inaktiv (now_ms={now_ms})"
        );
    }

    assert!(n_steps > 28_000, "zu wenige Schritte: {n_steps}");
    assert!(n_invalid > 0, "kein ungültiges Paket");
    assert!(n_rollovers > 0, "kein Abschnittswechsel");
    assert!(rust[0].packet_count_sum > 0, "keine Pakete gezählt");
}

/// update ohne gesetztes `pending`: C `rawValueState` ist nach dem Boot 0
/// (INVALID, nicht NOT_PROCESSED), `updateDshotTelemetry` kehrt früh zurück;
/// Rust `pending` ist false. Der Zustand muss unverändert bleiben.
#[test]
fn update_without_pending_matches_c() {
    let mut rig = setup(0);
    update_c(&rig.fc);
    rig.rust.update();
    // SAFETY: rawValueState bei Offset 260; muss 0 bleiben.
    assert_eq!(
        unsafe {
            (rig.fc.addr("dshotTelemetryState") as *const u8)
                .add(RAW_VALUE_STATE_OFFSET)
                .read_unaligned()
        },
        0,
        "C: rawValueState ohne pending"
    );
    compare(&rig, "ohne pending");
}

/// 0 Motoren: C `updateDshotTelemetry` setzt `minMotorFrequencyHz` auf FLT_MAX
/// und läuft ohne Schleife; Rust `new(0, …)` und `update` genauso. Die
/// Dekodierung findet statt, weil `motorCount` 0 ist, nicht weil `pending` fehlt.
#[test]
fn zero_motors_matches_c() {
    let mut rig = setup(0);
    rig.fc.write("dshotMotorCount", 0u8);
    let motor = rig.fc.pg(PGN_MOTOR_CONFIG).expect("motorConfig");
    let pole_count = motor[36];
    let rpm = rig.fc.pg(PGN_RPM_FILTER_CONFIG).expect("rpmFilterConfig");
    let lpf_hz = u16::from_le_bytes([rpm[10], rpm[11]]);
    rig.rust = Telemetry::new(0, pole_count, 0, lpf_hz, LOOPTIME_US);
    // Rahmen als unverarbeitet melden, obwohl es keinen Motor gibt.
    // SAFETY: rawValueState bei Offset 260.
    unsafe {
        (rig.fc.addr("dshotTelemetryState") as *mut u8)
            .add(RAW_VALUE_STATE_OFFSET)
            .write(NOT_PROCESSED)
    };
    rig.rust.pending = true;
    update_c(&rig.fc);
    rig.rust.update();
    assert_eq!(rig.rust.min_frequency_hz, f32::MAX, "min ohne Motoren");
    compare(&rig, "0 Motoren");
}

/// Erster Güte-Aufruf mit Abschnitt ≠ 0: C zieht den (leeren) Abschnitt aus den
/// Summen und setzt `lastBucketIndex`; Rust genauso. Darauf folgt der Wechsel
/// von Abschnitts 9 nach 0.
#[test]
fn quality_first_bucket_nonzero_matches_c() {
    let rig = setup(0);
    let fc = &rig.fc;
    // SAFETY: Signaturen wie in dshot.c:421 und dshot.c:405.
    let c_update = unsafe {
        fc.func::<extern "C" fn(*mut QualityC, bool, u32)>("updateDshotTelemetryQuality")
    };
    let c_percent =
        unsafe { fc.func::<extern "C" fn(u8) -> i16>("getDshotTelemetryMotorInvalidPercent") };
    let quality_base = fc.addr("dshotTelemetryQuality") as *mut QualityC;
    set_types_c(fc, 0, 1 << DSHOT_TELEMETRY_TYPE_eRPM);
    let mut rust = Quality::default();
    for (now_ms, valid) in [(500, true), (999, false), (1000, true), (1001, false)] {
        // quality_base + 0 liegt im Array dshotTelemetryQuality[8].
        c_update(quality_base, valid, now_ms);
        rust.update(valid, now_ms);
        // SAFETY: wie oben; QualityC ist #[repr(C)] wie der C-Typ (92 Byte).
        let c = unsafe { quality_base.read_unaligned() };
        assert_eq!(
            c.packet_count_sum, rust.packet_count_sum,
            "packetCountSum ({now_ms})"
        );
        assert_eq!(
            c.invalid_count_sum, rust.invalid_count_sum,
            "invalidCountSum ({now_ms})"
        );
        assert_eq!(
            c.packet_count_array, rust.packet_count_array,
            "packetCountArray ({now_ms})"
        );
        assert_eq!(
            c.invalid_count_array, rust.invalid_count_array,
            "invalidCountArray ({now_ms})"
        );
        assert_eq!(
            c.last_bucket_index, rust.last_bucket_index,
            "lastBucketIndex ({now_ms})"
        );
        assert_eq!(
            c_percent(0),
            rust.invalid_percent(true),
            "invalid_percent ({now_ms})"
        );
    }
}

/// Rundungsgrenzen von `invalid_percent`: exakt x,5 in 1/100 % muss wie C
/// `lrintf` auf das gerade Nachbarwert runden (312,5 → 312; 937,5 → 938).
/// Die Summen werden direkt gesetzt, weil der Weg über `update` diese Werte
/// nicht deterministisch erzeugt.
#[test]
fn invalid_percent_rounding_ties_match_c() {
    let rig = setup(0);
    let fc = &rig.fc;
    // SAFETY: Signatur wie in dshot.c:405.
    let c_percent =
        unsafe { fc.func::<extern "C" fn(u8) -> i16>("getDshotTelemetryMotorInvalidPercent") };
    let quality_base = fc.addr("dshotTelemetryQuality") as *mut QualityC;
    set_types_c(fc, 0, 1 << DSHOT_TELEMETRY_TYPE_eRPM);
    for (packet, invalid, expected) in [
        (32u32, 1u32, 312i16),
        (32, 3, 938),
        (16, 1, 625),
        (1, 1, 10000),
        (0, 0, 0),
    ] {
        // SAFETY: quality_base + 0 liegt im Array dshotTelemetryQuality[8].
        unsafe {
            quality_base.write_unaligned(QualityC {
                packet_count_sum: packet,
                invalid_count_sum: invalid,
                ..Default::default()
            })
        };
        let rust = Quality {
            packet_count_sum: packet,
            invalid_count_sum: invalid,
            ..Default::default()
        };
        assert_eq!(
            c_percent(0),
            rust.invalid_percent(true),
            "{packet}/{invalid}"
        );
        assert_eq!(
            rust.invalid_percent(true),
            expected,
            "Erwartung {packet}/{invalid}"
        );
    }
    // Inaktiv ergibt 10000, unabhängig von den Summen.
    assert_eq!(c_percent(1), 10000, "inaktiv");
    assert_eq!(Quality::default().invalid_percent(false), 10000, "inaktiv");
}

/// Vorgabe aus der Aufgabe: `pole_count` 0 wird wie 2 behandelt (in C wäre der
/// Umrechnungsfaktor unendlich). Rust-only, weil C hier nicht nachbildbar ist:
/// zwei Instanzen mit `pole_count` 0 und 2 müssen bitgleich auswerten.
#[test]
fn pole_count_zero_behaves_like_two() {
    let mut a = Telemetry::new(MOTORS, 0, 0, 20, LOOPTIME_US);
    let mut b = Telemetry::new(MOTORS, 2, 0, 20, LOOPTIME_US);
    for t in [&mut a, &mut b] {
        t.motors[0].raw = 0x0001;
        t.motors[1].raw = 0x0fff;
        t.pending = true;
        t.update();
    }
    assert_eq!(a.motors[0].rpm.to_bits(), b.motors[0].rpm.to_bits(), "rpm");
    assert_eq!(
        a.motors[0].frequency_hz.to_bits(),
        b.motors[0].frequency_hz.to_bits(),
        "frequency_hz"
    );
    assert_eq!(
        a.min_frequency_hz.to_bits(),
        b.min_frequency_hz.to_bits(),
        "min"
    );
    assert_eq!(a.rpm_average.to_bits(), b.rpm_average.to_bits(), "average");
}

/// Vorgabe aus der Aufgabe: `motor_count` wird auf 8 begrenzt (in C lief die
/// zweite Schleife von `updateDshotTelemetry` bei mehr Motoren über das Array
/// hinaus). Rust-only: `new(12, …)` darf nicht abstürzen und muss auswerten.
#[test]
fn motor_count_clamped_to_max() {
    let mut t = Telemetry::new(12, 2, 0, 20, LOOPTIME_US);
    t.motors[0].raw = 0x0001;
    t.pending = true;
    t.update();
    assert!(!t.pending, "pending nach update");
    assert!(t.min_frequency_hz.is_finite(), "min ist endlich");
    assert!(t.motors[0].rpm > 0.0, "rpm gesetzt");
}
