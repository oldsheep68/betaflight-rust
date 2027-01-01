// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/servos.c
//! Vergleich von `Servos` mit dem C-Original: Nach jedem Durchgang von `writeServos`
//! sind `servo[]` und die geschriebenen Ausgänge auf beiden Seiten gleich. Beide Seiten
//! laufen ab `boot` mit denselben Eingaben; der Zustand (Regel-Ausgänge, Filter,
//! `servoWritten`) läuft mit, es wird nichts zwischendurch angeglichen.

use bf_config::gen_pg::PG_META;
use bf_config::gen_pg::{
    CustomServoMixers, FeatureConfig, GimbalConfig, MixerConfig, ServoConfig, ServoParams,
};
use bf_config::pg::Config;
use bf_flight::servos::{load_mix, ServoInputs, Servos, MAX_SERVOS, MAX_SERVO_RULES};
use bf_flight::shared::{arming, feature, mode, BoxId, BoxMask, Shared, RC_CHANNELS};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

/// Durchgänge je Aufbau.
const PASSES: u32 = 200;
/// Bitmuster für einen Ausgang, den der Durchgang nicht geschrieben hat (ein quiet NaN).
const SENTINEL_BITS: u32 = 0x7fc0_0001;
/// `channelCount` liegt hinter `rxProvider` und `serialrxProvider` an Offset 2 von `rxRuntimeState_t`.
const CHANNEL_COUNT_OFFSET: usize = 2;
/// Leere Regel, wie sie `memset` in C hinterlässt.
const ZERO_RULE: CustomServoMixers = CustomServoMixers {
    targetChannel: 0,
    inputSource: 0,
    rate: 0,
    speed: 0,
    min: 0,
    max: 0,
    r#box: 0,
};

struct Rig {
    fc: Fc,
    cfg: Config,
    servos: Servos,
    sh: Shared,
    channel_count: u8,
    motor: [f32; 8],
    /// Ausgänge unter 8, die Rust im letzten Durchgang geschrieben hat.
    written: [Option<f32>; MAX_SERVOS],
    /// Aufrufe für Ausgänge ab 8 über alle Durchgänge; C verwirft sie in `servoWrite`.
    discarded_total: u32,
}

impl Rig {
    fn new(edit: impl FnOnce(&mut Config)) -> Self {
        let mut cfg = test_config();
        edit(&mut cfg);
        let fc = Fc::full();
        fc.boot(&cfg);
        // Werte übernehmen, wie C sie nach der Prüfung benutzt
        for (i, meta) in PG_META.iter().enumerate() {
            if let Some(b) = fc.pg(meta.pgn) {
                let own = cfg.bytes_mut(i);
                if own.len() == b.len() {
                    own.copy_from_slice(&b);
                }
            }
        }
        let features: u32 = fc.read("runtimeFeatureMask");
        let looptime_us: u32 = fc.read("targetPidLooptime");
        // SAFETY: `uint8_t bf_rx_channels(void)` aus shim/platform.c.
        let channel_count = unsafe { fc.func::<extern "C" fn() -> u8>("bf_rx_channels")() };
        // Wie in init.c nach servosInit; mit den Werten nach der Prüfung idempotent.
        fc.call("servosFilterInit");
        let servos = Servos::new(&cfg, features, looptime_us);
        // Der C-Zustand nach `boot` muss dem frischen Rust-Zustand entsprechen:
        // `boot` ruft `writeServos` nicht auf.
        assert_eq!(
            fc.read::<u32>("servos.c:servoWritten"),
            0,
            "servoWritten nach boot"
        );
        let c_servo: [i16; MAX_SERVOS] = fc.read("servo");
        assert_eq!(&c_servo, servos.values(), "servo nach boot");
        // SAFETY: `bool isMixerUsingServos(void)` aus flight/servos.h.
        let c_in_use = unsafe { fc.func::<extern "C" fn() -> bool>("isMixerUsingServos")() };
        assert_eq!(servos.in_use(), c_in_use, "isMixerUsingServos");
        let mut sh = Shared::new();
        sh.features = features;
        Self {
            fc,
            cfg,
            servos,
            sh,
            channel_count,
            motor: [1500.0; 8],
            written: [None; MAX_SERVOS],
            discarded_total: 0,
        }
    }

