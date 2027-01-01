// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleichstest T-1384: Flugzähler, Speicherzeitpunkt und Gasstatistik gegen
//! das C-Original (fc/stats.c, fc/dispatch.c, rx/rc_stats.c) über 2000 zufällige
//! Flüge sowie Gasfolgen um 14, 15, 99 und 100 Prozent inklusive Überlauf der Uhr.
//!
//! C-Seite: `Fc` lädt eine eigene Kopie des Originalcodes. Gesteuert wird über
//! `statsOnArm`, `statsOnDisarm`, `dispatchProcess(uint32_t)`, `rcStatsUpdate(uint32_t)`,
//! `NotifyRcStatsArming`, `calculateThrottlePercent`, `setMAhDrawn`/`getMAhDrawn`
//! und `RcStatsGet…`; `micros()` und `millis()` stellt `fc.set_time`. Die Werte
//! stehen in `GPS_distanceFlownInCm`, `armingFlags`, `gyro.gyroADCf[0..2]`
//! (über `fc.set_field`), `rcData[THROTTLE]`, `rcModeActivationMask`,
//! `config.c:configIsDirty` (setzen mit `setConfigDirty`), `stats.c:saveRequired`,
//! `stats.c:arm_millis`, `stats.c:arm_distance_cm`, `dispatch.c:head`,
//! `writeStatsEntry` und den Globals aus `rc_stats.c`. Die Konfiguration ist die
//! Parametergruppe `statsConfig` unter der Nummer `StatsConfig::PGN`.
//!
//! Gespeichert hat C, wenn sich `eepromData` während `dispatchProcess` ändert:
//! `eepromData` (src/main/config/config_streamer.c:34) ist der RAM-Nachbau des
//! Flash, den `writeEEPROM` über `configWriteWord` (shim/platform.c) füllt.
//! Zusätzlich wird die in der Aufgabe genannte Erkennung geprüft: `writeStatsEntry`
//! nicht mehr in der Warteschlange und `stats.c:saveRequired` == 0.

use bf_config::gen_pg::StatsConfig;
use bf_config::view::PgView;
use bf_io::flight_stats::{PersistentStats, StatsAction, ThrottleStats};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

/// C: `dispatchEntry_t` (src/main/fc/dispatch.h): Funktionszeiger, `delayedUntil`,
/// `next`, `inQue`; auf x86-64 32 Byte.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct DispatchEntry {
    dispatch: usize,
    delayed_until: u32,
    next: usize,
    in_que: u8,
}

/// C: `EEPROM_SIZE` des SITL-Ziels (src/platform/SIMULATOR/target/SITL/target.h:70)
const EEPROM_SIZE: usize = 32768;

/// C: `ARMED` (src/main/fc/runtime_config.h:30)
const ARMED: u8 = 1;

/// C: `BOXCRASHFLIP` = 31 (src/main/fc/rc_modes.h:68), Bit in `rcModeActivationMask.bits[0]`
const CRASHFLIP: u32 = 1 << 31;

/// C: `THROTTLE` = 3 (src/main/fc/rc_controls.h:33)
const THROTTLE: usize = 3;

/// C: `STATS_SAVE_DELAY_US` (src/main/fc/stats.c:47)
const SAVE_DELAY_US: u32 = 500_000;

/// C: `millis()` = (uint32_t)(Uhr / 1000), siehe shim/platform.c:52
fn ms(us: u64) -> u32 {
    (us / 1000) as u32
}

/// `StatsConfig` als Bytes für `fc.set_pg`.
fn stats_bytes(cfg: &StatsConfig) -> [u8; 24] {
    // SAFETY: `StatsConfig` ist #[repr(C)] mit ausdrücklichen Füllbytes und
    // 24 Byte gross wie `statsConfig_t` (src/main/pg/stats.h:28).
    unsafe { core::mem::transmute::<StatsConfig, [u8; 24]>(*cfg) }
}

/// Die C-Seite: eine eigene Kopie des Originalcodes.
struct CSide {
    fc: Fc,
}

impl CSide {
    fn new() -> Self {
        let fc = Fc::new();
        fc.boot(&test_config());
        // `BOXCRASHFLIP` = 31 prüfen: Bit 31 in `rcModeActivationMask.bits[0]`.
        fc.write("rcModeActivationMask", [CRASHFLIP, 0u32]);
        // SAFETY: `bool bf_active(int box)` aus shim/platform.c.
        assert!(unsafe { fc.func::<extern "C" fn(i32) -> bool>("bf_active")(31) });
        fc.write("rcModeActivationMask", [0u32; 2]);
        assert!(!unsafe { fc.func::<extern "C" fn(i32) -> bool>("bf_active")(31) });
        Self { fc }
    }

    /// Alle flüchtigen Zustände auf Anfang; die Parametergruppe stellt der Test.
    fn reset(&self) {
        self.fc.write("stats.c:arm_millis", 0u32);
        self.fc.write("stats.c:arm_distance_cm", 0u32);
        self.fc.write("stats.c:saveRequired", 0u8);
        // Den Funktionszeiger des Eintrags stehen lassen, nur die Warteschlange leeren.
        let mut entry: DispatchEntry = self.fc.read("writeStatsEntry");
        (entry.delayed_until, entry.next, entry.in_que) = (0, 0, 0);
        self.fc.write("writeStatsEntry", entry);
        self.fc.write("dispatch.c:head", 0usize);
        self.fc.write("config.c:configIsDirty", 0u8);
        self.fc.write("armingFlags", 0u8);
        self.fc.write("GPS_distanceFlownInCm", 0u32);
        self.set_gyro([0.0; 3]);
        self.set_crash_flip(false);
    }

