// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/timer_common.c,
// src/platform/common/stm32/dshot_dpwm.c und src/platform/STM32/dshot_bitbang.c

#[path = "../../bf-hal-stm32/tests/common/mod.rs"]
mod common;

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::TimerIOConfig;
use bf_config::gen_tables::TIMER_HW;
use bf_config::pg::Config;
use bf_fw_stm32::motor_setup::{self, Family};
use bf_hal_stm32::motor::{Mode, Pacer, Protocol, Stream};
use common::*;

/// Familie zum Chip des Oracle.
fn family_of(chip: Chip) -> Family {
    match chip {
        Chip::F405 => Family::F405,
        Chip::F411 => Family::F411,
    }
}

/// Konfiguration mit genau einem `timerIOConfig`-Eintrag, alle anderen leer.
fn one_entry(tag: u8, index: u8, dmaopt: i8) -> Config {
    let mut cfg = Config::with_board(&JHEF405PRO);
    for i in 0..cfg.count::<TimerIOConfig>() {
        *cfg.get_at_mut::<TimerIOConfig>(i) = TimerIOConfig {
            ioTag: 0,
            index: 0,
            dmaopt: -1,
        };
    }
    *cfg.get_at_mut::<TimerIOConfig>(0) = TimerIOConfig {
        ioTag: tag,
        index,
        dmaopt,
    };
    cfg
}

/// Betriebsart nach den Regeln von `dshot`: Bitbang ON oder AUTO mit Telemetrie
/// (ausser Proshot), sonst Burst ON oder AUTO ohne Telemetrie (ausser Proshot),
/// sonst Kanäle. Burst mit Telemetrie (ON) fällt auf Kanäle zurück.
fn expected_mode(protocol: u8, bitbang: u8, burst: u8, telemetry: u8) -> Mode {
    let proshot = protocol == 8;
    let telemetry = telemetry != 0;
    if bitbang == 1 || (bitbang == 2 && telemetry && !proshot) {
        Mode::Port
    } else if !proshot && !telemetry && (burst == 1 || burst == 2) {
        Mode::Burst
    } else {
        Mode::Channels
    }
}

/// MODER eines GPIO-Ports.
fn moder(port: u8) -> u32 {
    0x4002_0000 + u32::from(port) * 0x400
}

/// PUPDR eines GPIO-Ports.
fn pupdr(port: u8) -> u32 {
    moder(port) + 0x0C
}

/// Motorpins mit Konfiguration für ein digitales Protokoll.
fn dshot_config(chip: Chip, protocol: u8, bitbang: u8, burst: u8, telemetry: u8) -> Config {
    config(&pins(chip), |m| {
        m.dev_motorProtocol = protocol;
        m.dev_useDshotBitbang = bitbang;
        m.dev_useBurstDshot = burst;
        m.dev_useDshotTelemetry = telemetry;
    })
}

#[test]
fn timer_table_matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        let family = family_of(chip);
        let mut hw = c_side(chip, &one_entry(0, 0, -1));
        for row in TIMER_HW.iter() {
            for index in 1..=3u8 {
                for dmaopt in -1..=2i8 {
                    let cfg = one_entry(row.tag, index, dmaopt);
                    hw.config(&cfg);
                    let got = bf_fw_stm32::motor_setup::line(&cfg, family, clock(chip), row.tag);
                    match hw.timer(row.tag) {
                        None => assert_eq!(
                            got, None,
                            "{chip:?} Tag {:#04x} Index {index} Dmaopt {dmaopt}: C hat keinen Timer",
                            row.tag
                        ),
                        Some(_) => assert_eq!(
                            got.as_ref(),
                            Some(&line(&hw, row.tag)),
                            "{chip:?} Tag {:#04x} Index {index} Dmaopt {dmaopt}",
                            row.tag
                        ),
                    }
                }
            }
        }
    }
}

#[test]
fn dshot_matches_c_setup() {
    for chip in [Chip::F405, Chip::F411] {
        let family = family_of(chip);
        for protocol in [5u8, 6, 7, 8] {
            let proto = Protocol::from_config(protocol).expect("Protokoll");
            // (Bitbang, Burst, Telemetrie)
            for (bitbang, burst, telemetry) in
                [(0u8, 0u8, 0u8), (0, 1, 0), (1, 0, 0), (2, 0, 1), (0, 1, 1)]
            {
                let cfg = dshot_config(chip, protocol, bitbang, burst, telemetry);
                let hw = c_side(chip, &cfg);
                let mode = expected_mode(protocol, bitbang, burst, telemetry);
                let expected = setup(chip, &hw, mode, proto, telemetry != 0);
                let got = bf_fw_stm32::motor_setup::dshot(&cfg, family, clock(chip), 4, 0);
                assert_eq!(
                    got.as_ref(),
                    Some(&expected),
                    "{chip:?} Protokoll {protocol} Bitbang {bitbang} Burst {burst} Telemetrie {telemetry}"
                );
            }
        }
    }
}

