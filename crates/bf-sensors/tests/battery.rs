// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/battery.c

//! Vergleichstests von `Battery` gegen den C-Originalcode (`bf-oracle-fc`):
//! Erkennung und Zellenzahl (`batteryUpdatePresence`), Warn- und Kritisch-Schwellen
//! (`batteryUpdateStates`), Profilwechsel (`changeBatteryProfile`), Restkapazität
//! (`calculateBatteryPercentageRemaining`) und Leistungsgrenze (`batteryUpdateLVC`
//! über `lowVoltageCutoff`). Die Messwerte schreibt der Test auf beiden Seiten
//! direkt in die C-Variablen `voltageMeter` und `currentMeter`, wie es die Tasks
//! BATTERY_VOLTAGE/BATTERY_CURRENT täten; die Uhr stellt `fc.set_time`.

use bf_config::gen_pg::{BatteryConfig, BatteryProfiles};
use bf_config::pg::{find, Config};
use bf_oracle_fc::{flight::test_config, Fc};
use bf_sensors::battery::{Battery, BatteryState};
use bf_sensors::voltage::VoltageMeter;

/// C: pg/pg_ids.h:34
const PG_BATTERY_CONFIG: u16 = 11;
/// C: pg/pg_ids.h:162
const PG_BATTERY_PROFILES: u16 = 561;
/// C: fc/runtime_config.h:27 (ARMED)
const ARMED: u8 = 1;
/// C: src/main/sensors/battery.h:103-107 (BATTERY_NOT_PRESENT, BATTERY_INIT, BATTERY_OK)
const C_NOT_PRESENT: u8 = 3;
const C_INIT: u8 = 4;
const C_OK: u8 = 0;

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

/// C: src/main/sensors/current.h:41 (currentMeter_t, mit USE_BATTERY_CONTINUE)
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CCurrentMeter {
    amperage: i32,
    amperage_latest: i32,
    mah_drawn: i32,
    mah_drawn_offset: i32,
}
const _: () = assert!(core::mem::size_of::<CCurrentMeter>() == 16);
const _: () = assert!(core::mem::offset_of!(CCurrentMeter, amperage) == 0);
const _: () = assert!(core::mem::offset_of!(CCurrentMeter, amperage_latest) == 4);
const _: () = assert!(core::mem::offset_of!(CCurrentMeter, mah_drawn) == 8);
const _: () = assert!(core::mem::offset_of!(CCurrentMeter, mah_drawn_offset) == 12);

/// C: src/main/sensors/battery.h:96 (lowVoltageCutoff_t)
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CLowVoltageCutoff {
    enabled: bool,
    percentage: u8,
    start_time: u32,
}
const _: () = assert!(core::mem::size_of::<CLowVoltageCutoff>() == 8);
const _: () = assert!(core::mem::offset_of!(CLowVoltageCutoff, enabled) == 0);
const _: () = assert!(core::mem::offset_of!(CLowVoltageCutoff, percentage) == 1);
const _: () = assert!(core::mem::offset_of!(CLowVoltageCutoff, start_time) == 4);

/// Akku-Konfiguration für die Tests (gültig, damit die C-Prüfung beim Boot
/// sie nicht verwirft, config.c:585).
fn battery_config(lvc_percentage: u8, consumption_alerts: u8) -> BatteryConfig {
    BatteryConfig {
        vbatnotpresentcellvoltage: 300,
        lvcPercentage: lvc_percentage,
        voltageMeterSource: 1,
        currentMeterSource: 1,
        useVBatAlerts: 1,
        useConsumptionAlerts: consumption_alerts,
        vbathysteresis: 1,
        vbatDisplayLpfPeriod: 30,
        ibatLpfPeriod: 10,
        vbatDurationForWarning: 5,
        vbatDurationForCritical: 3,
        vbatSagLpfPeriod: 2,
        isBatteryContinueEnabled: 0,
    }
}

/// Batterieprofil mit den wichtigsten Feldern. `vbatfullcellvoltage` bleibt
/// innerhalb des gültigen Bereichs (warning <= full <= max, config.c:588),
/// damit die C-Prüfung beim Boot das Profil nicht verwirft.
fn make_profile(
    max: u16,
    min: u16,
    warning: u16,
    capacity: u16,
    force: u8,
    consumption_warning: u8,
) -> BatteryProfiles {
    BatteryProfiles {
        vbatmaxcellvoltage: max,
        vbatmincellvoltage: min,
        vbatwarningcellvoltage: warning,
        vbatfullcellvoltage: if max < 410 { max } else { 410 },
        batteryCapacity: capacity,
        forceBatteryCellCount: force,
        consumptionWarningPercentage: consumption_warning,
        profileName: [0; 9],
        _pad21: [0; 1],
    }
}

fn push_pg(fc: &Fc, cfg: &Config, pgn: u16) {
    let idx = find(pgn).expect("PGN fehlt");
    assert!(
        fc.set_pg(pgn, cfg.bytes(idx)),
        "set_pg({pgn}) fehlgeschlagen"
    );
}

/// Bootet das Orakel mit eigener Akku-Konfiguration.
/// Liefert (Fc, BatteryConfig, [BatteryProfiles; 3]) als Rust-Spiegel.
fn boot(
    cfg: &BatteryConfig,
    profiles: &[BatteryProfiles; 3],
) -> (Fc, BatteryConfig, [BatteryProfiles; 3]) {
    let fc = Fc::new();
    let mut config = test_config();
    *config.get_mut::<BatteryConfig>() = *cfg;
    for (i, p) in profiles.iter().enumerate() {
        *config.get_at_mut::<BatteryProfiles>(i) = *p;
    }
    fc.boot(&config);
    // Die C-Prüfung beim Lesen des EEPROMs darf die Werte nicht verändert haben.
    assert_eq!(
        fc.pg(PG_BATTERY_CONFIG).as_deref(),
        Some(config.bytes(find(PG_BATTERY_CONFIG).expect("PGN"))),
        "batteryConfig nach dem Boot verändert"
    );
    assert_eq!(
        fc.pg(PG_BATTERY_PROFILES).as_deref(),
        Some(config.bytes(find(PG_BATTERY_PROFILES).expect("PGN"))),
        "batteryProfiles nach dem Boot verändert"
    );
    // SAFETY: Signatur wie in config/config.c:154.
    let active = unsafe { fc.func::<extern "C" fn() -> u8>("getCurrentBatteryProfileIndex")() };
    assert_eq!(active, 0, "aktives Batterieprofil nach dem Boot");
    // Scharf gestellt: Dann wechselt C in batteryUpdatePresence nicht das
    // PID-Profil (changePidProfileFromCellCount); das ist Aufgabe des Aufrufers.
    fc.write("armingFlags", ARMED);
    (fc, *cfg, *profiles)
}

