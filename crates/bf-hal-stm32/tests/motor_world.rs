// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft den Aufbau der gemeinsamen Teile: Adressen, Ströme und Belegung passen zum C-Original.
mod common;
use bf_hal_stm32::motor::*;
use common::*;

#[test]
fn setup_matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        for mode in [Mode::Channels, Mode::Burst, Mode::Port] {
            let cfg = config(&pins(chip), |m| {
                m.dev_motorProtocol = 7;
                m.dev_useDshotTelemetry = 0;
                m.dev_useBurstDshot = (mode == Mode::Burst).into();
                m.dev_useDshotBitbang = if mode == Mode::Port { 1 } else { 0 };
            });
            let mut hw = c_side(chip, &cfg);
            let s = setup(chip, &hw, mode, Protocol::Dshot600, false);
            assert_eq!(Protocol::from_config(7), Some(s.protocol));
            hw.motor_init(4);
            hw.motor_post_init();
            hw.motor_enable();
            hw.motor_write(&[1000.0; 8]);
            for stream in streams(&s) {
                assert_eq!(hw.irq_priority(stream.irq().into()), Some(9), "{stream:?}");
                assert_eq!(
                    hw.regs.read(stream.registers()) >> 25,
                    stream.channel.into()
                );
                let t = hw.finish(stream.controller, stream.stream).expect("läuft");
                assert!(!t.words.is_empty());
                assert_eq!(hw.regs.read(stream.status()) >> stream.shift() & 0x3D, 0);
            }
            // Jeder Strom war dabei
            for (c, n) in (1..=2).flat_map(|c| (0..8).map(move |n| (c, n))) {
                assert!(hw.finish(c, n).is_none(), "Strom {c}/{n} fehlt");
            }
            let sim = Sim::like(chip, &hw);
            same(&sim, &hw, "Kopie");
        }
    }
}