    /// Die Globals aus rx/rc_stats.c auf Anfang. Sie sind in C nicht `static` und
    /// stehen daher im globalen Symbolbereich der Bibliothek ohne zugehörige
    /// Dateimarke; der Dateiname als Vorsatz fände sie nicht (Symboltabelle des
    /// Vergleichsbaus, siehe crates/bf-oracle-fc/src/symbols.rs). Die Namen sind
    /// eindeutig, deshalb reicht der kurze Name.
    fn reset_rc_stats(&self) {
        self.fc.write("previousTimeUs", 0u32);
        self.fc.write("throttleEverRaisedAfterArming", 0u8);
        self.fc.write("counter", 0u32);
        self.fc.write("totalTrottleNumber", 0u32);
        self.fc.write("fullThrottleTimeUs", 0u32);
        self.fc.write("fullThrottleCounter", 0u32);
        self.fc.write("previousThrottlePercent", 0i8);
    }

    fn set_stats(&self, cfg: &StatsConfig) {
        assert!(
            self.fc.set_pg(StatsConfig::PGN, &stats_bytes(cfg)),
            "statsConfig PG"
        );
    }

    fn stats(&self) -> StatsConfig {
        let bytes = self.fc.pg(StatsConfig::PGN).expect("statsConfig PG");
        assert_eq!(bytes.len(), 24);
        // SAFETY: gleiches Layout wie `statsConfig_t`, jedes Bitmuster gültig.
        unsafe { core::mem::transmute::<[u8; 24], StatsConfig>(bytes.try_into().expect("24 Byte")) }
    }

    fn set_armed(&self, armed: bool) {
        self.fc.write("armingFlags", if armed { ARMED } else { 0 });
    }

    fn set_gyro(&self, gyro: [f32; 3]) {
        for (i, v) in gyro.into_iter().enumerate() {
            self.fc
                .set_field(&format!("gyro.gyroADCf[{i}]"), f64::from(v));
        }
    }

    fn set_crash_flip(&self, on: bool) {
        self.fc.write(
            "rcModeActivationMask",
            [if on { CRASHFLIP } else { 0 }, 0u32],
        );
    }

    fn set_dirty(&self) {
        self.fc.call("setConfigDirty");
    }

    fn config_dirty(&self) -> bool {
        self.fc.read::<u8>("config.c:configIsDirty") != 0
    }

    fn entry(&self) -> DispatchEntry {
        self.fc.read("writeStatsEntry")
    }

    fn save_required(&self) -> bool {
        self.fc.read::<u8>("stats.c:saveRequired") != 0
    }

    /// C: `statsOnArm` zur Zeit `us` mit Entfernung `cm`.
    fn on_arm(&self, us: u64, cm: u32) {
        self.fc.set_time(us);
        self.fc.write("GPS_distanceFlownInCm", cm);
        self.set_armed(true);
        self.fc.call("statsOnArm");
    }

    /// C: `statsOnDisarm` zur Zeit `us`; liefert `getMAhDrawn()` für die Rust-Seite.
    fn on_disarm(&self, us: u64, cm: u32, mah: u32) -> i32 {
        self.fc.set_time(us);
        self.fc.write("GPS_distanceFlownInCm", cm);
        self.set_armed(false);
        // SAFETY: `void setMAhDrawn(uint32_t)` (src/main/sensors/battery.c:667).
        unsafe { self.fc.func::<extern "C" fn(u32)>("setMAhDrawn")(mah) };
        self.fc.call("statsOnDisarm");
        // SAFETY: `int32_t getMAhDrawn(void)` (src/main/sensors/battery.c:649).
        unsafe { self.fc.func::<extern "C" fn() -> i32>("getMAhDrawn")() }
    }

    /// C: `dispatchProcess(currentTimeUs)`; die Uhr steht bereits auf `us`.
    fn dispatch(&self, now_us: u32) {
        // SAFETY: `void dispatchProcess(uint32_t)` (src/main/fc/dispatch.c:48).
        unsafe { self.fc.func::<extern "C" fn(u32)>("dispatchProcess")(now_us) };
    }

    /// Inhalt des Flash-Nachbaus `eepromData`.
    fn eeprom(&self) -> Vec<u8> {
        let ptr = self.fc.addr("eepromData");
        // SAFETY: globales Array von `EEPROM_SIZE` Byte
        // (src/main/config/config_streamer.c:34).
        unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), EEPROM_SIZE) }.to_vec()
    }
}

/// Vergleicht die Zähler in C (Parametergruppe) mit den Rust-Werten.
fn assert_stats(c: &CSide, cfg: &StatsConfig, what: &str) {
    let got = c.stats();
    assert_eq!(
        got.stats_total_flights, cfg.stats_total_flights,
        "{what}: Flüge"
    );
    assert_eq!(
        got.stats_total_time_s, cfg.stats_total_time_s,
        "{what}: Flugzeit"
    );
    assert_eq!(
        got.stats_total_dist_m, cfg.stats_total_dist_m,
        "{what}: Strecke"
    );
    assert_eq!(got.stats_mah_used, cfg.stats_mah_used, "{what}: mAh");
    assert_eq!(
        got.stats_min_armed_time_s, cfg.stats_min_armed_time_s,
        "{what}: Mindestzeit"
    );
    assert_eq!(
        got.statsSaveMoveLimit, cfg.statsSaveMoveLimit,
        "{what}: Bewegungsgrenze"
    );
}