/// Setzt die drei Batterieprofile im Orakel nach dem Boot (ohne C-Prüfung).
fn set_c_profiles(fc: &Fc, profiles: &[BatteryProfiles; 3]) {
    let mut config = test_config();
    for (i, p) in profiles.iter().enumerate() {
        *config.get_at_mut::<BatteryProfiles>(i) = *p;
    }
    push_pg(fc, &config, PG_BATTERY_PROFILES);
}

/// Schreibt den Rust-Messwert in die C-Variable `voltageMeter` (battery.c).
fn set_c_voltage(fc: &Fc, v: &VoltageMeter) {
    fc.write(
        "battery.c:voltageMeter",
        CVoltageMeter {
            display_filtered: v.display,
            stable_prev_filtered: v.stable_prev_filtered,
            stable_last_update: v.stable_last_update_ms,
            stable_bits: v.stable_bits,
            unfiltered: v.unfiltered,
            sag_filtered: v.sag,
            low_voltage_cutoff: false,
        },
    );
}

/// Schreibt den mAh-Stand in die C-Variable `currentMeter` (battery.c).
/// Der Offset aus USE_BATTERY_CONTINUE bleibt 0 (offener Punkt, siehe Bericht).
fn set_c_mah(fc: &Fc, mah: i32) {
    fc.write(
        "battery.c:currentMeter",
        CCurrentMeter {
            mah_drawn: mah,
            ..CCurrentMeter::default()
        },
    );
}

/// Der komplette Vergleichszustand aus dem C-Original.
struct CState {
    cell_count: u8,
    voltage_state: u8,
    consumption_state: u8,
    battery_state: u8,
    warning_voltage: u16,
    critical_voltage: u16,
    warning_hysteresis: u16,
    critical_hysteresis: u16,
    cutoff: CLowVoltageCutoff,
    watt_hours: f32,
}

fn read_c_state(fc: &Fc) -> CState {
    CState {
        cell_count: fc.read("battery.c:batteryCellCount"),
        voltage_state: fc.read("battery.c:voltageState"),
        consumption_state: fc.read("battery.c:consumptionState"),
        battery_state: fc.read("battery.c:batteryState"),
        warning_voltage: fc.read("battery.c:batteryWarningVoltage"),
        critical_voltage: fc.read("battery.c:batteryCriticalVoltage"),
        warning_hysteresis: fc.read("battery.c:batteryWarningHysteresisVoltage"),
        critical_hysteresis: fc.read("battery.c:batteryCriticalHysteresisVoltage"),
        cutoff: fc.read("battery.c:lowVoltageCutoff"),
        watt_hours: fc.read("battery.c:wattHoursDrawn"),
    }
}

/// Vergleicht den Rust-Zustand mit dem C-Original.
fn assert_state(bat: &Battery, c: &CState, t_us: u64, display: u16) {
    assert_eq!(
        bat.cell_count, c.cell_count,
        "cell_count bei t={t_us} display={display}"
    );
    assert_eq!(
        bat.voltage_state as u8, c.voltage_state,
        "voltage_state bei t={t_us} display={display}"
    );
    assert_eq!(
        bat.consumption_state as u8, c.consumption_state,
        "consumption_state bei t={t_us} display={display}"
    );
    assert_eq!(
        bat.state as u8, c.battery_state,
        "state bei t={t_us} display={display}"
    );
    let cutoff = if c.cutoff.enabled {
        Some(c.cutoff.percentage)
    } else {
        None
    };
    assert_eq!(bat.cutoff, cutoff, "cutoff bei t={t_us} display={display}");
    assert_eq!(
        bat.watt_hours.to_bits(),
        c.watt_hours.to_bits(),
        "watt_hours bei t={t_us} display={display}"
    );
}

/// Eine Testseite: Orakel plus Rust-Zustand mit gleichen Eingaben.
struct Rig {
    fc: Fc,
    bat: Battery,
    cfg: BatteryConfig,
    profiles: [BatteryProfiles; 3],
    active: usize,
    meter: VoltageMeter,
    t_us: u64,
}

impl Rig {
    fn new(cfg: &BatteryConfig, profiles: &[BatteryProfiles; 3]) -> Self {
        let (fc, cfg, profiles) = boot(cfg, profiles);
        Self {
            fc,
            bat: Battery::new(),
            cfg,
            profiles,
            active: 0,
            meter: VoltageMeter::default(),
            t_us: 0,
        }
    }

    /// Schreibt die Eingaben auf beide Seiten: Spannung, Stabilität, mAh, Uhr.
    /// `stable` setzt die Stabilitätsbits so, dass `voltageIsStable` wahr ist.
    fn drive(&mut self, t_us: u64, display: u16, stable: bool, mah: i32) {
        self.t_us = t_us;
        self.meter.display = display;
        self.meter.stable_bits = if stable { 0x0FFF } else { 0 };
        set_c_voltage(&self.fc, &self.meter);
        set_c_mah(&self.fc, mah);
        self.fc.set_time(t_us);
    }

    /// Nur `batteryUpdatePresence` auf beiden Seiten; prüft die Rückgabe.
    fn presence(&mut self) -> Option<u8> {
        let before = self.fc.read::<u8>("battery.c:voltageState");
        self.fc.call("batteryUpdatePresence");
        let after = self.fc.read::<u8>("battery.c:voltageState");
        let p = self.profiles[self.active];
        let detected = self.bat.update_presence(&self.meter, &self.cfg, &p);
        // Neu erkannt heisst in C: voltageState war NOT_PRESENT/INIT und ist jetzt OK.
        let expect = if (before == C_NOT_PRESENT || before == C_INIT) && after == C_OK {
            Some(self.fc.read::<u8>("battery.c:batteryCellCount"))
        } else {
            None
        };
        assert_eq!(
            detected, expect,
            "Rückgabe von update_presence bei t={}",
            self.t_us
        );
        detected
    }

