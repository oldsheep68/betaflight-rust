// SPDX-License-Identifier: GPL-3.0-or-later
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{AccelerometerConfig, CustomMotorMixer, PidProfiles, RxConfig, PG_META};
use bf_config::pg::Config;

#[test]
fn aligned() {
    let cfg = Config::new();
    for (i, meta) in PG_META.iter().enumerate() {
        assert_eq!(cfg.bytes(i).as_ptr() as usize % 4, 0, "{}", meta.name);
        // Mehrere Elemente: jedes beginnt an einer für den Typ passenden Stelle, siehe `reads_all`.
        assert_eq!(
            cfg.bytes(i).len(),
            meta.elem_size as usize * meta.count as usize
        );
    }
}

#[test]
fn reads_and_writes() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    assert_eq!(cfg.get::<RxConfig>().midrc, 1500);
    assert_eq!(cfg.count::<PidProfiles>(), 4);
    cfg.get_at_mut::<PidProfiles>(2).pidSumLimit = 777;
    assert_eq!(cfg.get_at::<PidProfiles>(2).pidSumLimit, 777);
    assert_eq!(cfg.get_at::<PidProfiles>(1).pidSumLimit, 500);
    // Zu grosse Nummer: letztes Element.
    cfg.get_at_mut::<PidProfiles>(3).pidSumLimit = 888;
    assert_eq!(cfg.get_at::<PidProfiles>(99).pidSumLimit, 888);
    cfg.get_at_mut::<CustomMotorMixer>(7).yaw = -1.0;
    assert_eq!(cfg.get_at::<CustomMotorMixer>(7).yaw, -1.0);
    assert!(cfg.is_dirty());
    cfg.get_mut::<AccelerometerConfig>().acc_lpf_hz = 5;
    let idx = bf_config::pg::find(35).unwrap();
    assert_eq!(cfg.u16_at(idx, 0), 5);
}

#[test]
fn defaults() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<RxConfig>().midrc = 1400;
    cfg.get_at_mut::<PidProfiles>(3).pidSumLimit = 1;
    assert_eq!(cfg.default_at::<RxConfig>(0).unwrap().midrc, 1500);
    assert_eq!(cfg.default_at::<PidProfiles>(3).unwrap().pidSumLimit, 500);
    assert!(cfg.default_at::<PidProfiles>(4).is_none());
    assert!(cfg.default_at::<PidProfiles>(usize::MAX).is_none());
}
