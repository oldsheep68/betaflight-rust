// SPDX-License-Identifier: GPL-3.0-or-later
//! Jeder serielle Empfänger des F405-Baus lässt sich im C-Code öffnen; die Lage wird wirklich gerechnet.
use bf_oracle_fc::{flight::*, Fc};

#[test]
fn every_provider_opens() {
    for (p, baud, n) in [
        (1, 115200, 12),
        (2, 100000, 18),
        (3, 115200, 18),
        (4, 115200, 8),
        (5, 115200, 12),
        (6, 250000, 12),
        (7, 115200, 18),
        (9, 420000, 16),
        (10, 115200, 12),
        (12, 115200, 18),
        (13, 115200, 32),
        (14, 420000, 16),
        (15, 115200, 7),
    ] {
        let r = CReceiver::new(p, |_| ());
        let got = (r.fc.uart_settings(0).map(|s| s.0), r.channel_count());
        println!("{p}: {got:?} {:?}", r.fc.uart_settings(0));
        assert_eq!(got, (Some(baud), n), "Empfänger {p}");
    }
}

#[test]
fn crsf_frame_arrives() {
    let r = CReceiver::new(9, |_| ());
    let mut ch = IDLE;
    ch[5] = 1750;
    let t = r.fc.time() + 10_000;
    for (i, b) in crsf_rc_frame(&ch).into_iter().enumerate() {
        assert_eq!(r.status(), 0);
        r.byte(t + 24 * i as u64, b);
    }
    assert_eq!((r.status(), r.status()), (1, 0));
    assert!((r.raw(5) - 1750.0).abs() < 1.0 && (r.raw(2) - 1000.0).abs() < 1.0);
    assert_eq!(u64::from(r.frame_time()), t + 25 * 24);
}

#[test]
fn attitude_follows_gravity() {
    let fc = Fc::new();
    fc.boot(&test_config());
    // 30 Grad gekippt, ruhend
    fc.fly(5000, Some(&IDLE), |_| ([0; 3], [0, 1024, 1774]));
    let a = fc.read::<[i16; 3]>("attitude");
    println!("{a:?}");
    assert!((a[0].abs() - 300).abs() < 10 || (a[1].abs() - 300).abs() < 10);
}

#[test]
fn yaw_spin_is_detected() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let spin = |fc: &Fc| fc.read::<u8>("yawSpinDetected") != 0;
    fc.fly(1500, Some(&IDLE), |_| ([0; 3], [0, 0, 2048]));
    assert!(!spin(&fc));
    // 1960 °/s, Schwelle liegt darunter
    fc.fly(100, Some(&IDLE), |_| ([0, 0, 32145], [0, 0, 2048]));
    println!("{}", fc.read::<i32>("yawSpinRecoveryThreshold"));
    assert!(spin(&fc));
}

#[test]
fn fields_by_name() {
    let fc = Fc::new();
    fc.boot(&test_config());
    assert_eq!(fc.field("mixerRuntime.motorCount"), 4.0);
    assert_eq!(fc.field("pidRuntime.dT"), f64::from(125.0f32 * 1e-6));
    fc.set_field("pidData[1].Sum", -3.5);
    assert_eq!(fc.field("pidData[1].Sum"), -3.5);
    fc.set_field("gyro.gyroADCf[2]", 7.0);
    let names = fc.field_names();
    assert!(names.len() > 200 && names.iter().all(|n| fc.field(n).is_finite()));
}
