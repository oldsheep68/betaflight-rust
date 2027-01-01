// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleichstest T-1305: Verstellung im Flug gegen den C-Code (`Fc::full()`).
//!
//! Je Aufbau 400 Durchgänge im Abstand von 5 bis 700 ms; die Kanäle springen
//! zwischen -1, 0 und 1 oder laufen stufenlos, manchmal unverändert, der
//! Empfang fällt aus. Nach jedem Durchgang sind PG 14, die Drehraten-Profile,
//! `getAdjustmentsRangeName`, `getAdjustmentsRangeValue`, die Profilwechsel und
//! die Zahl der Töne (über `beeper.c:beep_multiBeeps`) gleich.

use bf_config::gen_pg::{
    AdjustmentRanges, ControlRateProfiles, PidProfiles, RxConfig, SystemConfig,
};
use bf_core::adjustments::{
    AdjustHost, Adjustments, ADJUSTMENT_FEEDFORWARD_TRANSITION, ADJUSTMENT_HORIZON_STRENGTH,
    ADJUSTMENT_LED_DIMMER, ADJUSTMENT_OSD_PROFILE, ADJUSTMENT_PITCH_D, ADJUSTMENT_PITCH_F,
    ADJUSTMENT_PITCH_I, ADJUSTMENT_PITCH_P, ADJUSTMENT_PITCH_RATE, ADJUSTMENT_PITCH_ROLL_D,
    ADJUSTMENT_PITCH_ROLL_F, ADJUSTMENT_PITCH_ROLL_I, ADJUSTMENT_PITCH_ROLL_P,
    ADJUSTMENT_PITCH_ROLL_RATE, ADJUSTMENT_RATE_PROFILE, ADJUSTMENT_RC_EXPO, ADJUSTMENT_RC_RATE,
    ADJUSTMENT_RC_RATE_YAW, ADJUSTMENT_ROLL_D, ADJUSTMENT_ROLL_F, ADJUSTMENT_ROLL_I,
    ADJUSTMENT_ROLL_P, ADJUSTMENT_ROLL_RATE, ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER,
    ADJUSTMENT_THROTTLE_EXPO, ADJUSTMENT_YAW_D, ADJUSTMENT_YAW_F, ADJUSTMENT_YAW_I,
    ADJUSTMENT_YAW_P, ADJUSTMENT_YAW_RATE,
};
use bf_flight::shared::{mode_step_to_norm, Shared};
use bf_oracle_fc::{flight::test_config, Fc};
use std::ffi::{c_char, CStr};

/// Durchgänge je Aufbau (Aufgabe T-1305).
const PASSES: u32 = 400;
/// C: `MAX_MULTI_BEEPS * 2 + 1` (io/beeper.c:84, :195).
const BEEP_BYTES: usize = 65;
/// C: `CONTROL_RATE_PROFILE_COUNT` (target/common_pre.h:379).
const RATE_PROFILE_COUNT: u8 = 4;
/// C: `BATTERY_PROFILE_COUNT` (target/common_pre.h:381).
const BATTERY_PROFILE_COUNT: u8 = 3;

/// Kleiner Zufallsgenerator (xorshift32), immer gleiche Folge je Startwert.
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.next() % bound
    }

    /// Gleichverteilt in [0, 1).
    fn f32(&mut self) -> f32 {
        self.next() as f32 / u32::MAX as f32
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u32) as usize]
    }
}

/// Host im Test: zählt die Rückwirkungen und bildet den C-Zustand nach.
struct TestHost {
    rate_profile: u8,
    battery_profile: u8,
    /// C: `beep_multiBeeps` (io/beeper.c:195), nach jedem Durchgang abgeglichen.
    beeps: [u8; BEEP_BYTES],
    beep_calls: Vec<u8>,
    logs: Vec<(u8, i32)>,
    others: Vec<(u8, u8)>,
    pid_changed: u32,
    rates_changed: u32,
    config_dirty: u32,
}

impl TestHost {
    fn new(rate_profile: u8, battery_profile: u8) -> Self {
        Self {
            rate_profile,
            battery_profile,
            beeps: [0; BEEP_BYTES],
            beep_calls: Vec::new(),
            logs: Vec::new(),
            others: Vec::new(),
            pid_changed: 0,
            rates_changed: 0,
            config_dirty: 0,
        }
    }

    fn no_calls(&self) -> bool {
        self.beep_calls.is_empty()
            && self.logs.is_empty()
            && self.others.is_empty()
            && self.pid_changed == 0
            && self.rates_changed == 0
            && self.config_dirty == 0
    }
}

impl AdjustHost for TestHost {
    /// C: `beeperConfirmationBeeps` (io/beeper.c:326) mit `beep_multiBeepsAdd` (:314):
    /// je Ton 2, dazwischen 20, Ende 255, höchstens 32 Töne (Platz für das Stop-Byte).
    fn beep(&mut self, count: u8) {
        self.beep_calls.push(count);
        let mut pos = 0usize;
        let mut count = usize::from(count);
        while pos < BEEP_BYTES - 2 && count > 0 {
            self.beeps[pos] = 2;
            self.beeps[pos + 1] = 20;
            pos += 2;
            count -= 1;
        }
        self.beeps[pos] = 255;
    }

    fn log(&mut self, function: u8, value: i32) {
        self.logs.push((function, value));
    }

    fn pid_changed(&mut self) {
        self.pid_changed += 1;
    }

    fn rates_changed(&mut self) {
        self.rates_changed += 1;
    }

    fn config_dirty(&mut self) {
        self.config_dirty += 1;
    }

    fn rate_profile(&self) -> u8 {
        self.rate_profile
    }

    /// C: `changeControlRateProfile` (controlrate_profile.c:83): nur Indizes unter
    /// `CONTROL_RATE_PROFILE_COUNT` wechseln das Profil.
    fn select_rate_profile(&mut self, index: u8) {
        if index < RATE_PROFILE_COUNT {
            self.rate_profile = index;
        }
    }

    fn battery_profile(&self) -> u8 {
        self.battery_profile
    }

    /// C: `changeBatteryProfile` (battery.c:407): nur Indizes unter
    /// `BATTERY_PROFILE_COUNT` wechseln das Profil.
    fn select_battery_profile(&mut self, index: u8) {
        if index < BATTERY_PROFILE_COUNT {
            self.battery_profile = index;
        }
    }