/// Ein Durchlauf von `dispatchProcess` in C und `PersistentStats::poll` in Rust
/// zur Zeit `us` (Mikrosekunden seit Start); vergleicht, ob gespeichert wurde.
fn poll_step(
    c: &CSide,
    stats: &mut PersistentStats,
    cfg: &StatsConfig,
    us: u64,
    armed: bool,
    gyro: [f32; 3],
    what: &str,
) -> StatsAction {
    c.fc.set_time(us);
    c.set_armed(armed);
    c.set_gyro(gyro);
    let now_us = us as u32;
    let entry = c.entry();
    // Speichern ist nur möglich, wenn der Eintrag in der Warteschlange und
    // fällig ist (`cmp32(currentTimeUs, delayedUntil) >= 0`).
    let may_save = entry.in_que != 0 && (now_us.wrapping_sub(entry.delayed_until) as i32) >= 0;
    let eeprom_before = may_save.then(|| c.eeprom());
    let dirty = c.config_dirty();
    c.dispatch(now_us);
    let c_saved = eeprom_before.is_some_and(|before| c.eeprom() != before);
    let action = stats.poll(now_us, armed, dirty, &gyro, cfg);
    assert_eq!(
        c_saved,
        action == StatsAction::Save,
        "{what}: C gespeichert={c_saved}, Rust={action:?} (Zeit {now_us})"
    );
    if action == StatsAction::Save {
        // Die in der Aufgabe genannte Erkennung: Eintrag nicht mehr in der
        // Warteschlange und `saveRequired` == 0.
        assert_eq!(
            c.entry().in_que,
            0,
            "{what}: Eintrag noch in der Warteschlange"
        );
        assert!(!c.save_required(), "{what}: saveRequired steht noch");
    }
    action
}