    /// Nur `batteryUpdateStates` auf beiden Seiten, danach Vergleich.
    fn states(&mut self, mah: i32) {
        let now_us = self.t_us as u32;
        let now_ms = (self.t_us / 1000) as u32;
        // SAFETY: Signatur wie in sensors/battery.c:358.
        let c_update = unsafe { self.fc.func::<extern "C" fn(u32)>("batteryUpdateStates") };
        c_update(now_us);
        let p = self.profiles[self.active];
        self.bat
            .update_states(now_us, now_ms, &self.meter, mah, &self.cfg, &p);
        self.compare();
    }

    /// Ein ganzer Zyklus wie `taskBatteryAlerts`: erst presence, dann states.
    fn cycle(&mut self, t_us: u64, display: u16, stable: bool, mah: i32) -> Option<u8> {
        self.drive(t_us, display, stable, mah);
        let detected = self.presence();
        self.states(mah);
        detected
    }

    /// `changeBatteryProfile` auf beiden Seiten; der Aufrufer führt den Index.
    fn change_to(&mut self, index: u8) {
        // SAFETY: Signatur wie in sensors/battery.c:407.
        let c_change = unsafe { self.fc.func::<extern "C" fn(u8)>("changeBatteryProfile") };
        let old = self.profiles[self.active];
        c_change(index);
        // C übernimmt den Index nur innerhalb des Bereichs (battery.c:411).
        if (index as usize) < self.profiles.len() {
            self.active = index as usize;
        }
        // SAFETY: Signatur wie in config/config.c:154.
        let c_active = unsafe {
            self.fc
                .func::<extern "C" fn() -> u8>("getCurrentBatteryProfileIndex")()
        };
        assert_eq!(
            c_active as usize, self.active,
            "aktives Profil nach Wechsel"
        );
        let new = self.profiles[self.active];
        self.bat.change_profile(&self.meter, &self.cfg, &old, &new);
        self.compare();
    }

    /// Setzt den Spannungszustand auf beiden Seiten direkt (für Grenzwert-Tests).
    fn reset_voltage_state(&mut self, state: BatteryState) {
        self.fc.write("battery.c:voltageState", state as u8);
        self.bat.voltage_state = state;
    }

    fn compare(&self) {
        let c = read_c_state(&self.fc);
        assert_state(&self.bat, &c, self.t_us, self.meter.display);
    }
}

/// Zustand vorher/nachher für die Zweig-Zähler.
#[derive(Clone, Copy)]
struct Snap {
    voltage: BatteryState,
    consumption: BatteryState,
    cutoff: Option<u8>,
}

fn snap(bat: &Battery) -> Snap {
    Snap {
        voltage: bat.voltage_state,
        consumption: bat.consumption_state,
        cutoff: bat.cutoff,
    }
}

/// Zählt, welche Zweige im Vergleich tatsächlich durchlaufen wurden.
#[derive(Default)]
struct Events {
    connects: u32,
    disconnects: u32,
    ok_to_warning: u32,
    warning_to_critical: u32,
    critical_to_warning: u32,
    warning_to_ok: u32,
    consumption_warning: u32,
    consumption_critical: u32,
    lvc_enabled: u32,
    lvc_full: u32,
}

impl Events {
    fn count(&mut self, before: Snap, bat: &Battery, detected: Option<u8>, lvc_target: u8) {
        if detected.is_some() {
            self.connects += 1;
        }
        if before.voltage != BatteryState::NotPresent
            && bat.voltage_state == BatteryState::NotPresent
        {
            self.disconnects += 1;
        }
        match (before.voltage, bat.voltage_state) {
            (BatteryState::Ok, BatteryState::Warning) => self.ok_to_warning += 1,
            (BatteryState::Warning, BatteryState::Critical) => self.warning_to_critical += 1,
            (BatteryState::Critical, BatteryState::Warning) => self.critical_to_warning += 1,
            (BatteryState::Warning, BatteryState::Ok) => self.warning_to_ok += 1,
            _ => {}
        }
        if before.consumption != BatteryState::Warning
            && bat.consumption_state == BatteryState::Warning
        {
            self.consumption_warning += 1;
        }
        if before.consumption != BatteryState::Critical
            && bat.consumption_state == BatteryState::Critical
        {
            self.consumption_critical += 1;
        }
        if before.cutoff.is_none() && bat.cutoff.is_some() {
            self.lvc_enabled += 1;
        }
        if bat.cutoff == Some(lvc_target) && before.cutoff != Some(lvc_target) {
            self.lvc_full += 1;
        }
    }

    fn assert_all(&self) {
        assert!(self.connects > 0, "kein Anstecken geprüft");
        assert!(self.disconnects > 0, "kein Abstecken geprüft");
        assert!(self.ok_to_warning > 0, "kein Ok->Warning geprüft");
        assert!(
            self.warning_to_critical > 0,
            "kein Warning->Critical geprüft"
        );
        assert!(
            self.critical_to_warning > 0,
            "kein Critical->Warning geprüft"
        );
        assert!(self.warning_to_ok > 0, "kein Warning->Ok geprüft");
        assert!(
            self.consumption_warning > 0,
            "keine Verbrauchswarnung geprüft"
        );
        assert!(
            self.consumption_critical > 0,
            "kein Verbrauch-kritisch geprüft"
        );
        assert!(self.lvc_enabled > 0, "keine Leistungsgrenze aktiviert");
        assert!(self.lvc_full > 0, "Leistungsgrenze nie voll wirksam");
    }
}

