// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

// Vergleich des Piepers mit dem C-Original: Tonfolgen, Vorrang, Warnleuchte und das
// Rufsignal über die Motoren (T-1210, REQ-BEEP-001).

use bf_config::gen_pg::BeeperConfig;
use bf_config::pg::Config;
use bf_config::validate_rx::FEATURE_GPS;
use bf_io::beeper::{Beeper, BeeperState};
use bf_io::data::{mode_box, state_flag, FlightData};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

/// C: `BEEPER_GET_FLAG(BEEPER_USB)` (Mode 18)
const FLAG_USB: u32 = 1 << 17;
/// C: `BEEPER_GET_FLAG(BEEPER_RX_LOST)` (Mode 2)
const FLAG_RX_LOST: u32 = 1 << 1;
/// C: `BEEPER_GET_FLAG(BEEPER_RX_SET)` (Mode 10)
const FLAG_RX_SET: u32 = 1 << 9;
/// C: `BEEPER_ALLOWED_MODES` (config.c:497): Modi 1..=23
const ALLOWED_MODES: u32 = 0x7F_FFFF;
/// C: `DSHOT_BEACON_ALLOWED_MODES`: RX_LOST und RX_SET
const BEACON_ALLOWED_MODES: u32 = FLAG_RX_LOST | FLAG_RX_SET;

/// C-Seite: eine eigene Kopie des Flugcodes mit den Pieper-Funktionen.
struct CSide {
    fc: Fc,
    beeper: extern "C" fn(i32),
    silence: extern "C" fn(),
    confirmation: extern "C" fn(u8),
    warning: extern "C" fn(u8),
    update: extern "C" fn(u32),
    monitoring: extern "C" fn() -> bool,
    receiving: extern "C" fn() -> bool,
    trying: extern "C" fn() -> bool,
    last_disarm: extern "C" fn() -> u32,
    usb: extern "C" fn() -> bool,
    configurator: extern "C" fn() -> bool,
    motors: extern "C" fn() -> bool,
}

impl CSide {
    /// Startet C mit `edit` an der Konfiguration und stellt den Pieper nach dem Start stumm.
    fn boot(edit: impl FnOnce(&mut Config)) -> (Self, BeeperConfig) {
        let mut cfg = test_config();
        edit(&mut cfg);
        let fc = Fc::full();
        fc.boot(&cfg);
        fc.call("beeperSilence");
        // SAFETY: Signaturen aus io/beeper.h, flight/failsafe.h, fc/core.h, flight/mixer.h,
        // drivers/usb_io.h und msp/msp_serial.h.
        let side = unsafe {
            Self {
                beeper: fc.func("beeper"),
                silence: fc.func("beeperSilence"),
                confirmation: fc.func("beeperConfirmationBeeps"),
                warning: fc.func("beeperWarningBeeps"),
                update: fc.func("beeperUpdate"),
                monitoring: fc.func("failsafeIsMonitoring"),
                receiving: fc.func("failsafeIsReceivingRxData"),
                trying: fc.func("isTryingToArm"),
                last_disarm: fc.func("getLastDisarmTimeUs"),
                usb: fc.func("usbCableIsActive"),
                configurator: fc.func("mspSerialIsConfiguratorActive"),
                motors: fc.func("areMotorsRunning"),
                fc,
            }
        };
        let bcfg = beeper_config_aus_c(&side.fc);
        (side, bcfg)
    }

    /// Lage der übrigen Firmware. In der Vergleichsbibliothek sind USB, Konfigurator und
    /// Motoren immer aus und das Failsafe wird nicht überwacht; die Werte werden abgefragt
    /// und übernommen.
    fn ambient(&self) -> BeeperState {
        BeeperState {
            usb_active: (self.usb)(),
            configurator_active: (self.configurator)(),
            motors_running: (self.motors)(),
            failsafe_monitoring: (self.monitoring)(),
            failsafe_receiving: (self.receiving)(),
            trying_to_arm: (self.trying)(),
            last_disarm_us: (self.last_disarm)(),
        }
    }

    /// C: `beeper.c:beeperIsOn`
    fn is_on(&self) -> bool {
        self.fc.read("beeper.c:beeperIsOn")
    }

    /// C: `beeper.c:armingBeepTimeMicros`
    fn arming_us(&self) -> u32 {
        self.fc.read("beeper.c:armingBeepTimeMicros")
    }