    fn select_other(&mut self, function: u8, position: u8) {
        self.others.push((function, position));
    }
}

/// Bytes bis einschließlich des ersten Stop-Bytes (255).
fn beep_prefix(bytes: &[u8; BEEP_BYTES]) -> &[u8] {
    match bytes.iter().position(|&b| b == 255) {
        Some(end) => &bytes[..=end],
        None => &bytes[..],
    }
}

/// Bytes einer Struktur zum Vergleich (Test, `repr(C)`-Aufbau).
fn bytes_of<T>(value: &T) -> &[u8] {
    // SAFETY: jedes Bitmuster ist für `u8` gültig; die Strukturen sind `repr(C)`.
    unsafe {
        std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>())
    }
}

/// Eine Zeile `adjrange` im Test.
#[derive(Clone, Copy, Debug)]
struct Row {
    function: u8,
    aux: u8,
    start: u8,
    end: u8,
    switch: u8,
    center: u16,
    scale: u16,
}

/// Ein Aufbau mit Zeilen und Stimulus.
struct Scenario {
    name: String,
    rows: Vec<Row>,
    /// rcData-Kanäle, die nur steigen dürfen: Bei HORIZON STRENGTH würde ein
    /// fallender Wert im C-Code die Tonzahl überlaufen lassen (C-FIX F-062).
    rising: Vec<usize>,
    six_pos: bool,
    simplified_mode: u8,
    seed: u32,
}

/// Bereichsgrenzen, die mit den Sprungwerten -1, 0 und 1 umschalten.
fn pick_range(rng: &mut Rng) -> (u8, u8) {
    rng.pick(&[(0u8, 48u8), (10, 38), (20, 48), (0, 28), (5, 30)])
}

/// Ein einzelner Aufbau für eine Funktion, ohne (`mit_mittelwert` = false) oder
/// mit Mittelwert (`adjustmentCenter` ungleich 0).
fn single(function: u8, mit_mittelwert: bool, seed: u32) -> Scenario {
    let mut rng = Rng::new(seed);
    let (start, end) = pick_range(&mut rng);
    let (center, scale) = if mit_mittelwert {
        (
            rng.pick(&[50u16, 100, 500, 1000]),
            rng.pick(&[100u16, 200, 500, 1000, 2000]),
        )
    } else {
        (0, rng.pick(&[0u16, 100, 125, 250, 1000]))
    };
    let mut scenario = Scenario {
        name: format!("einzeln Funktion {function} Mittelpunkt {center}"),
        rows: vec![Row {
            function,
            aux: 0,
            start,
            end,
            switch: 5,
            center,
            scale,
        }],
        rising: Vec::new(),
        six_pos: false,
        simplified_mode: 0,
        seed,
    };
    if function == ADJUSTMENT_HORIZON_STRENGTH {
        scenario.rising.push(4 + 5); // rcData[4 + auxSwitchChannelIndex]
    }
    if function == ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER {
        scenario.simplified_mode = 1; // apply_pids mit Wirkung
    }
    if function == ADJUSTMENT_RATE_PROFILE && mit_mittelwert {
        scenario.six_pos = true; // 6 Rastpositionen bei nur 4 Profilen
    }
    scenario
}

/// Drei Funktionen gemischt auf eigenen Kanälen.
fn triple(functions: &[u8], mit_mittelwert: bool, seed: u32) -> Scenario {
    let mut rng = Rng::new(seed);
    let (center, scale) = if mit_mittelwert {
        (
            rng.pick(&[50u16, 100, 500, 1000]),
            rng.pick(&[100u16, 200, 500, 1000, 2000]),
        )
    } else {
        (0, rng.pick(&[0u16, 100, 125, 250, 1000]))
    };
    let rows: Vec<Row> = functions
        .iter()
        .enumerate()
        .map(|(i, &function)| {
            let (start, end) = pick_range(&mut rng);
            Row {
                function,
                aux: i as u8,
                start,
                end,
                switch: 5 + i as u8,
                center,
                scale,
            }
        })
        .collect();
    let mut scenario = Scenario {
        name: format!("zu dritt {functions:?} Mittelpunkt {center}"),
        rows,
        rising: Vec::new(),
        six_pos: false,
        simplified_mode: 0,
        seed,
    };
    for (i, row) in scenario.rows.iter().enumerate() {
        if row.function == ADJUSTMENT_HORIZON_STRENGTH {
            scenario.rising.push(4 + 5 + i);
        }
        if row.function == ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER {
            scenario.simplified_mode = 1;
        }
    }
    if scenario
        .rows
        .iter()
        .any(|r| r.function == ADJUSTMENT_RATE_PROFILE)
        && mit_mittelwert
    {
        scenario.six_pos = true;
    }
    scenario
}

/// Zwei Zeilen am selben Kanal.
fn same_channel(functions: &[u8], center: u16, scale: u16, seed: u32) -> Scenario {
    Scenario {
        name: format!("gleicher Kanal {functions:?} Mittelpunkt {center}"),
        rows: functions
            .iter()
            .enumerate()
            .map(|(i, &function)| Row {
                function,
                aux: i as u8,
                start: 0,
                end: 48,
                switch: 5,
                center,
                scale,
            })
            .collect(),
        rising: Vec::new(),
        six_pos: false,
        simplified_mode: 0,
        seed,
    }
}