    /// Ein Durchgang mit den aktuellen Eingaben auf beiden Seiten.
    fn step(&mut self, what: &str) {
        let (fc, sh) = (&self.fc, &self.sh);
        fc.write("rcData", sh.rc_data);
        fc.write("rcCommand", sh.rc_command);
        fc.write("pidData", sh.pid.map(|a| [a.p, a.i, a.d, a.f, a.s, a.sum]));
        fc.write("attitude", sh.attitude);
        fc.write("flightModeFlags", sh.flight_mode);
        fc.write("rcModeActivationMask", sh.boxes.0);
        fc.write("armingFlags", sh.arming_flags);
        fc.write("runtimeFeatureMask", sh.features);
        fc.write("motor", self.motor);
        // SAFETY: `channelCount` ist das dritte Byte von `rxRuntimeState_t`
        // (hinter `rxProvider` und `serialrxProvider`, beide ein Byte).
        unsafe {
            fc.addr("rxRuntimeState")
                .cast::<u8>()
                .add(CHANNEL_COUNT_OFFSET)
                .write(self.channel_count)
        };

        // `motor0_us` wie in C: `motorDeviceCount() ? motorConvertToExternal(motor[0]) : motor[0]`
        // SAFETY: `unsigned motorDeviceCount(void)` und
        // `uint16_t motorConvertToExternal(float)` aus drivers/motor.h.
        let (count, convert) = unsafe {
            (
                fc.func::<extern "C" fn() -> u32>("motorDeviceCount")(),
                fc.func::<extern "C" fn(f32) -> u16>("motorConvertToExternal"),
            )
        };
        let motor0_us = if count != 0 {
            f32::from(convert(self.motor[0]))
        } else {
            self.motor[0]
        };

        // C-Seite: Ausgänge auf Sentinel setzen, dann ein Durchgang.
        // SAFETY: `float *bf_servo_values(void)` aus shim/platform.c, acht Werte.
        let out_ptr =
            unsafe { fc.func::<extern "C" fn() -> *mut [f32; MAX_SERVOS]>("bf_servo_values")() };
        unsafe { *out_ptr = [f32::from_bits(SENTINEL_BITS); MAX_SERVOS] };
        fc.call("writeServos");
        let c_servo: [i16; MAX_SERVOS] = fc.read("servo");
        let c_out: [f32; MAX_SERVOS] = unsafe { *out_ptr };

        // Rust-Seite
        let mut written = [None; MAX_SERVOS];
        let mut discarded = 0u32;
        let inp = ServoInputs {
            motor0_us,
            channel_count: self.channel_count,
        };
        self.servos
            .write(&self.sh, &self.cfg, &inp, &mut |index, value| {
                if let Some(slot) = written.get_mut(usize::from(index)) {
                    *slot = Some(value);
                } else {
                    discarded += 1;
                }
            });

        assert_eq!(self.servos.values(), &c_servo, "{what}: servo");
        for (i, slot) in written.iter().enumerate() {
            match slot {
                Some(v) => assert_eq!(
                    v.to_bits(),
                    c_out[i].to_bits(),
                    "{what}: Ausgang {i}: Rust {v:?}, C {:?}",
                    c_out[i]
                ),
                None => assert_eq!(
                    c_out[i].to_bits(),
                    SENTINEL_BITS,
                    "{what}: Ausgang {i} nur in C geschrieben"
                ),
            }
        }
        self.written = written;
        self.discarded_total += discarded;
    }

    /// Neue zufällige Eingaben für beide Seiten.
    fn random(&mut self, rng: &mut Rng) {
        let sh = &mut self.sh;
        for ch in sh.rc_data.iter_mut() {
            // Meist im normierten Bereich, manchmal darüber hinaus
            *ch = if rng.next_u32().is_multiple_of(8) {
                rng.f32_range(-1.5, 1.5)
            } else {
                rng.f32_range(-1.0, 1.0)
            };
        }
        for c in sh.rc_command.iter_mut() {
            *c = rng.f32_range(-1.0, 1.0);
        }
        for axis in sh.pid.iter_mut() {
            axis.sum = rng.f32_range(-2000.0, 2000.0);
        }
        for a in sh.attitude.iter_mut() {
            // -3000..3000 in 0,1 Grad, also auch über die ±1800 der Gimbal-Skalierung hinaus
            *a = (rng.next_u32() % 6001) as i16 - 3000;
        }
        // Passthru ab und zu, sonst assistierte Modi
        sh.flight_mode = if rng.next_u32().is_multiple_of(2) {
            mode::PASSTHRU
        } else {
            0
        };
        sh.boxes = BoxMask(0);
        for id in [BoxId::CamStab, BoxId::Servo1, BoxId::Servo2, BoxId::Servo3] {
            sh.boxes.set(id as u8, rng.next_u32().is_multiple_of(2));
        }
        sh.arming_flags = if rng.next_u32().is_multiple_of(2) {
            arming::ARMED
        } else {
            0
        };
        // Kanalzahl 0..=18 und Motorwert; beides geht in die Rechnung ein
        self.channel_count = (rng.next_u32() % (RC_CHANNELS as u32 + 1)) as u8;
        self.motor[0] = rng.f32_range(750.0, 2250.0);
    }