    /// C: `beeper.c:lastDshotBeaconCommandTimeUs`
    fn beacon_us(&self) -> u32 {
        self.fc.read("beeper.c:lastDshotBeaconCommandTimeUs")
    }

    /// C: `statusindicator.c:warningLedState` (0 aus, 1 an, 2 blinkt; geblinkt wird hier nie)
    fn warning_led(&self) -> bool {
        let state: u8 = self.fc.read("statusindicator.c:warningLedState");
        assert_ne!(state, 2, "Warnleuchte blinkt unerwartet");
        state == 1
    }
}

/// Die Pieper-Konfiguration, mit der C tatsächlich läuft (PG 502). Die Validierung beim
/// Start (config.c:497-508) kann Werte ändern, darum wird sie aus C zurückgelesen.
fn beeper_config_aus_c(fc: &Fc) -> BeeperConfig {
    let b = fc
        .pg(502)
        .expect("C kennt die Pieper-Konfiguration (PG 502)");
    assert_eq!(b.len(), 12, "Unerwarteter Aufbau der Pieper-Konfiguration");
    BeeperConfig {
        beeper_off_flags: u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        dshotBeaconTone: b[4],
        _pad5: [b[5], b[6], b[7]],
        dshotBeaconOffFlags: u32::from_le_bytes([b[8], b[9], b[10], b[11]]),
    }
}

/// Ein Durchgang auf beiden Seiten zur Zeit `us`; vergleicht Ein, Warnleuchte,
/// Arming-Zeit und ESC-Signal.
fn vergleich(
    c: &CSide,
    rust: &mut Beeper,
    us: u32,
    cfg: &BeeperConfig,
    d: &FlightData,
    st: &BeeperState,
    wo: &str,
) {
    let beacon_vorher = c.beacon_us();
    c.fc.set_time(u64::from(us));
    (c.update)(us);
    let out = rust.update(us, cfg, d, st);
    let beacon_nachher = c.beacon_us();
    // ESC-Signal genau dann, wenn sich der Zeitstempel auf die aktuelle Zeit ändert
    let c_beacon = beacon_nachher == us && beacon_vorher != us;
    assert_eq!(out.dshot_beacon, c_beacon, "{wo}: ESC-Signal");
    let c_on = c.is_on();
    if rust.is_on() != c_on {
        let pos: u16 = c.fc.read("beeper.c:beeperPos");
        let entry: usize = c.fc.read("beeper.c:currentBeeperEntry");
        panic!(
            "{wo}: Ein: Rust {}, C {c_on} (beeperPos={pos}, Eintrag={entry:#x})",
            rust.is_on()
        );
    }
    assert_eq!(rust.warning_led(), c.warning_led(), "{wo}: Warnleuchte");
    assert_eq!(rust.arming_beep_us(), c.arming_us(), "{wo}: Arming-Zeit");
}

/// Schritte, die nach dem Ende einer Folge (bzw. nach dem Start des Nachfolgers) noch
/// verglichen werden, damit ein Unterschied am Ende nicht untergeht.
const NACHLAUF_SCHRITTE: u32 = 100;

/// Vergleicht beide Seiten ab `us0 + 1 ms` in 1-ms-Schritten, bis C den Pieper-Eintrag
/// [`NACHLAUF_SCHRITTE`] Schritte lang freigegeben hat. Die Tonfolge muss vor dem Aufruf
/// auf beiden Seiten gestartet sein; Flugzustand und Lage bleiben während des Laufs gleich.
fn bis_ende_gegen_c(
    c: &CSide,
    rust: &mut Beeper,
    us0: u32,
    cfg: &BeeperConfig,
    d: &FlightData,
    st: &BeeperState,
    wo: &str,
) {
    let mut us = us0;
    let mut frei_seit: Option<u32> = None;
    for schritt in 0..30_000u32 {
        us = us.wrapping_add(1000);
        vergleich(c, rust, us, cfg, d, st, &format!("{wo} Schritt {schritt}"));
        let eintrag: usize = c.fc.read("beeper.c:currentBeeperEntry");
        if eintrag == 0 {
            match frei_seit {
                Some(seit) if schritt - seit >= NACHLAUF_SCHRITTE => return,
                None => frei_seit = Some(schritt),
                _ => {}
            }
        } else {
            frei_seit = None;
        }
    }
    panic!("{wo}: die Folge ist nach 30 s nicht zu Ende");
}