/// Ein zufälliger Flug: scharf, fliegen, entschärfen, dann das Speicherverhalten
/// in einem von sechs Szenarien gegen C prüfen. Liefert, ob die Speicherung
/// vorgemerkt war (`counted1`) und ob tatsächlich gespeichert wurde; der Test
/// darf nicht degenerieren und nur triviale Gleichheit prüfen.
fn one_flight(c: &CSide, rng: &mut Rng, flight: u32) -> (bool, bool) {
    c.reset();

    // Zufällige Zählerstände, oft knapp vor dem Überlauf, damit `wrapping_add` prüft.
    let base = |rng: &mut Rng| -> u32 {
        if rng.next_u32().is_multiple_of(4) {
            u32::MAX - rng.next_u32() % 1000
        } else {
            rng.next_u32()
        }
    };
    let min_armed_time_s = [-1i8, 0, 10, 127][(rng.next_u32() % 4) as usize];
    let move_limit = [0u8, 10, 100][(rng.next_u32() % 3) as usize];
    let mut cfg = StatsConfig {
        stats_total_flights: base(rng),
        stats_total_time_s: base(rng),
        stats_total_dist_m: base(rng),
        stats_min_armed_time_s: min_armed_time_s,
        _pad13: [0; 3],
        stats_mah_used: base(rng),
        statsSaveMoveLimit: move_limit,
        _pad21: [0; 3],
    };
    c.set_stats(&cfg);
    // `eepromData` ändert sich nur durch `writeEEPROM`; der Vergleich am Ende
    // zeigt, ob der Flug mindestens einmal gespeichert hat.
    let eeprom_start = c.eeprom();
    let mut stats = PersistentStats::default();

    // Startzeit; jedes vierte Mal knapp vor dem Überlauf von `micros()`.
    let t0: u64 = if rng.next_u32().is_multiple_of(4) {
        u64::from(u32::MAX) - u64::from(rng.next_u32() % 400_000_000)
    } else {
        1_000_000 + u64::from(rng.next_u32() % 100_000_000)
    };
    let duration_us =
        u64::from(rng.next_u32() % 301) * 1_000_000 + u64::from(rng.next_u32() % 1_000_000);
    let dist0 = rng.next_u32();
    let dist1 = dist0.wrapping_add(rng.next_u32() % 2_000_000);
    let mah = rng.next_u32();

    // Scharf und entschärfen.
    c.on_arm(t0, dist0);
    stats.on_arm(ms(t0), dist0);
    let t_dis = t0 + duration_us;
    let mah_c = c.on_disarm(t_dis, dist1, mah);
    stats.on_disarm(&mut cfg, t_dis as u32, ms(t_dis), dist1, mah_c);
    let what = format!("Flug {flight}");
    assert_stats(c, &cfg, &format!("{what}: nach dem Entschärfen"));

    // Eigene Rechnung der C-Regeln für die direkten Zustandsprüfungen.
    let dt_s1 = ms(t_dis).wrapping_sub(ms(t0)) / 1000;
    let counted1 = min_armed_time_s >= 0 && dt_s1 >= u32::from(min_armed_time_s as u8);
    assert_eq!(
        c.save_required(),
        counted1,
        "{what}: saveRequired nach dem Entschärfen"
    );
    assert_eq!(
        c.entry().in_que != 0,
        counted1,
        "{what}: Warteschlange nach dem Entschärfen"
    );
    if counted1 {
        assert_eq!(
            c.entry().delayed_until,
            (t_dis as u32).wrapping_add(SAVE_DELAY_US),
            "{what}: Speicherzeitpunkt"
        );
    }

    // Drehraten knapp unter, auf und über der Bewegungsgrenze.
    let limit = f32::from(move_limit);
    let still: [f32; 3] = if move_limit == 0 {
        [0.0; 3]
    } else {
        [limit - 0.25, 0.0, 0.5 * (limit - 0.25)]
    };
    let moving = if rng.next_u32().is_multiple_of(2) {
        [limit + 0.25, limit, 0.0] // alle Achsen an oder über der Grenze
    } else {
        [0.0, -(limit + 0.25), 0.0] // nur eine Achse darüber
    };

    // Zeitpunkt `t_dis + delta` als u64; die u32-Sicht wrapped wie `micros()`.
    let at = |delta: i64| -> u64 { (t_dis as i64 + delta) as u64 };
    let due1 = i64::from(SAVE_DELAY_US);

    // Bei Bewegungsgrenze 0 ist „bewegt" unmöglich; die Szenarien 1 und 4
    // entfielen dann zu sofortigem Speichern.
    let scenario = if move_limit == 0 {
        [0u32, 2, 3, 5][(rng.next_u32() % 4) as usize]
    } else {
        rng.next_u32() % 6
    };

    match scenario {
        0 => {
            // Ruhig: beim ersten Fälligkeitspunkt speichern.
            for (i, d) in [100_000i64, due1 - 1, due1, due1 + 1, due1 + 600_000]
                .into_iter()
                .enumerate()
            {
                poll_step(
                    c,
                    &mut stats,
                    &cfg,
                    at(d),
                    false,
                    still,
                    &format!("{what} S0.{i}"),
                );
            }
        }
        1 => {
            // Bewegt sich bei Fälligkeit: erneut 500 ms warten, dann ruhig speichern.
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1),
                false,
                moving,
                &format!("{what} S1.0"),
            );
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1 + 499_999),
                false,
                still,
                &format!("{what} S1.1"),
            );
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1 + 500_000),
                false,
                moving,
                &format!("{what} S1.2"),
            );
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1 + 1_000_000),
                false,
                still,
                &format!("{what} S1.3"),
            );
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1 + 1_500_000),
                false,
                still,
                &format!("{what} S1.4"),
            );
        }
        2 => {
            // Innerhalb der 500 ms erneut scharf: beim Fälligkeitspunkt geschieht
            // nichts, `saveRequired` bleibt stehen; das nächste Entschärfen plant neu.
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(100_000),
                false,
                still,
                &format!("{what} S2.0"),
            );
            let t_rearm = at(200_000);
            let dist2 = dist1.wrapping_add(rng.next_u32() % 100_000);
            c.on_arm(t_rearm, dist2);
            stats.on_arm(ms(t_rearm), dist2);
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1),
                true,
                still,
                &format!("{what} S2.1"),
            );
            // Beim Fälligkeitspunkt scharf: nichts geschehen, saveRequired steht noch.
            assert_eq!(
                c.save_required(),
                counted1,
                "{what}: saveRequired nach scharfem Fälligkeitspunkt"
            );
            assert_eq!(c.entry().in_que, 0, "{what}: Eintrag aus der Warteschlange");

            let t_dis2 = at(800_000);
            let dist3 = dist2.wrapping_add(rng.next_u32() % 100_000);
            let mah2 = rng.next_u32();
            let mah2_c = c.on_disarm(t_dis2, dist3, mah2);
            stats.on_disarm(&mut cfg, t_dis2 as u32, ms(t_dis2), dist3, mah2_c);
            assert_stats(c, &cfg, &format!("{what}: nach dem zweiten Entschärfen"));
            let dt_s2 = ms(t_dis2).wrapping_sub(ms(t_rearm)) / 1000;
            let counted2 = min_armed_time_s >= 0 && dt_s2 >= u32::from(min_armed_time_s as u8);
            assert_eq!(
                c.save_required(),
                counted1 || counted2,
                "{what}: saveRequired nach dem zweiten Entschärfen"
            );
            for (i, d) in [1_299_999i64, 1_300_000, 1_800_000].into_iter().enumerate() {
                poll_step(
                    c,
                    &mut stats,
                    &cfg,
                    at(d),
                    false,
                    still,
                    &format!("{what} S2.2.{i}"),
                );
            }
        }
        3 => {
            // Veränderte, ungespeicherte Konfiguration: das Speichern verfällt.
            c.set_dirty();
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1 - 1),
                false,
                still,
                &format!("{what} S3.0"),
            );
            let action = poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1),
                false,
                still,
                &format!("{what} S3.1"),
            );
            assert_eq!(action, StatsAction::None, "{what}: verwerfen");
            assert!(
                !c.save_required(),
                "{what}: saveRequired nach dem Verwerfen"
            );
            assert_eq!(
                c.entry().in_que,
                0,
                "{what}: Warteschlange nach dem Verwerfen"
            );
            assert!(c.config_dirty(), "{what}: dirty bleibt stehen");
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1 + 500_000),
                false,
                still,
                &format!("{what} S3.2"),
            );
        }
        4 => {
            // Bewegt sich weiter: alle 500 ms neu planen, ohne zu speichern.
            for i in 0..3i64 {
                poll_step(
                    c,
                    &mut stats,
                    &cfg,
                    at(due1 + i * 500_000),
                    false,
                    moving,
                    &format!("{what} S4.{i}"),
                );
                if counted1 {
                    assert_eq!(
                        c.entry().in_que,
                        1,
                        "{what}: weiterhin in der Warteschlange"
                    );
                }
                assert!(
                    !c.save_required(),
                    "{what}: saveRequired nach dem Verschieben"
                );
            }
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1 + 1_500_000),
                false,
                still,
                &format!("{what} S4.3"),
            );
        }
        _ => {
            // Speichern, dann ein zweiter Flug: neues Entschärfen plant erneut.
            poll_step(
                c,
                &mut stats,
                &cfg,
                at(due1),
                false,
                still,
                &format!("{what} S5.0"),
            );
            let t_arm2 = at(700_000);
            c.on_arm(t_arm2, dist1);
            stats.on_arm(ms(t_arm2), dist1);
            let dur2 = u64::from(rng.next_u32() % 301) * 1_000_000;
            let t_dis2 = t_arm2 + dur2;
            let dist2 = dist1.wrapping_add(rng.next_u32() % 2_000_000);
            let mah2 = rng.next_u32();
            let mah2_c = c.on_disarm(t_dis2, dist2, mah2);
            stats.on_disarm(&mut cfg, t_dis2 as u32, ms(t_dis2), dist2, mah2_c);
            assert_stats(c, &cfg, &format!("{what}: nach dem zweiten Flug"));
            let base2 = (t_dis2 - t_dis) as i64;
            for (i, d) in [base2 + due1 - 1, base2 + due1, base2 + due1 + 600_000]
                .into_iter()
                .enumerate()
            {
                poll_step(
                    c,
                    &mut stats,
                    &cfg,
                    at(d),
                    false,
                    still,
                    &format!("{what} S5.1.{i}"),
                );
            }
        }
    }

    // Am Ende stimmen die Zähler noch überein (Speichern ändert sie nicht).
    assert_stats(c, &cfg, &format!("{what}: am Ende"));
    (counted1, c.eeprom() != eeprom_start)
}

