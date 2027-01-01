// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des MSP-Videosenders (`MspVtx`) mit dem C-Original.
//!
//! Ein Durchgang ruft auf der C-Seite `vtxCommonProcess` und auf der Rust-Seite
//! `MspVtx::process`; eingestellt wird auf der C-Seite über `vtxCommonSet…` und
//! auf der Rust-Seite über die gleichnamige Wrapper-Schicht `VtxCommon`. Nach
//! jedem Durchgang müssen die gesendeten Bytes, der Status und alle
//! Geräteabfragen übereinstimmen. Getrennte Tests prüfen den CRSF-Weg
//! (`crsf_frame` gegen `mspCrsfPush`), die Abfragen bei nicht bereitem Gerät
//! und unbekannter Leistung sowie `set_ready` mit leerer Tabelle.
mod common;

use std::ffi::c_void;

use bf_config::gen_pg::{RxConfig, VtxSettingsConfig, VtxTableConfig};
use bf_config::pg::Config;
use bf_io::data::{arming_flag, FlightData};
use bf_io::vtx::common::VtxCommon;
use bf_io::vtx::control::{low_power_disarmed, VtxState};
use bf_io::vtx::msp::MspVtx;
use bf_io::vtx::table::VtxTable;
use bf_io::vtx::{VtxDevice, VtxInput};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

use common::{
    apply, assert_bytes, boot_vtx_msp, vtx_device, vtx_process, vtx_table, Pipe, PORT, UART,
};

/// C-Funktionen der Wrapper-Schicht an einem gebooteten Flugcode.
///
/// Die Leistungsstufen fragt C über `vtxCommonGetVTXPowerLevels` ab, das die
/// Funktion aus der `vTable` des Geräts aufruft (src/main/drivers/vtx_common.c:146).
struct CSide {
    dev: *mut c_void,
    is_ready: extern "C" fn(*const c_void) -> bool,
    kind: extern "C" fn(*const c_void) -> u8,
    get_bc: extern "C" fn(*const c_void, *mut u8, *mut u8) -> bool,
    get_pi: extern "C" fn(*const c_void, *mut u8) -> bool,
    get_f: extern "C" fn(*const c_void, *mut u16) -> bool,
    get_s: extern "C" fn(*const c_void, *mut u32) -> bool,
    get_pl: extern "C" fn(*const c_void, *mut u16, *mut u16) -> u8,
    set_bc: extern "C" fn(*mut c_void, u8, u8),
    set_pi: extern "C" fn(*mut c_void, u8),
    set_pm: extern "C" fn(*mut c_void, u8),
    set_f: extern "C" fn(*mut c_void, u16),
}

impl CSide {
    fn new(fc: &Fc) -> Self {
        // SAFETY: Signaturen aus src/main/drivers/vtx_common.c; die Funktionen
        // sind dort öffentlich und das Orakel löst sie über dlsym auf.
        unsafe {
            Self {
                dev: vtx_device(fc),
                is_ready: fc.func("vtxCommonDeviceIsReady"),
                kind: fc.func("vtxCommonGetDeviceType"),
                get_bc: fc.func("vtxCommonGetBandAndChannel"),
                get_pi: fc.func("vtxCommonGetPowerIndex"),
                get_f: fc.func("vtxCommonGetFrequency"),
                get_s: fc.func("vtxCommonGetStatus"),
                get_pl: fc.func("vtxCommonGetVTXPowerLevels"),
                set_bc: fc.func("vtxCommonSetBandAndChannel"),
                set_pi: fc.func("vtxCommonSetPowerByIndex"),
                set_pm: fc.func("vtxCommonSetPitMode"),
                set_f: fc.func("vtxCommonSetFrequency"),
            }
        }
    }
}

/// Flugzustand für den Videosender; `isLowPowerDisarmed` fragt nur diese Felder.
fn vtx_state(d: &FlightData) -> VtxState {
    VtxState {
        armed: d.arming_flags & arming_flag::ARMED != 0,
        ever_armed: d.arming_flags & arming_flag::WAS_EVER_ARMED != 0,
        failsafe: d.failsafe_active != 0,
        pit_switch: false,
    }
}