/// Die Betriebsart stimmt mit dem C-Original überein: `useBurstDshot` wird in
/// `dshotPwmDevInit` gesetzt, `bbPuPdMode` in `dshotBitbangDevInit`.
#[test]
fn mode_matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        for protocol in [5u8, 6, 7, 8] {
            for (bitbang, burst, telemetry) in [(0u8, 0u8, 0u8), (0, 1, 0), (1, 0, 0), (2, 0, 1)] {
                let cfg = dshot_config(chip, protocol, bitbang, burst, telemetry);
                let mut hw = c_side(chip, &cfg);
                hw.motor_init(4);
                let mode = expected_mode(protocol, bitbang, burst, telemetry);
                assert_eq!(
                    hw.get::<u8>("useBurstDshot") != 0,
                    mode == Mode::Burst,
                    "{chip:?} Protokoll {protocol} Bitbang {bitbang} Burst {burst} Telemetrie {telemetry}: Burst"
                );
                assert_eq!(
                    hw.get::<u8>("bbPuPdMode") != 0,
                    mode == Mode::Port,
                    "{chip:?} Protokoll {protocol} Bitbang {bitbang} Burst {burst} Telemetrie {telemetry}: Port"
                );
            }
        }
    }
}

#[test]
fn reordering_matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        let family = family_of(chip);
        let cfg = config(&pins(chip), |m| {
            m.dev_motorProtocol = 7;
            m.dev_useDshotBitbang = 0;
            m.dev_motorOutputReordering = [3, 2, 1, 0, 4, 5, 6, 7];
        });
        let hw = c_side(chip, &cfg);
        let lines =
            bf_fw_stm32::motor_setup::motor_lines(&cfg, family, clock(chip), 4).expect("Linien");
        for i in 0..4usize {
            let tag = pins(chip)[3 - i].0;
            assert_eq!(
                lines.get(i).copied().flatten(),
                Some(line(&hw, tag)),
                "{chip:?} Motor {i}"
            );
        }
    }
}

/// `motorInversion` kehrt das Vorzeichen um. C wendet es in `dshotPwmDevInit`
/// als `output ^ TIMER_OUTPUT_INVERTED` an; sichtbar wird es am Pull-Widerstand
/// des Pins (`pupMode` in `pwmDshotMotorHardwareConfig`): UP = 1, DOWN = 2.
#[test]
fn inversion_matches_c() {
    for chip in [Chip::F405, Chip::F411] {
        let family = family_of(chip);
        for inversion in [0u8, 1] {
            let cfg = config(&pins(chip), |m| {
                m.dev_motorProtocol = 7;
                m.dev_useDshotBitbang = 0;
                m.dev_motorInversion = inversion;
            });
            let mut hw = c_side(chip, &cfg);
            let lines = bf_fw_stm32::motor_setup::motor_lines(&cfg, family, clock(chip), 4)
                .expect("Linien");
            hw.motor_init(4);
            for (i, p) in pins(chip).iter().enumerate() {
                let tag = p.0;
                let mut expected = line(&hw, tag);
                if inversion != 0 {
                    expected.inverted = !expected.inverted;
                }
                assert_eq!(
                    lines.get(i).copied().flatten(),
                    Some(expected),
                    "{chip:?} Motor {i} Inversion {inversion}"
                );
                let port = (tag >> 4) - 1;
                let bits = (hw.regs.read(pupdr(port)) >> (u32::from(tag & 15) * 2)) & 3;
                let want = if expected.inverted { 2 } else { 1 };
                assert_eq!(
                    bits, want,
                    "{chip:?} Pin {tag:#04x} Inversion {inversion}: Pull-Richtung"
                );
            }
        }
    }
}

