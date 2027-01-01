// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleichstests für die Befehle der Bodenstation gegen das C-Original:
//! Antwort und Wirkung aller Befehle mit Grenzwerten (T-1630, REQ-TLM-030).
mod common;

use bf_config::gen_pg::GpsConfig;
use bf_io::data::{arming_flag, state_flag, FlightData};
use bf_io::telemetry::mavlink::commands::{execute, param_to_u32};
use bf_io::telemetry::mavlink::Action;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{apply, boot_telemetry, random_data};

/// Die fünf Befehle aus `mavlinkExecCommand` (src/main/telemetry/mavlink.c:677).
const RETURN_TO_LAUNCH: u16 = 20;
const SET_MODE: u16 = 176;
const SET_HOME: u16 = 179;
const REBOOT: u16 = 246;
const ARM_DISARM: u16 = 400;
const COMMANDS: [u16; 5] = [ARM_DISARM, SET_MODE, RETURN_TO_LAUNCH, SET_HOME, REBOOT];

/// param1 und param2 für die Befehlstests, einschließlich NaN, Unendlich und der Grenzen.
const PARAMS: [f32; 19] = [
    -1.0,
    -0.0,
    0.0,
    0.5,
    1.0,
    1.5,
    2.0,
    3.0,
    4.0,
    7.0,
    8.0,
    128.0,
    129.0,
    255.0,
    256.0,
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    1e10,
];

/// Die C-Variablen, deren Änderung ein Befehl auslöst.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Effects {
    /// C: `rc_modes.c:rcModeExternalOverride` (boxBitmask_t, zwei uint32_t bei 51 Boxen)
    override_mask: u64,
    /// C: `GPS_home_llh` (gpsLocation_t: lat, lon, altCm)
    home: [i32; 3],
    /// C: `stateFlags`
    state_flags: u8,
    /// C: `armingFlags`
    arming_flags: u8,
    /// C: `mavlink.c:mavlinkRebootPending`
    reboot_pending: bool,
    /// C: `mavlink.c:mavlinkRebootToBootloader`
    reboot_bootloader: bool,
}

fn read_effects(fc: &Fc) -> Effects {
    Effects {
        override_mask: fc.read("rc_modes.c:rcModeExternalOverride"),
        home: fc.read("GPS_home_llh"),
        state_flags: fc.read("stateFlags"),
        arming_flags: fc.read("armingFlags"),
        reboot_pending: fc.read("mavlink.c:mavlinkRebootPending"),
        reboot_bootloader: fc.read("mavlink.c:mavlinkRebootToBootloader"),
    }
}

/// Setzt die Variablen zurück, die `apply` nicht aus `FlightData` füllt.
fn reset_effects(fc: &Fc) {
    fc.write("rc_modes.c:rcModeExternalOverride", 0u64);
    fc.write("mavlink.c:mavlinkRebootPending", false);
    fc.write("mavlink.c:mavlinkRebootToBootloader", false);
}

/// C-Seite für einen Befehl: geflogene Konfiguration, C-Aufruf und Wirkung.
struct Rig {
    fc: Fc,
    /// C: `gnssGetMinSats()`
    min_sats: u8,
    /// C: `gpsConfig()->gps_set_home_point_once`
    home_once: bool,
}

/// Koordinaten eines Befehls auf beiden Seiten: die Rust-Sicht (`home`) und die
/// C-Sicht (`coordsValid`, lat, lon, altCm wie in `mavlinkExecCommand`).
#[derive(Clone, Copy)]
struct Coords {
    home: Option<(i32, i32, i32)>,
    c: (bool, i32, i32, i32),
}

impl From<Option<(i32, i32, i32)>> for Coords {
    fn from(home: Option<(i32, i32, i32)>) -> Self {
        let c = match home {
            Some((lat, lon, alt_cm)) => (true, lat, lon, alt_cm),
            None => (false, 0, 0, 0),
        };
        Self { home, c }
    }
}

