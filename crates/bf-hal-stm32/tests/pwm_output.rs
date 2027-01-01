// SPDX-License-Identifier: GPL-3.0-or-later
//! Analoge Motorausgabe und Servos: dieselben Register wie das C-Original.
mod common;
use bf_hal_stm32::pwm_output::*;
use common::*;

fn lines(hw: &Hw, chip: Chip, inversion: bool) -> [Option<bf_hal_stm32::motor::Line>; 8] {
    std::array::from_fn(|i| {
        pins(chip).get(i).map(|p| {
            let mut l = line(hw, p.0);
            l.inverted ^= inversion;
            l
        })
    })
}

#[test]
fn motors_match_c() {
    for chip in [Chip::F405, Chip::F411] {
        for protocol in 0..5u8 {
            for (rate, continuous, inversion) in [
                (480, false, false),
                (4000, true, true),
                (32000, false, true),
            ] {
                if protocol == 0 && rate > 480 {
                    continue; // validateAndFixGyroConfig begrenzt PWM
                }
                let text =
                    format!("{chip:?} Protokoll {protocol} Rate {rate} {continuous} {inversion}");
                let cfg = config(&pins(chip), |m| {
                    m.dev_motorProtocol = protocol;
                    m.dev_motorPwmRate = rate;
                    m.dev_useContinuousUpdate = continuous.into();
                    m.dev_motorInversion = inversion.into();
                });
                let mut hw = c_side(chip, &cfg);
                let sim = Sim::like(chip, &hw);
                let lines = lines(&hw, chip, inversion);
                hw.motor_init(4);
                hw.motor_post_init();
                hw.motor_enable();
                let analog = Analog::from_config(protocol).expect("analog");
                let idle = cfg.get::<bf_config::gen_pg::MotorConfig>().mincommand;
                let mut motors = PwmMotors::new(&sim, &lines, analog, rate, continuous, idle);
                same(&sim, &hw, &text);
                for l in lines.iter().flatten() {
                    assert_eq!(sim.0.borrow().read(0x4002_3830) >> l.pin.port & 1, 1);
                }
                for round in 0..50 {
                    let values: [f32; 8] =
                        std::array::from_fn(|i| 1000.0 + (round * 211 + i * 97) as f32 % 1001.0);
                    hw.motor_write(&values);
                    motors.write(&values);
                    motors.complete();
                    same(&sim, &hw, &text);
                    // Vor dem Abschluss steht der Puls im Vergleichsregister
                    motors.write(&values);
                    let ccr =
                        bf_hal_stm32::timer::ccr(lines[0].unwrap().tim, lines[0].unwrap().channel);
                    assert!(protocol == 4 || sim.0.borrow().read(ccr) > 0);
                    motors.complete();
                    same(&sim, &hw, &text);
                }
                hw.motor_disable();
                motors.stop();
                same(&sim, &hw, &text);
            }
        }
    }
}

#[test]
fn servos_match_c() {
    let pins = [(0x25, 1, 0), (0x18, 1, 1), (0x1E, 2, -1)]; // PB5 TIM3, PA8 TIM1, PA14 ohne Timer entfällt
    let cfg = config(&pins[..2], |_| {});
    for (center, rate) in [(1500, 50), (1520, 333), (760, 498)] {
        let mut hw = c_side(Chip::F405, &cfg);
        let sim = Sim::like(Chip::F405, &hw);
        let lines = std::array::from_fn(|i| {
            [0, 2]
                .iter()
                .position(|&s| s == i)
                .map(|n| line(&hw, pins[n].0))
        });
        hw.servo_init(&[0x25, 0, 0x18, 0, 0, 0, 0, 0], center, rate);
        let mut servos = Servos::new(&sim, &lines, center, rate);
        same(&sim, &hw, "Servos");
        for us in [500.0, 999.5, 1000.5, 1499.49, 1500.0, 2250.0] {
            for i in 0..8 {
                hw.servo_write(i, us + f32::from(i));
                servos.write(i.into(), us + f32::from(i));
            }
            same(&sim, &hw, "Servos");
        }
    }
}