/// Bestätigt die Offsets der C-Variablen mit bekannten Werten über die
/// unabhängigen C-Getter und den Zustand nach `batteryInit` im Boot.
#[test]
fn offsets_and_init_state_match_c() {
    let profiles = [
        make_profile(430, 330, 350, 1000, 0, 10),
        make_profile(430, 330, 350, 0, 0, 10),
        make_profile(430, 330, 350, 0, 0, 10),
    ];
    let (fc, _, _) = boot(&battery_config(100, 0), &profiles);

    // Zustand nach batteryInit (init.c:921 ruft sie im Boot auf).
    let c = read_c_state(&fc);
    let bat = Battery::new();
    assert_state(&bat, &c, 0, 0);
    assert_eq!(c.cutoff.percentage, 100, "Anfangs-Prozentzahl");
    assert_eq!(c.cutoff.start_time, 0, "Anfangs-Startzeit");

    // voltageMeter: bekannte Werte, gelesen über die C-Getter.
    let meter = CVoltageMeter {
        display_filtered: 0x1234,
        stable_prev_filtered: 0x2345,
        stable_last_update: 0x3456_7890,
        stable_bits: 0x0FFF,
        unfiltered: 0x4567,
        sag_filtered: 0x5678,
        low_voltage_cutoff: false,
    };
    fc.write("battery.c:voltageMeter", meter);
    // SAFETY: Signaturen wie in sensors/battery.c.
    let (voltage, latest) = unsafe {
        (
            fc.func::<extern "C" fn() -> u16>("getBatteryVoltage")(),
            fc.func::<extern "C" fn() -> u16>("getBatteryVoltageLatest")(),
        )
    };
    assert_eq!(voltage, 0x1234, "displayFiltered bei Offset 0");
    assert_eq!(latest, 0x4567, "unfiltered bei Offset 10");
    fc.write("battery.c:batteryCellCount", 1u8);
    // SAFETY: Signaturen wie in sensors/battery.c:622/:628.
    let (average, sag) = unsafe {
        (
            fc.func::<extern "C" fn() -> u16>("getBatteryAverageCellVoltage")(),
            fc.func::<extern "C" fn() -> u16>("getBatterySagCellVoltage")(),
        )
    };
    assert_eq!(average, 0x1234, "average_cell mit 1 Zelle");
    assert_eq!(sag, 0x5678, "sagFiltered bei Offset 12");
    fc.write("battery.c:batteryCellCount", 0u8);
    // SAFETY: wie oben.
    let (average, sag) = unsafe {
        (
            fc.func::<extern "C" fn() -> u16>("getBatteryAverageCellVoltage")(),
            fc.func::<extern "C" fn() -> u16>("getBatterySagCellVoltage")(),
        )
    };
    assert_eq!(average, 0, "average_cell ohne Zellen");
    assert_eq!(sag, 0, "sag_cell ohne Zellen");
    // stable_bits bei Offset 8: 12 gesetzte Bits von 12 sind stabil.
    let stable = unsafe {
        // SAFETY: Zeiger auf die C-Variable voltageMeter, Typ wie voltageMeter_t.
        fc.func::<extern "C" fn(*const CVoltageMeter) -> bool>("voltageIsStable")(
            fc.addr("battery.c:voltageMeter").cast(),
        )
    };
    assert!(stable, "voltageStableBits bei Offset 8");

    // currentMeter: mAhDrawn bei Offset 8, mAhDrawnOffset bei Offset 12.
    fc.write(
        "battery.c:currentMeter",
        CCurrentMeter {
            amperage: 111,
            amperage_latest: 222,
            mah_drawn: 1000,
            mah_drawn_offset: 7,
        },
    );
    // SAFETY: Signaturen wie in sensors/battery.c und sensors/current.h.
    let (amperage, latest, mah) = unsafe {
        (
            fc.func::<extern "C" fn() -> i32>("getAmperage")(),
            fc.func::<extern "C" fn() -> i32>("getAmperageLatest")(),
            fc.func::<extern "C" fn() -> i32>("getMAhDrawn")(),
        )
    };
    assert_eq!(amperage, 111, "amperage bei Offset 0");
    assert_eq!(latest, 222, "amperageLatest bei Offset 4");
    assert_eq!(
        mah, 1007,
        "getMAhDrawn addiert den Offset (USE_BATTERY_CONTINUE)"
    );

    // lowVoltageCutoff: { bool; u8; u32 } über den C-Getter.
    let lvc = CLowVoltageCutoff {
        enabled: true,
        percentage: 42,
        start_time: 0x1234_5678,
    };
    fc.write("battery.c:lowVoltageCutoff", lvc);
    let c_lvc = unsafe {
        // SAFETY: getLowVoltageCutoff liefert die Adresse der C-Variable.
        let ptr = fc.func::<extern "C" fn() -> *const CLowVoltageCutoff>("getLowVoltageCutoff")();
        *ptr
    };
    assert!(c_lvc.enabled, "enabled bei Offset 0");
    assert_eq!(c_lvc.percentage, 42, "percentage bei Offset 1");
    assert_eq!(c_lvc.start_time, 0x1234_5678, "startTime bei Offset 4");

    // Zustände und wattHoursDrawn als u8 beziehungsweise f32.
    fc.write("battery.c:voltageState", 2u8);
    fc.write("battery.c:consumptionState", 1u8);
    fc.write("battery.c:batteryState", 2u8);
    fc.write("battery.c:wattHoursDrawn", 3.5f32);
    fc.write("battery.c:batteryCellCount", 6u8);
    // SAFETY: Signaturen wie in sensors/battery.c; Enums sind mit -fshort-enums u8.
    let (vs, cs, bs, cells, wh) = unsafe {
        (
            fc.func::<extern "C" fn() -> u8>("getVoltageState")(),
            fc.func::<extern "C" fn() -> u8>("getConsumptionState")(),
            fc.func::<extern "C" fn() -> u8>("getBatteryState")(),
            fc.func::<extern "C" fn() -> u8>("getBatteryCellCount")(),
            fc.func::<extern "C" fn() -> f32>("getWhDrawn")(),
        )
    };
    assert_eq!((vs, cs, bs), (2, 1, 2), "Zustands-Variablen als u8");
    assert_eq!(cells, 6, "batteryCellCount als u8");
    assert_eq!(wh.to_bits(), 3.5f32.to_bits(), "wattHoursDrawn als f32");
}