impl Rig {
    fn new(home_once: bool) -> Self {
        let (fc, _cfg) = boot_telemetry(5, |cfg| {
            // Ohne GPS-Empfänger ist `gpsPort` in C NULL; mit der Vorgabe
            // provider = GPS_UBLOX würde GPS_reset_home_position über
            // setSatInfoMessageRate auf den NULL-Zeiger schreiben. GPS_NMEA lässt
            // diesen Zweig aus; an der Befehlslogik ändert der Provider nichts.
            let g = cfg.get_mut::<GpsConfig>();
            g.provider = 0; // GPS_NMEA
            g.gps_set_home_point_once = u8::from(home_once);
        });
        // SAFETY: Signatur aus io/gps.h.
        let min_sats = unsafe { fc.func::<extern "C" fn() -> u8>("gnssGetMinSats")() };
        Self {
            fc,
            min_sats,
            home_once,
        }
    }

    /// Ein Befehl auf beiden Seiten: erst C ausführen und die Wirkung lesen,
    /// dann Rust zum Vergleich. Liefert Antwort und Handlung von Rust.
    fn run(
        &self,
        d: &FlightData,
        command: u16,
        param1: f32,
        param2: f32,
        coords: impl Into<Coords>,
        what: &str,
    ) -> (u8, Option<Action>) {
        let coords = coords.into();
        reset_effects(&self.fc);
        apply(&self.fc, d);
        let before = read_effects(&self.fc);
        // SAFETY: Signatur aus telemetry/mavlink.c:677.
        let c_result = unsafe {
            self.fc
                .func::<extern "C" fn(u16, f32, f32, bool, i32, i32, i32) -> u8>(
                    "mavlink.c:mavlinkExecCommand",
                )(
                command, param1, param2, coords.c.0, coords.c.1, coords.c.2, coords.c.3,
            )
        };
        let c_after = read_effects(&self.fc);
        let (r_result, action) = execute(command, param1, param2, coords.home, d);
        assert_eq!(r_result, c_result, "{what}: Antwort auf Befehl {command}");
        assert_eq!(
            c_after,
            self.expected(&before, d, action),
            "{what}: Wirkung von Befehl {command} mit Aktion {action:?}"
        );
        (r_result, action)
    }

    /// Die Wirkung, die der Aufrufer mit der Handlung auslöst; C hat sie im
    /// Befehl schon getan. Grundlage sind die C-Funktionen hinter [`Action`].
    fn expected(&self, before: &Effects, d: &FlightData, action: Option<Action>) -> Effects {
        let mut e = *before;
        match action {
            None => {}
            Some(Action::Disarm) => {
                // C: disarm() (fc/core.c:574) räumt mit ENABLE_TELEMETRY_MAVLINK_COMMANDS
                // die Override auf und merkt sich WAS_EVER_ARMED beim Entwaffnen.
                e.override_mask = 0;
                if (before.arming_flags & arming_flag::ARMED) != 0 {
                    e.arming_flags =
                        (before.arming_flags | arming_flag::WAS_EVER_ARMED) & !arming_flag::ARMED;
                }
            }
            Some(Action::ClearMode) => {
                // C: rcModeClearExternalOverrides
                e.override_mask = 0;
            }
            Some(Action::ForceMode(box_id)) => {
                // C: rcModeClearExternalOverrides, dann rcModeSetExternalOverride(box, true)
                e.override_mask = 1u64 << box_id;
            }
            Some(Action::HomeHere) => {
                // C: GPS_reset_home_position (io/gps.c:3018)
                if ((before.state_flags & state_flag::GPS_FIX_HOME) == 0 || !self.home_once)
                    && (before.state_flags & state_flag::GPS_FIX) != 0
                    && d.gps.num_sat >= self.min_sats
                {
                    e.home = [d.gps.lat, d.gps.lon, d.gps.alt_cm];
                    e.state_flags |= state_flag::GPS_FIX_HOME;
                }
            }
            Some(Action::Home { lat, lon, alt_cm }) => {
                // C: GPS_home_llh setzen und ENABLE_STATE(GPS_FIX_HOME)
                e.home = [lat, lon, alt_cm];
                e.state_flags |= state_flag::GPS_FIX_HOME;
            }
            Some(Action::Reboot { bootloader }) => {
                // C: mavlinkRebootPending = true, mavlinkRebootToBootloader = bootloader
                e.reboot_pending = true;
                e.reboot_bootloader = bootloader;
            }
        }
        e
    }
}