/// Lässt einen Aufbau gegen den C-Code laufen und vergleicht nach jedem Durchgang.
fn run(scenario: &Scenario) {
    let mut cfg = test_config();
    for (i, row) in scenario.rows.iter().enumerate() {
        let range = cfg.get_at_mut::<AdjustmentRanges>(i);
        range.auxChannelIndex = row.aux;
        range.range_startStep = row.start;
        range.range_endStep = row.end;
        range.adjustmentConfig = row.function;
        range.auxSwitchChannelIndex = row.switch;
        range._pad5 = [0];
        range.adjustmentCenter = row.center;
        range.adjustmentScale = row.scale;
    }
    if scenario.six_pos {
        cfg.get_mut::<SystemConfig>().rateProfile6PosSwitch = 1;
    }
    if scenario.simplified_mode != 0 {
        cfg.get_at_mut::<PidProfiles>(0).simplified_pids_mode = scenario.simplified_mode;
    }
    let fc = Fc::full();
    fc.boot(&cfg);
    fc.call("activeAdjustmentRangeReset");

    // Rust-Seite aus dem C-Zustand nach dem Start aufbauen, damit beide gleich starten.
    let pg37 = fc.pg(37).expect("adjustmentRanges");
    assert_eq!(pg37.len(), 30 * 10, "{}: adjustmentRanges", scenario.name);
    // SAFETY: Aufbau wie `[AdjustmentRanges; 30]` (repr(C), 10 Byte je Zeile).
    let ranges: [AdjustmentRanges; 30] = unsafe { std::ptr::read_unaligned(pg37.as_ptr().cast()) };
    let pg12 = fc.pg(12).expect("controlRateProfiles");
    assert_eq!(pg12.len(), 4 * 32, "{}: controlRateProfiles", scenario.name);
    let mut rate_slots = [[0u8; 32]; 4];
    for (slot, chunk) in rate_slots.iter_mut().zip(pg12.chunks_exact(32)) {
        slot.copy_from_slice(chunk);
    }
    let pg14 = fc.pg(14).expect("pidProfiles");
    assert_eq!(pg14.len(), 4 * 234, "{}: pidProfiles", scenario.name);
    let mut pid_slots = [[0u8; 234]; 4];
    for (slot, chunk) in pid_slots.iter_mut().zip(pg14.chunks_exact(234)) {
        slot.copy_from_slice(chunk);
    }
    let pg24 = fc.pg(24).expect("rxConfig");
    assert!(pg24.len() >= std::mem::size_of::<RxConfig>());
    // SAFETY: Aufbau wie `RxConfig` (repr(C)).
    let rx_cfg: RxConfig = unsafe { std::ptr::read_unaligned(pg24.as_ptr().cast()) };
    let pg18 = fc.pg(18).expect("systemConfig");
    assert!(pg18.len() >= std::mem::size_of::<SystemConfig>());
    // SAFETY: Aufbau wie `SystemConfig` (repr(C)).
    let sys_cfg: SystemConfig = unsafe { std::ptr::read_unaligned(pg18.as_ptr().cast()) };
    let midrc = rx_cfg.midrc;
    let six_pos = sys_cfg.rateProfile6PosSwitch != 0;
    assert_eq!(
        six_pos, scenario.six_pos,
        "{}: 6-Pos-Schalter",
        scenario.name
    );
    let pid_index = usize::from(sys_cfg.pidProfileIndex);
    assert!(
        pid_index < 4 && sys_cfg.activeRateProfile < 4,
        "{}",
        scenario.name
    );

    // HORIZON STRENGTH bei 0 starten, damit keine Verstellung verkleinert und der
    // C-Code nicht die Tonzahl überlaufen lässt (C-FIX F-062).
    if scenario
        .rows
        .iter()
        .any(|r| r.function == ADJUSTMENT_HORIZON_STRENGTH)
    {
        let within = std::mem::offset_of!(PidProfiles, pid_3_D);
        let mut pg14 = fc.pg(14).expect("pidProfiles");
        pg14[pid_index * 234 + within] = 0;
        assert!(fc.set_pg(14, &pg14), "{}: PG 14 schreiben", scenario.name);
        pid_slots[pid_index][within] = 0;
    }

    let mut host = TestHost::new(sys_cfg.activeRateProfile, sys_cfg.activeBatteryProfile);
    let mut adjustments = Adjustments::new();
    adjustments.ranges_changed();
    let mut sh = Shared::new();
    let mut rng = Rng::new(scenario.seed);
    let mut now_ms = 1000u32;
    let mut rc_data = [0.0f32; 18];
    for &channel in &scenario.rising {
        rc_data[channel] = -1.0;
    }

    for pass in 0..PASSES {
        now_ms = now_ms.wrapping_add(5 + rng.below(696)); // 5..=700 ms
        for (channel, value) in rc_data.iter_mut().enumerate().skip(4) {
            if scenario.rising.contains(&channel) {
                if rng.below(4) != 0 {
                    *value = (*value + rng.f32() * 0.02).min(1.0);
                }
            } else if rng.below(10) < 7 {
                *value = match rng.below(2) {
                    0 => [-1.0, 0.0, 1.0][rng.below(3) as usize],
                    _ => rng.f32() * 2.0 - 1.0,
                };
            }
        }
        let rx = rng.below(10) != 0; // Empfang fällt aus

        // C-Seite: Uhr, Kanäle, Empfang, Pieper zurücksetzen, dann einen Durchgang.
        fc.set_time(u64::from(now_ms) * 1000);
        fc.write("rcData", rc_data);
        fc.write("rxSignalReceived", rx);
        fc.call("beeperSilence");
        let mut c_beeps: [u8; BEEP_BYTES] = fc.read("beeper.c:beep_multiBeeps");
        c_beeps[0] = 255;
        fc.write("beeper.c:beep_multiBeeps", c_beeps);
        // SAFETY: Signatur aus fc/rc_adjustments.h; der Zeiger stammt aus C.
        unsafe {
            let profile: *mut u8 = fc.read("currentControlRateProfile");
            fc.func::<extern "C" fn(*mut u8)>("processRcAdjustments")(profile);
        }

        // Rust-Seite mit denselben Eingaben.
        sh.rc_data = rc_data;
        sh.rx_receiving = rx;
        host.beeps[0] = 255;
        let rate_slot = usize::from(host.rate_profile);
        // SAFETY: Aufbau wie `ControlRateProfiles` / `PidProfiles` (repr(C)).
        let mut rates: ControlRateProfiles =
            unsafe { std::ptr::read_unaligned(rate_slots[rate_slot].as_ptr().cast()) };
        let mut pid: PidProfiles =
            unsafe { std::ptr::read_unaligned(pid_slots[pid_index].as_ptr().cast()) };
        adjustments.process(
            now_ms, &sh, midrc, six_pos, &ranges, &mut rates, &mut pid, &mut host,
        );
        // SAFETY: wie oben; zurück in die Profile des Aufrufers.
        unsafe {
            std::ptr::write_unaligned(rate_slots[rate_slot].as_mut_ptr().cast(), rates);
            std::ptr::write_unaligned(pid_slots[pid_index].as_mut_ptr().cast(), pid);
        }

        // Vergleich nach jedem Durchgang.
        let c_rate =
            unsafe { fc.func::<extern "C" fn() -> u8>("getCurrentControlRateProfileIndex")() };
        let c_battery =
            unsafe { fc.func::<extern "C" fn() -> u8>("getCurrentBatteryProfileIndex")() };
        let c_pid = unsafe { fc.func::<extern "C" fn() -> u8>("getCurrentPidProfileIndex")() };
        assert_eq!(
            host.rate_profile, c_rate,
            "{}: Rate-Profil, Durchgang {pass}",
            scenario.name
        );
        assert_eq!(
            host.battery_profile, c_battery,
            "{}: Batterie-Profil, Durchgang {pass}",
            scenario.name
        );
        assert_eq!(
            pid_index as u8, c_pid,
            "{}: PID-Profil, Durchgang {pass}",
            scenario.name
        );
        let c14 = fc.pg(14).expect("pidProfiles");
        let rust14: Vec<u8> = pid_slots.iter().flatten().copied().collect();
        assert_eq!(c14, rust14, "{}: PG 14, Durchgang {pass}", scenario.name);
        let c12 = fc.pg(12).expect("controlRateProfiles");
        let rust12: Vec<u8> = rate_slots.iter().flatten().copied().collect();
        assert_eq!(
            c12, rust12,
            "{}: Drehraten, Durchgang {pass}",
            scenario.name
        );
        // SAFETY: Signaturen aus fc/rc_adjustments.h.
        let name_ptr =
            unsafe { fc.func::<extern "C" fn() -> *const c_char>("getAdjustmentsRangeName")() };
        match (name_ptr.is_null(), adjustments.osd_name()) {
            (true, None) => {}
            (false, Some(rust)) => {
                // SAFETY: Der Zeiger zeigt auf einen Text der Bibliothek.
                let cstr = unsafe { CStr::from_ptr(name_ptr) };
                assert_eq!(
                    cstr.to_str().expect("UTF-8"),
                    rust,
                    "{}: OSD-Name, Durchgang {pass}",
                    scenario.name
                );
            }
            (true, Some(rust)) => {
                panic!(
                    "{}: C ohne OSD-Namen, Rust {rust}, Durchgang {pass}",
                    scenario.name
                )
            }
            (false, None) => panic!("{}: Rust ohne OSD-Namen, Durchgang {pass}", scenario.name),
        }
        let c_value = unsafe { fc.func::<extern "C" fn() -> i32>("getAdjustmentsRangeValue")() };
        assert_eq!(
            c_value,
            adjustments.osd_value(),
            "{}: OSD-Wert, Durchgang {pass}",
            scenario.name
        );
        let c_beeps: [u8; BEEP_BYTES] = fc.read("beeper.c:beep_multiBeeps");
        assert_eq!(
            beep_prefix(&c_beeps),
            beep_prefix(&host.beeps),
            "{}: Töne, Durchgang {pass}",
            scenario.name
        );
    }
}