/// Ist der erste Strom des Taktgebers belegt, nimmt C den nächsten freien.
/// Jeder C-Lauf steht in einem eigenen Block, weil es nur ein `Hw` zur Zeit gibt.
#[test]
fn busy_pacer_stream_takes_next() {
    // F405: erster Taktgeber TIM8 CH1 mit Strom (2, 2); belegt bleiben TIM8 CH2
    // mit (2, 3) und TIM8 CH3 mit (2, 4).
    let chip = Chip::F405;
    let cfg = dshot_config(chip, 7, 1, 0, 0);
    {
        let mut hw = c_side(chip, &cfg);
        hw.claim_dma(2, 2);
        hw.motor_init(4);
        hw.motor_post_init();
        let claimed = Stream {
            controller: 2,
            stream: 2,
            channel: 7,
        };
        assert_eq!(
            hw.regs.read(claimed.registers()),
            0,
            "C benutzt (2, 2) nicht"
        );
        for s in [3u8, 4] {
            let cr = hw.regs.read(
                Stream {
                    controller: 2,
                    stream: s,
                    channel: 7,
                }
                .registers(),
            );
            assert_eq!(cr >> 25 & 7, 7, "C richtet Strom (2, {s}) ein");
        }
    }
    let busy = 1u16
        << Stream {
            controller: 2,
            stream: 2,
            channel: 7,
        }
        .index();
    let got =
        bf_fw_stm32::motor_setup::dshot(&cfg, Family::F405, clock(chip), 4, busy).expect("Setup");
    assert_eq!(got.mode, Mode::Port);
    assert_eq!(
        got.pacers,
        [
            Some(Pacer {
                port: 1,
                tim: 8,
                channel: 1,
                clock_hz: clock(chip),
                stream: Stream {
                    controller: 2,
                    stream: 3,
                    channel: 7,
                },
            }),
            Some(Pacer {
                port: 0,
                tim: 8,
                channel: 2,
                clock_hz: clock(chip),
                stream: Stream {
                    controller: 2,
                    stream: 4,
                    channel: 7,
                },
            }),
            None,
            None,
        ]
    );

    // F411: erster Taktgeber TIM1 CH1 mit Strom (2, 1); belegt bleiben TIM1 CH1
    // mit Option 2 und Strom (2, 3) sowie TIM1 CH2 mit (2, 2).
    let chip = Chip::F411;
    let cfg = dshot_config(chip, 7, 1, 0, 0);
    {
        let mut hw = c_side(chip, &cfg);
        hw.claim_dma(2, 1);
        hw.motor_init(4);
        hw.motor_post_init();
        let claimed = Stream {
            controller: 2,
            stream: 1,
            channel: 6,
        };
        assert_eq!(
            hw.regs.read(claimed.registers()),
            0,
            "C benutzt (2, 1) nicht"
        );
        for s in [3u8, 2] {
            let cr = hw.regs.read(
                Stream {
                    controller: 2,
                    stream: s,
                    channel: 6,
                }
                .registers(),
            );
            assert_eq!(cr >> 25 & 7, 6, "C richtet Strom (2, {s}) ein");
        }
    }
    let busy = 1u16
        << Stream {
            controller: 2,
            stream: 1,
            channel: 6,
        }
        .index();
    let got =
        bf_fw_stm32::motor_setup::dshot(&cfg, Family::F411, clock(chip), 4, busy).expect("Setup");
    assert_eq!(got.mode, Mode::Port);
    assert_eq!(
        got.pacers,
        [
            Some(Pacer {
                port: 0,
                tim: 1,
                channel: 0,
                clock_hz: clock(chip),
                stream: Stream {
                    controller: 2,
                    stream: 3,
                    channel: 6,
                },
            }),
            Some(Pacer {
                port: 1,
                tim: 1,
                channel: 1,
                clock_hz: clock(chip),
                stream: Stream {
                    controller: 2,
                    stream: 2,
                    channel: 6,
                },
            }),
            None,
            None,
        ]
    );
}