/// Alle fünf Befehle mit param1 und param2 aus [`PARAMS`], bewaffnet und nicht,
/// mit und ohne GPS-Fix, mit und ohne Koordinaten.
#[test]
fn commands_match_c() {
    let mut rng = Rng::new(31);
    let rig = Rig::new(false);
    // Deckung: jede Antwort und jede Handlung muss wenigstens einmal vorkommen.
    let mut results = [0usize; 4];
    let mut actions = [0usize; 7];
    for &command in &COMMANDS {
        for &param1 in &PARAMS {
            for &param2 in &PARAMS {
                let base = random_data(&mut rng);
                for armed in [false, true] {
                    for fix in [false, true] {
                        let mut d = base;
                        d.arming_flags &= !arming_flag::ARMED;
                        if armed {
                            d.arming_flags |= arming_flag::ARMED;
                        }
                        d.state_flags &= !state_flag::GPS_FIX;
                        if fix {
                            d.state_flags |= state_flag::GPS_FIX;
                        }
                        let homes: &[Option<(i32, i32, i32)>] = if command == SET_HOME {
                            // ohne Koordinaten, 0/0, gültig
                            &[
                                None,
                                Some((0, 0, 100)),
                                Some((525_000_000, 133_000_000, 15_000)),
                            ]
                        } else {
                            // Koordinaten sind für diese Befehle bedeutungslos
                            &[None, Some((525_000_000, 133_000_000, 15_000))]
                        };
                        for &home in homes {
                            let (result, action) = rig.run(
                                &d,
                                command,
                                param1,
                                param2,
                                home,
                                &format!(
                                    "param1 {param1:e}, param2 {param2:e}, scharf {armed}, Fix {fix}, home {home:?}"
                                ),
                            );
                            results[usize::from(result)] += 1;
                            actions[match action {
                                None => 0,
                                Some(Action::Disarm) => 1,
                                Some(Action::ClearMode) => 2,
                                Some(Action::ForceMode(_)) => 3,
                                Some(Action::HomeHere) => 4,
                                Some(Action::Home { .. }) => 5,
                                Some(Action::Reboot { .. }) => 6,
                            }] += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(
        results.iter().all(|&n| n > 0),
        "nicht jede Antwort kam vor: {results:?}"
    );
    assert!(
        actions.iter().all(|&n| n > 0),
        "nicht jede Handlung kam vor: {actions:?}"
    );
}

/// Startpunkt-Befehl im Detail: aktuelle Position übernehmen (Wirkung von
/// `GPS_reset_home_position`) und Koordinaten an und über den Grenzen.
#[test]
fn set_home_coordinates() {
    let mut rng = Rng::new(37);
    for home_once in [false, true] {
        let rig = Rig::new(home_once);
        // useCurrent = 1: die Wirkung hängt an Fix, gesetztem Startpunkt,
        // Satellitenzahl und gps_set_home_point_once; die Koordinaten sind egal.
        for fix in [false, true] {
            for fix_home in [false, true] {
                for num_sat in [
                    0,
                    rig.min_sats.saturating_sub(1),
                    rig.min_sats,
                    rig.min_sats.saturating_add(1),
                    u8::MAX,
                ] {
                    let mut d = random_data(&mut rng);
                    d.state_flags &= !(state_flag::GPS_FIX | state_flag::GPS_FIX_HOME);
                    if fix {
                        d.state_flags |= state_flag::GPS_FIX;
                    }
                    if fix_home {
                        d.state_flags |= state_flag::GPS_FIX_HOME;
                    }
                    d.gps.num_sat = num_sat;
                    for home in [None, Some((525_000_000, 133_000_000, 15_000))] {
                        rig.run(
                            &d,
                            SET_HOME,
                            1.0,
                            0.0,
                            home,
                            &format!(
                                "useCurrent, Fix {fix}, FixHome {fix_home}, Sat {num_sat}, home_once {home_once}, home {home:?}"
                            ),
                        );
                    }
                }
            }
        }
        // useCurrent = 0: Breite und Länge an und über den Grenzen; 0/0 wird abgelehnt.
        const LATS: [i32; 9] = [
            0,
            1,
            -1,
            900_000_000,
            900_000_001,
            -900_000_000,
            -900_000_001,
            i32::MAX,
            i32::MIN,
        ];
        const LONS: [i32; 9] = [
            0,
            1,
            -1,
            1_800_000_000,
            1_800_000_001,
            -1_800_000_000,
            -1_800_000_001,
            i32::MAX,
            i32::MIN,
        ];
        for &lat in &LATS {
            for &lon in &LONS {
                for &alt_cm in &[0, -100, 100_000] {
                    let d = random_data(&mut rng);
                    rig.run(
                        &d,
                        SET_HOME,
                        0.0,
                        0.0,
                        Some((lat, lon, alt_cm)),
                        &format!(
                            "Koordinaten lat {lat}, lon {lon}, alt {alt_cm}, home_once {home_once}"
                        ),
                    );
                }
            }
        }
        // coordsValid falsch: C lehnt auch mit Werten ungleich 0 ab und ignoriert
        // sie; Rust sieht nur `None`.
        let d = random_data(&mut rng);
        rig.run(
            &d,
            SET_HOME,
            0.0,
            0.0,
            Coords {
                home: None,
                c: (false, 525_000_000, 133_000_000, 15_000),
            },
            &format!("coordsValid falsch mit Werten, home_once {home_once}"),
        );
    }
}

/// Jeder Befehl von 0 bis 600 auf beiden Seiten: gleiche Antwort und Wirkung;
/// unbekannte Befehle liefern UNSUPPORTED ohne Handlung.
#[test]
fn all_commands_0_to_600() {
    let mut rng = Rng::new(41);
    let rig = Rig::new(false);
    for command in 0..=600u16 {
        for (param1, param2) in [(0.0, 0.0), (1.0, 1.0), (3.0, 7.0), (f32::NAN, -1.0)] {
            for armed in [false, true] {
                let mut d = random_data(&mut rng);
                d.arming_flags &= !arming_flag::ARMED;
                if armed {
                    d.arming_flags |= arming_flag::ARMED;
                }
                rig.run(
                    &d,
                    command,
                    param1,
                    param2,
                    None,
                    &format!("param1 {param1:e}, param2 {param2:e}, scharf {armed}"),
                );
            }
        }
    }
}

/// `param_to_u32` gegen `cmdParamToUint32`: 100000 zufällige Bitmuster je Grenze
/// plus die Grenzen selbst, ihre Nachbarn als f32 und Festwerte.
#[test]
fn param_to_u32_matches_c() {
    let (fc, _cfg) = boot_telemetry(5, |cfg| {
        // Wie in Rig::new: GPS_NMEA, damit kein C-Code auf den NULL-gpsPort schreibt.
        cfg.get_mut::<GpsConfig>().provider = 0;
    });
    // SAFETY: Signatur aus telemetry/mavlink.c:412.
    let c_fn = unsafe {
        fc.func::<extern "C" fn(f32, u32, *mut u32) -> bool>("mavlink.c:cmdParamToUint32")
    };
    let mut rng = Rng::new(43);
    let check = |value: f32, max: u32, what: &str| {
        let mut out = 0u32;
        let c_ok = c_fn(value, max, &mut out);
        let rust = param_to_u32(value, max);
        assert_eq!(
            rust.is_some(),
            c_ok,
            "{what}: Annahme bei value={value:e} (Bits {:#010x}), max={max}",
            value.to_bits()
        );
        if c_ok {
            assert_eq!(
                rust,
                Some(out),
                "{what}: Wert bei value={value:e}, max={max}"
            );
        }
    };
    for max in [1u32, 255, u32::MAX] {
        // Die Grenze als f32 und ihre Nachbarn: u32::MAX wird zu 2^32 gerundet
        // und muss über der Grenze liegen, weil C in double vergleicht.
        let bits = (max as f32).to_bits();
        for b in [
            bits.wrapping_sub(2),
            bits.wrapping_sub(1),
            bits,
            bits.wrapping_add(1),
            bits.wrapping_add(2),
        ] {
            check(f32::from_bits(b), max, "Grenznachbar");
        }
        for value in [
            -1.0,
            -0.0,
            0.0,
            0.5,
            1.0,
            1.5,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e10,
        ] {
            check(value, max, "Festwert");
        }
        for _ in 0..100_000 {
            check(f32::from_bits(rng.next_u32()), max, "Zufall");
        }
    }
}

/// Gegenprüfung T-5630: `param_to_u32` mit den Grenzen, die die Befehle
/// übergeben (3 und 7); `param_to_u32_matches_c` prüft 1, 255 und u32::MAX.
#[test]
fn param_to_u32_command_limits() {
    let (fc, _cfg) = boot_telemetry(5, |cfg| {
        // Wie in Rig::new: GPS_NMEA, damit kein C-Code auf den NULL-gpsPort schreibt.
        cfg.get_mut::<GpsConfig>().provider = 0;
    });
    // SAFETY: Signatur aus telemetry/mavlink.c:412.
    let c_fn = unsafe {
        fc.func::<extern "C" fn(f32, u32, *mut u32) -> bool>("mavlink.c:cmdParamToUint32")
    };
    let mut rng = Rng::new(53);
    for max in [3u32, 7] {
        let check = |value: f32, what: &str| {
            let mut out = 0u32;
            let c_ok = c_fn(value, max, &mut out);
            let rust = param_to_u32(value, max);
            assert_eq!(
                rust.is_some(),
                c_ok,
                "{what}: Annahme bei value={value:e} (Bits {:#010x}), max={max}",
                value.to_bits()
            );
            if c_ok {
                assert_eq!(
                    rust,
                    Some(out),
                    "{what}: Wert bei value={value:e}, max={max}"
                );
            }
        };
        // Die Grenze als f32 und ihre direkten Nachbarn.
        let bits = (max as f32).to_bits();
        for b in [bits.wrapping_sub(1), bits, bits.wrapping_add(1)] {
            check(f32::from_bits(b), "Grenznachbar");
        }
        for value in [
            -1.0,
            -0.0,
            0.0,
            0.5,
            1.0,
            1.5,
            2.0,
            3.0,
            4.0,
            7.0,
            8.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e10,
        ] {
            check(value, "Festwert");
        }
        for _ in 0..100_000 {
            check(f32::from_bits(rng.next_u32()), "Zufall");
        }
    }
}

/// Gegenprüfung T-5630: zwei Befehle hintereinander ohne Zurücksetzen. Die
/// bisherigen Tests setzen Override und Reboot-Merkmale vor jedem Befehl
/// zurück ([`reset_effects`]); hier bleibt die Wirkung des ersten Befehls
/// für den zweiten stehen.
#[test]
fn second_command_keeps_state() {
    /// Ein Befehl auf der C-Seite ohne Zurücksetzen; vergleicht Antwort und
    /// Wirkung mit Rust. `before` ist der C-Zustand vor dem Befehl, geliefert
    /// wird der Zustand danach.
    fn step(
        rig: &Rig,
        d: &FlightData,
        before: &Effects,
        cmd: (u16, f32, f32, Option<(i32, i32, i32)>),
        what: &str,
    ) -> Effects {
        let (valid, lat, lon, alt) = match cmd.3 {
            Some((la, lo, al)) => (true, la, lo, al),
            None => (false, 0, 0, 0),
        };
        // SAFETY: Signatur aus telemetry/mavlink.c:677.
        let c_result = unsafe {
            rig.fc
                .func::<extern "C" fn(u16, f32, f32, bool, i32, i32, i32) -> u8>(
                    "mavlink.c:mavlinkExecCommand",
                )(cmd.0, cmd.1, cmd.2, valid, lat, lon, alt)
        };
        let after = read_effects(&rig.fc);
        let (r_result, action) = execute(cmd.0, cmd.1, cmd.2, cmd.3, d);
        assert_eq!(r_result, c_result, "{what}: Antwort auf Befehl {}", cmd.0);
        assert_eq!(
            after,
            rig.expected(before, d, action),
            "{what}: Wirkung von Befehl {} mit Aktion {action:?}",
            cmd.0
        );
        after
    }

    /// Zwei Befehle nacheinander; dazwischen wird nichts zurückgesetzt und
    /// nichts neu angewendet.
    fn pair(
        rig: &Rig,
        d: &FlightData,
        a: (u16, f32, f32, Option<(i32, i32, i32)>),
        b: (u16, f32, f32, Option<(i32, i32, i32)>),
        what: &str,
    ) {
        reset_effects(&rig.fc);
        apply(&rig.fc, d);
        let before = read_effects(&rig.fc);
        let mid = step(rig, d, &before, a, &format!("{what}: erster Befehl"));
        step(rig, d, &mid, b, &format!("{what}: zweiter Befehl"));
    }

    let mut rng = Rng::new(59);
    for home_once in [false, true] {
        let rig = Rig::new(home_once);
        // Nicht scharf, mit GPS-Fix, ohne Startpunkt und mit genug Satelliten.
        let mut d = random_data(&mut rng);
        d.arming_flags &= !arming_flag::ARMED;
        d.state_flags = (d.state_flags | state_flag::GPS_FIX) & !state_flag::GPS_FIX_HOME;
        d.gps.num_sat = rig.min_sats;
        let coords_a = Some((525_000_000, 133_000_000, 15_000));
        let coords_b = Some((-525_000_000, -133_000_000, -15_000));
        // Modus: der Override wird ersetzt, abgelehnte Modi lassen ihn stehen.
        pair(
            &rig,
            &d,
            (SET_MODE, 1.0, 1.0, None),
            (SET_MODE, 1.0, 2.0, None),
            "Angle dann Horizon",
        );
        pair(
            &rig,
            &d,
            (SET_MODE, 1.0, 1.0, None),
            (SET_MODE, 1.0, 7.0, None),
            "Angle dann Failsafe",
        );
        pair(
            &rig,
            &d,
            (SET_MODE, 1.0, 1.0, None),
            (SET_MODE, 0.0, 1.0, None),
            "Angle dann ohne Custom-Flag",
        );
        pair(
            &rig,
            &d,
            (SET_MODE, 1.0, 1.0, None),
            (SET_MODE, 1.0, 0.0, None),
            "Angle dann Acro",
        );
        pair(
            &rig,
            &d,
            (SET_MODE, 1.0, 6.0, None),
            (ARM_DISARM, 0.0, 0.0, None),
            "GPS-Rettung dann Disarm",
        );
        // Neustart: die Merkmale bleiben stehen; 0 ändert nichts, 1 löscht das
        // Bootloader-Merkmal.
        pair(
            &rig,
            &d,
            (REBOOT, 3.0, 0.0, None),
            (REBOOT, 1.0, 0.0, None),
            "Bootloader dann Neustart",
        );
        pair(
            &rig,
            &d,
            (REBOOT, 3.0, 0.0, None),
            (REBOOT, 0.0, 0.0, None),
            "Bootloader dann nichts",
        );
        pair(
            &rig,
            &d,
            (REBOOT, 1.0, 0.0, None),
            (REBOOT, 3.0, 0.0, None),
            "Neustart dann Bootloader",
        );
        pair(
            &rig,
            &d,
            (REBOOT, 3.0, 0.0, None),
            (SET_MODE, 1.0, 1.0, None),
            "Bootloader dann Modus",
        );
        // Startpunkt: Koordinaten überschreiben sich, danach aktuelle Position.
        pair(
            &rig,
            &d,
            (SET_HOME, 0.0, 0.0, coords_a),
            (SET_HOME, 0.0, 0.0, coords_b),
            "Startpunkt zweimal",
        );
        pair(
            &rig,
            &d,
            (SET_HOME, 0.0, 0.0, coords_a),
            (SET_HOME, 1.0, 0.0, None),
            "Startpunkt dann aktuelle Position",
        );
    }

    // Scharf: Disarm und Rückkehr, danach ein Befehl, der den Flugzustand
    // nicht liest.
    let rig = Rig::new(false);
    let mut d = random_data(&mut rng);
    d.arming_flags |= arming_flag::ARMED;
    pair(
        &rig,
        &d,
        (ARM_DISARM, 0.0, 0.0, None),
        (SET_MODE, 1.0, 1.0, None),
        "Disarm scharf dann Modus",
    );
    pair(
        &rig,
        &d,
        (RETURN_TO_LAUNCH, 0.0, 0.0, None),
        (SET_MODE, 1.0, 0.0, None),
        "Rückkehr dann Acro",
    );
    pair(
        &rig,
        &d,
        (RETURN_TO_LAUNCH, 0.0, 0.0, None),
        (ARM_DISARM, 0.0, 0.0, None),
        "Rückkehr dann Disarm",
    );
}