#[test]
fn flights_match_c() {
    let c = CSide::new();
    let mut rng = Rng::new(1384);
    let (mut scheduled, mut saved) = (0u32, 0u32);
    for flight in 0..2000 {
        let (counted, did_save) = one_flight(&c, &mut rng, flight);
        scheduled += u32::from(counted);
        saved += u32::from(did_save);
    }
    // Der Vergleich darf nicht degenerieren: Die meisten Flüge merken eine
    // Speicherung vor und speichern auch tatsächlich.
    assert!(
        scheduled > 800,
        "nur {scheduled} von 2000 Flügen vorgemerkt"
    );
    assert!(saved > 600, "nur {saved} von 2000 Flügen gespeichert");
}

/// Ein Gasschritt: Kanalwert setzen, C und Rust fortschalten, Ausgaben vergleichen.
/// Das Prozent liefert `calculateThrottlePercent` in C; `rcStatsUpdate` in C
/// rechnet intern denselben Wert.
#[allow(clippy::too_many_arguments)]
fn throttle_step(
    c: &CSide,
    ts: &mut ThrottleStats,
    value_for: &[f32; 101],
    now: u64,
    armed: bool,
    crash_flip: bool,
    percent: usize,
    what: &str,
) {
    let mut d: [f32; 18] = c.fc.read("rcData");
    d[THROTTLE] = value_for[percent];
    c.fc.write("rcData", d);
    c.fc.set_time(now);
    c.set_armed(armed);
    c.set_crash_flip(crash_flip);
    // SAFETY: `int8_t calculateThrottlePercent(void)` (src/main/fc/core.c:839).
    let p_c = unsafe {
        c.fc.func::<extern "C" fn() -> i8>("calculateThrottlePercent")()
    };
    assert_eq!(p_c, percent as i8, "{what}: Prozent in C");
    let now_us = now as u32;
    // SAFETY: `void rcStatsUpdate(timeUs_t)` (src/main/rx/rc_stats.c:45).
    unsafe { c.fc.func::<extern "C" fn(u32)>("rcStatsUpdate")(now_us) };
    ts.update(now_us, p_c, armed, crash_flip);
    // SAFETY: `RcStatsGetFullThrottleCounter`, `RcStatsGetFullThrottleTimeUs`,
    // `RcStatsGetAverageThrottle` (src/main/rx/rc_stats.c:74-87).
    let (count, us, avg) = unsafe {
        (
            c.fc.func::<extern "C" fn() -> u32>("RcStatsGetFullThrottleCounter")(),
            c.fc.func::<extern "C" fn() -> u32>("RcStatsGetFullThrottleTimeUs")(),
            c.fc.func::<extern "C" fn() -> i8>("RcStatsGetAverageThrottle")(),
        )
    };
    assert_eq!(count, ts.full_throttle_count(), "{what}: Vollgas-Zähler");
    assert_eq!(us, ts.full_throttle_us(), "{what}: Vollgas-Zeit");
    assert_eq!(avg, ts.average(), "{what}: mittleres Gas");
}

#[test]
fn throttle_matches_c() {
    let c = CSide::new();
    c.reset_rc_stats();

    // `rcData[THROTTLE]`-Werte suchen, die die Ziel-Prozente liefern.
    let percent_at = |v: f32| -> i8 {
        let mut d: [f32; 18] = c.fc.read("rcData");
        d[THROTTLE] = v;
        c.fc.write("rcData", d);
        // SAFETY: `int8_t calculateThrottlePercent(void)` (src/main/fc/core.c:839).
        unsafe {
            c.fc.func::<extern "C" fn() -> i8>("calculateThrottlePercent")()
        }
    };
    // Kein 3D-Betrieb: Vollgas 100 %, Gas zu 0 %.
    assert_eq!(percent_at(1.0), 100);
    assert_eq!(percent_at(-1.0), 0);

    let mut value_for = [f32::NAN; 101];
    // Multiplikation statt Addition, damit der obere Endpunkt sicher erreicht wird.
    for i in 0..=4000 {
        let t = -1.0f32 + 0.0005f32 * i as f32;
        let p = percent_at(t);
        if p >= 0 && value_for[p as usize].is_nan() {
            value_for[p as usize] = t;
        }
    }
    for p in [13usize, 14, 15, 16, 50, 98, 99, 100] {
        assert!(!value_for[p].is_nan(), "kein Kanalwert für {p} %");
    }

    let mut ts = ThrottleStats::default();
    let mut rng = Rng::new(0x7A5);
    let choices = [0usize, 13, 14, 15, 16, 50, 98, 99, 100];
    let mut now: u64 = 2_000_000;

    for round in 0..40 {
        // Scharf: C `NotifyRcStatsArming`, Rust `on_arm`.
        c.fc.call("NotifyRcStatsArming");
        ts.on_arm();
        let mut armed = true;
        now += 1_000_000 + u64::from(rng.next_u32() % 50_000_000);
        let steps = 20 + rng.next_u32() % 60;
        for i in 0..steps {
            now += 1_000 + u64::from(rng.next_u32() % 40_000);
            let percent = choices[(rng.next_u32() as usize) % choices.len()];
            let crash = rng.next_u32().is_multiple_of(16);
            // Gelegentlich mitten in der Folge entschärfen.
            if rng.next_u32().is_multiple_of(32) {
                armed = false;
            }
            throttle_step(
                &c,
                &mut ts,
                &value_for,
                now,
                armed,
                crash,
                percent,
                &format!("Runde {round} Schritt {i}"),
            );
        }
        // Entschärft ausklingen lassen: vorherige Werte aktualisieren sich weiter.
        for i in 0..5 {
            now += 10_000;
            let percent = choices[(rng.next_u32() as usize) % choices.len()];
            throttle_step(
                &c,
                &mut ts,
                &value_for,
                now,
                false,
                false,
                percent,
                &format!("Runde {round} aus {i}"),
            );
        }
    }

    // Überlauf der Uhr: Vollgas über den Wechsel von u32::MAX zu 0 hinweg.
    c.fc.call("NotifyRcStatsArming");
    ts.on_arm();
    let mut now = u64::from(u32::MAX) - 20_000;
    for (i, percent) in [100usize, 100, 100, 99, 100, 100].into_iter().enumerate() {
        now += 10_000;
        throttle_step(
            &c,
            &mut ts,
            &value_for,
            now,
            true,
            false,
            percent,
            &format!("Überlauf {i}"),
        );
    }

    // Der Vergleich darf nicht degenerieren: gezählt und Vollgas gemessen wurde.
    assert!(ts.full_throttle_count() > 0, "kein Vollgas gezählt");
    assert!(ts.full_throttle_us() > 0, "keine Vollgas-Zeit");
}