/// Wie [`bis_ende_gegen_c`], aber sobald C den Eintrag freigibt, starten beide Seiten
/// sofort Mode 19 (BEEPER_BLACKBOX_ERASE, Priorität 19). Der ist schwächer als
/// MULTI_BEEPS (Priorität 14) und darf nur angenommen werden, wenn die vorige Folge
/// wirklich beendet ist. Ein noch laufender Rest (etwa eine nachgehängte Pause oder ein
/// Gap) würde ihn abweisen, und der nächste Vergleich zeigt den Unterschied im Ton.
fn bis_ende_mit_nachfolger_gegen_c(
    c: &CSide,
    rust: &mut Beeper,
    us0: u32,
    cfg: &BeeperConfig,
    d: &FlightData,
    st: &BeeperState,
    wo: &str,
) {
    let mut us = us0;
    let mut nachfolger_seit: Option<u32> = None;
    for schritt in 0..30_000u32 {
        us = us.wrapping_add(1000);
        vergleich(c, rust, us, cfg, d, st, &format!("{wo} Schritt {schritt}"));
        if nachfolger_seit.is_none() && c.fc.read::<usize>("beeper.c:currentBeeperEntry") == 0 {
            (c.beeper)(19);
            rust.play(19, cfg, d, st);
            assert_ne!(
                c.fc.read::<usize>("beeper.c:currentBeeperEntry"),
                0,
                "{wo}: Mode 19 startet auf C nicht"
            );
            nachfolger_seit = Some(schritt);
        }
        if let Some(seit) = nachfolger_seit {
            if schritt - seit >= NACHLAUF_SCHRITTE {
                return;
            }
        }
    }
    assert!(
        nachfolger_seit.is_some(),
        "{wo}: die Folge wurde nie beendet"
    );
}

/// Jede der 23 Meldungen (Modi 1..=23) einzeln bis zum Ende, Schritt 1 ms.
#[test]
fn meldungen_einzeln_gegen_c() {
    for mode in 1u8..=23 {
        let (c, cfg) = CSide::boot(|_| {});
        let d = FlightData {
            motor_count: 4,
            ..Default::default()
        };
        common::apply(&c.fc, &d);
        let st = c.ambient();
        let mut rust = Beeper::new();
        if mode == 9 || mode == 14 {
            // GPS_STATUS und MULTI_BEEPS spielen den veränderlichen Puffer. C liest bei einem
            // nie beschriebenen Puffer hinter `beep_multiBeeps` hinaus (C-Fund, siehe Bericht);
            // beide Seiten füllen ihn deshalb zuerst auf demselben definierten Weg.
            (c.confirmation)(5);
            rust.confirmation(5, &cfg, &d, &st);
            (c.silence)();
            rust.silence();
        }
        (c.beeper)(i32::from(mode));
        rust.play(mode, &cfg, &d, &st);
        let mut us = 10_000_000u32;
        for schritt in 0..5000 {
            us += 1000;
            vergleich(
                &c,
                &mut rust,
                us,
                &cfg,
                &d,
                &st,
                &format!("Mode {mode} Schritt {schritt}"),
            );
        }
        let entry: usize = c.fc.read("beeper.c:currentBeeperEntry");
        assert_eq!(entry, 0, "Mode {mode}: nach 5 s noch nicht zu Ende");
    }
}