#[test]
fn einzeln_gegen_c() {
    let mut seed = 11u32;
    for function in 1..=33u8 {
        for mit_mittelwert in [false, true] {
            run(&single(function, mit_mittelwert, seed));
            seed += 1;
        }
    }
}

#[test]
fn zu_dritt_gemischt_gegen_c() {
    let functions: Vec<u8> = (1..=33u8).collect();
    let mut seed = 1011u32;
    for group in functions.chunks(3) {
        for mit_mittelwert in [false, true] {
            run(&triple(group, mit_mittelwert, seed));
            seed += 1;
        }
    }
}

#[test]
fn gleicher_kanal_gegen_c() {
    for scenario in [
        // zwei schrittweise Zeilen am selben Kanal
        same_channel(&[ADJUSTMENT_PITCH_P, ADJUSTMENT_PITCH_I], 0, 100, 2011),
        // zwei Zeilen mit Mittelwert am selben Kanal
        same_channel(&[ADJUSTMENT_PITCH_P, ADJUSTMENT_PITCH_I], 100, 200, 2012),
        // schrittweise und Auswahl am selben Kanal
        same_channel(&[ADJUSTMENT_PITCH_P, ADJUSTMENT_RATE_PROFILE], 0, 100, 2013),
        // zwei Auswahl-Zeilen am selben Kanal
        same_channel(
            &[ADJUSTMENT_LED_DIMMER, ADJUSTMENT_OSD_PROFILE],
            0,
            100,
            2014,
        ),
    ] {
        run(&scenario);
    }
}

/// Genullte Zeile `adjrange`.
const ZERO_RANGE: AdjustmentRanges = AdjustmentRanges {
    auxChannelIndex: 0,
    range_startStep: 0,
    range_endStep: 0,
    adjustmentConfig: 0,
    auxSwitchChannelIndex: 0,
    _pad5: [0],
    adjustmentCenter: 0,
    adjustmentScale: 0,
};