/// F-083: Negative Gaswerte prüft der Test nur gegen die eigene Rechnung, denn C
/// addiert sie zu `uint32_t` und verliert das Vorzeichen (C-FIX(F-083)).
#[test]
fn throttle_negative_f083() {
    let mut rng = Rng::new(0xF083);
    let mut ts = ThrottleStats::default();
    ts.on_arm();

    // Eigene Rechnung aus gesammelten Messwerten statt mitgeführter Summen.
    let mut samples: Vec<i32> = Vec::new();
    let mut full_us: u32 = 0;
    let mut full_count: u32 = 0;
    let mut ever_raised = false;
    let mut previous_us = 0u32;
    let mut previous_percent = 0i8;
    let mut now = 0u32;

    let choices = [-100i8, -99, -50, -15, -14, -1, 0, 14, 15, 99, 100];
    for i in 0..2000 {
        now = now.wrapping_add(rng.next_u32() % 100_000);
        let p = choices[(rng.next_u32() as usize) % choices.len()];
        let armed = !rng.next_u32().is_multiple_of(8);
        let crash = rng.next_u32().is_multiple_of(16);
        if i % 251 == 0 {
            ts.on_arm();
            ever_raised = false;
        }
        ts.update(now, p, armed, crash);

        let delta = now.wrapping_sub(previous_us);
        previous_us = now;
        let pi = i32::from(p);
        if armed && !crash && !ever_raised && pi.abs() >= 15 {
            ever_raised = true;
        }
        if armed && !crash && ever_raised {
            samples.push(pi);
            if pi.abs() == 100 {
                full_us = full_us.wrapping_add(delta);
                if i32::from(previous_percent).abs() != 100 {
                    full_count = full_count.wrapping_add(1);
                }
            }
        }
        previous_percent = p;

        assert_eq!(ts.full_throttle_count(), full_count, "Schritt {i}: Zähler");
        assert_eq!(ts.full_throttle_us(), full_us, "Schritt {i}: Zeit");
        let expected_avg = if samples.is_empty() {
            0
        } else {
            let total: i32 = samples.iter().sum();
            (total as f32 / samples.len() as f32 + 0.5) as i8
        };
        assert_eq!(ts.average(), expected_avg, "Schritt {i}: Mittel");
    }

    // Gezielt nur negatives Gas: die C-Rundung (+0.5, dann kürzen gegen 0)
    // liefert -99 statt -100.
    let mut ts = ThrottleStats::default();
    ts.on_arm();
    let mut now = 0u32;
    for _ in 0..10 {
        now += 10_000;
        ts.update(now, -100, true, false);
    }
    assert_eq!(ts.full_throttle_count(), 1);
    assert_eq!(ts.full_throttle_us(), 100_000);
    assert_eq!(ts.average(), -99);

    // Ohne einen einzigen Messwert liefert `average` 0 (C: NaN, auf dem Chip 0).
    assert_eq!(ThrottleStats::default().average(), 0);
}

