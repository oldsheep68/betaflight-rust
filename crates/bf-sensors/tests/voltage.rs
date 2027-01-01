// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/voltage.c

//! Vergleichstests der Spannungsmessung gegen den C-Originalcode (`bf-oracle-fc`).
//! Das Orakel ist ohne `USE_ADC` übersetzt, `voltageMeterADCRefresh` ist dort ein
//! Stub. Verglichen werden deshalb die Bausteine, aus denen er besteht:
//! `voltageAdcToVoltage`, `pt1FilterGain`/`pt1FilterInit`/`pt1FilterApply`,
//! `voltageStableUpdate`/`voltageIsStable` und `voltageMeterReset`.

use bf_common::filter::pt1_filter_gain;
use bf_config::gen_pg::{BatteryConfig, VoltageSensorADCConfig};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use bf_sensors::voltage::{
    adc_to_voltage, VoltageAdc, VoltageMeter, FAST_VOLTAGE_TASK_FREQ_HZ, SLOW_VOLTAGE_TASK_FREQ_HZ,
    VOLTAGE_STABLE_MAX_DELTA, VOLTAGE_STABLE_TICK_MS,
};

/// C: src/main/common/filter.h:37 (pt1Filter_t)
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CPt1Filter {
    state: f32,
    k: f32,
}

/// C: src/main/sensors/voltage.h:50 (voltageMeter_t, mit USE_BATTERY_VOLTAGE_SAG_COMPENSATION)
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CVoltageMeter {
    display_filtered: u16,
    stable_prev_filtered: u16,
    stable_last_update: u32,
    stable_bits: u16,
    unfiltered: u16,
    sag_filtered: u16,
    low_voltage_cutoff: bool,
}
const _: () = assert!(core::mem::size_of::<CVoltageMeter>() == 16);
const _: () = assert!(core::mem::offset_of!(CVoltageMeter, display_filtered) == 0);
const _: () = assert!(core::mem::offset_of!(CVoltageMeter, stable_prev_filtered) == 2);
const _: () = assert!(core::mem::offset_of!(CVoltageMeter, stable_last_update) == 4);
const _: () = assert!(core::mem::offset_of!(CVoltageMeter, stable_bits) == 8);
const _: () = assert!(core::mem::offset_of!(CVoltageMeter, unfiltered) == 10);
const _: () = assert!(core::mem::offset_of!(CVoltageMeter, sag_filtered) == 12);
const _: () = assert!(core::mem::offset_of!(CVoltageMeter, low_voltage_cutoff) == 14);

fn battery_config(display_period: u8, sag_period: u8) -> BatteryConfig {
    BatteryConfig {
        vbatnotpresentcellvoltage: 330,
        lvcPercentage: 100,
        voltageMeterSource: 1,
        currentMeterSource: 1,
        useVBatAlerts: 1,
        useConsumptionAlerts: 0,
        vbathysteresis: 1,
        vbatDisplayLpfPeriod: display_period,
        ibatLpfPeriod: 10,
        vbatDurationForWarning: 0,
        vbatDurationForCritical: 0,
        vbatSagLpfPeriod: sag_period,
        isBatteryContinueEnabled: 0,
    }
}

/// Alle 4096 Rohwerte mit 200 Einstellungen gegen `voltageAdcToVoltage` (3300 mV).
#[test]
fn adc_to_voltage_matches_c() {
    let fc = Fc::new();
    // SAFETY: Signaturen wie in adcinternal.h und voltage.c:161; der
    // Konfigurationszeiger zeigt auf die drei Bytes von voltageSensorADCConfig_t.
    let c_vref = unsafe { fc.func::<extern "C" fn() -> u16>("getVrefMv") };
    let c_adc = unsafe { fc.func::<extern "C" fn(u16, *const u8) -> u16>("voltageAdcToVoltage") };
    assert_eq!(c_vref(), 3300, "Orakel rechnet nicht mit 3300 mV");

    // Feste Grenzfälle plus deterministische Zufallswerte. Teiler und Multiplikator
    // bleiben >= 1: Die Division durch 0 löst auf dem PC (x86) eine Exception aus,
    // das Verhalten bei 0 prüft `adc_to_voltage_zero_divider_is_zero` ohne C.
    let mut settings = vec![
        (110u8, 10u8, 1u8), // Standard
        (255, 255, 255),
        (0, 1, 1),
        (1, 1, 1),
        (255, 1, 1),
        (1, 255, 1),
        (1, 1, 255),
        (110, 1, 255),
        (110, 255, 1),
        (0, 255, 255),
        (128, 64, 2),
        (200, 100, 3),
    ];
    let mut rng = Rng::new(1);
    while settings.len() < 200 {
        let scale = (rng.next_u32() % 256) as u8;
        let divider = (rng.next_u32() % 255 + 1) as u8;
        let multiplier = (rng.next_u32() % 255 + 1) as u8;
        settings.push((scale, divider, multiplier));
    }

    for &(scale, divider, multiplier) in &settings {
        let cfg = VoltageSensorADCConfig {
            vbatscale: scale,
            vbatresdivval: divider,
            vbatresdivmultiplier: multiplier,
        };
        // C: voltageSensorADCConfig_t, drei Bytes in dieser Reihenfolge.
        let c_cfg = [scale, divider, multiplier];
        for raw in 0..4096u16 {
            let rust = adc_to_voltage(raw, &cfg, 3300);
            let c = c_adc(raw, c_cfg.as_ptr());
            assert_eq!(
                rust, c,
                "scale={scale} divider={divider} multiplier={multiplier} raw={raw}"
            );
        }
    }
}