/// 200 Abläufe mit je 3000 Durchgängen im Abstand von 1 bis 15 ms gegen C.
#[test]
fn zufall_gegen_c() {
    for ablauf in 0..200u32 {
        let mut rng = Rng::new(ablauf + 1);
        // Zufällige Flags, wie die C-Validierung beim Start sie zulässt (config.c:497-504).
        let off_flags = rng.next_u32() & ALLOWED_MODES;
        let beacon_off_flags = rng.next_u32() & BEACON_ALLOWED_MODES;
        let (c, cfg) = CSide::boot(|c| {
            let b = c.get_mut::<BeeperConfig>();
            b.beeper_off_flags = off_flags;
            b.dshotBeaconOffFlags = beacon_off_flags;
        });
        assert_eq!(
            cfg.beeper_off_flags, off_flags,
            "C hat beeper_off_flags verändert"
        );
        assert_eq!(
            cfg.dshotBeaconOffFlags, beacon_off_flags,
            "C hat dshotBeaconOffFlags verändert"
        );
        let mut rust = Beeper::new();
        // Der Puffer muss beschrieben sein, sonst liest C hinter ihm hinaus (C-Fund);
        // beide Seiten füllen ihn gleich.
        let d0 = FlightData {
            motor_count: 4,
            ..Default::default()
        };
        let st0 = c.ambient();
        (c.confirmation)(1);
        rust.confirmation(1, &cfg, &d0, &st0);
        (c.silence)();
        rust.silence();
        // Ein Teil der Abläufe beginnt kurz vor dem Überlauf der Zeit.
        let mut us = if ablauf % 4 == 0 {
            0xFFFF_0000u32.wrapping_add(rng.next_u32() % 1_000_000)
        } else {
            rng.next_u32() % 100_000_000
        };
        for schritt in 0..3000 {
            us = us.wrapping_add(1000 * (1 + rng.next_u32() % 15));
            let mut d = FlightData {
                motor_count: 4,
                ..Default::default()
            };
            if rng.next_u32().is_multiple_of(2) {
                d.boxes |= 1u64 << mode_box::BEEPER_ON;
            }
            if rng.next_u32().is_multiple_of(2) {
                d.boxes |= 1u64 << mode_box::BEEP_GPS_COUNT;
            }
            if rng.next_u32().is_multiple_of(2) {
                d.boxes |= 1u64 << mode_box::BEEPER_MUTE;
            }
            if rng.next_u32().is_multiple_of(2) {
                d.features |= FEATURE_GPS;
            }
            d.battery.state = (rng.next_u32() % 5) as u8;
            d.gps.num_sat = (rng.next_u32() % 41) as u8;
            if rng.next_u32().is_multiple_of(2) {
                d.state_flags |= state_flag::GPS_FIX;
            }
            common::apply(&c.fc, &d);
            let st = c.ambient();
            match rng.next_u32() % 8 {
                0 => {
                    let mode = (rng.next_u32() % 26) as u8;
                    (c.beeper)(i32::from(mode));
                    rust.play(mode, &cfg, &d, &st);
                }
                1 => {
                    (c.silence)();
                    rust.silence();
                }
                2 => {
                    let n = (rng.next_u32() % 41) as u8;
                    (c.confirmation)(n);
                    rust.confirmation(n, &cfg, &d, &st);
                }
                3 => {
                    let n = (rng.next_u32() % 41) as u8;
                    (c.warning)(n);
                    rust.warning(n, &cfg, &d, &st);
                }
                _ => {}
            }
            vergleich(
                &c,
                &mut rust,
                us,
                &cfg,
                &d,
                &st,
                &format!("Ablauf {ablauf} Schritt {schritt}"),
            );
        }
    }
}

/// Pieper-Konfiguration für die eigenen Tests ohne C.
fn test_beeper_config(off_flags: u32, beacon_off_flags: u32) -> BeeperConfig {
    BeeperConfig {
        beeper_off_flags: off_flags,
        dshotBeaconTone: 1,
        _pad5: [0; 3],
        dshotBeaconOffFlags: beacon_off_flags,
    }
}

/// Flugzustand für die eigenen Tests ohne C.
fn flug(boxes: u64, features: u32, battery_state: u8, num_sat: u8, fix: bool) -> FlightData {
    let mut d = FlightData {
        motor_count: 4,
        ..Default::default()
    };
    d.boxes = boxes;
    d.features = features;
    d.battery.state = battery_state;
    d.gps.num_sat = num_sat;
    if fix {
        d.state_flags |= state_flag::GPS_FIX;
    }
    d
}

#[test]
fn usb_unterdrueckt_den_ton() {
    let cfg = test_beeper_config(FLAG_USB, 0);
    let d_ohne_akku = flug(0, 0, 3, 0, false); // BATTERY_NOT_PRESENT
    let mut st = BeeperState {
        usb_active: true,
        ..Default::default()
    };

    // USB aktiv, kein Akku, ON_USB-Flag gesetzt: die Meldung wird unterdrückt
    let mut b = Beeper::new();
    b.play(5, &cfg, &d_ohne_akku, &st); // BEEPER_ARMING
    let out = b.update(1_000_000, &cfg, &d_ohne_akku, &st);
    assert!(!b.is_on(), "USB unterdrückt den Ton");
    assert!(!b.warning_led());
    assert!(!out.visual_beep);

    // Ohne USB läuft dieselbe Meldung
    st.usb_active = false;
    let mut b = Beeper::new();
    b.play(5, &cfg, &d_ohne_akku, &st);
    b.update(1_000_000, &cfg, &d_ohne_akku, &st);
    assert!(b.is_on(), "Ohne USB klingt die Meldung");

    // Mit Akku ist USB egal
    let d_akku = flug(0, 0, 0, 0, false);
    st.usb_active = true;
    let mut b = Beeper::new();
    b.play(5, &cfg, &d_akku, &st);
    b.update(1_000_000, &cfg, &d_akku, &st);
    assert!(b.is_on(), "Mit Akku unterdrückt USB nichts");

    // Ohne das ON_USB-Flag unterdrückt USB nichts
    let cfg_ohne_flag = test_beeper_config(0, 0);
    let mut b = Beeper::new();
    b.play(5, &cfg_ohne_flag, &d_ohne_akku, &st);
    b.update(1_000_000, &cfg_ohne_flag, &d_ohne_akku, &st);
    assert!(b.is_on(), "Ohne ON_USB-Flag unterdrückt USB nichts");

    // Unterdrückung während des Abspielens: Ton bleibt aus, Warnleuchte geht an
    let mut b = Beeper::new();
    st.usb_active = false;
    b.play(5, &cfg, &d_ohne_akku, &st);
    st.usb_active = true;
    b.update(1_000_000, &cfg, &d_ohne_akku, &st);
    assert!(
        !b.is_on(),
        "Nachträgliche USB-Unterdrückung schaltet den Ton ab"
    );
    assert!(b.warning_led(), "Warnleuchte geht trotz Unterdrückung an");
}