/// Entladekurven 1S bis 8S gegen C: Anstecken, Warn- und Kritisch-Schwellen
/// mit Haltezeiten, Verbrauchswarnung, Leistungsgrenze mit Rampe, Abstecken,
/// Erholen beziehungsweise erneutes Anstecken.
#[test]
fn discharge_curves_match_c() {
    let cfg = battery_config(50, 1);
    let profiles = [
        make_profile(430, 330, 350, 1000, 0, 10),
        make_profile(430, 330, 350, 0, 0, 10),
        make_profile(430, 330, 350, 0, 0, 10),
    ];
    let mut events = Events::default();
    for cells in 1u16..=8 {
        let mut rig = Rig::new(&cfg, &profiles);
        let n = cells;
        // Vor dem Anstecken: Init, keine Erkennung.
        let before = snap(&rig.bat);
        assert_eq!(
            rig.cycle(500_000, 0, false, 0),
            None,
            "{cells}S vor Anstecken"
        );
        events.count(before, &rig.bat, None, 50);
        // Anstecken mit 4,00 V je Zelle: automatische Erkennung.
        let before = snap(&rig.bat);
        let detected = rig.cycle(1_000_000, n * 400, true, 0);
        assert_eq!(detected, Some(cells as u8), "{cells}S Erkennung");
        assert_eq!(rig.bat.cell_count, cells as u8, "{cells}S Zellenzahl");
        events.count(before, &rig.bat, detected, 50);
        // Entladen: 4,00 V bis 2,90 V je Zelle in 0,05-V-Schritten, je 100 ms,
        // der Verbrauch wächst um 50 mAh je Schritt.
        let mut mah = 0i32;
        for step in 1..=22u64 {
            let cv = 400 - 5 * step as u16;
            mah += 50;
            let before = snap(&rig.bat);
            let detected = rig.cycle(1_000_000 + 100_000 * step, n * cv, true, mah);
            events.count(before, &rig.bat, detected, 50);
        }
        // Halten am unteren Ende, bis die Leistungsgrenze voll wirkt (10 s Rampe).
        for hold in 1..=130u64 {
            mah += 50;
            let before = snap(&rig.bat);
            let detected = rig.cycle(1_000_000 + 100_000 * (22 + hold), n * 290, true, mah);
            events.count(before, &rig.bat, detected, 50);
        }
        // Wieder hochfahren: Erholung der Warnstufen beziehungsweise erneutes
        // Anstecken (1S und 2S sind zwischendurch abgesteckt).
        for step in 1..=22u64 {
            let cv = 290 + 5 * step as u16;
            let before = snap(&rig.bat);
            let detected = rig.cycle(1_000_000 + 100_000 * (152 + step), n * cv, true, mah);
            events.count(before, &rig.bat, detected, 50);
        }
    }
    events.assert_all();
}

/// presence-Grenzfälle gegen C: instabile Spannung, tote Zone zwischen
/// 1S-Maximum und 2S-Mindestspannung, erzwungene Zellenzahl.
#[test]
fn presence_edges_match_c() {
    let cfg = battery_config(100, 0);
    let profiles = [make_profile(430, 330, 350, 0, 0, 10); 3];
    let mut rig = Rig::new(&cfg, &profiles);
    // Instabil: keine Erkennung trotz passender Spannung.
    assert_eq!(rig.cycle(1_000_000, 400, false, 0), None, "instabil");
    assert_eq!(
        rig.bat.voltage_state,
        BatteryState::Init,
        "instabil bleibt Init"
    );
    // Stabil: Erkennung als 1S.
    assert_eq!(rig.cycle(1_100_000, 400, true, 0), Some(1), "1S erkannt");
    // Tote Zone: über 4,30 V und nicht über 6,00 V ist kein Akku (C: isVoltageFromBattery).
    assert_eq!(rig.cycle(1_200_000, 500, true, 0), None, "tote Zone");
    assert_eq!(
        rig.bat.voltage_state,
        BatteryState::NotPresent,
        "tote Zone steckt ab"
    );
    // Über 6,00 V gilt wieder als Akku ("2s or more"): 7,00 V werden als 2S
    // erkannt (700 / 430 + 1), wie in C.
    assert_eq!(rig.cycle(1_300_000, 700, true, 0), Some(2), "7V als 2S");
    assert_eq!(rig.bat.cell_count, 2, "Zellenzahl bei 7V");
    // Abstecken nur bei stabiler Spannung: instabil bleibt der Zustand bestehen.
    let mut rig = Rig::new(&cfg, &profiles);
    assert_eq!(rig.cycle(1_000_000, 400, true, 0), Some(1), "wieder 1S");
    assert_eq!(rig.cycle(1_100_000, 500, false, 0), None, "instabil hält");
    assert_eq!(
        rig.bat.voltage_state,
        BatteryState::Ok,
        "instabil nicht abgesteckt"
    );
    assert_eq!(rig.cycle(1_200_000, 500, true, 0), None, "stabil steckt ab");
    assert_eq!(
        rig.bat.voltage_state,
        BatteryState::NotPresent,
        "stabil abgesteckt"
    );
    // Erzwungene Zellenzahl: presence übernimmt forceBatteryCellCount.
    let forced = [make_profile(430, 330, 350, 0, 4, 10); 3];
    let mut rig = Rig::new(&cfg, &forced);
    assert_eq!(rig.cycle(1_000_000, 1600, true, 0), Some(4), "erzwungen 4S");
    assert_eq!(rig.bat.cell_count, 4, "erzwungene Zellenzahl");
}

