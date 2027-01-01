# Betaflight in Rust (experimental port)

An unofficial port of the flight controller firmware [Betaflight](https://github.com/betaflight/betaflight) **2026.12.2** from C to Rust.

The goal is a drop-in replacement: same flash layout, same update path (DFU), same MSP interface, same CLI and the same stored settings. The unmodified Betaflight App is used to flash and configure it.

> **Warning:** This is experimental software, tested on a handful of boards by one pilot. A flight controller bug can injure people. Remove the propellers for every bench test, back up your original firmware and settings first, and do not fly it near people.

This project is not affiliated with or endorsed by the Betaflight project. Please do not report problems with this port to the Betaflight developers.

## Status (January 2027)

It flies. A 1S whoop (STM32G473, ICM42688P, ELRS receiver, analog video) has been flown in acro mode with the Rust firmware and compared with the C original on the same drone and the same settings. The pilot described the two as very similar.

| Area | State |
|---|---|
| Gyro, filters, PID, mixer, arming, failsafe | working, flown |
| DShot output, bidirectional DShot, RPM filter | working, flown |
| CRSF/ELRS serial receiver | working, flown |
| CRSF telemetry (battery voltage, current, used mAh) | working, flown |
| Analog OSD (MAX7456) | working, flown |
| VTX control, SmartAudio | channel switching confirmed on real hardware; power levels and pit mode not yet |
| VTX control, Tramp | tested on the PC only |
| Betaflight App (MSP) | all settings pages read and save; about 36 of 172 messages still missing |
| CLI | about 18 of 68 commands still missing |
| OSD menu (CMS), blackbox recording in flight | logic ported, not connected to the firmware yet |
| GPS, GPS rescue, barometer, compass | logic ported, not connected to the firmware yet |
| SPI receivers, LED strip, digital OSD (MSP DisplayPort) | not usable yet |

### Hardware

| MCU | Tested on | State |
|---|---|---|
| STM32G473/G474 | BETAFPVG473 | flown |
| STM32F405 | JHEF405PRO, BETAFPVF405 | bench tested, not flown |
| STM32F411 | CRAZYBEEF4DX, JHEF411, Black Pill | bench tested, not flown; does not yet fit into flash with OSD and VTX together |
| AT32F435 | DAKEFPVF435, JHEF435 | drivers bench tested, not integrated |
| all others | none | planned |

"Bench tested" does not mean that every function of the board was tested. Board support is compiled in, so do not flash these images on other boards.

### Known limits

- CPU load is higher than in C. On an STM32F411 at 108 MHz with a 3.2 kHz gyro loop we measured 55.9 % against 42.3 % for the original.
- Drivers for gyros, barometers, compasses and flash chips that are not on the tested boards have only been checked against simulated devices.

## How equality is checked

Ported code is tested against the original C code: the C sources are compiled into the test programs, both versions get the same inputs, and the results must match, for floating-point values bit for bit. The full test run currently has more than 3800 tests. On top of that come measurements on real boards; the reports are in `spec/evidence/`.

Bugs found in the C original are collected in `spec/c-findings.md` (about 140 entries). They are fixed in the port unless tools, protocols or flight behaviour depend on them.

Most of the code was written by AI models (Claude, Mistral and a local model) from small, individually tested work packages. Nobody has reviewed all of it by hand.

## Repository layout

| Path | Content |
|---|---|
| `crates/` | portable logic, drivers and chip support |
| `firmware/` | one firmware crate per MCU family |
| `xtask/` | build tool and code generators |
| `hil/` | scripts for tests on real hardware |
| `spec/` | specification, work packages, findings, test evidence |

The specification, comments and reports are mostly **in German**. Board and chip serial numbers in the reports have been replaced by placeholders.

## Building

You need a stable Rust toolchain (`rust-toolchain.toml` selects the components), GCC for the comparison tests, and the original sources in `ref/betaflight`:

```bash
git clone --branch 2026.12.2 https://github.com/betaflight/betaflight.git ref/betaflight
git -C ref/betaflight submodule update --init src/config lib/modules/mavlink lib/modules/dronecan/libcanard
```

Build an image:

```bash
mkdir -p dist
cargo xtask build --board STM32G474 --out dist/g474.hex --report-size
```

The flight controller board is chosen with `--board` and `--features`:

| `--board` | default | with `--features` |
|---|---|---|
| `STM32G474` | BETAFPVG473 | `v3`: BETAFPVG473_V3 (never tested on hardware) |
| `STM32F405` | JHEF405PRO | `betafpvf405`: BETAFPVF405 |
| `STM32F411` | Black Pill (25 MHz crystal) | `jhef411`: JHEF411, `crazybeef4dx`: CRAZYBEEF4DX, `osd`: analog OSD |

Run the tests:

```bash
cargo test
```

The comparison tests compile large parts of Betaflight, so the first run takes a while.

## License

GPL-3.0-or-later, see `LICENSE`. This is a derived work of Betaflight, which itself builds on Cleanflight and Baseflight. Thanks to everyone who wrote the original. `crates/bf-drivers/src/bmi270_config.rs` contains data by Bosch Sensortec under its own license, stated in the file.