/// Zwei Motoren am selben Strom, Motor ohne Pin, Motor ohne Strom und
/// analoges Protokoll ergeben `None`.
#[test]
fn none_cases() {
    for chip in [Chip::F405, Chip::F411] {
        let family = family_of(chip);

        // Zwei Motoren am selben Strom: PA8 und PE9 sind beide TIM1 CH1.
        let cfg = config(
            &[(0x18, 1, 0), (0x59, 1, 0), (0x13, 1, 1), (0x12, 1, 0)],
            |m| {
                m.dev_motorProtocol = 7;
                m.dev_useDshotBitbang = 0;
                m.dev_useBurstDshot = 0;
            },
        );
        assert_eq!(
            bf_fw_stm32::motor_setup::dshot(&cfg, family, clock(chip), 4, 0),
            None,
            "{chip:?}: zwei Motoren am selben Strom"
        );
        // C bricht beim zweiten Motor ab, sein Pin (PE9, GPIOE) bleibt Eingang.
        {
            let mut hw = c_side(chip, &cfg);
            let before = hw.regs.read(moder(4));
            hw.motor_init(4);
            assert_eq!(hw.regs.read(moder(4)), before, "{chip:?}: C bricht ab");
        }

        // Burst: derselbe Strom am selben Timer ist erlaubt.
        let cfg = config(
            &[(0x18, 1, 0), (0x59, 1, 0), (0x13, 1, 1), (0x12, 1, 0)],
            |m| {
                m.dev_motorProtocol = 7;
                m.dev_useDshotBitbang = 0;
                m.dev_useBurstDshot = 1;
            },
        );
        assert!(
            bf_fw_stm32::motor_setup::dshot(&cfg, family, clock(chip), 4, 0).is_some(),
            "{chip:?}: Burst am selben Timer"
        );
        {
            let mut hw = c_side(chip, &cfg);
            hw.motor_init(4);
            assert_eq!(
                (hw.regs.read(moder(4)) >> 18) & 3,
                2,
                "{chip:?}: C richtet PE9 im Burst ein"
            );
        }

        // Motor ohne Pin.
        let cfg = config(&pins(chip), |m| {
            m.dev_motorProtocol = 7;
            m.dev_useDshotBitbang = 0;
            m.dev_ioTags[0] = 0;
        });
        assert_eq!(
            bf_fw_stm32::motor_setup::dshot(&cfg, family, clock(chip), 4, 0),
            None,
            "{chip:?}: Motor ohne Pin"
        );
        {
            let mut hw = c_side(chip, &cfg);
            let before: Vec<u32> = (0..5).map(|port| hw.regs.read(moder(port))).collect();
            hw.motor_init(4);
            for port in 0..5u8 {
                assert_eq!(
                    hw.regs.read(moder(port)),
                    before[usize::from(port)],
                    "{chip:?}: C bricht ohne Pin ab"
                );
            }
        }

        // Motor ohne Strom: TIM9 hat keinen Eintrag in `TIMER_DMA`.
        let cfg = config(
            &[(0x12, 3, 0), (0x13, 1, 1), (0x20, 2, 0), (0x21, 2, 0)],
            |m| {
                m.dev_motorProtocol = 7;
                m.dev_useDshotBitbang = 0;
                m.dev_useBurstDshot = 0;
            },
        );
        assert_eq!(
            bf_fw_stm32::motor_setup::dshot(&cfg, family, clock(chip), 4, 0),
            None,
            "{chip:?}: Motor ohne Strom"
        );

        // Analoges Protokoll.
        let cfg = config(&pins(chip), |m| {
            m.dev_motorProtocol = 0;
        });
        assert_eq!(
            bf_fw_stm32::motor_setup::dshot(&cfg, family, clock(chip), 4, 0),
            None,
            "{chip:?}: analoges Protokoll"
        );
    }
}

/// T-5680: C setzt `useBurstDshot` bei ON auch mit Telemetrie; die Aufgabe T-1680
/// schreibt dafür Channels vor. Dieser Test hält das C-Verhalten fest.
#[test]
fn t5680_burst_on_with_telemetry_c_behavior() {
    for chip in [Chip::F405, Chip::F411] {
        for protocol in [5u8, 6, 7] {
            let cfg = dshot_config(chip, protocol, 0, 1, 1);
            let mut hw = c_side(chip, &cfg);
            hw.motor_init(4);
            // C: useBurstDshot == DSHOT_DMAR_ON setzt das Flag unabhängig von Telemetrie.
            assert_eq!(
                hw.get::<u8>("useBurstDshot"),
                1,
                "{chip:?} Protokoll {protocol}: C setzt useBurstDshot bei ON+Telemetrie"
            );
            // Rust (nach Aufgaben-Spezifikation T-1680): Channels statt Burst.
            let got = bf_fw_stm32::motor_setup::dshot(&cfg, family_of(chip), clock(chip), 4, 0);
            assert_eq!(
                got.as_ref().map(|s| s.mode),
                Some(Mode::Channels),
                "{chip:?} Protokoll {protocol}: Rust waehlt Channels (Aufgaben-Spezifikation)"
            );
        }
    }
}

/// USB (PA11, PA12) und SWD (PA13, PA14) werden nie Motorausgang, auch nicht über `resource MOTOR`.
#[test]
fn usb_and_debug_pins_are_refused() {
    // PA8 bis PA11 sind TIM1 CH1 bis CH4: Der Nachbar geht, der USB-Pin nicht.
    for (num, ok) in [
        (8u8, true),
        (10, true),
        (11, false),
        (12, false),
        (13, false),
        (14, false),
    ] {
        let tag = 1 << 4 | num;
        let mut cfg = one_entry(tag, 1, 0);
        let m = cfg.get_mut::<bf_config::gen_pg::MotorConfig>();
        m.dev_ioTags[0] = tag;
        m.dev_motorOutputReordering[0] = 0;
        assert_eq!(
            motor_setup::motor_lines(&cfg, Family::F405, 168_000_000, 1).is_some(),
            ok,
            "PA{num}"
        );
    }
    let usb = one_entry(1 << 4 | 11, 1, 0);
    assert!(
        motor_setup::line(&usb, Family::F405, 168_000_000, 1 << 4 | 11).is_some(),
        "PA11 hat einen Timer"
    );
}