/// Schwellen gegen C exakt an der Grenze: Ok->Warning bei warning_hysteresis,
/// Warning->Critical bei critical_hysteresis, Warning->Ok bei warning_voltage,
/// Critical->Warning bei critical_voltage (Dauer 0, damit sofort geschaltet wird).
#[test]
fn threshold_boundaries_match_c() {
    let mut cfg = battery_config(100, 0);
    cfg.vbatDurationForWarning = 0;
    cfg.vbatDurationForCritical = 0;
    let profiles = [make_profile(430, 330, 350, 0, 0, 10); 3];
    let mut rig = Rig::new(&cfg, &profiles);
    // 4S anschliessen: Schwellen 1400/1320 und Hysteresen 1399/1319.
    assert_eq!(rig.cycle(1_000_000, 1600, true, 0), Some(4), "4S erkannt");
    let c = read_c_state(&rig.fc);
    assert_eq!(c.warning_voltage, 1400, "C warning_voltage");
    assert_eq!(c.critical_voltage, 1320, "C critical_voltage");
    assert_eq!(c.warning_hysteresis, 1399, "C warning_hysteresis");
    assert_eq!(c.critical_hysteresis, 1319, "C critical_hysteresis");

    // Ok -> Warning genau bei display <= 1399.
    for display in 1396..=1402u16 {
        rig.reset_voltage_state(BatteryState::Ok);
        rig.drive(rig.t_us + 100_000, display, true, 0);
        rig.states(0);
        let expect = if display <= 1399 {
            BatteryState::Warning
        } else {
            BatteryState::Ok
        };
        assert_eq!(
            rig.bat.voltage_state, expect,
            "Ok->Warning bei display={display}"
        );
    }
    // Warning -> Critical genau bei display <= 1319.
    for display in 1316..=1322u16 {
        rig.reset_voltage_state(BatteryState::Warning);
        rig.drive(rig.t_us + 100_000, display, true, 0);
        rig.states(0);
        let expect = if display <= 1319 {
            BatteryState::Critical
        } else {
            BatteryState::Warning
        };
        assert_eq!(
            rig.bat.voltage_state, expect,
            "Warning->Critical bei display={display}"
        );
    }
    // Warning -> Ok genau bei display > 1400.
    for display in 1397..=1403u16 {
        rig.reset_voltage_state(BatteryState::Warning);
        rig.drive(rig.t_us + 100_000, display, true, 0);
        rig.states(0);
        let expect = if display > 1400 {
            BatteryState::Ok
        } else {
            BatteryState::Warning
        };
        assert_eq!(
            rig.bat.voltage_state, expect,
            "Warning->Ok bei display={display}"
        );
    }
    // Critical -> Warning genau bei display > 1320.
    for display in 1317..=1323u16 {
        rig.reset_voltage_state(BatteryState::Critical);
        rig.drive(rig.t_us + 100_000, display, true, 0);
        rig.states(0);
        let expect = if display > 1320 {
            BatteryState::Warning
        } else {
            BatteryState::Critical
        };
        assert_eq!(
            rig.bat.voltage_state, expect,
            "Critical->Warning bei display={display}"
        );
    }
}

/// Profilwechsel gegen C: erzwungenes Profil, Rückkehr zur Automatik mit
/// Neuerkennung, verlorene Zellenzahl, Wechsel im abgesteckten Zustand und
/// Index ausserhalb des Bereichs.
#[test]
fn profile_change_matches_c() {
    let cfg = battery_config(100, 0);
    let profiles = [
        make_profile(430, 330, 350, 0, 0, 10), // 0: automatisch
        make_profile(430, 320, 340, 0, 4, 10), // 1: erzwungen 4S, andere Schwellen
        make_profile(400, 300, 320, 0, 0, 10), // 2: automatisch mit max 4,00 V
    ];
    let mut rig = Rig::new(&cfg, &profiles);
    // 4S bei 16,00 V anschliessen: automatisch 4 Zellen (1600 / 430 + 1).
    assert_eq!(rig.cycle(1_000_000, 1600, true, 0), Some(4), "4S erkannt");
    // Wechsel auf das erzwungene Profil: Zellenzahl aus forceBatteryCellCount.
    rig.change_to(1);
    assert_eq!(rig.bat.cell_count, 4, "erzwungenes Profil");
    // Wechsel auf Automatik mit max 4,00 V: das alte Profil war erzwungen,
    // also neu erkennen: 1600 / 400 + 1 = 5 (C-Verhalten in changeBatteryProfile).
    rig.change_to(2);
    assert_eq!(
        rig.bat.cell_count, 5,
        "Neuerkennung nach erzwungenem Profil"
    );
    // Zurück auf Profil 0: weder erzwungen noch Zellenzahl 0, also keine
    // Neuerkennung — die 5 Zellen bleiben (C-Verhalten).
    rig.change_to(0);
    assert_eq!(rig.bat.cell_count, 5, "keine Neuerkennung ohne Grund");
    // Im abgesteckten Zustand ändert ein Profilwechsel nichts.
    assert_eq!(rig.cycle(2_000_000, 0, true, 0), None, "abgesteckt");
    assert_eq!(
        rig.bat.voltage_state,
        BatteryState::NotPresent,
        "abgesteckt"
    );
    let before = (rig.bat.cell_count, rig.bat.voltage_state, rig.bat.state);
    rig.change_to(1);
    assert_eq!(
        (rig.bat.cell_count, rig.bat.voltage_state, rig.bat.state),
        before,
        "Wechsel im abgesteckten Zustand"
    );
    // Index ausserhalb des Bereichs: C lädt das aktive Profil erneut.
    rig.change_to(5);
    assert_eq!(
        (rig.bat.cell_count, rig.bat.voltage_state, rig.bat.state),
        before,
        "Index ausserhalb des Bereichs"
    );
    // Verlorene Zellenzahl im Ok-Zustand: Wechsel auf Automatik erkennt neu.
    // Dazu beide Seiten auf denselben Ausgangszustand setzen.
    rig.drive(3_000_000, 1600, true, 0);
    rig.fc.write("battery.c:batteryCellCount", 0u8);
    rig.fc.write("battery.c:voltageState", C_OK);
    rig.bat.cell_count = 0;
    rig.bat.voltage_state = BatteryState::Ok;
    rig.change_to(2);
    assert_eq!(rig.bat.cell_count, 5, "Neuerkennung bei Zellenzahl 0");
    // Ein paar Zyklen nach dem Wechsel: die neuen Schwellen wirken gleich.
    for step in 1..=10u64 {
        rig.cycle(3_000_000 + 100_000 * step, 1600 - 20 * step as u16, true, 0);
    }
}