/// Teiler 0 nur in beschädigten Konfigurationen: Ergebnis 0 wie auf dem Cortex-M.
#[test]
fn adc_to_voltage_zero_divider_is_zero() {
    // Auf dem PC würde das C-Original hier mit einer Exception abbrechen, deshalb
    // steht hier bewusst kein C-Vergleich.
    for raw in [0u16, 1, 2048, 4095] {
        let cfg = VoltageSensorADCConfig {
            vbatscale: 110,
            vbatresdivval: 0,
            vbatresdivmultiplier: 1,
        };
        assert_eq!(adc_to_voltage(raw, &cfg, 3300), 0, "Teiler 0, raw={raw}");
        let cfg = VoltageSensorADCConfig {
            vbatscale: 110,
            vbatresdivval: 10,
            vbatresdivmultiplier: 0,
        };
        assert_eq!(
            adc_to_voltage(raw, &cfg, 3300),
            0,
            "Multiplikator 0, raw={raw}"
        );
        let cfg = VoltageSensorADCConfig {
            vbatscale: 110,
            vbatresdivval: 0,
            vbatresdivmultiplier: 0,
        };
        assert_eq!(adc_to_voltage(raw, &cfg, 3300), 0, "beide 0, raw={raw}");
    }
}

/// Filterkette aus `VoltageAdc::refresh` gegen die C-Bausteine zusammengesetzt.
#[test]
fn refresh_filter_matches_c() {
    let fc = Fc::new();
    // SAFETY: Signaturen wie in common/filter.h (pt1Filter_t = { float state; float k; })
    // und voltage.c:161.
    let c_gain = unsafe { fc.func::<extern "C" fn(f32, f32) -> f32>("pt1FilterGain") };
    let c_init = unsafe { fc.func::<extern "C" fn(*mut CPt1Filter, f32)>("pt1FilterInit") };
    let c_apply =
        unsafe { fc.func::<extern "C" fn(*mut CPt1Filter, f32) -> f32>("pt1FilterApply") };
    let c_adc = unsafe { fc.func::<extern "C" fn(u16, *const u8) -> u16>("voltageAdcToVoltage") };

    let cfg = VoltageSensorADCConfig {
        vbatscale: 110,
        vbatresdivval: 10,
        vbatresdivmultiplier: 1,
    };
    let c_cfg = [110u8, 10, 1];

    // (vbatDisplayLpfPeriod, vbatSagLpfPeriod, sag)
    let combos = [
        (30u8, 2u8, false), // C-Standard, ohne Sag
        (30, 2, true),
        (10, 10, true),
        (255, 255, true),
        (1, 1, false),
        (100, 50, true),
    ];

    for &(display_period, sag_period, sag) in &combos {
        let bat = battery_config(display_period, sag_period);
        let mut adc = VoltageAdc::new(&bat, sag);
        // Sentinel: ohne Sag-Kompensation muss out.sag unverändert bleiben.
        let mut out = VoltageMeter {
            sag: 4242,
            ..VoltageMeter::default()
        };

        // C-Seite: Filter aus den C-Bausteinen zusammensetzen, Gain mit denselben
        // Makros wie in voltageMeterADCInit (GET_BATTERY_LPF_FREQUENCY, HZ_TO_INTERVAL).
        let freq_hz = if sag {
            FAST_VOLTAGE_TASK_FREQ_HZ
        } else {
            SLOW_VOLTAGE_TASK_FREQ_HZ
        };
        let f_cut_display = 1.0f32 / (display_period as f32 / 10.0f32);
        let d_t = 1.0f32 / freq_hz as f32;
        let k_display = c_gain(f_cut_display, d_t);
        assert_eq!(
            pt1_filter_gain(f_cut_display, d_t).to_bits(),
            k_display.to_bits(),
            "Gain display period={display_period} sag={sag}"
        );
        let mut c_display_filter = CPt1Filter::default();
        c_init(&mut c_display_filter, k_display);

        let mut c_sag_filter = CPt1Filter::default();
        if sag {
            let f_cut_sag = 1.0f32 / (sag_period as f32 / 10.0f32);
            let d_t_sag = 1.0f32 / FAST_VOLTAGE_TASK_FREQ_HZ as f32;
            let k_sag = c_gain(f_cut_sag, d_t_sag);
            assert_eq!(
                pt1_filter_gain(f_cut_sag, d_t_sag).to_bits(),
                k_sag.to_bits(),
                "Gain sag period={sag_period}"
            );
            c_init(&mut c_sag_filter, k_sag);
        }

        // Rohwertfolge: Rampe über alle 4096 Werte, dann deterministische Zufallswerte.
        let mut rng = Rng::new(7);
        let raws = (0..4096u16).chain((0..4096).map(|_| (rng.next_u32() & 0xFFF) as u16));

        for raw in raws {
            adc.refresh(raw, &cfg, 3300, &mut out);

            // C: uint16_t filteredDisplaySample = pt1FilterApply(...); die Umwandlung
            // float -> uint16_t schneidet ab, die Werte bleiben hier in 0..4095.
            let c_filtered = c_apply(&mut c_display_filter, raw as f32) as u16;
            let c_display = c_adc(c_filtered, c_cfg.as_ptr());
            let c_unfiltered = c_adc(raw, c_cfg.as_ptr());
            assert_eq!(
                out.display, c_display,
                "display sag={sag} period={display_period} raw={raw}"
            );
            assert_eq!(out.unfiltered, c_unfiltered, "unfiltered raw={raw}");
            if sag {
                let c_filtered_sag = c_apply(&mut c_sag_filter, raw as f32) as u16;
                let c_sag = c_adc(c_filtered_sag, c_cfg.as_ptr());
                assert_eq!(out.sag, c_sag, "sag period={sag_period} raw={raw}");
            } else {
                // Wie in C bleibt sagFiltered ohne Sag-Kompensation unverändert.
                assert_eq!(out.sag, 4242, "sag ohne Kompensation raw={raw}");
            }
        }
    }
}