/// Ruhiger Grundzustand mit zufälligem Scharfschalten und Failsafe.
fn flight_data(rng: &mut Rng) -> FlightData {
    FlightData {
        // Wie die Basis in `random_data` (tests/common): RX_SERIAL | GPS | TELEMETRY
        features: 1 << 3 | 1 << 7 | 1 << 10,
        rc_data: [0.0; 18],
        motor_count: 4,
        channel_count: 16,
        arming_flags: (rng.next_u32() % 4) as u8,
        failsafe_active: (rng.next_u32() % 2) as u8,
        ..Default::default()
    }
}

/// Frequenzwahl: Grenzwerte und zufällige Werte, auch außerhalb des Bands.
fn pick_freq(rng: &mut Rng) -> u16 {
    match rng.next_u32() % 8 {
        0 => 0,
        1 => 4999,
        2 => 5000,
        3 => 5999,
        4 => 6000,
        5 => u16::MAX,
        _ => 5000 + (rng.next_u32() % 1000) as u16,
    }
}

/// Pit-Frequenz: 0, im Band oder roh (C begrenzt sie nur beim Start).
fn pick_pit_freq(rng: &mut Rng) -> u16 {
    match rng.next_u32() % 4 {
        0 => 0,
        1 => 5000 + (rng.next_u32() % 1000) as u16,
        _ => (rng.next_u32() % 65536) as u16,
    }
}

/// `lowPowerDisarm`: meist die definierten Werte 0, 1, 2, manchmal roh.
fn pick_lpd(rng: &mut Rng) -> u8 {
    match rng.next_u32() % 8 {
        0..=4 => (rng.next_u32() % 3) as u8,
        _ => (rng.next_u32() % 256) as u8,
    }
}

/// Nachweise, dass die interessanten Fälle tatsächlich vorkamen.
#[derive(Debug, Default)]
struct Coverage {
    frames: u32,
    armed: u32,
    failsafe: u32,
    lpd: [u32; 4], // 0, 1, 2, andere Werte von lowPowerDisarm
    low_power: u32,
    set_bc: u32,
    set_pi: u32,
    set_pm: u32,
    set_f: u32,
    cfg_writes: u32,
    ready_runs: u32,
    offline_runs: u32,
    pit_status: u32,
    power_found: u32,
    power_zero: u32,
}

/// Vergleicht nach einem Durchgang Status und alle Geräteabfragen.
fn compare(
    fc: &Fc,
    c: &CSide,
    msp: &MspVtx,
    common: &VtxCommon,
    table: &VtxTable,
    ctx: &str,
    cov: &mut Coverage,
) {
    // Die Funktionszeiger löst `CSide::new` auf; das Aufrufen ist sicher.
    assert_eq!((c.is_ready)(c.dev), msp.is_ready(), "{ctx}: bereit");
    assert_eq!((c.kind)(c.dev), msp.kind(), "{ctx}: Geraetetyp");
    assert_eq!(
        fc.read::<u8>("mspVtxStatus"),
        u8::from(msp.is_ready()),
        "{ctx}: mspVtxStatus"
    );

    let (mut band, mut channel) = (0u8, 0u8);
    let ok = (c.get_bc)(c.dev, &mut band, &mut channel);
    assert_eq!(
        ok.then_some((band, channel)),
        common.band_and_channel(msp, table),
        "{ctx}: Band/Kanal"
    );

    let mut index = 0u8;
    let ok = (c.get_pi)(c.dev, &mut index);
    assert_eq!(
        ok.then_some(index),
        msp.power_index(table),
        "{ctx}: Leistungsindex"
    );
    cov.power_found += u32::from(ok && index > 0);
    cov.power_zero += u32::from(ok && index == 0);

    let mut freq = 0u16;
    let ok = (c.get_f)(c.dev, &mut freq);
    assert_eq!(ok.then_some(freq), msp.frequency(table), "{ctx}: Frequenz");

    let mut status = 0u32;
    let ok = (c.get_s)(c.dev, &mut status);
    assert_eq!(ok.then_some(status), msp.status(), "{ctx}: Status");
    cov.pit_status += u32::from(ok && status & 1 != 0);

    let (mut c_levels, mut c_powers) = ([0u16; 8], [0u16; 8]);
    let c_count = (c.get_pl)(c.dev, c_levels.as_mut_ptr(), c_powers.as_mut_ptr());
    let (mut r_levels, mut r_powers) = ([0u16; 8], [0u16; 8]);
    let r_count = msp.power_levels(&mut r_levels, &mut r_powers);
    assert_eq!(
        (c_count, &c_levels, &c_powers),
        (r_count, &r_levels, &r_powers),
        "{ctx}: Leistungsstufen"
    );
}

