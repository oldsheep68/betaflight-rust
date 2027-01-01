// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/gyro_sync.c,
// src/main/sensors/gyro_init.c, src/main/drivers/accgyro/accgyro_spi_mpu6000.c,
// src/main/drivers/accgyro/accgyro_spi_icm426xx.c und
// src/main/drivers/accgyro/accgyro_spi_bmi270.c

/// Sensorart. `gyroSetSampleRate` in `gyro_sync.c` unterscheidet die
/// unterstützten Sensoren nur in den Raten; die übrigen Kennwerte
/// (`scale`, `acc_1g`, `max_clock_hz`, `short_period_us`, Temperatur)
/// stehen in den jeweiligen `accgyro_spi_*.c`-Dateien.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImuKind {
    Mpu6000,
    Bmi270,
    Icm42605,
    Icm42622p,
    Icm42686p,
    Icm42688p,
    Iim42652,
    Iim42653,
    Mpu6500,
    Mpu9250,
    Icm20601,
    Icm20602,
    Icm20608g,
    Icm20689,
    Lsm6dso,
    Lsm6dsv16x,
    Lsm6dsv32x,
    Lsm6dsk320x,
    Bmi423,
    Icm45605,
    Icm45686,
    Icm56686,
    Icm40609d,
}

/// Kennwerte eines Sensors. `scale` ist die Gyro-Skalierung in °/s pro
/// Rohwert (`GYRO_SCALE_2000DPS` bzw. `GYRO_SCALE_4000DPS`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImuInfo {
    pub name: &'static str,
    pub gyro_rate_hz: u16,
    pub acc_rate_hz: u16,
    pub scale: f32,
    pub acc_1g: u16,
    pub has_overflow_protection: bool,
    pub max_clock_hz: u32,
    pub short_period_us: u32,
}

/// Registerlayout eines Burst-Reads. Die Offsets zählen ab `rx[0]`;
/// `rx[0]` kommt, während die Registeradresse gesendet wird, und ist
/// ohne Bedeutung (beim BMI270 auch `rx[1]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameLayout {
    pub start_reg: u8,
    pub len: usize,
    pub acc_at: usize,
    pub gyro_at: usize,
    pub temp_at: Option<usize>,
    pub big_endian: bool,
}

/// Zerlegter Messwert: Acc und Gyro als Rohwerte, Temperatur in °C,
/// falls der Sensor eine liefert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub acc: [i16; 3],
    pub gyro: [i16; 3],
    pub temp_c: Option<i16>,
}

/// C: src/main/drivers/accgyro/gyro_sync.c:49 (`gyroSetSampleRate`).
/// Die Raten kommen aus der Sensorart; die übrige Kennwerte stehen
/// in den Treiberdateien (`MPU6000_MAX_SPI_CLK_HZ`,
/// `MPU6000_SHORT_THRESHOLD`, `BMI270_MAX_SPI_CLK_HZ`,
/// `ICM426XX_MAX_SPI_CLK_HZ`).
impl ImuKind {
    pub fn info(self) -> ImuInfo {
        match self {
            ImuKind::Mpu6000 => ImuInfo {
                name: "MPU6000",
                gyro_rate_hz: 8000,
                acc_rate_hz: 1000,
                scale: 2000.0 / 32768.0,
                acc_1g: 2048,
                has_overflow_protection: true,
                max_clock_hz: 20_000_000,
                short_period_us: 82,
            },
            ImuKind::Bmi270 => ImuInfo {
                name: "BMI270",
                gyro_rate_hz: 3200,
                acc_rate_hz: 800,
                scale: 2000.0 / 32768.0,
                acc_1g: 2048,
                has_overflow_protection: true,
                max_clock_hz: 10_000_000,
                short_period_us: 0,
            },
            ImuKind::Icm42605 => icm2000_info("ICM42605"),
            ImuKind::Icm42622p => icm2000_info("ICM42622P"),
            ImuKind::Icm42686p => icm2000_info("ICM42686P"),
            ImuKind::Icm42688p => icm2000_info("ICM42688P"),
            ImuKind::Iim42652 => icm2000_info("IIM42652"),
            ImuKind::Iim42653 => ImuInfo {
                name: "IIM42653",
                gyro_rate_hz: 8000,
                acc_rate_hz: 1000,
                scale: 4000.0 / 32768.0,
                acc_1g: 1024,
                has_overflow_protection: true,
                max_clock_hz: 24_000_000,
                short_period_us: 0,
            },
            ImuKind::Mpu6500 => mpu6500_info("MPU6500"),
            ImuKind::Mpu9250 => mpu6500_info("MPU9250"),
            // Schutz vor Überlauf fehlt diesen vier, C: `gyroInitSensor` (gyro_init.c:344)
            ImuKind::Icm20601 => ImuInfo {
                has_overflow_protection: false,
                ..mpu6500_info("ICM20601")
            },
            ImuKind::Icm20602 => ImuInfo {
                has_overflow_protection: false,
                ..mpu6500_info("ICM20602")
            },
            ImuKind::Icm20608g => ImuInfo {
                has_overflow_protection: false,
                ..mpu6500_info("ICM20608G")
            },
            ImuKind::Icm20689 => ImuInfo {
                has_overflow_protection: false,
                max_clock_hz: 8_000_000,
                ..mpu6500_info("ICM20689")
            },
            // Die wirkliche Rate misst `lsm6dso::init`.
            ImuKind::Lsm6dso => ImuInfo {
                gyro_rate_hz: 6664,
                acc_rate_hz: 833,
                ..lsm6_info("LSM6DSO")
            },
            ImuKind::Lsm6dsv16x => lsm6_info("LSM6DSV16X"),
            ImuKind::Lsm6dsv32x => ImuInfo {
                scale: 0.140,
                acc_1g: 1024,
                ..lsm6_info("LSM6DSV32X")
            },
            ImuKind::Lsm6dsk320x => lsm6_info("LSM6DSK320X"),
            ImuKind::Bmi423 => ImuInfo {
                gyro_rate_hz: 6400,
                acc_rate_hz: 800,
                max_clock_hz: 10_000_000,
                ..icm2000_info("BMI423")
            },
            ImuKind::Icm45605 => icm45_info("ICM45605"),
            ImuKind::Icm45686 => icm45_info("ICM45686"),
            ImuKind::Icm56686 => ImuInfo {
                short_period_us: 156,
                ..icm45_info("ICM56686")
            },
            // In C fällt er unter `default`: ohne Schutz vor Überlauf (gyro_init.c:352)
            ImuKind::Icm40609d => ImuInfo {
                has_overflow_protection: false,
                ..icm2000_info("ICM40609D")
            },
        }
    }