/// Stabilitätsbits gegen `voltageStableUpdate`/`voltageIsStable`.
#[test]
fn stable_update_matches_c() {
    let fc = Fc::new();
    // SAFETY: Signaturen wie in voltage.c:367/:383; der Zeiger zeigt auf ein
    // voltageMeter_t (16 Byte, siehe CVoltageMeter).
    let c_update = unsafe { fc.func::<extern "C" fn(*mut CVoltageMeter)>("voltageStableUpdate") };
    let c_stable =
        unsafe { fc.func::<extern "C" fn(*mut CVoltageMeter) -> bool>("voltageIsStable") };

    let mut c_meter = CVoltageMeter::default();
    let mut rust = VoltageMeter::default();
    let (mut delta_only, mut tick_only, mut both, mut neither) = (0, 0, 0, 0);

    // (display, now_ms): Sprünge über die Schwelle, Ticks unter und über 100 ms,
    // beides im selben Aufruf und eine Folge von Ticks, bis is_stable kippt.
    let script: &[(u16, u32)] = &[
        (1000, 0),   // Differenz > 10, noch kein Tick
        (1005, 50),  // weder Differenz noch Tick
        (1005, 100), // Tick
        (1005, 199), // 99 ms: kein Tick
        (1005, 200), // Tick
        (1020, 250), // Differenz, kein Tick
        (1050, 350), // Differenz und Tick im selben Aufruf
        (1050, 450),
        (1050, 550),
        (1050, 650),
        (1050, 750),
        (1050, 850),
        (1050, 950),
        (1050, 1050),
        (1050, 1150),
        (1050, 1250),
        (1050, 1350),
        (1050, 1450),
        (1050, 1550),
        (1050, 1650),
        (1050, 1750),
        (1070, 1800), // Differenz löscht nur das LSB, alte Bits bleiben
        (1070, 1900),
        (1070, 2000),
    ];

    for &(display, now_ms) in script {
        // Zweige anhand der Eingangswerte zählen (Bedingungen wie im C-Code).
        let delta =
            (rust.stable_prev_filtered as i32 - display as i32).abs() > VOLTAGE_STABLE_MAX_DELTA;
        let tick =
            now_ms.wrapping_sub(rust.stable_last_update_ms) as i32 >= VOLTAGE_STABLE_TICK_MS as i32;
        match (delta, tick) {
            (true, true) => both += 1,
            (true, false) => delta_only += 1,
            (false, true) => tick_only += 1,
            (false, false) => neither += 1,
        }

        c_meter.display_filtered = display;
        rust.display = display;
        fc.set_time(u64::from(now_ms) * 1000);
        c_update(&mut c_meter);
        rust.stable_update(now_ms);

        assert_eq!(
            rust.stable_prev_filtered, c_meter.stable_prev_filtered,
            "prev bei now={now_ms}"
        );
        assert_eq!(
            rust.stable_last_update_ms, c_meter.stable_last_update,
            "last bei now={now_ms}"
        );
        assert_eq!(
            rust.stable_bits, c_meter.stable_bits,
            "bits bei now={now_ms}"
        );
        assert_eq!(
            rust.is_stable(),
            c_stable(&mut c_meter),
            "is_stable bei now={now_ms}"
        );
    }
    assert!(
        delta_only > 0 && tick_only > 0 && both > 0 && neither > 0,
        "Zweige nicht alle erreicht: delta={delta_only} tick={tick_only} beide={both} keiner={neither}"
    );

    // Überlauf der Uhr: last kurz vor u32::MAX, now klein -> cmp32 positiv.
    c_meter.stable_last_update = u32::MAX - 99;
    rust.stable_last_update_ms = u32::MAX - 99;
    fc.set_time(50 * 1000);
    c_update(&mut c_meter);
    rust.stable_update(50);
    assert_eq!(rust.stable_last_update_ms, 50, "Überlauf: Tick bei now=50");
    assert_eq!(rust.stable_last_update_ms, c_meter.stable_last_update);
    assert_eq!(rust.stable_bits, c_meter.stable_bits);

    // Rücksprung der Uhr: cmp32 negativ, kein Tick.
    c_meter.stable_last_update = 1000;
    rust.stable_last_update_ms = 1000;
    fc.set_time(500 * 1000);
    c_update(&mut c_meter);
    rust.stable_update(500);
    assert_eq!(rust.stable_last_update_ms, 1000, "Rücksprung: kein Tick");
    assert_eq!(rust.stable_bits, c_meter.stable_bits);
    assert_eq!(rust.is_stable(), c_stable(&mut c_meter));
}