#[test]
fn configurator_unterdrueckt_den_ton() {
    let cfg = test_beeper_config(FLAG_USB, 0);
    let d = flug(0, 0, 3, 0, false); // BATTERY_NOT_PRESENT
    let st = BeeperState {
        configurator_active: true,
        ..Default::default()
    };

    let mut b = Beeper::new();
    b.play(5, &cfg, &d, &st);
    b.update(1_000_000, &cfg, &d, &st);
    assert!(!b.is_on(), "Konfigurator unterdrückt den Ton");

    // Der RX_LOST-Weg des Rufsignals ist bei aktivem Konfigurator ebenfalls stumm
    let cfg_beacon = test_beeper_config(0, 0);
    let st_beacon = BeeperState {
        configurator_active: true,
        failsafe_monitoring: true,
        failsafe_receiving: false,
        ..Default::default()
    };
    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg_beacon, &d, &st_beacon);
    assert!(
        !out.dshot_beacon,
        "Konfigurator unterdrückt den RX_LOST-Weg"
    );
}

#[test]
fn rufsignal_ueber_die_motoren() {
    let cfg = test_beeper_config(0, 0); // beide Wege erlaubt
    let d = flug(0, 0, 0, 0, false);
    let mut st = BeeperState {
        failsafe_monitoring: true,
        failsafe_receiving: false,
        ..Default::default()
    };

    // RX_LOST-Weg: Failsafe überwacht, kein Empfang
    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg, &d, &st);
    assert!(out.dshot_beacon, "Rufsignal bei Signalverlust");
    let out = b.update(2_100_000, &cfg, &d, &st);
    assert!(
        !out.dshot_beacon,
        "450 ms Intervall zwischen zwei Rufsignalen"
    );
    let out = b.update(2_500_000, &cfg, &d, &st);
    assert!(out.dshot_beacon, "Nach dem Intervall wieder ein Rufsignal");

    // Motoren laufen: kein Rufsignal
    st.motors_running = true;
    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg, &d, &st);
    assert!(!out.dshot_beacon, "Mit laufenden Motoren kein Rufsignal");

    // Failsafe wird nicht überwacht: kein RX_LOST-Rufsignal
    st.motors_running = false;
    st.failsafe_monitoring = false;
    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg, &d, &st);
    assert!(
        !out.dshot_beacon,
        "Ohne Failsafe-Überwachung kein RX_LOST-Rufsignal"
    );

    // RX_SET-Weg: Schalter BEEPER_ON bei gesundem Empfang, ohne Failsafe-Überwachung
    st.failsafe_receiving = true;
    let d_schalter = flug(1u64 << mode_box::BEEPER_ON, 0, 0, 0, false);
    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg, &d_schalter, &st);
    assert!(out.dshot_beacon, "Rufsignal über den Schalter BEEPER_ON");

    // Schutzzeit nach dem Disarm
    st.last_disarm_us = 1_500_000;
    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg, &d_schalter, &st);
    assert!(!out.dshot_beacon, "Schutzzeit nach dem Disarm");
    let out = b.update(2_800_000, &cfg, &d_schalter, &st);
    assert!(out.dshot_beacon, "Nach der Schutzzeit wieder ein Rufsignal");

    // Scharfschaltversuch sperrt das Rufsignal
    st.last_disarm_us = 0;
    st.trying_to_arm = true;
    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg, &d_schalter, &st);
    assert!(
        !out.dshot_beacon,
        "Während des Scharfschaltens kein Rufsignal"
    );

    // dshotBeaconOffFlags sperren die Wege
    st.trying_to_arm = false;
    let cfg_aus = test_beeper_config(0, FLAG_RX_LOST | FLAG_RX_SET);
    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg_aus, &d_schalter, &st);
    assert!(
        !out.dshot_beacon,
        "dshotBeaconOffFlags sperren den RX_SET-Weg"
    );
    st.failsafe_receiving = false;
    st.failsafe_monitoring = true;
    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg_aus, &d, &st);
    assert!(
        !out.dshot_beacon,
        "dshotBeaconOffFlags sperren den RX_LOST-Weg"
    );
}

