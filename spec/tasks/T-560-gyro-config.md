+++
id = "T-560"
title = "Konfiguration der Sensoren lesen"
status = "done"
layer = "core"
depends = ["T-500"]
requirements = ["REQ-CFG-001"]
targets = []
paths = ["crates/bf-sensors/src/gyro_config.rs", "crates/bf-sensors/tests/gyro_config.rs", "crates/bf-sensors/Cargo.toml"]
context = [
  "spec/contracts/pg/0010-gyroConfig.toml",
  "spec/contracts/pg/0540-gyroDeviceConfig.toml",
  "spec/contracts/pg/0035-accelerometerConfig.toml",
  "spec/contracts/pg/0002-boardAlignment.toml",
  "crates/bf-sensors/Cargo.toml",
  "ref/betaflight/src/main/sensors/gyro.h:40-150",
]

[[test]]
id = "T-560-T1"
level = "host"
command = 'cargo test -p bf-sensors --test gyro_config'
measure = 'jedes Feld einzeln: Muster in die Bytes, genau dieses Feld ändert sich'
expect = 'alle Felder der vier Gruppen'
verifies = ["REQ-CFG-001"]
+++

# Konfiguration der Sensoren lesen

## Ziel
Aus den Bytes der Parametergruppen werden typisierte Einstellungen für die Sensorverarbeitung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct GyroConfig { … }          // Gruppe 10, Felder wie im Vertrag in snake_case ohne Vorsatz gyro_
pub struct GyroDeviceConfig { pub index: u8, pub bus_type: u8, pub spi_bus: u8, pub csn_tag: u8, pub i2c_bus: u8, pub i2c_address: u8, pub exti_tag: u8, pub alignment: u8, pub custom_alignment: [i16; 3], pub clk_in_tag: u8 }   // Gruppe 540
pub struct AccelerometerConfig { pub lpf_hz: u16, pub hardware: u8, pub high_fsr: bool, pub zero: [i16; 3], pub calibration_completed: i16, pub trims: [i16; 2] }   // Gruppe 35
pub fn board_alignment_degrees(b: &[u8]) -> Option<[i32; 3]>;                  // Gruppe 2
// je Struktur: pub fn from_bytes(b: &[u8]) -> Option<Self>;  AccelerometerConfig zusätzlich: pub fn write_to(&self, b: &mut [u8]) -> bool
```

## Vorgaben
- Offsets und Typen aus den angefügten Verträgen, little-endian, keine Annahme über Füllbytes. Zu kurze Slices: `None` bzw. `false`.
- `GyroConfig` leitet `Clone, Copy, Debug, PartialEq, Default` ab. Feldnamen: `movement_calibration_threshold, hardware_lpf, high_fsr, lpf1_static_hz, lpf2_static_hz, soft_notch_hz_1, soft_notch_cutoff_1, soft_notch_hz_2, soft_notch_cutoff_2, offset_yaw, check_overflow, lpf1_type, lpf2_type, yaw_spin_recovery, yaw_spin_threshold, calibration_duration, lpf1_dyn_min_hz, lpf1_dyn_max_hz, filter_debug_axis, gyros_detected, lpf1_dyn_expo, simplified_gyro_filter, simplified_gyro_filter_multiplier, enabled_bitmask`; so heissen sie auch in `bf_oracle::gyro::GyroConfig`.
- `bf-config` als `[dev-dependencies]` ergänzen. Test mit echten Werten: `gen_defaults::BASE_DEFAULTS` Gruppe 10 ergibt `lpf1_static_hz` 250, `lpf2_static_hz` 500, `check_overflow` 2, `yaw_spin_recovery` 2, `yaw_spin_threshold` 1950, `calibration_duration` 125, `lpf1_dyn_min_hz` 250, `lpf1_dyn_max_hz` 500, `lpf1_dyn_expo` 5, `enabled_bitmask` 1.
- Test für `GyroDeviceConfig` mit den Bytes des JHEF405PRO `0002012c00002d020000000084030000`: SPI-Bus 1, CS-Tag 0x2c, EXTI-Tag 0x2d, Ausrichtung 2, freie Winkel 0/0/900.
- `write_to` schreibt nur die eigenen Felder; Füllbytes bleiben.

## Nicht im Umfang
- Prüfen auf sinnvolle Werte

## Fertig wenn
- Alle Tests bestanden