/// Gegenprüfung T-5384 (1): Zweites Entschärfen, während der Speicher-Eintrag
/// noch in der Warteschlange steht. C bricht in `dispatchAdd` mit «already in
/// queue» ab und behält den alten Zeitpunkt (src/main/fc/dispatch.c:64-66); das
/// Speichern kann so weniger als 500 ms nach dem zweiten Entschärfen erfolgen.
/// Rust darf in `on_disarm` nicht neu planen, solange `in_que` steht.
#[test]
fn second_disarm_while_queued_keeps_old_due() {
    let c = CSide::new();
    c.reset();
    let mut cfg = StatsConfig {
        stats_total_flights: 0,
        stats_total_time_s: 0,
        stats_total_dist_m: 0,
        stats_min_armed_time_s: 0,
        _pad13: [0; 3],
        stats_mah_used: 0,
        statsSaveMoveLimit: 10,
        _pad21: [0; 3],
    };
    c.set_stats(&cfg);
    let mut stats = PersistentStats::default();

    let t0 = 1_000_000u64;
    c.on_arm(t0, 1_000);
    stats.on_arm(ms(t0), 1_000);
    let t1 = t0 + 10_000_000;
    let mah1 = c.on_disarm(t1, 5_000, 100);
    stats.on_disarm(&mut cfg, t1 as u32, ms(t1), 5_000, mah1);
    assert_stats(&c, &cfg, "W1: nach dem ersten Entschärfen");
    let due1 = (t1 as u32).wrapping_add(SAVE_DELAY_US);
    assert!(c.save_required(), "W1: saveRequired steht");
    assert_eq!(c.entry().in_que, 1, "W1: Eintrag in der Warteschlange");
    assert_eq!(c.entry().delayed_until, due1, "W1: Speicherzeitpunkt");

    // Erneutes Schärfen und Entschärfen vor der Fälligkeit, ohne
    // `dispatchProcess` dazwischen: der Eintrag bleibt in der Warteschlange.
    let t2 = t1 + 100_000;
    c.on_arm(t2, 5_000);
    stats.on_arm(ms(t2), 5_000);
    let t3 = t1 + 200_000;
    let mah2 = c.on_disarm(t3, 9_000, 200);
    stats.on_disarm(&mut cfg, t3 as u32, ms(t3), 9_000, mah2);
    assert_stats(&c, &cfg, "W1: nach dem zweiten Entschärfen");
    assert_eq!(c.entry().delayed_until, due1, "W1: alter Zeitpunkt bleibt");
    assert_eq!(c.entry().in_que, 1, "W1: weiterhin in der Warteschlange");

    poll_step(
        &c,
        &mut stats,
        &cfg,
        t1 + 499_999,
        false,
        [0.0; 3],
        "W1: vor der Fälligkeit",
    );
    // Am alten Zeitpunkt speichern beide, nur 300 ms nach dem zweiten
    // Entschärfen. Hätte Rust mit t3 + 500 ms neu geplant, sagte es hier None.
    let action = poll_step(
        &c,
        &mut stats,
        &cfg,
        t1 + 500_000,
        false,
        [0.0; 3],
        "W1: alte Fälligkeit",
    );
    assert_eq!(
        action,
        StatsAction::Save,
        "W1: Speichern am alten Zeitpunkt"
    );
    // Der bei einem Neubplanten entstehende Zeitpunkt ist verstrichen: beide
    // Seiten tun dort nichts mehr.
    poll_step(
        &c,
        &mut stats,
        &cfg,
        t3 + 500_000,
        false,
        [0.0; 3],
        "W1: nach dem Speichern",
    );
}

/// Gegenprüfung T-5384 (2): NaN in einer Gyro-Achse. C vergleicht
/// `fabsf(gyro.gyroADCf[..]) < statsSaveMoveLimit` (src/main/fc/stats.c:76-78);
/// bei NaN ist der Vergleich falsch, das Gerät gilt als bewegt und das
/// Speichern wird um weitere 500 ms verschoben (stats.c:85). Rust muss mit
/// `f32::abs` ebenso vergleichen (NaN-Vergleiche sind falsch).
#[test]
fn nan_gyro_replans_like_c() {
    let c = CSide::new();
    c.reset();
    let mut cfg = StatsConfig {
        stats_total_flights: 0,
        stats_total_time_s: 0,
        stats_total_dist_m: 0,
        stats_min_armed_time_s: 0,
        _pad13: [0; 3],
        stats_mah_used: 0,
        statsSaveMoveLimit: 10,
        _pad21: [0; 3],
    };
    c.set_stats(&cfg);
    let mut stats = PersistentStats::default();

    let t0 = 1_000_000u64;
    c.on_arm(t0, 0);
    stats.on_arm(ms(t0), 0);
    let t1 = t0 + 10_000_000;
    let mah = c.on_disarm(t1, 0, 7);
    stats.on_disarm(&mut cfg, t1 as u32, ms(t1), 0, mah);
    assert_stats(&c, &cfg, "W2: nach dem Entschärfen");
    let due1 = t1 + 500_000;

    let action = poll_step(
        &c,
        &mut stats,
        &cfg,
        due1,
        false,
        [f32::NAN, 0.0, 0.0],
        "W2: NaN bei Fälligkeit",
    );
    assert_eq!(
        action,
        StatsAction::None,
        "W2: NaN verhindert das Speichern"
    );
    assert_eq!(c.entry().in_que, 1, "W2: Eintrag wieder eingeplant");
    assert_eq!(
        c.entry().delayed_until,
        (due1 as u32).wrapping_add(SAVE_DELAY_US),
        "W2: um 500 ms verschoben"
    );
    assert!(!c.save_required(), "W2: saveRequired nach dem Verschieben");

    poll_step(
        &c,
        &mut stats,
        &cfg,
        due1 + 499_999,
        false,
        [0.0; 3],
        "W2: vor der neuen Fälligkeit",
    );
    let action = poll_step(
        &c,
        &mut stats,
        &cfg,
        due1 + 500_000,
        false,
        [0.0; 3],
        "W2: neue Fälligkeit",
    );
    assert_eq!(
        action,
        StatsAction::Save,
        "W2: Speichern am neuen Zeitpunkt"
    );
}