#[test]
fn rufsignal_nach_zeitueberlauf() {
    let cfg = test_beeper_config(0, 0);
    let d = flug(1u64 << mode_box::BEEPER_ON, 0, 0, 0, false); // RX_SET-Weg
    let mut st = BeeperState {
        failsafe_receiving: true,
        ..Default::default()
    };

    let mut b = Beeper::new();
    let out = b.update(2_000_000, &cfg, &d, &st);
    assert!(out.dshot_beacon, "Erstes Rufsignal");

    // Zeit läuft über; der Guard wird mit passendem last_disarm_us offen gehalten
    st.last_disarm_us = 100_000u32.wrapping_sub(2_000_000);
    let out = b.update(100_000, &cfg, &d, &st);
    assert!(
        !out.dshot_beacon,
        "Direkt nach dem Überlauf liegt noch das Intervall dazwischen"
    );

    // Die Klemmung auf BEACON_MAX_AGE_US hat den Zeitstempel nachgeführt, darum
    // ist das Intervall jetzt vorbei.
    st.last_disarm_us = 200_000u32.wrapping_sub(2_000_000);
    let out = b.update(200_000, &cfg, &d, &st);
    assert!(
        out.dshot_beacon,
        "Klemmung macht das Rufsignal nach dem Überlauf wieder möglich"
    );
}

#[test]
fn visuelles_signal_nur_beim_uebergang() {
    let cfg = test_beeper_config(0, 0);
    let d = flug(0, 0, 0, 0, false);
    let st = BeeperState::default();
    let mut b = Beeper::new();
    b.play(4, &cfg, &d, &st); // BEEPER_DISARMING: 150 ms ein, 50 aus, 150 ein, 50 aus
    let t0 = 1_000_000u32;

    let out = b.update(t0, &cfg, &d, &st);
    assert!(out.visual_beep && b.is_on(), "Erster Ton ist ein Übergang");
    let out = b.update(t0 + 1000, &cfg, &d, &st);
    assert!(!out.visual_beep, "Warten löst kein Signal aus");
    let out = b.update(t0 + 150_000, &cfg, &d, &st);
    assert!(
        !out.visual_beep && !b.is_on(),
        "Pause ist kein Übergang zum Ton"
    );
    let out = b.update(t0 + 200_000, &cfg, &d, &st);
    assert!(
        out.visual_beep && b.is_on(),
        "Zweiter Ton ist wieder ein Übergang"
    );

    // Unterdrückter Ton: kein visuelles Signal, aber die Warnleuchte geht an
    let cfg_aus = test_beeper_config(1 << 3, 0); // Flag für Mode 4 (DISARMING)
    let mut b = Beeper::new();
    b.play(4, &cfg_aus, &d, &st);
    let out = b.update(t0, &cfg_aus, &d, &st);
    assert!(
        !out.visual_beep && !b.is_on(),
        "Unterdrückter Ton gibt kein Signal"
    );
    assert!(
        b.warning_led(),
        "Warnleuchte geht auch bei unterdrücktem Ton an"
    );
}

#[test]
fn leerer_puffer_gilt_wie_fehler() {
    // C liest bei einem nie beschriebenen Puffer hinter `beep_multiBeeps` hinaus (C-Fund,
    // siehe Bericht). Die Aufgabe legt fest: Fehlt das Ende, gilt das wie BeepError.
    let cfg = test_beeper_config(0, 0);
    let d = flug(0, 0, 0, 0, false);
    let st = BeeperState::default();

    let mut b = Beeper::new();
    b.play(14, &cfg, &d, &st); // MULTI_BEEPS mit leerem Puffer
    let out = b.update(1_000_000, &cfg, &d, &st);
    assert!(!b.is_on() && !b.warning_led() && !out.visual_beep);

    let mut b = Beeper::new();
    b.play(9, &cfg, &d, &st); // GPS_STATUS mit leerem Puffer
    b.update(1_000_000, &cfg, &d, &st);
    assert!(!b.is_on());
}

