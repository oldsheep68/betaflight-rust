// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft das Orakel selbst: Der C-Code startet, wird scharf, regelt und geht bei Empfangsverlust in den Failsafe.
use bf_oracle_fc::{flight::*, Fc};

fn level(_: u64) -> ([i16; 3], [i16; 3]) {
    ([0; 3], [0, 0, 2048])
}
fn armed(fc: &Fc) -> bool {
    fc.read::<u8>("armingFlags") & 1 != 0
}

#[test]
fn arms_flies_and_fails_safe() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut ch = IDLE;
    fc.fly(6000, Some(&ch), level);
    assert_eq!(
        fc.arming_disable_flags(),
        0,
        "nach der Startfrist startklar"
    );
    assert!(!armed(&fc));
    assert_eq!(fc.motors().0[..4], [0.0; 4]);

    ch[4] = 2000;
    fc.fly(500, Some(&ch), level);
    assert!(armed(&fc));
    let idle = fc.motors().0;
    assert!(
        idle[..4].iter().all(|m| (100.0..250.0).contains(m)),
        "{idle:?}"
    );

    ch[2] = 1500;
    fc.fly(500, Some(&ch), level);
    let half = fc.motors().0;
    assert!(
        half[..4].iter().all(|m| (950.0..1150.0).contains(m)),
        "{half:?}"
    );

    ch[0] = 1800;
    fc.fly(300, Some(&ch), level);
    let roll = fc.motors().0;
    assert!(
        roll[2].min(roll[3]) > roll[0].max(roll[1]) + 1000.0,
        "{roll:?}"
    );

    fc.fly(5000, None, level);
    assert!(!armed(&fc), "Failsafe schaltet ab");
    assert_eq!(fc.motors().0[..4], [0.0; 4]);
}

#[test]
fn instances_are_independent() {
    let (a, b) = (Fc::new(), Fc::new());
    a.write("armingFlags", 5u8);
    assert_eq!(b.read::<u8>("armingFlags"), 0);
}

/// `static`-Funktionen und Variablen sind erreichbar, mehrdeutige Namen mit Quelldatei.
#[test]
fn reaches_module_internals() {
    let fc = Fc::new();
    fc.boot(&test_config());
    // SAFETY: Signatur aus fc/rc.c und rx/sbus.c.
    let rates = unsafe { fc.func::<extern "C" fn(i32, f32, f32) -> f32>("applyActualRates") };
    assert_eq!(rates(0, 1.0, 1.0), 670.0);
    fc.addr("sbus.c:sbusDataReceive");
    assert!(fc.read::<f32>("smoothedRxRateHz") >= 100.0);
}