/// Leistungsgrenze gegen C: Rampe mit exakten Zeitpunkten, Überlauf der Uhr,
/// Anstecken während die Grenze aktiv ist, lvcPercentage 100 schaltet nie ein.
#[test]
fn lvc_boundaries_match_c() {
    let mut cfg = battery_config(50, 0);
    cfg.vbatDurationForWarning = 0;
    cfg.vbatDurationForCritical = 0;
    let profiles = [make_profile(430, 330, 350, 0, 0, 10); 3];

    // Rampe ab dem Kritisch-Werden: percentage = 100 - dt * (100 - 50) / 10^7.
    let mut rig = Rig::new(&cfg, &profiles);
    rig.cycle(1_000_000, 1600, true, 0);
    rig.cycle(1_100_000, 1300, true, 0);
    rig.cycle(1_200_000, 1300, true, 0);
    assert_eq!(
        rig.bat.voltage_state,
        BatteryState::Critical,
        "kritisch bei 1,2 s"
    );
    assert_eq!(rig.bat.cutoff, Some(100), "Grenze aktiviert mit 100 %");
    let c_lvc = rig
        .fc
        .read::<CLowVoltageCutoff>("battery.c:lowVoltageCutoff");
    assert!(c_lvc.enabled, "C enabled");
    assert_eq!(c_lvc.start_time, 1_200_000, "C Startzeit der Rampe");
    for dt_us in [
        0u64, 1_000_000, 5_000_000, 9_999_999, 10_000_000, 10_000_001, 20_000_000,
    ] {
        rig.drive(1_200_000 + dt_us, 1300, true, 0);
        rig.states(0);
        let expected = if dt_us < 10_000_000 {
            Some((100 - (dt_us * 50 / 10_000_000)) as u8)
        } else {
            Some(50)
        };
        assert_eq!(rig.bat.cutoff, expected, "Rampe bei dt={dt_us}");
    }

    // Uhr zurückgestellt: cmp32 wird negativ, die Prozentzahl steigt über 100
    // (C rechnet in int und schneidet auf uint8_t ab).
    for (t_us, expected) in [
        (500_000u64, 103u8), // 0,7 s vor Start: 100 - (-3) = 103
        (0, 44),             // 40 s vor Start bei Start 40 s: 300 mod 256 = 44
    ] {
        let mut rig = Rig::new(&cfg, &profiles);
        let start_us = if t_us == 0 { 40_000_000 } else { 1_200_000 };
        rig.cycle(start_us - 200_000, 1600, true, 0);
        rig.cycle(start_us - 100_000, 1300, true, 0);
        rig.cycle(start_us, 1300, true, 0);
        assert_eq!(rig.bat.cutoff, Some(100), "Grenze aktiviert");
        rig.drive(t_us, 1300, true, 0);
        rig.states(0);
        assert_eq!(
            rig.bat.cutoff,
            Some(expected),
            "Rampe bei Uhr zurück t={t_us}"
        );
    }

    // Überlauf der Uhr: micros() läuft bei 2^32 us über, cmp32 rechnet wrapping.
    let mut rig = Rig::new(&cfg, &profiles);
    let base = (1u64 << 32) - 1_000_000; // 1 s vor dem Überlauf
    rig.cycle(base, 1600, true, 0);
    rig.cycle(base + 100_000, 1300, true, 0);
    rig.cycle(base + 200_000, 1300, true, 0);
    assert_eq!(rig.bat.cutoff, Some(100), "Grenze vor dem Überlauf");
    let start = (base + 200_000) as u32;
    for x in [0u64, 100_000, 1_000_000] {
        rig.drive((1u64 << 32) + x, 1300, true, 0);
        rig.states(0);
        let elapsed = (x as u32).wrapping_sub(start) as i32;
        let expected = if elapsed < 10_000_000 {
            Some((100 - elapsed * 50 / 10_000_000) as u8)
        } else {
            Some(50)
        };
        assert_eq!(rig.bat.cutoff, expected, "Rampe nach Überlauf bei x={x}");
    }

    // Anstecken während die Grenze aktiv ist: Prozentzahl auf 100, Startzeit 0
    // (C setzt beides in batteryUpdatePresence auch bei enabled).
    let mut rig = Rig::new(&cfg, &profiles);
    rig.cycle(1_000_000, 1600, true, 0);
    rig.cycle(1_100_000, 1300, true, 0);
    rig.cycle(1_200_000, 1300, true, 0);
    rig.cycle(2_000_000, 0, true, 0);
    assert_eq!(
        rig.bat.voltage_state,
        BatteryState::NotPresent,
        "abgesteckt bei 2 s"
    );
    rig.drive(3_000_000, 1600, true, 0);
    assert_eq!(rig.presence(), Some(4), "wieder angesteckt");
    assert_eq!(
        rig.bat.cutoff,
        Some(100),
        "Prozentzahl auf 100 beim Anstecken"
    );
    let c_lvc = rig
        .fc
        .read::<CLowVoltageCutoff>("battery.c:lowVoltageCutoff");
    assert!(c_lvc.enabled, "enabled bleibt");
    assert_eq!(c_lvc.percentage, 100, "C percentage nach Anstecken");
    assert_eq!(c_lvc.start_time, 0, "C Startzeit nach Anstecken");
    // Erst states() rechnet mit startTime = 0: bei 3 s ist elapsed = 3 s.
    rig.states(0);
    assert_eq!(
        rig.bat.cutoff,
        Some(85),
        "Rampe startet nach Anstecken ab Uhr-Null"
    );

    // lvcPercentage 100: die Grenze wird nie aktiviert, auch nicht bei Critical.
    let mut cfg100 = battery_config(100, 0);
    cfg100.vbatDurationForWarning = 0;
    cfg100.vbatDurationForCritical = 0;
    let mut rig = Rig::new(&cfg100, &profiles);
    rig.cycle(1_000_000, 1600, true, 0);
    rig.cycle(1_100_000, 1300, true, 0);
    rig.cycle(1_200_000, 1300, true, 0);
    rig.cycle(1_300_000, 1300, true, 0);
    assert_eq!(
        rig.bat.voltage_state,
        BatteryState::Critical,
        "kritisch ohne Grenze"
    );
    assert_eq!(rig.bat.cutoff, None, "keine Grenze bei lvcPercentage 100");
    let c_lvc = rig
        .fc
        .read::<CLowVoltageCutoff>("battery.c:lowVoltageCutoff");
    assert!(!c_lvc.enabled, "C enabled bleibt falsch");
}

