// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/gyro_sync.c,
// src/main/sensors/gyro_init.c, src/main/drivers/accgyro/accgyro_spi_mpu6000.c,
// src/main/drivers/accgyro/accgyro_spi_icm426xx.c und
// src/main/drivers/accgyro/accgyro_spi_bmi270.c

use bf_drivers::imu::{looptimes, FrameLayout, ImuInfo, ImuKind};

fn check_info(kind: ImuKind, expected: ImuInfo) {
    assert_eq!(kind.info(), expected, "{kind:?}");
}

#[test]
fn info_table() {
    check_info(
        ImuKind::Mpu6000,
        ImuInfo {
            name: "MPU6000",
            gyro_rate_hz: 8000,
            acc_rate_hz: 1000,
            scale: 2000.0 / 32768.0,
            acc_1g: 2048,
            has_overflow_protection: true,
            max_clock_hz: 20_000_000,
            short_period_us: 82,
        },
    );
    check_info(
        ImuKind::Bmi270,
        ImuInfo {
            name: "BMI270",
            gyro_rate_hz: 3200,
            acc_rate_hz: 800,
            scale: 2000.0 / 32768.0,
            acc_1g: 2048,
            has_overflow_protection: true,
            max_clock_hz: 10_000_000,
            short_period_us: 0,
        },
    );
    for (kind, name) in [
        (ImuKind::Icm42605, "ICM42605"),
        (ImuKind::Icm42622p, "ICM42622P"),
        (ImuKind::Icm42686p, "ICM42686P"),
        (ImuKind::Icm42688p, "ICM42688P"),
        (ImuKind::Iim42652, "IIM42652"),
    ] {
        check_info(
            kind,
            ImuInfo {
                name,
                gyro_rate_hz: 8000,
                acc_rate_hz: 1000,
                scale: 2000.0 / 32768.0,
                acc_1g: 2048,
                has_overflow_protection: true,
                max_clock_hz: 24_000_000,
                short_period_us: 0,
            },
        );
    }
    check_info(
        ImuKind::Iim42653,
        ImuInfo {
            name: "IIM42653",
            gyro_rate_hz: 8000,
            acc_rate_hz: 1000,
            scale: 4000.0 / 32768.0,
            acc_1g: 1024,
            has_overflow_protection: true,
            max_clock_hz: 24_000_000,
            short_period_us: 0,
        },
    );
}

#[test]
fn layout_table() {
    assert_eq!(
        ImuKind::Mpu6000.layout(),
        FrameLayout {
            start_reg: 0x3B,
            len: 15,
            acc_at: 1,
            gyro_at: 9,
            temp_at: Some(7),
            big_endian: true,
        }
    );
    assert_eq!(
        ImuKind::Bmi270.layout(),
        FrameLayout {
            start_reg: 0x0C,
            len: 14,
            acc_at: 2,
            gyro_at: 8,
            temp_at: None,
            big_endian: false,
        }
    );
    for kind in [
        ImuKind::Icm42605,
        ImuKind::Icm42622p,
        ImuKind::Icm42686p,
        ImuKind::Icm42688p,
        ImuKind::Iim42652,
        ImuKind::Iim42653,
    ] {
        assert_eq!(
            kind.layout(),
            FrameLayout {
                start_reg: 0x1D,
                len: 15,
                acc_at: 3,
                gyro_at: 9,
                temp_at: Some(1),
                big_endian: true,
            },
            "{kind:?}"
        );
    }
}

/// Muster `rx[i] = i`: prüft jeden Offset und beide Bytefolgen.
#[test]
fn decode_index_pattern() {
    let rx: Vec<u8> = (0..15).map(|i| i as u8).collect();

    let mpu = ImuKind::Mpu6000.decode(&rx).expect("MPU6000 frame");
    assert_eq!(mpu.acc, [258, 772, 1286]);
    assert_eq!(mpu.gyro, [2314, 2828, 3342]);
    // raw = (7 << 8) | 8 = 1800: 1800 * (1.0/340.0) + 36.53 = 41.82… → 41
    assert_eq!(mpu.temp_c, Some(41));

    let icm = ImuKind::Icm42605.decode(&rx).expect("ICM42605 frame");
    assert_eq!(icm.acc, [772, 1286, 1800]);
    assert_eq!(icm.gyro, [2314, 2828, 3342]);
    // raw = (1 << 8) | 2 = 258: 258 * (1.0/132.48) + 25.0 = 26.94… → 26
    assert_eq!(icm.temp_c, Some(26));

    let bmi = ImuKind::Bmi270.decode(&rx[..14]).expect("BMI270 frame");
    assert_eq!(bmi.acc, [770, 1284, 1798]);
    assert_eq!(bmi.gyro, [2312, 2826, 3340]);
    assert_eq!(bmi.temp_c, None);
}