#[test]
fn funktion_null_aendert_nichts() {
    // C-FIX(F-061): Zeilen mit Funktion 0 oder über 33 überspringen, C liest dort
    // vor der Tabelle. Hier steht sonst ein gültiger Bereich in der Zeile.
    let mut ranges = [ZERO_RANGE; 30];
    ranges[0] = AdjustmentRanges {
        adjustmentConfig: 0,
        auxSwitchChannelIndex: 5,
        range_endStep: 48,
        adjustmentScale: 100,
        ..ZERO_RANGE
    };
    ranges[1] = AdjustmentRanges {
        auxChannelIndex: 1,
        range_startStep: 10,
        range_endStep: 38,
        adjustmentConfig: 34,
        auxSwitchChannelIndex: 6,
        adjustmentCenter: 100,
        adjustmentScale: 100,
        ..ZERO_RANGE
    };
    let mut adjustments = Adjustments::new();
    // SAFETY: Nullinitialisierung der repr(C)-Strukturen für den Test.
    let (mut rates, mut pid): (ControlRateProfiles, PidProfiles) =
        unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    let rates_before = bytes_of(&rates).to_vec();
    let pid_before = bytes_of(&pid).to_vec();
    let mut host = TestHost::new(0, 0);
    let mut sh = Shared::new();
    let mut rng = Rng::new(99);
    let mut now_ms = 1000u32;
    for _ in 0..PASSES {
        now_ms = now_ms.wrapping_add(5 + rng.below(696));
        for value in sh.rc_data.iter_mut().skip(4) {
            *value = match rng.below(2) {
                0 => [-1.0, 0.0, 1.0][rng.below(3) as usize],
                _ => rng.f32() * 2.0 - 1.0,
            };
        }
        sh.rx_receiving = rng.below(10) != 0;
        adjustments.process(
            now_ms, &sh, 1500, false, &ranges, &mut rates, &mut pid, &mut host,
        );
    }
    assert_eq!(
        bytes_of(&rates),
        rates_before.as_slice(),
        "Drehraten verändert"
    );
    assert_eq!(bytes_of(&pid), pid_before.as_slice(), "PG 14 verändert");
    assert!(host.no_calls(), "Rückwirkungen: {host:?}", host = host.logs);
    assert_eq!(adjustments.osd_name(), None);
    assert_eq!(adjustments.osd_value(), -1);
}

#[test]
fn horizon_strength_abnahme_zaehlt_betrag() {
    // C-FIX(F-062): Bei abnehmender Horizont-Stärke ist die Zahl der Töne
    // |neu - alt| / 8 + 1; C rechnet mit dem Vorzeichen und lässt `uint8_t` überlaufen.
    let mut ranges = [ZERO_RANGE; 30];
    ranges[0] = AdjustmentRanges {
        adjustmentConfig: ADJUSTMENT_HORIZON_STRENGTH,
        auxSwitchChannelIndex: 5,
        range_endStep: 48,
        ..ZERO_RANGE
    };
    let mut adjustments = Adjustments::new();
    // SAFETY: Nullinitialisierung der repr(C)-Strukturen für den Test.
    let (mut rates, mut pid): (ControlRateProfiles, PidProfiles) =
        unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    let mut host = TestHost::new(0, 0);
    let mut sh = Shared::new();
    sh.rx_receiving = true;
    let mut now_ms = 1000u32;

    // Kanalwert für eine Rastposition: fraction * 255 = position + 0,5.
    let channel_for = |position: u8| -> f32 { (f32::from(position) + 0.5) / 255.0 * 2.4 - 1.2 };
    // Erwartete Rastposition wie in C aus dem Kanalwert.
    let expected_position = |v: f32| -> u8 {
        let low = mode_step_to_norm(0);
        let high = mode_step_to_norm(48);
        let clamped = if v < low {
            low
        } else if v > high {
            high
        } else {
            v
        };
        let fraction = (clamped - low) / (high - low);
        ((fraction * 255.0) as i32).min(254) as u8
    };

    let mut old = 0i32;
    // (Rastposition, erwartet eine Änderung); die zweite 100 bleibt unverändert.
    for (position, changed) in [
        (100u8, true),
        (100, false),
        (84, true),
        (83, true),
        (70, true),
        (90, true),
        (250, true),
    ] {
        let v = channel_for(position);
        assert_eq!(
            expected_position(v),
            position.min(254),
            "Position {position}"
        );
        let before = host.beep_calls.len();
        now_ms += 600;
        sh.rc_data[9] = v; // rcData[4 + auxSwitchChannelIndex]
        adjustments.process(
            now_ms, &sh, 1500, false, &ranges, &mut rates, &mut pid, &mut host,
        );
        if changed {
            let new_value = i32::from(position.min(200));
            assert_eq!(i32::from(pid.pid_3_D), new_value, "Position {position}");
            let beeps = ((new_value - old).abs() / 8 + 1) as u8;
            assert_eq!(host.beep_calls.len(), before + 1, "Position {position}");
            assert_eq!(host.beep_calls[before], beeps, "Position {position}");
            old = new_value;
        } else {
            assert_eq!(
                host.beep_calls.len(),
                before,
                "unveränderter Kanal löst nichts aus"
            );
        }
    }
}

/// Schrittfunktionen mit Unter- und Obergrenze aus `applyStepAdjustment` und
/// `applyAbsoluteAdjustment` (C: rc_adjustments.c:289 und :436).
const STEP_FUNCTIONS: &[(u8, i32, i32)] = &[
    (ADJUSTMENT_RC_RATE, 1, 255),
    (ADJUSTMENT_RC_EXPO, 0, 100),
    (ADJUSTMENT_THROTTLE_EXPO, 0, 100),
    (ADJUSTMENT_PITCH_ROLL_RATE, 0, 255),
    (ADJUSTMENT_YAW_RATE, 0, 255),
    (ADJUSTMENT_PITCH_ROLL_P, 0, 200),
    (ADJUSTMENT_PITCH_ROLL_I, 0, 200),
    (ADJUSTMENT_PITCH_ROLL_D, 0, 200),
    (ADJUSTMENT_YAW_P, 0, 200),
    (ADJUSTMENT_YAW_I, 0, 200),
    (ADJUSTMENT_YAW_D, 0, 200),
    (ADJUSTMENT_PITCH_RATE, 0, 255),
    (ADJUSTMENT_ROLL_RATE, 0, 255),
    (ADJUSTMENT_PITCH_P, 0, 200),
    (ADJUSTMENT_PITCH_I, 0, 200),
    (ADJUSTMENT_PITCH_D, 0, 200),
    (ADJUSTMENT_ROLL_P, 0, 200),
    (ADJUSTMENT_ROLL_I, 0, 200),
    (ADJUSTMENT_ROLL_D, 0, 200),
    (ADJUSTMENT_RC_RATE_YAW, 1, 255),
    (ADJUSTMENT_PITCH_ROLL_F, 0, 2000),
    (ADJUSTMENT_FEEDFORWARD_TRANSITION, 1, 100),
    (ADJUSTMENT_PITCH_F, 0, 2000),
    (ADJUSTMENT_ROLL_F, 0, 2000),
    (ADJUSTMENT_YAW_F, 0, 2000),
];