    /// Abtastrate des Gyros mit dem eingestellten Hardware-Filter.
    ///
    /// C: src/main/drivers/accgyro/gyro_sync.c:49 (`gyroSetSampleRate`); der BMI270 liefert mit
    /// `GYRO_HARDWARE_LPF_EXPERIMENTAL` ungefilterte 6400 Hz.
    pub fn gyro_rate_hz(self, hardware_lpf: u8) -> u16 {
        if self == ImuKind::Bmi270 && hardware_lpf == 3 {
            6400
        } else {
            self.info().gyro_rate_hz
        }
    }

    /// C: Startregister und Burst-Länge aus den `accgyro_spi_*.c`-Dateien
    /// (`MPU_RA_ACCEL_XOUT_H` 0x3B, `ICM426XX_RA_TEMP_OUT_H` 0x1D,
    /// BMI270-Register 0x0C). Die Reihenfolge der Felder in `rx` ist
    /// die Reihenfolge der Register.
    pub fn layout(self) -> FrameLayout {
        match self {
            ImuKind::Mpu6000
            | ImuKind::Mpu6500
            | ImuKind::Mpu9250
            | ImuKind::Icm20601
            | ImuKind::Icm20602
            | ImuKind::Icm20608g
            | ImuKind::Icm20689 => FrameLayout {
                start_reg: 0x3B,
                len: 15,
                acc_at: 1,
                gyro_at: 9,
                temp_at: Some(7),
                big_endian: true,
            },
            ImuKind::Bmi270 => FrameLayout {
                start_reg: 0x0C,
                len: 14,
                acc_at: 2,
                gyro_at: 8,
                temp_at: None,
                big_endian: false,
            },
            // Gyro vor Beschleunigung ab `OUTX_L_G`
            ImuKind::Lsm6dso | ImuKind::Lsm6dsv16x | ImuKind::Lsm6dsv32x | ImuKind::Lsm6dsk320x => {
                FrameLayout {
                    start_reg: 0x22,
                    len: 13,
                    acc_at: 7,
                    gyro_at: 1,
                    temp_at: None,
                    big_endian: false,
                }
            }
            // Zwei Leerbytes; die Register sind 16 Bit breit, darum folgt Gyro (0x59) direkt
            ImuKind::Bmi423 => FrameLayout {
                start_reg: 0x56,
                len: 15,
                acc_at: 3,
                gyro_at: 9,
                temp_at: None,
                big_endian: false,
            },
            ImuKind::Icm45605 | ImuKind::Icm45686 | ImuKind::Icm56686 => FrameLayout {
                start_reg: 0x00,
                len: 13,
                acc_at: 1,
                gyro_at: 7,
                temp_at: None,
                big_endian: false,
            },
            ImuKind::Icm42605
            | ImuKind::Icm42622p
            | ImuKind::Icm42686p
            | ImuKind::Icm42688p
            | ImuKind::Iim42652
            | ImuKind::Iim42653
            | ImuKind::Icm40609d => FrameLayout {
                start_reg: 0x1D,
                len: 15,
                acc_at: 3,
                gyro_at: 9,
                temp_at: Some(1),
                big_endian: true,
            },
        }
    }