#[test]
fn decode_negative_values() {
    // Big-endian: 0xFF 0xFF → -1, 0x80 0x00 → -32768, 0xFF 0x00 → -256.
    let mut rx = [0u8; 15];
    rx[1] = 0xFF;
    rx[2] = 0xFF;
    rx[3] = 0x80;
    rx[4] = 0x00;
    rx[9] = 0xFF;
    rx[10] = 0x00;
    let frame = ImuKind::Mpu6000.decode(&rx).expect("MPU6000 frame");
    assert_eq!(frame.acc[0], -1);
    assert_eq!(frame.acc[1], -32768);
    assert_eq!(frame.gyro[0], -256);

    // Little-endian: 0xFF 0xFF → -1, 0x00 0x80 → -32768, 0x00 0xFF → -256.
    let mut rx = [0u8; 14];
    rx[2] = 0xFF;
    rx[3] = 0xFF;
    rx[4] = 0x00;
    rx[5] = 0x80;
    rx[8] = 0x00;
    rx[9] = 0xFF;
    let frame = ImuKind::Bmi270.decode(&rx).expect("BMI270 frame");
    assert_eq!(frame.acc[0], -1);
    assert_eq!(frame.acc[1], -32768);
    assert_eq!(frame.gyro[0], -256);
}

#[test]
fn decode_temperature() {
    // raw 0: MPU6000 → 36.53 → 36, ICM/IIM → 25.0 → 25.
    let rx = [0u8; 15];
    assert_eq!(
        ImuKind::Mpu6000.decode(&rx).expect("MPU6000 frame").temp_c,
        Some(36)
    );
    assert_eq!(
        ImuKind::Iim42653
            .decode(&rx)
            .expect("IIM42653 frame")
            .temp_c,
        Some(25)
    );

    // Negativ: raw -32768 → MPU6000 -59.81… → -59, ICM -222.3… → -222.
    let mut rx = [0u8; 15];
    rx[7] = 0x80;
    assert_eq!(
        ImuKind::Mpu6000.decode(&rx).expect("MPU6000 frame").temp_c,
        Some(-59)
    );
    rx[1] = 0x80;
    assert_eq!(
        ImuKind::Icm42688p
            .decode(&rx)
            .expect("ICM42688P frame")
            .temp_c,
        Some(-222)
    );

    // ICM raw -1: 25 - 1/132.48 = 24.99… → 24 (Abschnitt, kein Runden).
    let mut rx = [0u8; 15];
    rx[1] = 0xFF;
    rx[2] = 0xFF;
    assert_eq!(
        ImuKind::Icm42622p
            .decode(&rx)
            .expect("ICM42622P frame")
            .temp_c,
        Some(24)
    );
}

#[test]
fn decode_too_short() {
    assert_eq!(ImuKind::Mpu6000.decode(&[]), None);
    assert_eq!(ImuKind::Mpu6000.decode(&[0u8; 14]), None);
    assert_eq!(ImuKind::Bmi270.decode(&[0u8; 13]), None);
    assert_eq!(ImuKind::Icm42605.decode(&[0u8; 14]), None);
    // Genau `len` und mehr: decodiert.
    assert!(ImuKind::Mpu6000.decode(&[0u8; 15]).is_some());
    assert!(ImuKind::Bmi270.decode(&[0u8; 16]).is_some());
}

#[test]
fn looptimes_examples() {
    assert_eq!(looptimes(8000, 2), (125, 250));
    assert_eq!(looptimes(3200, 1), (312, 312));
    assert_eq!(looptimes(3200, 2), (312, 625));
    assert_eq!(looptimes(6664, 1), (150, 150));
    assert_eq!(looptimes(0, 2), (0, 0));
    assert_eq!(looptimes(0, 0), (0, 0));
    // Teiler 0 zählt wie 1.
    assert_eq!(looptimes(8000, 0), (125, 125));
}