/// Deterministischer Aufbau gegen den C-Code: feste Zeilenkonfiguration, danach
/// einzelne Durchgänge mit vorgegebenen Kanalwerten (Gegensatz zu `run` mit Zufall).
struct Rig {
    fc: Fc,
    name: String,
    ranges: [AdjustmentRanges; 30],
    rate_slots: [[u8; 32]; 4],
    pid_slots: [[u8; 234]; 4],
    pid_index: usize,
    midrc: u16,
    six_pos: bool,
    host: TestHost,
    adjustments: Adjustments,
    sh: Shared,
    now_ms: u32,
}

impl Rig {
    /// Wie `run`, aber ohne Zufall und ohne HORIZON-STRENGTH-Vorbereitung.
    fn boot(rows: &[Row], simplified_mode: u8) -> Self {
        let mut cfg = test_config();
        for (i, row) in rows.iter().enumerate() {
            let range = cfg.get_at_mut::<AdjustmentRanges>(i);
            range.auxChannelIndex = row.aux;
            range.range_startStep = row.start;
            range.range_endStep = row.end;
            range.adjustmentConfig = row.function;
            range.auxSwitchChannelIndex = row.switch;
            range._pad5 = [0];
            range.adjustmentCenter = row.center;
            range.adjustmentScale = row.scale;
        }
        if simplified_mode != 0 {
            for slot in 0..4 {
                cfg.get_at_mut::<PidProfiles>(slot).simplified_pids_mode = simplified_mode;
            }
        }
        let fc = Fc::full();
        fc.boot(&cfg);
        fc.call("activeAdjustmentRangeReset");

        let pg37 = fc.pg(37).expect("adjustmentRanges");
        assert_eq!(pg37.len(), 30 * 10, "adjustmentRanges");
        // SAFETY: Aufbau wie `[AdjustmentRanges; 30]` (repr(C), 10 Byte je Zeile).
        let ranges: [AdjustmentRanges; 30] =
            unsafe { std::ptr::read_unaligned(pg37.as_ptr().cast()) };
        let pg12 = fc.pg(12).expect("controlRateProfiles");
        assert_eq!(pg12.len(), 4 * 32, "controlRateProfiles");
        let mut rate_slots = [[0u8; 32]; 4];
        for (slot, chunk) in rate_slots.iter_mut().zip(pg12.chunks_exact(32)) {
            slot.copy_from_slice(chunk);
        }
        let pg14 = fc.pg(14).expect("pidProfiles");
        assert_eq!(pg14.len(), 4 * 234, "pidProfiles");
        let mut pid_slots = [[0u8; 234]; 4];
        for (slot, chunk) in pid_slots.iter_mut().zip(pg14.chunks_exact(234)) {
            slot.copy_from_slice(chunk);
        }
        let pg24 = fc.pg(24).expect("rxConfig");
        assert!(pg24.len() >= std::mem::size_of::<RxConfig>());
        // SAFETY: Aufbau wie `RxConfig` (repr(C)).
        let rx_cfg: RxConfig = unsafe { std::ptr::read_unaligned(pg24.as_ptr().cast()) };
        let pg18 = fc.pg(18).expect("systemConfig");
        assert!(pg18.len() >= std::mem::size_of::<SystemConfig>());
        // SAFETY: Aufbau wie `SystemConfig` (repr(C)).
        let sys_cfg: SystemConfig = unsafe { std::ptr::read_unaligned(pg18.as_ptr().cast()) };
        let pid_index = usize::from(sys_cfg.pidProfileIndex);
        assert!(pid_index < 4 && sys_cfg.activeRateProfile < 4);
        let host = TestHost::new(sys_cfg.activeRateProfile, sys_cfg.activeBatteryProfile);
        let mut adjustments = Adjustments::new();
        adjustments.ranges_changed();
        Self {
            fc,
            name: format!("{rows:?}"),
            ranges,
            rate_slots,
            pid_slots,
            pid_index,
            midrc: rx_cfg.midrc,
            six_pos: sys_cfg.rateProfile6PosSwitch != 0,
            host,
            adjustments,
            sh: Shared::new(),
            now_ms: 1000,
        }
    }

    /// C: `activeAdjustmentRangeReset` auf beiden Seiten.
    fn recalc(&mut self) {
        self.adjustments.ranges_changed();
        self.fc.call("activeAdjustmentRangeReset");
    }