/// Ein Durchgang auf beiden Seiten mit denselben Zeiten und Einstellungen.
/// Liefert die Bytes, die C seit dem letzten Abholen gesendet hat.
#[allow(clippy::too_many_arguments)]
fn step(
    fc: &Fc,
    c: &CSide,
    msp: &mut MspVtx,
    common: &mut VtxCommon,
    pipe: &mut Pipe,
    table: &VtxTable,
    d: &FlightData,
    now_us: u32,
    ctx: &str,
    cov: &mut Coverage,
) -> Vec<u8> {
    // Aktuelle Einstellungen stehen in C; `low_power` rechnet der Aufrufer
    // wie `control::low_power_disarmed` aus denselben Daten.
    let cfg = fc.read::<VtxSettingsConfig>("vtxSettingsConfig_System");
    let low_power = low_power_disarmed(&cfg, &vtx_state(d));
    msp.set_input(&cfg, low_power);
    cov.low_power += u32::from(low_power);

    vtx_process(fc, now_us);
    let input = VtxInput {
        now_us,
        now_ms: now_us / 1000,
        control_disabled: false,
        table,
    };
    msp.process(&input, pipe);

    let c_sent = fc.serial_tx(PORT);
    let r_sent: Vec<u8> = pipe.tx.drain(..).collect();
    assert_bytes(&r_sent, &c_sent, ctx);
    cov.frames += u32::from(!c_sent.is_empty());
    compare(fc, c, msp, common, table, ctx, cov);
    c_sent
}

/// Stellt zufällig Band/Kanal, Leistung, Pit-Modus oder Frequenz ein;
/// C über `vtxCommonSet…`, Rust über die Wrapper-Schicht `VtxCommon`.
fn random_setter(
    c: &CSide,
    msp: &mut MspVtx,
    common: &mut VtxCommon,
    table: &VtxTable,
    rng: &mut Rng,
    cov: &mut Coverage,
) {
    // Die Funktionszeiger löst `CSide::new` auf; das Aufrufen ist sicher.
    match rng.next_u32() % 4 {
        0 => {
            let band = (rng.next_u32() % 7) as u8;
            let channel = (rng.next_u32() % 10) as u8;
            (c.set_bc)(c.dev, band, channel);
            common.set_band_and_channel(msp, table, band, channel);
            cov.set_bc += 1;
        }
        1 => {
            let index = (rng.next_u32() % 7) as u8;
            (c.set_pi)(c.dev, index);
            common.set_power_by_index(msp, table, index);
            cov.set_pi += 1;
        }
        2 => {
            let on = (rng.next_u32() % 3) as u8;
            (c.set_pm)(c.dev, on);
            msp.set_pit_mode(on);
            cov.set_pm += 1;
        }
        _ => {
            let freq = pick_freq(rng);
            (c.set_f)(c.dev, freq);
            common.set_frequency(msp, freq);
            cov.set_f += 1;
        }
    }
}