    fn run(&mut self, name: &str, seed: u32) {
        let mut rng = Rng::new(seed);
        for tick in 0..PASSES {
            self.random(&mut rng);
            self.step(&format!("{name}, Durchgang {tick}"));
        }
    }
}

fn mixer(cfg: &mut Config) -> &mut MixerConfig {
    cfg.get_mut::<MixerConfig>()
}

/// PG-21-Bytes der Regeln: sieben Bytes je Regel in Feldreihenfolge.
fn rules_to_bytes(rules: &[CustomServoMixers; MAX_SERVO_RULES]) -> Vec<u8> {
    let mut out = Vec::with_capacity(MAX_SERVO_RULES * 7);
    for r in rules {
        out.extend_from_slice(&[
            r.targetChannel,
            r.inputSource,
            r.rate as u8,
            r.speed,
            r.min as u8,
            r.max as u8,
            r.r#box,
        ]);
    }
    out
}

/// Bauart 14, ein Durchgang mit festen Werten: der kleine Vergleich zuerst.
#[test]
fn airplane_single_pass() {
    let mut rig = Rig::new(|c| mixer(c).mixerMode = 14); // MIXER_AIRPLANE
    rig.sh.rc_data = [0.0; RC_CHANNELS]; // Knüppel in der Mitte
    rig.sh.rc_command = [0.2, 0.0, 0.0, 0.0];
    rig.sh.flight_mode = mode::PASSTHRU;
    rig.channel_count = 16;
    rig.step("Airplane, ein Durchgang");
    // Querruder folgen dem Knüppel: 0,2 · 500 = 100 µs über der Mitte
    let v = rig.servos.values();
    assert_eq!((v[3], v[4], v[5]), (1600, 1600, 1500));
    // Ausgänge der Reihe nach ab SERVO_FLAPS (2)
    assert_eq!(rig.written[1], Some(1600.0));
}

/// Alle Bauarten 1 bis 26. Die C-Prüfung mappt 16 und 19 nach 24 und 21 nach 23
/// um (config.c: `validateAndFixConfig`); beide Seiten rechnen mit dem umgemappten Wert.
#[test]
fn mixer_modes() {
    for mixer_mode in 1u8..=26 {
        let mut rig = Rig::new(|c| {
            mixer(c).mixerMode = mixer_mode;
            // Tri: auch unscharf ohne Schalter killen, damit beide Zweige laufen
            if mixer_mode == 1 || mixer_mode == 25 {
                c.get_mut::<ServoConfig>().tri_unarmed_servo = 0;
            }
        });
        rig.run(
            &format!("Bauart {mixer_mode}"),
            1000 + u32::from(mixer_mode),
        );
    }
}