/// Gegenprüfung T-5384 (3): Überlauf der Millisekunden-Uhr zwischen Schärfen
/// und Entschärfen. C rechnet `dtS = (millis() - arm_millis) / 1000` in
/// `uint32_t` (src/main/fc/stats.c:103), die Differenz also modulo 2^32; Rust
/// muss mit `wrapping_sub` dasselbe bilden. Hier läuft `millis()` =
/// `(uint32_t)(bf_now / 1000)` (shim/platform.c:52) zwischen den Aufrufen über.
#[test]
fn millis_wrap_counts_wrapped_duration() {
    let c = CSide::new();
    c.reset();
    let mut cfg = StatsConfig {
        stats_total_flights: 0,
        stats_total_time_s: 0,
        stats_total_dist_m: 0,
        stats_min_armed_time_s: 0,
        _pad13: [0; 3],
        stats_mah_used: 0,
        statsSaveMoveLimit: 0,
        _pad21: [0; 3],
    };
    c.set_stats(&cfg);
    let mut stats = PersistentStats::default();

    // millis() = 4_294_967_000, knapp unter 2^32.
    let t_arm = 4_294_967_000_000u64;
    assert_eq!(ms(t_arm), 4_294_967_000);
    c.on_arm(t_arm, 1_000);
    stats.on_arm(ms(t_arm), 1_000);
    // 33 s später ist millis() übergelaufen: 32_704.
    let t_dis = t_arm + 33_000_000;
    assert_eq!(ms(t_dis), 32_704);
    let mah = c.on_disarm(t_dis, 5_000, 42);
    stats.on_disarm(&mut cfg, t_dis as u32, ms(t_dis), 5_000, mah);
    // Beide Seiten: (32_704 - 4_294_967_000) mod 2^32 = 33_000 ms, / 1000 = 33 s.
    assert_stats(&c, &cfg, "W3: nach dem Entschärfen");
    assert_eq!(cfg.stats_total_flights, 1, "W3: Flug gezählt");
    assert_eq!(cfg.stats_total_time_s, 33, "W3: Flugzeit modulo 2^32");
    assert_eq!(cfg.stats_total_dist_m, 40, "W3: Strecke");
    assert!(c.save_required(), "W3: saveRequired steht");

    // micros() ist ebenfalls übergelaufen; beide Seiten rechnen mit den
    // umgebrochenen 32-Bit-Werten weiter.
    poll_step(
        &c,
        &mut stats,
        &cfg,
        t_dis + 499_999,
        false,
        [0.0; 3],
        "W3: vor der Fälligkeit",
    );
    let action = poll_step(
        &c,
        &mut stats,
        &cfg,
        t_dis + 500_000,
        false,
        [0.0; 3],
        "W3: Fälligkeit",
    );
    assert_eq!(action, StatsAction::Save, "W3: Speichern nach dem Überlauf");
}

/// Gegenprüfung T-5384 (4): Überlauf der Gas-Summe bei ausschliesslich
/// positiven Werten. C addiert zu `uint32_t` (src/main/rx/rc_stats.c:40), Rust
/// nach Vorgabe C-FIX(F-083) zu `i32`. Ab einer Summe von 2^31 — 21_474_837
/// Messwerte zu 100 %, bei 100 Hz Task-Takt (tasks.c:528) rund 60 Stunden —
/// läuft die i32-Summe über und wird negativ, C erst bei 2^32: die Mittelwerte
/// weichen voneinander ab. Der Test hält diese Folge der vorgegebenen
/// i32-Summe fest; die Aufgabenangabe «ohne negative Werte gleich wie C» gilt
/// nur bis 2^31. siehe spec/evidence/review/T-1384.md, «Unsicher».
#[test]
fn positive_sum_over_i32_wraps_diverges_from_c() {
    let c = CSide::new();
    c.reset_rc_stats();
    let mut d: [f32; 18] = c.fc.read("rcData");
    d[THROTTLE] = 1.0; // calculateThrottlePercent liefert 100 %
    c.fc.write("rcData", d);
    c.set_armed(true);
    c.set_crash_flip(false);
    let now = 1_000_000u32;
    c.fc.set_time(u64::from(now));
    // SAFETY: `void rcStatsUpdate(timeUs_t)` (src/main/rx/rc_stats.c:45).
    let upd = unsafe { c.fc.func::<extern "C" fn(u32)>("rcStatsUpdate") };
    // ceil(2^31 / 100): die Summe überschreitet gerade 2^31.
    let steps = 21_474_837u32;
    for _ in 0..steps {
        upd(now);
    }
    let mut ts = ThrottleStats::default();
    ts.on_arm();
    for _ in 0..steps {
        ts.update(now, 100, true, false);
    }
    // SAFETY: `int8_t RcStatsGetAverageThrottle(void)` (src/main/rx/rc_stats.c:84).
    let avg_c = unsafe {
        c.fc.func::<extern "C" fn() -> i8>("RcStatsGetAverageThrottle")()
    };
    // C: uint32-Summe 2_147_483_700 ist noch positiv, Mittel 100.
    assert_eq!(avg_c, 100, "C: uint32-Summe unter 2^32");
    // Rust: i32-Summe über 2^31 gelaufen und negativ, Mittel -99.
    assert_eq!(ts.average(), -99, "Rust: i32-Summe über 2^31 gelaufen");
    // Zähler und Vollgas-Zeit stimmen weiterhin überein (beide wrapping).
    // SAFETY: `uint32_t RcStatsGetFullThrottleCounter(void)` (rc_stats.c:74).
    let count_c = unsafe {
        c.fc.func::<extern "C" fn() -> u32>("RcStatsGetFullThrottleCounter")()
    };
    assert_eq!(count_c, ts.full_throttle_count(), "Vollgas-Zähler");
    // SAFETY: `timeUs_t RcStatsGetFullThrottleTimeUs(void)` (rc_stats.c:79).
    let us_c = unsafe {
        c.fc.func::<extern "C" fn() -> u32>("RcStatsGetFullThrottleTimeUs")()
    };
    assert_eq!(us_c, ts.full_throttle_us(), "Vollgas-Zeit");
}