/// Schreibt zufällige Einstellungen in die Konfigurationsgruppe (C: `vtxSettingsConfig_System`).
fn random_config(fc: &Fc, rng: &mut Rng, cov: &mut Coverage) {
    let mut cfg = fc.read::<VtxSettingsConfig>("vtxSettingsConfig_System");
    cfg.band = (rng.next_u32() % 7) as u8;
    cfg.channel = (rng.next_u32() % 10) as u8;
    cfg.power = (rng.next_u32() % 6) as u8;
    cfg.freq = pick_freq(rng);
    cfg.pitModeFreq = pick_pit_freq(rng);
    cfg.lowPowerDisarm = pick_lpd(rng);
    fc.write("vtxSettingsConfig_System", cfg);
    cov.cfg_writes += 1;
    cov.lpd[usize::from(cfg.lowPowerDisarm.min(3))] += 1;
}

/// 200 Abläufe mit je 200 Durchgängen gegen das C-Original.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1236);
    let mut cov = Coverage::default();
    for run in 0..200u32 {
        // Zufällige Starteinstellungen; jedes vierte Mal bleibt das Gerät offline
        let (band, channel, power) = (
            (rng.next_u32() % 7) as u8,
            (rng.next_u32() % 10) as u8,
            (rng.next_u32() % 6) as u8,
        );
        let (freq, pit_freq, lpd) = (
            pick_freq(&mut rng),
            pick_pit_freq(&mut rng),
            pick_lpd(&mut rng),
        );
        let (fc, cfg) = boot_vtx_msp(|v| {
            (
                v.band,
                v.channel,
                v.power,
                v.freq,
                v.pitModeFreq,
                v.lowPowerDisarm,
            ) = (band, channel, power, freq, pit_freq, lpd);
        });
        let ready = run % 4 != 0;
        if !ready {
            fc.write("mspVtxStatus", 0u8); // MSP_VTX_STATUS_OFFLINE
        }
        cov.lpd[usize::from(lpd.min(3))] += 1;

        // Die Tabelle liest Rust aus C, damit beide Seiten denselben Stand haben
        let table_cfg = fc.read::<VtxTableConfig>("vtxTableConfig_System");
        let table = VtxTable::new(&table_cfg);
        let c = CSide::new(&fc);
        let mut msp = MspVtx::new(false);
        let mut common = VtxCommon::default();
        let mut pipe = Pipe::default();
        if ready {
            msp.set_ready(&table);
            cov.ready_runs += 1;
        } else {
            cov.offline_runs += 1;
        }

        let mut d = flight_data(&mut rng);
        apply(&fc, &d);
        cov.armed += u32::from(d.arming_flags & arming_flag::ARMED != 0);
        cov.failsafe += u32::from(d.failsafe_active != 0);
        let mut now_us = 1_000_000u32;
        for cycle in 0..200u32 {
            // Abstand 1 bis 400 ms
            now_us = now_us.wrapping_add(1000 + (rng.next_u32() % 400) * 1000);
            match rng.next_u32() % 6 {
                0..=1 => random_setter(&c, &mut msp, &mut common, &table, &mut rng, &mut cov),
                2 => random_config(&fc, &mut rng, &mut cov),
                3 => {
                    d = flight_data(&mut rng);
                    apply(&fc, &d);
                    cov.armed += u32::from(d.arming_flags & arming_flag::ARMED != 0);
                    cov.failsafe += u32::from(d.failsafe_active != 0);
                }
                _ => {}
            }
            let ctx = format!("Lauf {run}, Durchgang {cycle}");
            step(
                &fc,
                &c,
                &mut msp,
                &mut common,
                &mut pipe,
                &table,
                &d,
                now_us,
                &ctx,
                &mut cov,
            );
        }
        let _ = cfg;
    }
    // Jeder eingebaute Fall braucht einen Auslöser; diese Nachweise machen
    // den Testlauf aussagekräftig.
    assert!(cov.frames > 1000, "zu wenige Rahmen: {}", cov.frames);
    assert!(cov.armed > 100, "nie scharf: {}", cov.armed);
    assert!(cov.failsafe > 100, "nie Failsafe: {}", cov.failsafe);
    assert!(
        cov.lpd[0] > 0 && cov.lpd[1] > 0 && cov.lpd[2] > 0,
        "lowPowerDisarm: {:?}",
        cov.lpd
    );
    assert!(cov.lpd[3] > 0, "nie ein undefinierter lowPowerDisarm-Wert");
    assert!(
        cov.low_power > 100,
        "low_power griff nie: {}",
        cov.low_power
    );
    assert!(
        cov.set_bc > 100 && cov.set_pi > 100 && cov.set_pm > 100 && cov.set_f > 100,
        "Setter: {cov:?}"
    );
    assert!(cov.cfg_writes > 100, "nie Konfigurationsschreibzugriff");
    assert!(
        cov.ready_runs > 100 && cov.offline_runs > 10,
        "Läufe: {cov:?}"
    );
    assert!(cov.pit_status > 0, "Pit-Status nie gemeldet");
    assert!(cov.power_found > 0, "Leistungsindex nie gefunden");
    assert!(cov.power_zero > 0, "Leistung nie unbekannt (Index 0)");
}