    /// Ein Durchgang mit festen Kanalwerten; vergleicht danach alles wie `run`.
    fn pass(&mut self, rc_data: [f32; 18], rx: bool, advance_ms: u32, context: &str) {
        self.now_ms = self.now_ms.wrapping_add(advance_ms);
        let now_ms = self.now_ms;
        // C-Seite: Uhr, Kanäle, Empfang, Pieper zurücksetzen, dann ein Durchgang.
        self.fc.set_time(u64::from(now_ms) * 1000);
        self.fc.write("rcData", rc_data);
        self.fc.write("rxSignalReceived", rx);
        self.fc.call("beeperSilence");
        let mut c_beeps: [u8; BEEP_BYTES] = self.fc.read("beeper.c:beep_multiBeeps");
        c_beeps[0] = 255;
        self.fc.write("beeper.c:beep_multiBeeps", c_beeps);
        // SAFETY: Signatur aus fc/rc_adjustments.h; der Zeiger stammt aus C.
        unsafe {
            let profile: *mut u8 = self.fc.read("currentControlRateProfile");
            self.fc
                .func::<extern "C" fn(*mut u8)>("processRcAdjustments")(profile);
        }
        // Rust-Seite mit denselben Eingaben.
        self.sh.rc_data = rc_data;
        self.sh.rx_receiving = rx;
        self.host.beeps[0] = 255;
        let rate_slot = usize::from(self.host.rate_profile);
        // SAFETY: Aufbau wie `ControlRateProfiles` / `PidProfiles` (repr(C)).
        let mut rates: ControlRateProfiles =
            unsafe { std::ptr::read_unaligned(self.rate_slots[rate_slot].as_ptr().cast()) };
        let mut pid: PidProfiles =
            unsafe { std::ptr::read_unaligned(self.pid_slots[self.pid_index].as_ptr().cast()) };
        self.adjustments.process(
            now_ms,
            &self.sh,
            self.midrc,
            self.six_pos,
            &self.ranges,
            &mut rates,
            &mut pid,
            &mut self.host,
        );
        // SAFETY: wie oben; zurück in die Profile des Aufrufers.
        unsafe {
            std::ptr::write_unaligned(self.rate_slots[rate_slot].as_mut_ptr().cast(), rates);
            std::ptr::write_unaligned(self.pid_slots[self.pid_index].as_mut_ptr().cast(), pid);
        }
        // Vergleich nach dem Durchgang (wie `run`).
        // SAFETY: Signaturen aus fc/rc_adjustments.h und fc/runtime_config.h.
        let (c_rate, c_battery, c_pid) = unsafe {
            (
                self.fc
                    .func::<extern "C" fn() -> u8>("getCurrentControlRateProfileIndex")(
                ),
                self.fc
                    .func::<extern "C" fn() -> u8>("getCurrentBatteryProfileIndex")(
                ),
                self.fc
                    .func::<extern "C" fn() -> u8>("getCurrentPidProfileIndex")(),
            )
        };
        assert_eq!(
            self.host.rate_profile, c_rate,
            "{}: Rate-Profil, {context}",
            self.name
        );
        assert_eq!(
            self.host.battery_profile, c_battery,
            "{}: Batterie-Profil, {context}",
            self.name
        );
        assert_eq!(
            self.pid_index as u8, c_pid,
            "{}: PID-Profil, {context}",
            self.name
        );
        let c14 = self.fc.pg(14).expect("pidProfiles");
        let rust14: Vec<u8> = self.pid_slots.iter().flatten().copied().collect();
        assert_eq!(c14, rust14, "{}: PG 14, {context}", self.name);
        let c12 = self.fc.pg(12).expect("controlRateProfiles");
        let rust12: Vec<u8> = self.rate_slots.iter().flatten().copied().collect();
        assert_eq!(c12, rust12, "{}: Drehraten, {context}", self.name);
        // SAFETY: Signatur aus fc/rc_adjustments.h.
        let name_ptr = unsafe {
            self.fc
                .func::<extern "C" fn() -> *const c_char>("getAdjustmentsRangeName")()
        };
        match (name_ptr.is_null(), self.adjustments.osd_name()) {
            (true, None) => {}
            (false, Some(rust)) => {
                // SAFETY: Der Zeiger zeigt auf einen Text der Bibliothek.
                let cstr = unsafe { CStr::from_ptr(name_ptr) };
                assert_eq!(
                    cstr.to_str().expect("UTF-8"),
                    rust,
                    "{}: OSD-Name, {context}",
                    self.name
                );
            }
            (true, Some(rust)) => {
                panic!("{}: C ohne OSD-Namen, Rust {rust}, {context}", self.name)
            }
            (false, None) => panic!("{}: Rust ohne OSD-Namen, {context}", self.name),
        }
        // SAFETY: Signatur aus fc/rc_adjustments.h.
        let c_value = unsafe {
            self.fc
                .func::<extern "C" fn() -> i32>("getAdjustmentsRangeValue")()
        };
        assert_eq!(
            c_value,
            self.adjustments.osd_value(),
            "{}: OSD-Wert, {context}",
            self.name
        );
        let c_beeps: [u8; BEEP_BYTES] = self.fc.read("beeper.c:beep_multiBeeps");
        assert_eq!(
            beep_prefix(&c_beeps),
            beep_prefix(&self.host.beeps),
            "{}: Töne, {context}",
            self.name
        );
    }
}

#[test]
fn grenzwerte_gegen_c() {
    // Je Schrittfunktion die Werte knapp um die Grenzen aus `applyStepAdjustment` /
    // `applyAbsoluteAdjustment`: low-1, low, high, high+1. Der Kanalwert trifft den
    // Zielwert exakt: value = rc * scale + center mit center = 1, scale = |Ziel - 1|
    // und rc = +/-1 (alles ganze Zahlen, in f32 exakt darstellbar).
    for &(function, low, high) in STEP_FUNCTIONS {
        for target in [low - 1, low, high, high + 1] {
            let (scale, rc) = if target >= 1 {
                ((target - 1) as u16, 1.0f32)
            } else {
                ((1 - target) as u16, -1.0f32)
            };
            let row = Row {
                function,
                aux: 0,
                start: 0,
                end: 48,
                switch: 5,
                center: 1,
                scale,
            };
            let mut rig = Rig::boot(&[row], 0);
            let mut rc_data = [0.0f32; 18];
            rc_data[9] = rc; // rcData[4 + auxSwitchChannelIndex]
            rig.pass(
                rc_data,
                true,
                100,
                &format!("Funktion {function} Ziel {target}"),
            );
        }
    }
}

#[test]
fn master_multiplier_scale_gegen_c() {
    // ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER: Skala 0 bedeutet Standard 125,
    // Skala 1 ist eine eigene Skala (C: `adjustmentScale > 0`), über 250 wird
    // auf 250 begrenzt (C: `constrain(..., 0, 250)`).
    for scale in [0u16, 1, 2, 250, 251, 1000] {
        let row = Row {
            function: ADJUSTMENT_SIMPLIFIED_MASTER_MULTIPLIER,
            aux: 0,
            start: 0,
            end: 48,
            switch: 5,
            center: 0,
            scale,
        };
        let mut rig = Rig::boot(&[row], 1);
        for (i, &value) in [-1.2f32, 1.2, -0.6, 0.6, 0.0, -1.2, 1.2].iter().enumerate() {
            let mut rc_data = [0.0f32; 18];
            rc_data[9] = value;
            rig.pass(rc_data, true, 100, &format!("Skala {scale} Durchgang {i}"));
        }
    }
}