/// SERVO_TILT, CHANNEL_FORWARDING und 3D einzeln und zusammen, auf einer Bauart
/// ohne eigene Servos (3) und mit eigenen Servos (14); dazu die Gimbal-Bauart.
#[test]
fn features() {
    let combos: [u32; 8] = [
        0,
        feature::SERVO_TILT,
        feature::CHANNEL_FORWARDING,
        feature::F3D,
        feature::SERVO_TILT | feature::CHANNEL_FORWARDING,
        feature::SERVO_TILT | feature::F3D,
        feature::CHANNEL_FORWARDING | feature::F3D,
        feature::SERVO_TILT | feature::CHANNEL_FORWARDING | feature::F3D,
    ];
    for base in [3u8, 14] {
        for (i, combo) in combos.iter().enumerate() {
            let mut rig = Rig::new(|c| {
                mixer(c).mixerMode = base;
                c.get_mut::<FeatureConfig>().enabledFeatures |= combo;
            });
            // Die Prüfung darf die gewünschten Features nicht streichen
            assert_eq!(
                rig.sh.features & combo,
                *combo,
                "Feature {combo:#x} gestrichen"
            );
            rig.run(
                &format!("Bauart {base}, Features {combo:#x}"),
                2000 + 100 * u32::from(base) + i as u32,
            );
            if combo & feature::CHANNEL_FORWARDING != 0 && base == 14 {
                // Sechs Mischer-Ausgaben, dann AUX-Weiterleitung ab Ausgang 6:
                // Ausgänge ab 8 muss `out` trotzdem aufrufen, C verwirft sie.
                assert!(rig.discarded_total > 0, "keine Ausgänge ab 8");
            }
        }
    }
    // Gimbal-Bauart mit Kamera-Stabilisierung, normal und MIXTILT
    for (i, gimbal_mode) in [0u8, 1].into_iter().enumerate() {
        let mut rig = Rig::new(|c| {
            mixer(c).mixerMode = 5; // MIXER_GIMBAL
            c.get_mut::<FeatureConfig>().enabledFeatures |= feature::SERVO_TILT;
            c.get_mut::<GimbalConfig>().mode = gimbal_mode;
        });
        rig.run(&format!("Gimbal, Modus {gimbal_mode}"), 3000 + i as u32);
    }
}

/// Weiterleitung einzelner Servos über `forwardFromChannel`, dazu umgekehrte
/// Richtungen (`reversedSources`) an Servos mit Regeln.
#[test]
fn forwarding() {
    // Bauart ohne eigene Servo-Ausgaben: die Weiterleitung schreibt die Ausgänge
    let mut rig = Rig::new(|c| {
        mixer(c).mixerMode = 3; // MIXER_QUADX
        for i in 0..MAX_SERVOS {
            let p = c.get_at_mut::<ServoParams>(i);
            p.min = 750 + i as i16 * 100;
            p.max = 2250 - i as i16 * 100;
            p.middle = 1500;
            // Kanäle bleiben unter 18, sonst liest C über rcData hinaus
            p.forwardFromChannel = match i {
                0 => 4,  // AUX1
                2 => 9,  // AUX6
                7 => 17, // letzter Kanal
                _ => -1, // aus
            };
        }
    });
    rig.run("Weiterleitung einzeln", 4000);

    // Bauart mit eigenen Servos: umgekehrte Richtungen und Weiterleitung
    // an Servos, die der Mischer nicht schreibt
    let mut rig = Rig::new(|c| {
        mixer(c).mixerMode = 14; // MIXER_AIRPLANE
        c.get_mut::<FeatureConfig>().enabledFeatures |= feature::CHANNEL_FORWARDING;
        for i in 0..MAX_SERVOS {
            let p = c.get_at_mut::<ServoParams>(i);
            p.reversedSources = match i {
                3 => 1 << 0, // FLAPPERON_1: STABILIZED_ROLL umkehren
                4 => 1 << 0, // FLAPPERON_2
                5 => 1 << 2, // RUDDER: STABILIZED_YAW
                6 => 1 << 1, // ELEVATOR: STABILIZED_PITCH
                7 => 1 << 3, // THROTTLE: STABILIZED_THROTTLE
                _ => 0,
            };
            p.forwardFromChannel = match i {
                0 => 4,
                1 => 6,
                _ => -1,
            };
        }
    });
    rig.run("Weiterleitung mit Regeln", 4100);
}