/// Startet C mit einem MSP-Videosender an dem UART, den ein CRSF-Empfänger
/// belegt, und meldet ihn bereit.
///
/// `test_config` schickt bereits einen CRSF-Empfänger los (Provider 9, damit
/// steht `rxRuntimeState.serialrxProvider` nach `rxInit` auf CRSF); hier bekommt
/// er [`UART`]. Der VTX-UART bleibt beim Boot absichtlich frei: Ein MSP-Videosender
/// beansprucht über `vtxFunctionMask` auch `FUNCTION_MSP`
/// (src/main/io/serial_feature_map.c:70), und MSP zusammen mit seriellem
/// Empfänger auf einem UART verwirft die Konfliktprüfung beim Boot die
/// Zuweisungen (src/main/io/serial.c:436 `serialPortFunctionsConflict`, in
/// diesem Build ohne `USE_MSP_OVER_TELEMETRY`; src/main/config/config.c:254).
/// Die Zuweisung geschieht deshalb erst nach dem Boot, wo nicht mehr geprüft
/// wird; das Gerät meldet der Test wie `vtxMspInit` über `vtxCommonSetDevice`
/// an (src/main/io/vtx_msp.c:392). Danach gilt `isCrsfPort` für den VTX-UART,
/// und C schickt die Rahmen als CRSF-Telemetrie desselben Empfängers.
fn boot_vtx_msp_crsf(change: impl Fn(&mut VtxSettingsConfig)) -> (Fc, Config) {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().rx_uart = UART; // CRSF-Empfänger auf UART3
    let v = cfg.get_mut::<VtxSettingsConfig>();
    (v.vtx_type, v.vtx_uart) = (5, -1); // SERIAL_PORT_NONE beim Boot
    change(v);
    vtx_table(cfg.get_mut::<VtxTableConfig>(), [0; 5], [14, 20, 27, 30]);
    let fc = Fc::full();
    fc.boot(&cfg);
    assert!(
        fc.uart_settings(PORT).is_some(),
        "C hat UART3 nicht für den CRSF-Empfänger geöffnet"
    );
    // Erst nach dem Boot den VTX auf denselben UART setzen (siehe oben).
    let mut v = fc.read::<VtxSettingsConfig>("vtxSettingsConfig_System");
    v.vtx_uart = UART;
    fc.write("vtxSettingsConfig_System", v);
    // Gerät anmelden wie vtxMspInit (src/main/io/vtx_msp.c:392).
    let device = fc.addr("vtx_msp.c:vtxMsp");
    // SAFETY: Signatur aus drivers/vtx_common.h; `device` ist das statische
    // `vtxMsp` aus io/vtx_msp.c mit seinem Initialisierer.
    unsafe { fc.func::<extern "C" fn(*mut c_void)>("vtxCommonSetDevice")(device) };
    // Ohne gültiges isCrsfPort liefe C über MSP statt über CRSF.
    // SAFETY: Signatur aus io/vtx_msp.c:98 (`static bool isCrsfPort`).
    let is_crsf = unsafe { fc.func::<extern "C" fn(i32) -> bool>("vtx_msp.c:isCrsfPort") };
    assert!(
        is_crsf(i32::from(UART)),
        "isCrsfPort ist für den VTX-UART nicht wahr"
    );
    fc.write("mspVtxStatus", 1u8); // MSP_VTX_STATUS_READY
    fc.serial_tx(PORT);
    (fc, cfg)
}