/// Bestätigungstöne bis zum Ende gegen C, an den Grenzen des Puffers: In die 65 Bytes von
/// `beep_multiBeeps` passen höchstens 32 Töne (`MAX_MULTI_BEEPS * 2 - 1`); mehr angeforderte
/// Töne müssen auf beiden Seiten gleich ablaufen und sauber mit STOP enden.
#[test]
fn bestaetigung_an_der_puffergrenze_gegen_c() {
    for n in [0u8, 1, 2, 3, 31, 32, 33, 34, 40] {
        let (c, cfg) = CSide::boot(|_| {});
        let d = FlightData {
            motor_count: 4,
            ..Default::default()
        };
        common::apply(&c.fc, &d);
        let st = c.ambient();
        let mut rust = Beeper::new();
        (c.confirmation)(n);
        rust.confirmation(n, &cfg, &d, &st);
        assert_ne!(
            c.fc.read::<usize>("beeper.c:currentBeeperEntry"),
            0,
            "Bestätigung {n}: C startet die Folge nicht"
        );
        bis_ende_gegen_c(
            &c,
            &mut rust,
            10_000_000,
            &cfg,
            &d,
            &st,
            &format!("Bestätigung {n}"),
        );
    }
}

/// Warntöne bis zum Ende gegen C, an den Grenzen des Wechsels zwischen Lang- und
/// Kurztönen (`count / 5` bzw. `count % 5`) und mit den Pausen dazwischen: Die Pausenlänge
/// (500 ms) bestimmt, wann der nächste Ton beginnt.
#[test]
fn warnung_gegen_c() {
    for n in [0u8, 1, 2, 4, 5, 6, 7, 9, 10, 11, 39, 40] {
        let (c, cfg) = CSide::boot(|_| {});
        let d = FlightData {
            motor_count: 4,
            ..Default::default()
        };
        common::apply(&c.fc, &d);
        let st = c.ambient();
        let mut rust = Beeper::new();
        (c.warning)(n);
        rust.warning(n, &cfg, &d, &st);
        assert_ne!(
            c.fc.read::<usize>("beeper.c:currentBeeperEntry"),
            0,
            "Warnung {n}: C startet die Folge nicht"
        );
        bis_ende_gegen_c(
            &c,
            &mut rust,
            10_000_000,
            &cfg,
            &d,
            &st,
            &format!("Warnung {n}"),
        );
    }
}

/// Ende der Warnfolge gegen C: Nach dem letzten Kurzton folgt in C sofort STOP
/// (offLast == 0, kein Gap). Ab dem Ende muss die schwächere Meldung Mode 19 angenommen
/// werden; ein irrtümlich angehängter Gap würde sie noch für dessen Dauer blockieren.
#[test]
fn warnung_ende_und_nachfolger_gegen_c() {
    for n in [1u8, 2, 5, 6, 7, 39] {
        let (c, cfg) = CSide::boot(|_| {});
        let d = FlightData {
            motor_count: 4,
            ..Default::default()
        };
        common::apply(&c.fc, &d);
        let st = c.ambient();
        let mut rust = Beeper::new();
        (c.warning)(n);
        rust.warning(n, &cfg, &d, &st);
        assert_ne!(
            c.fc.read::<usize>("beeper.c:currentBeeperEntry"),
            0,
            "Warnung {n}: C startet die Folge nicht"
        );
        bis_ende_mit_nachfolger_gegen_c(
            &c,
            &mut rust,
            10_000_000,
            &cfg,
            &d,
            &st,
            &format!("Warnung {n}"),
        );
    }
}