/// `VoltageMeter::reset` gegen `voltageMeterReset`.
#[test]
fn reset_matches_c() {
    let fc = Fc::new();
    // SAFETY: Signatur wie in voltage.c:89; der Zeiger zeigt auf ein voltageMeter_t.
    let c_reset = unsafe { fc.func::<extern "C" fn(*mut CVoltageMeter)>("voltageMeterReset") };

    let mut c_meter = CVoltageMeter {
        display_filtered: 1234,
        stable_prev_filtered: 5678,
        stable_last_update: 0x1234_5678,
        stable_bits: 0xABCD,
        unfiltered: 99,
        sag_filtered: 77,
        low_voltage_cutoff: true,
    };
    let mut rust = VoltageMeter {
        display: 1234,
        unfiltered: 99,
        sag: 77,
        stable_prev_filtered: 5678,
        stable_last_update_ms: 0x1234_5678,
        stable_bits: 0xABCD,
    };
    c_reset(&mut c_meter);
    rust.reset();

    assert_eq!(rust, VoltageMeter::default());
    assert_eq!(c_meter.display_filtered, 0);
    assert_eq!(c_meter.stable_prev_filtered, 0);
    assert_eq!(c_meter.stable_last_update, 0);
    assert_eq!(c_meter.stable_bits, 0);
    assert_eq!(c_meter.unfiltered, 0);
    assert_eq!(c_meter.sag_filtered, 0);
    // C: voltageMeterReset lässt lowVoltageCutoff unverändert; das Feld ist nicht
    // Teil der Rust-Schnittstelle.
    assert!(c_meter.low_voltage_cutoff);
}