/// Der CRSF-Weg: `crsf_frame` gegen `mspCrsfPush` im C-Original.
///
/// Der Empfänger auf dem VTX-UART nimmt die MSP-Rahmen entgegen; C schickt sie
/// als CRSF-Rahmen an denselben UART, Rust in die Pipe. Gesendete Bytes müssen
/// übereinstimmen, und jeder Rahmen trägt Sync, Länge, Typ und Adressen.
#[test]
fn crsf_matches_c() {
    let mut rng = Rng::new(1237);
    let mut cov = Coverage::default();
    for run in 0..50u32 {
        let (band, channel, power) = (
            (rng.next_u32() % 7) as u8,
            (rng.next_u32() % 10) as u8,
            (rng.next_u32() % 6) as u8,
        );
        let (freq, pit_freq, lpd) = (
            pick_freq(&mut rng),
            pick_pit_freq(&mut rng),
            pick_lpd(&mut rng),
        );
        let (fc, _cfg) = boot_vtx_msp_crsf(|v| {
            (
                v.band,
                v.channel,
                v.power,
                v.freq,
                v.pitModeFreq,
                v.lowPowerDisarm,
            ) = (band, channel, power, freq, pit_freq, lpd);
        });
        let table_cfg = fc.read::<VtxTableConfig>("vtxTableConfig_System");
        let table = VtxTable::new(&table_cfg);
        let c = CSide::new(&fc);
        let mut msp = MspVtx::new(true);
        let mut common = VtxCommon::default();
        let mut pipe = Pipe::default();
        msp.set_ready(&table);

        let mut d = flight_data(&mut rng);
        apply(&fc, &d);
        let mut now_us = 1_000_000u32;
        for cycle in 0..100u32 {
            now_us = now_us.wrapping_add(1000 + (rng.next_u32() % 400) * 1000);
            match rng.next_u32() % 6 {
                0..=1 => random_setter(&c, &mut msp, &mut common, &table, &mut rng, &mut cov),
                2 => random_config(&fc, &mut rng, &mut cov),
                3 => {
                    d = flight_data(&mut rng);
                    apply(&fc, &d);
                }
                _ => {}
            }
            let ctx = format!("CRSF-Lauf {run}, Durchgang {cycle}");
            let sent = step(
                &fc,
                &c,
                &mut msp,
                &mut common,
                &mut pipe,
                &table,
                &d,
                now_us,
                &ctx,
                &mut cov,
            );
            // Jeder CRSF-Rahmen: Sync 0xC8, Typ 0x7B (MSP_RESP), Empfänger 0xEC,
            // Absender 0xC8; die Länge zählt alles nach dem Längenbyte.
            if !sent.is_empty() {
                assert_eq!(sent.len(), 28, "{ctx}: CRSF-Rahmenlänge");
                assert_eq!(
                    (sent[0], sent[2], sent[3], sent[4]),
                    (0xC8, 0x7B, 0xEC, 0xC8),
                    "{ctx}: CRSF-Kopf"
                );
                assert_eq!(usize::from(sent[1]), sent.len() - 2, "{ctx}: CRSF-Länge");
            }
        }
    }
    assert!(cov.frames > 100, "zu wenige CRSF-Rahmen: {}", cov.frames);
    assert!(cov.set_pm > 10 && cov.set_pi > 10, "Setter: {cov:?}");
}