#[test]
fn schritt_deflectionsgrenze_gegen_c() {
    // Die Schaltschwelle liegt bei genau +/-0,4 (C: ADJUSTMENT_STEP_DEFLECTION):
    // Auf der Grenze zählt der Wert zur Mitte (kein Schritt), erst dahinter nicht.
    // Bei midrc 1500 ist die Normauslenkung exakt 0, darum ist der Kanalwert
    // +/-0,4 auch die Auslenkung +/-0,4 (in f32 exakt).
    let row = Row {
        function: ADJUSTMENT_PITCH_P,
        aux: 0,
        start: 0,
        end: 48,
        switch: 5,
        center: 0,
        scale: 0,
    };
    let mut rig = Rig::boot(&[row], 0);
    assert_eq!(rig.midrc, 1500, "midrc für exakte Auslenkung 0");
    // 600 ms Abstand, damit die 500-ms-Frist (RESET_FREQUENCY_2HZ) abläuft.
    for (value, step) in [
        (0.0f32, false),
        (-0.4, false), // genau auf der Grenze: Mitte
        (-0.4, false),
        (0.4, false), // genau auf der Grenze: Mitte
        (-0.401, true),
        (0.401, true),
        (-0.399, false),
        (0.399, false),
    ] {
        let mut rc_data = [0.0f32; 18];
        rc_data[9] = value;
        let calls_before = rig.host.beep_calls.len();
        rig.pass(rc_data, true, 600, &format!("Kanal {value}"));
        // Jed(er) Schritt piept genau einmal; die Mitte piept nie.
        assert_eq!(
            rig.host.beep_calls.len() > calls_before,
            step,
            "Kanal {value}: Schritt erwartet?"
        );
    }
}

#[test]
fn neutart_nach_bereichswechsel_gegen_c() {
    // Stufenloser Bereich mit Mittelwert. Nach `activeAdjustmentRangeReset` startet C
    // mit `lastRcData = 0`: Ein Kanalwert von genau 0 löst dann nichts aus, ein Wert
    // ungleich 0 schon. Ein Zustand, der den Reset überlebt, würde hier fälschlich
    // mit dem Mittelwert statt mit 0 verrechnen.
    let row = Row {
        function: ADJUSTMENT_PITCH_P,
        aux: 0,
        start: 0,
        end: 48,
        switch: 5,
        center: 100,
        scale: 100,
    };
    let mut rig = Rig::boot(&[row], 0);
    let mut rc_data = [0.0f32; 18];

    rc_data[9] = 0.5; // Wert = 0,5 * 100 + 100 = 150
    rig.pass(rc_data, true, 100, "vor Reset");
    assert!(
        !rig.host.logs.is_empty(),
        "vor Reset muss verrechnet werden"
    );
    let logs_before = rig.host.logs.len();

    rig.recalc();

    rc_data[9] = 0.0;
    rig.pass(rc_data, true, 100, "nach Reset, Kanal 0");
    assert_eq!(
        rig.host.logs.len(),
        logs_before,
        "Kanal 0 nach Reset darf nichts auslösen"
    );

    rc_data[9] = 0.5;
    rig.pass(rc_data, true, 100, "nach Reset, Kanal 0,5");
    assert!(
        rig.host.logs.len() > logs_before,
        "Kanal 0,5 nach Reset muss verrechnen"
    );
}

#[test]
fn rates_changed_nur_bei_throttle_expo() {
    // Vertrag von `AdjustHost::rates_changed`: Es bildet C `initRcProcessing` ab,
    // das in rc_adjustments.c nur im Fall ADJUSTMENT_THROTTLE_EXPO steht (:311, :456).
    // Weitere Aufrufe sind im C-Zustand nicht sichtbar (idempotente Neuberechnung),
    // darum prüft dieser Test den Vertrag direkt am Host.
    for &(function, _, _) in STEP_FUNCTIONS {
        let expected = u32::from(function == ADJUSTMENT_THROTTLE_EXPO);

        // schrittweise (Mittelpunkt 0)
        let mut ranges = [ZERO_RANGE; 30];
        ranges[0] = AdjustmentRanges {
            adjustmentConfig: function,
            auxSwitchChannelIndex: 5,
            range_endStep: 48,
            ..ZERO_RANGE
        };
        // SAFETY: Nullinitialisierung der repr(C)-Strukturen für den Test.
        let (mut rates, mut pid): (ControlRateProfiles, PidProfiles) =
            unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        let mut host = TestHost::new(0, 0);
        let mut sh = Shared::new();
        sh.rx_receiving = true;
        sh.rc_data[9] = 1.0; // Auslenkung +1 über der Schwelle 0,4 (midrc 1500)
        let mut adjustments = Adjustments::new();
        adjustments.process(
            1000, &sh, 1500, false, &ranges, &mut rates, &mut pid, &mut host,
        );
        assert_eq!(host.beep_calls, [2], "Funktion {function}: Schritt piept");
        assert_eq!(
            host.pid_changed, 1,
            "Funktion {function}: pid_changed schrittweise"
        );
        assert_eq!(
            host.config_dirty, 1,
            "Funktion {function}: config_dirty schrittweise"
        );
        assert_eq!(
            host.rates_changed, expected,
            "Funktion {function}: rates_changed schrittweise"
        );

        // stufenlos mit Mittelpunkt (absolut)
        let mut ranges = [ZERO_RANGE; 30];
        ranges[0] = AdjustmentRanges {
            adjustmentConfig: function,
            auxSwitchChannelIndex: 5,
            range_endStep: 48,
            adjustmentCenter: 100,
            adjustmentScale: 100,
            ..ZERO_RANGE
        };
        // SAFETY: Nullinitialisierung der repr(C)-Strukturen für den Test.
        let (mut rates, mut pid): (ControlRateProfiles, PidProfiles) =
            unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        let mut host = TestHost::new(0, 0);
        let mut sh = Shared::new();
        sh.rx_receiving = true;
        sh.rc_data[9] = 0.5; // Wert = 0,5 * 100 + 100 = 150
        let mut adjustments = Adjustments::new();
        adjustments.process(
            1000, &sh, 1500, false, &ranges, &mut rates, &mut pid, &mut host,
        );
        assert!(
            !host.logs.is_empty(),
            "Funktion {function}: absolut verrechnet"
        );
        assert!(
            host.beep_calls.is_empty(),
            "Funktion {function}: absolut piept nicht"
        );
        assert_eq!(
            host.pid_changed, 1,
            "Funktion {function}: pid_changed absolut"
        );
        assert_eq!(
            host.config_dirty, 0,
            "Funktion {function}: dauerhafter Bereich 0..48"
        );
        assert_eq!(
            host.rates_changed, expected,
            "Funktion {function}: rates_changed absolut"
        );
    }
}