/// Eigene Regeln aus PG 21 in den Custom-Bauarten: `rate` -100 bis 100,
/// `speed` 0 bis 255, `min` < `max`, `box` 0 bis 3, Servogrenzen 750 bis 2250.
#[test]
fn custom_rules() {
    for (i, mixer_mode) in [24u8, 25].into_iter().enumerate() {
        let mut rng = Rng::new(5000 + i as u32);
        let mut rig = Rig::new(|c| {
            mixer(c).mixerMode = mixer_mode;
            for s in 0..MAX_SERVOS {
                let p = c.get_at_mut::<ServoParams>(s);
                let min = 750 + (rng.next_u32() % 751) as i16; // 750..1500
                let max = min + 1 + (rng.next_u32() % (2250 - min) as u32) as i16; // min+1..2250
                p.min = min;
                p.max = max;
                p.middle = min + (rng.next_u32() % (max - min + 1) as u32) as i16;
            }
            // Ziele und Quellen bleiben im gültigen Bereich, weil C bei anderen
            // Nummern über servoParams, servo und input hinaus liest.
            let count = 1 + (rng.next_u32() % MAX_SERVO_RULES as u32) as usize;
            for r in 0..MAX_SERVO_RULES {
                let m = c.get_at_mut::<CustomServoMixers>(r);
                if r < count {
                    let mut rate = ((rng.next_u32() % 201) as i16 - 100) as i8; // -100..100
                    if rate == 0 {
                        rate = 100;
                    }
                    let rmin = (rng.next_u32() % 201) as i16 - 100; // -100..100
                    let rmax = rmin + 1 + (rng.next_u32() % (127 - rmin) as u32) as i16; // rmin+1..=127
                    *m = CustomServoMixers {
                        targetChannel: (rng.next_u32() % MAX_SERVOS as u32) as u8,
                        inputSource: (rng.next_u32() % 14) as u8,
                        rate,
                        speed: (rng.next_u32() % 256) as u8,
                        min: rmin as i8,
                        max: rmax as i8,
                        r#box: (rng.next_u32() % 4) as u8,
                    };
                } else {
                    // Terminator: rate 0 beendet die Regelliste
                    *m = ZERO_RULE;
                }
            }
        });
        rig.run(
            &format!("Eigene Regeln, Bauart {mixer_mode}"),
            5100 + i as u32,
        );
    }
}

/// Tiefpass 0, 5, 50 und 400 Hz.
#[test]
fn lowpass() {
    for (i, freq) in [0u16, 5, 50, 400].into_iter().enumerate() {
        let mut rig = Rig::new(|c| {
            mixer(c).mixerMode = 14;
            c.get_mut::<ServoConfig>().servo_lowpass_freq = freq;
        });
        rig.run(&format!("Tiefpass {freq} Hz"), 6000 + i as u32);
    }
}

/// `load_mix` gegen `servoMixerLoadMix` für 0 bis 24; danach laufen die Regeln
/// aus PG 21 als eigene Regeln in einer Custom-Bauart.
#[test]
fn load_mix_matches_c() {
    let fc = Fc::full();
    let cfg = test_config();
    fc.boot(&cfg);
    let mut rng = Rng::new(7000);
    for index in 0..25usize {
        // Gleiche zufällige Ausgangsregeln auf beiden Seiten; `speed`, `min` und
        // `max` alter Regeln muss die Funktion stehen lassen (C-COMPAT).
        let mut custom = [ZERO_RULE; MAX_SERVO_RULES];
        for rule in custom.iter_mut() {
            *rule = CustomServoMixers {
                targetChannel: (rng.next_u32() % MAX_SERVOS as u32) as u8,
                inputSource: (rng.next_u32() % 14) as u8,
                rate: ((rng.next_u32() % 201) as i16 - 100) as i8,
                speed: (rng.next_u32() % 256) as u8,
                min: ((rng.next_u32() % 201) as i16 - 100) as i8,
                max: ((rng.next_u32() % 201) as i16 - 100) as i8,
                r#box: (rng.next_u32() % 4) as u8,
            };
        }
        assert!(fc.set_pg(21, &rules_to_bytes(&custom)), "PG 21 setzen");
        // SAFETY: `void servoMixerLoadMix(int index)` aus flight/servos.h.
        unsafe { fc.func::<extern "C" fn(i32)>("servoMixerLoadMix")(index as i32) };
        let c_bytes = fc.pg(21).expect("PG 21");
        let mut rust = custom;
        assert!(load_mix(index, &mut rust), "load_mix({index})");
        assert_eq!(
            rules_to_bytes(&rust),
            c_bytes,
            "load_mix({index}): Regeln nach dem Laden"
        );
    }

    // Die Singlecopter-Regeln (Bauart 21) erreicht die C-Prüfung nicht (sie mappt
    // nach 23 um); über Index 20 landen sie in PG 21 und laufen als eigene Regeln.
    let mut custom = [ZERO_RULE; MAX_SERVO_RULES];
    assert!(load_mix(20, &mut custom));
    let mut rig = Rig::new(|c| {
        mixer(c).mixerMode = 24; // MIXER_CUSTOM_AIRPLANE
        for (i, rule) in custom.iter().enumerate() {
            *c.get_at_mut::<CustomServoMixers>(i) = *rule;
        }
    });
    rig.run("Eigene Regeln aus load_mix(20)", 7100);
}