/// Abfragen bei nicht bereitem Gerät, unbekannter Leistung und nach einem
/// Tabellenwechsel. Jede Stufe ab «bereit» bekommt einen eigenen Boot: Die
/// C-Statiken (`mspConfPower`, `mspVtxConfigChanged`, …) bleiben über einen
/// Boot hinweg erhalten, ein frisches `MspVtx` startet dagegen leer — nur mit
/// frischem Boot auf beiden Seiten bleiben die Ausgangslagen gleich.
#[test]
fn getters() {
    // Nicht bereit: alle Abfragen lesen `false`, gesendet wird nichts, auch
    // wenn Einstellungen vorgemerkt werden.
    {
        let (fc, _cfg) = boot_vtx_msp(|v| (v.band, v.channel, v.power) = (2, 3, 1));
        let table_cfg = fc.read::<VtxTableConfig>("vtxTableConfig_System");
        let c = CSide::new(&fc);
        let mut rng = Rng::new(1238);
        let mut cov = Coverage::default();
        let d = flight_data(&mut rng);
        apply(&fc, &d);
        let mut now_us = 1_000_000u32;

        fc.write("mspVtxStatus", 0u8); // MSP_VTX_STATUS_OFFLINE
        let table = VtxTable::new(&table_cfg);
        let mut msp = MspVtx::new(false);
        let mut common = VtxCommon::default();
        let mut pipe = Pipe::default();
        (c.set_pm)(c.dev, 1);
        (c.set_pi)(c.dev, 2);
        msp.set_pit_mode(1);
        common.set_power_by_index(&mut msp, &table, 2);
        for cycle in 0..20u32 {
            now_us += 250_000;
            let ctx = format!("nicht bereit, Durchgang {cycle}");
            step(
                &fc,
                &c,
                &mut msp,
                &mut common,
                &mut pipe,
                &table,
                &d,
                now_us,
                &ctx,
                &mut cov,
            );
        }
        assert_eq!(cov.frames, 0, "offline wurde gesendet");
        assert!(!msp.is_ready(), "offline meldet bereit");
    }

    // Frischer Boot: bereit, aber noch nie eine Leistung gesetzt.
    let (fc, _cfg) = boot_vtx_msp(|v| (v.band, v.channel, v.power) = (2, 3, 1));
    let table_cfg = fc.read::<VtxTableConfig>("vtxTableConfig_System");
    let c = CSide::new(&fc);
    let mut rng = Rng::new(1239);
    let mut cov = Coverage::default();
    let d = flight_data(&mut rng);
    apply(&fc, &d);
    let mut now_us = 1_000_000u32;
    let table = VtxTable::new(&table_cfg);
    let mut msp = MspVtx::new(false);
    msp.set_ready(&table);
    let mut common = VtxCommon::default();
    let mut pipe = Pipe::default();

    // Bereit, aber nie eine Leistung gesetzt: Index 0 heisst unbekannt.
    now_us += 250_000;
    step(
        &fc,
        &c,
        &mut msp,
        &mut common,
        &mut pipe,
        &table,
        &d,
        now_us,
        "bereit, Leistung unbekannt",
        &mut cov,
    );
    assert_eq!(msp.power_index(&table), Some(0), "unbekannte Leistung");
    assert_eq!(cov.power_zero, 1, "Index 0 nicht gesehen");

    // Leistung einstellen, die in der Tabelle steht: Index wird gefunden.
    (c.set_pi)(c.dev, 2);
    common.set_power_by_index(&mut msp, &table, 2);
    now_us += 250_000;
    step(
        &fc,
        &c,
        &mut msp,
        &mut common,
        &mut pipe,
        &table,
        &d,
        now_us,
        "Leistung gefunden",
        &mut cov,
    );
    assert_eq!(msp.power_index(&table), Some(2), "Leistungsindex 2");

    // Tabellenwechsel: der eingestellte Wert (20) steht nicht mehr darin.
    // C übernimmt die Konfiguration mit `vtxTableInit` in seine Globals,
    // Rust liest die Tabelle live; der Durchgang frischt die Gerätekopie auf.
    let mut changed = table_cfg;
    changed.powerValues = [15, 25, 35, 45, 0, 0, 0, 0];
    fc.write("vtxTableConfig_System", changed);
    fc.call("vtxTableInit");
    let table = VtxTable::new(&changed);
    now_us += 250_000;
    step(
        &fc,
        &c,
        &mut msp,
        &mut common,
        &mut pipe,
        &table,
        &d,
        now_us,
        "Leistung nach Tabellenwechsel",
        &mut cov,
    );
    assert_eq!(
        msp.power_index(&table),
        None,
        "Wert 20 ist nach dem Wechsel nicht mehr in der Tabelle"
    );
    let (mut levels, mut powers) = ([0u16; 8], [0u16; 8]);
    assert_eq!(msp.power_levels(&mut levels, &mut powers), 4);
    assert_eq!(&levels[..4], &[15, 25, 35, 45], "neue Stufen");
}