/// GPS-Statusmeldung bis zum Ende gegen C, ausgelöst über den Schalter BEEP_GPS_COUNT mit
/// Feature GPS. Grenzwerte: `GPS_MIN_SAT_COUNT` (4), fehlender Fix und die Puffergrenze
/// (ab 33 Satelliten kürzt C auf 32 Töne).
#[test]
fn gps_status_gegen_c() {
    for (num_sat, fix) in [
        (4u8, true),
        (5, true),
        (5, false),
        (6, true),
        (31, true),
        (32, true),
        (33, true),
        (40, true),
    ] {
        let (c, cfg) = CSide::boot(|_| {});
        let mut d = flug(
            1u64 << mode_box::BEEP_GPS_COUNT,
            FEATURE_GPS,
            0,
            num_sat,
            fix,
        );
        common::apply(&c.fc, &d);
        let st = c.ambient();
        let mut rust = Beeper::new();
        let us0 = 10_000_000u32;
        // Der erste Durchgang mit eingeschaltetem Schalter löst beeperGpsStatus aus
        vergleich(
            &c,
            &mut rust,
            us0,
            &cfg,
            &d,
            &st,
            &format!("GPS {num_sat}/{fix} Schritt 0"),
        );
        // Schalter wieder aus, sonst startet jeder Durchgang die Folge von vorn
        d.boxes &= !(1u64 << mode_box::BEEP_GPS_COUNT);
        common::apply(&c.fc, &d);
        let gestartet = c.fc.read::<usize>("beeper.c:currentBeeperEntry") != 0;
        if fix && num_sat > 4 {
            assert!(gestartet, "GPS {num_sat}: C startet die Folge nicht");
            assert!(rust.is_on(), "GPS {num_sat}: Rust startet die Folge nicht");
            bis_ende_gegen_c(&c, &mut rust, us0, &cfg, &d, &st, &format!("GPS {num_sat}"));
        } else {
            assert!(!gestartet, "GPS {num_sat}/{fix}: C startet unerwartet");
            assert!(
                !rust.is_on(),
                "GPS {num_sat}/{fix}: Rust startet unerwartet"
            );
        }
    }
}

/// Ende der GPS-Folge gegen C: Nach dem letzten Satellitenton folgt die lange Pause
/// (offLast = 500 ms) und dann STOP. Ab dem Ende muss die schwächere Meldung Mode 19
/// angenommen werden; eine veränderte Pausenlänge verschiebt das Ende.
#[test]
fn gps_status_ende_und_nachfolger_gegen_c() {
    for num_sat in [5u8, 6, 32] {
        let (c, cfg) = CSide::boot(|_| {});
        let mut d = flug(
            1u64 << mode_box::BEEP_GPS_COUNT,
            FEATURE_GPS,
            0,
            num_sat,
            true,
        );
        common::apply(&c.fc, &d);
        let st = c.ambient();
        let mut rust = Beeper::new();
        let us0 = 10_000_000u32;
        vergleich(
            &c,
            &mut rust,
            us0,
            &cfg,
            &d,
            &st,
            &format!("GPS {num_sat} Schritt 0"),
        );
        d.boxes &= !(1u64 << mode_box::BEEP_GPS_COUNT);
        common::apply(&c.fc, &d);
        assert!(
            c.fc.read::<usize>("beeper.c:currentBeeperEntry") != 0,
            "GPS {num_sat}: C startet die Folge nicht"
        );
        bis_ende_mit_nachfolger_gegen_c(
            &c,
            &mut rust,
            us0,
            &cfg,
            &d,
            &st,
            &format!("GPS {num_sat}"),
        );
    }
}

/// Frisch gestartete Folge zu Zeiten mit gesetztem höchstem Bit und über den Überlauf der
/// Zeit hinweg gegen C: `beeperNextToggleTime == 0` heisst «sofort», und der Warte-Vergleich
/// muss mit `wrapping_sub` auch dort und über den Überlauf stimmen.
#[test]
fn start_bei_hoher_zeit_gegen_c() {
    for us0 in [0xF000_0000u32, 0xFFFF_0000, 0xFFFF_FFF0] {
        let (c, cfg) = CSide::boot(|_| {});
        let d = FlightData {
            motor_count: 4,
            ..Default::default()
        };
        common::apply(&c.fc, &d);
        let st = c.ambient();
        let mut rust = Beeper::new();
        c.fc.set_time(u64::from(us0));
        (c.beeper)(2); // BEEPER_RX_LOST: 500 ms ein, 500 ms aus, dann Ende
        rust.play(2, &cfg, &d, &st);
        vergleich(
            &c,
            &mut rust,
            us0,
            &cfg,
            &d,
            &st,
            &format!("Start {us0:#x} Schritt 0"),
        );
        assert!(
            rust.is_on(),
            "Start {us0:#x}: die Folge läuft nicht sofort an"
        );
        bis_ende_gegen_c(
            &c,
            &mut rust,
            us0,
            &cfg,
            &d,
            &st,
            &format!("Start {us0:#x}"),
        );
    }
}