/// Restkapazität gegen `calculateBatteryPercentageRemaining`: Kapazitätszweig
/// (mit Nachkommastellen) und Spannungszweig inklusive beschädigter Profile.
#[test]
fn percent_matches_c() {
    let profiles = [make_profile(430, 330, 350, 1000, 0, 10); 3];
    let (fc, _, _) = boot(&battery_config(100, 0), &profiles);
    // SAFETY: Signatur wie in sensors/battery.c:562.
    let c_percent =
        unsafe { fc.func::<extern "C" fn() -> u8>("calculateBatteryPercentageRemaining") };
    let mut bat = Battery::new();
    let meter = VoltageMeter::default();

    // Kapazitätszweig: (capacity - mah) * 100 / capacity, nach int abgeschnitten.
    for (capacity, mah) in [
        (1000u16, 0i32),
        (1000, 333),
        (1000, 999),
        (1000, 1000),
        (1000, 1001),
        (1000, 2500),
        (7, 1),
        (3, 1),
        (1000, -250),
        (65535, 12345),
    ] {
        let p = make_profile(430, 330, 350, capacity, 0, 10);
        set_c_profiles(&fc, &[p; 3]);
        for cells in [1u8, 4, 8] {
            fc.write("battery.c:batteryCellCount", cells);
            set_c_mah(&fc, mah);
            bat.cell_count = cells;
            assert_eq!(
                bat.percent(&meter, mah, &p),
                c_percent(),
                "Kapazität capacity={capacity} mah={mah} cells={cells}"
            );
        }
    }

    // Spannungszweig (Kapazität 0): zwischen Minimum und Maximum der Zellspannung.
    for (p, cells, display) in [
        (make_profile(430, 330, 350, 0, 0, 10), 4u8, 1000u16), // unter Minimum
        (make_profile(430, 330, 350, 0, 0, 10), 4, 1320),      // genau Minimum
        (make_profile(430, 330, 350, 0, 0, 10), 4, 1321),      // knapp darüber
        (make_profile(430, 330, 350, 0, 0, 10), 4, 1520),      // Mitte
        (make_profile(430, 330, 350, 0, 0, 10), 4, 1719),      // knapp unter Maximum
        (make_profile(430, 330, 350, 0, 0, 10), 4, 1720),      // genau Maximum
        (make_profile(430, 330, 350, 0, 0, 10), 4, 2000),      // über Maximum
        // Beschädigte Profile (keine Division durch 0 in diesem Zweig):
        (make_profile(0, 330, 350, 0, 0, 10), 1, 700), // max 0: über Maximum
        (make_profile(0, 330, 350, 0, 0, 10), 1, 200), // max 0: unter Minimum
        (make_profile(400, 400, 350, 0, 0, 10), 2, 800), // max == min: Minimum
        (make_profile(400, 400, 350, 0, 0, 10), 2, 801), // max == min: Maximum
        (make_profile(300, 330, 350, 0, 0, 10), 1, 310), // max < min: unter Minimum
        (make_profile(300, 330, 350, 0, 0, 10), 1, 350), // max < min: über Maximum
    ] {
        set_c_profiles(&fc, &[p; 3]);
        fc.write("battery.c:batteryCellCount", cells);
        let meter = VoltageMeter {
            display,
            ..VoltageMeter::default()
        };
        set_c_voltage(&fc, &meter);
        set_c_mah(&fc, 0);
        bat.cell_count = cells;
        assert_eq!(
            bat.percent(&meter, 0, &p),
            c_percent(),
            "Spannung display={display} cells={cells} max={} min={}",
            p.vbatmaxcellvoltage,
            p.vbatmincellvoltage
        );
    }

    // Ohne Zellen ist die Restkapazität 0.
    fc.write("battery.c:batteryCellCount", 0u8);
    bat.cell_count = 0;
    let p = make_profile(430, 330, 350, 1000, 0, 10);
    set_c_profiles(&fc, &[p; 3]);
    assert_eq!(bat.percent(&meter, 500, &p), c_percent(), "ohne Zellen");
}

/// Zellspannungen gegen `getBatteryAverageCellVoltage`/`getBatterySagCellVoltage`.
#[test]
fn cell_voltages_match_c() {
    let profiles = [make_profile(430, 330, 350, 0, 0, 10); 3];
    let (fc, _, _) = boot(&battery_config(100, 0), &profiles);
    // SAFETY: Signaturen wie in sensors/battery.c:622/:628.
    let c_avg = unsafe { fc.func::<extern "C" fn() -> u16>("getBatteryAverageCellVoltage") };
    let c_sag = unsafe { fc.func::<extern "C" fn() -> u16>("getBatterySagCellVoltage") };
    let mut bat = Battery::new();
    for cells in [0u8, 1, 2, 3, 4, 8, 255] {
        for (display, sag) in [
            (0u16, 0u16),
            (1, 65535),
            (400, 390),
            (1600, 1500),
            (65535, 65535),
        ] {
            fc.write("battery.c:batteryCellCount", cells);
            let meter = VoltageMeter {
                display,
                sag,
                ..VoltageMeter::default()
            };
            set_c_voltage(&fc, &meter);
            bat.cell_count = cells;
            assert_eq!(
                bat.average_cell(&meter),
                c_avg(),
                "average cells={cells} display={display}"
            );
            assert_eq!(bat.sag_cell(&meter), c_sag(), "sag cells={cells} sag={sag}");
        }
    }
}

/// Beschädigte Konfiguration `vbatmaxcellvoltage == 0`: 1 Zelle, kein Panic.
/// Auf dem PC würde das C-Original in `autoDetectCellCount` mit einer Exception
/// abbrechen (Division durch 0), deshalb steht hier bewusst kein C-Vergleich —
/// wie beim Teiler 0 in T-960.
#[test]
fn corrupt_max_cell_voltage_detects_one_cell() {
    let cfg = battery_config(100, 0);
    let p = make_profile(0, 330, 350, 0, 0, 10);
    let mut bat = Battery::new();
    // Über 6,00 V gilt die Spannung als Akku (zweiter Zweig von isVoltageFromBattery).
    let meter = VoltageMeter {
        display: 700,
        stable_bits: 0x0FFF,
        ..VoltageMeter::default()
    };
    let detected = bat.update_presence(&meter, &cfg, &p);
    assert_eq!(detected, Some(1), "1 Zelle bei max == 0");
    assert_eq!(bat.cell_count, 1, "Zellenzahl bei max == 0");
    assert_eq!(
        bat.voltage_state,
        BatteryState::Ok,
        "Zustand nach Erkennung"
    );
}