    /// Temperatur in °C = Rohwert * erster + zweiter Wert; `None`: Der Treiber liest keine.
    /// C: `tempScale` und `tempZero` in den Treiberdateien
    pub fn temperature(self) -> Option<(f32, f32)> {
        self.layout().temp_at?;
        Some(match self {
            ImuKind::Icm20689 => (0.003, 25.0),
            ImuKind::Mpu6000
            | ImuKind::Mpu6500
            | ImuKind::Mpu9250
            | ImuKind::Icm20601
            | ImuKind::Icm20602
            | ImuKind::Icm20608g => (1.0 / 340.0, 36.53),
            _ => (1.0 / 132.48, 25.0),
        })
    }

    /// Zerlegt die empfangenen Bytes einer Übertragung. `rx` kürzer als
    /// `layout.len` ergibt `None`. Temperatur wie in den Treiberdateien:
    /// MPU6000 `raw * (1.0 / 340.0) + 36.53`, ICM/IIM
    /// `raw * (1.0 / 132.48) + 25.0`, BMI270 liefert keine Temperatur.
    pub fn decode(self, rx: &[u8]) -> Option<Frame> {
        let layout = self.layout();
        if rx.len() < layout.len {
            return None;
        }
        let acc = [
            read_i16(rx, layout.acc_at, layout.big_endian)?,
            read_i16(rx, layout.acc_at + 2, layout.big_endian)?,
            read_i16(rx, layout.acc_at + 4, layout.big_endian)?,
        ];
        let gyro = [
            read_i16(rx, layout.gyro_at, layout.big_endian)?,
            read_i16(rx, layout.gyro_at + 2, layout.big_endian)?,
            read_i16(rx, layout.gyro_at + 4, layout.big_endian)?,
        ];
        let temp_c = match layout.temp_at {
            Some(at) => {
                let raw = read_i16(rx, at, layout.big_endian)?;
                let (scale, zero) = self.temperature()?;
                Some((raw as f32 * scale + zero) as i16)
            }
            None => None,
        };
        Some(Frame { acc, gyro, temp_c })
    }
}

/// Kennwerte der ICM/IIM-Sensoren mit 2000 °/s (`GYRO_SCALE_2000DPS`),
/// die sich nur im Namen unterscheiden.
fn icm2000_info(name: &'static str) -> ImuInfo {
    ImuInfo {
        name,
        gyro_rate_hz: 8000,
        acc_rate_hz: 1000,
        scale: 2000.0 / 32768.0,
        acc_1g: 2048,
        has_overflow_protection: true,
        max_clock_hz: 24_000_000,
        short_period_us: 0,
    }
}

/// Kennwerte der Familie MPU6500, bei ICM-20601 im Bereich 2000 °/s.
fn mpu6500_info(name: &'static str) -> ImuInfo {
    ImuInfo {
        max_clock_hz: 20_000_000,
        ..icm2000_info(name)
    }
}

/// Kennwerte der LSM6-Sensoren mit 70 m°/s je Rohwert.
fn lsm6_info(name: &'static str) -> ImuInfo {
    ImuInfo {
        scale: 0.070,
        max_clock_hz: 10_000_000,
        ..icm2000_info(name)
    }
}

/// Kennwerte von ICM-456xx und ICM-56686.
fn icm45_info(name: &'static str) -> ImuInfo {
    ImuInfo {
        gyro_rate_hz: 6400,
        acc_rate_hz: 1600,
        ..icm2000_info(name)
    }
}

/// Liest einen `i16` ab `at` in der angegebenen Bytefolge.
/// Gibt `None`, wenn die Bytes fehlen.
fn read_i16(rx: &[u8], at: usize, big_endian: bool) -> Option<i16> {
    let first = rx.get(at)?;
    let second = rx.get(at + 1)?;
    let value = if big_endian {
        ((*first as u16) << 8) | (*second as u16)
    } else {
        ((*second as u16) << 8) | (*first as u16)
    };
    Some(value as i16)
}

/// C: src/main/sensors/gyro_init.c:814 (`gyroSetTargetLooptime`).
/// (Abtastzeit, Zykluszeit der Regelung) in µs, getrennt mit `f32`
/// gerechnet und abgeschnitten, beide aus der Rate. Rate 0 → `(0, 0)`;
/// Teiler 0 zählt wie 1.
pub fn looptimes(gyro_rate_hz: u16, pid_denom: u8) -> (u32, u32) {
    if gyro_rate_hz == 0 {
        return (0, 0);
    }
    let denom = if pid_denom == 0 { 1 } else { pid_denom };
    let sample = 1_000_000.0f32 / gyro_rate_hz as f32;
    let target = denom as f32 * 1_000_000.0f32 / gyro_rate_hz as f32;
    (sample as u32, target as u32)
}