/// `set_ready` mit leerer Tabelle ändert nichts (C: `setMspVtxDeviceStatusReady`).
#[test]
fn set_ready_leere_tabelle() {
    let (fc, _cfg) = boot_vtx_msp(|_| {});
    // Deskriptor des MSP-Ports, über den der Videosender antwortet
    let port = fc.read::<u8>("mspVtxPortIdentifier");
    // SAFETY: Signaturen aus src/main/telemetry/msp_shared.c und io/vtx_msp.c.
    let desc = unsafe {
        fc.func::<extern "C" fn(i32) -> i32>("getMspSerialPortDescriptor")(i32::from(port))
    };
    fc.write("mspVtxStatus", 0u8);
    // SAFETY: wie oben.
    unsafe { fc.func::<extern "C" fn(i32)>("setMspVtxDeviceStatusReady")(desc) };
    assert_eq!(
        fc.read::<u8>("mspVtxStatus"),
        1,
        "gefüllte Tabelle muss bereit melden"
    );

    // Leere Tabelle: weder C noch Rust werden bereit.
    let mut empty_cfg = fc.read::<VtxTableConfig>("vtxTableConfig_System");
    (empty_cfg.bands, empty_cfg.channels, empty_cfg.powerLevels) = (0, 0, 0);
    fc.write("vtxTableConfig_System", empty_cfg);
    fc.write("mspVtxStatus", 0u8);
    // SAFETY: wie oben.
    unsafe { fc.func::<extern "C" fn(i32)>("setMspVtxDeviceStatusReady")(desc) };
    assert_eq!(
        fc.read::<u8>("mspVtxStatus"),
        0,
        "leere Tabelle darf nicht bereit melden"
    );

    let empty = VtxTable::new(&empty_cfg);
    let mut msp = MspVtx::new(false);
    msp.set_ready(&empty);
    assert!(!msp.is_ready(), "set_ready mit leerer Tabelle");
    assert_eq!(
        msp.power_index(&empty),
        None,
        "offline lesen alle Abfragen false"
    );
    assert_eq!(msp.band_and_channel(&empty), None, "offline Band/Kanal");
    assert_eq!(msp.frequency(&empty), None, "offline Frequenz");
    assert_eq!(msp.status(), None, "offline Status");
    let (mut levels, mut powers) = ([0u16; 8], [0u16; 8]);
    assert_eq!(
        msp.power_levels(&mut levels, &mut powers),
        0,
        "offline Stufen"
    );

    // Zum Vergleich: mit gefüllter Tabelle wird bereit gemeldet.
    let full_cfg = {
        let mut t = empty_cfg;
        (t.bands, t.channels, t.powerLevels) = (5, 8, 4);
        t
    };
    let full = VtxTable::new(&full_cfg);
    let mut msp = MspVtx::new(false);
    msp.set_ready(&full);
    assert!(msp.is_ready(), "set_ready mit gefüllter Tabelle");
}
