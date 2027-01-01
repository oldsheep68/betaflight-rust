// SPDX-License-Identifier: GPL-3.0-or-later
// T-990-1: MSP-Flugnachrichten und Flugzustandsbits gegen das C-Original
// (REQ-MSP-011).
//
// `mspProcessOutCommand` ist `static` in msp.c und über das Orakel nicht
// direkt aufrufbar; auch der serielle Weg über `fc.serial_rx`/`fc.task`
// ("SERIAL") scheitert daran, dass die MSP-UART-Konfiguration des
// Test-Boards keinen freien Port für MSP übrig lässt (UART1 trägt CRSF).
// Daher setzt der Test die Antwort aus den C-Variablen nach dem
// Quelltext in `msp.c` zusammen (Vorgabe der Aufgabe): Die C-Seite
// liefert die Rohwerte und die aufruferseitigen Verarbeitungen
// (`getBatteryVoltage`, `gyroRateDps`, `motorConvertToExternal`,
// `getRssi` usw.), der Test setzt die erwarteten Bytes nach den
// `sbufWrite*`-Zeilen des C-Codes zusammen und vergleicht mit
// `flight::reply`.

use bf_common::sbuf::Writer;
use bf_config::gen_pg::PG_META;
use bf_config::pg::Config;
use bf_msp::flight::{
    pack_modes, reply, EscView, FlightView, MSP_ANALOG, MSP_ATTITUDE, MSP_BATTERY_STATE, MSP_MOTOR,
    MSP_RAW_IMU, MSP_RC,
};
use bf_oracle_fc::{flight::test_config, Fc};

/// xorshift32 wie `bf_oracle::Rng` (bf-oracle ist keine Dev-Abhängigkeit
/// von bf-msp, darum steht die Folge hier).
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        let frac = self.next_u32() as f32 / 4294967296.0;
        lo + frac * (hi - lo)
    }

    fn i16_range(&mut self, lo: i16, hi: i16) -> i16 {
        lo + (self.next_u32() % ((hi - lo) as u32 + 1)) as i16
    }

    fn u16_range(&mut self, lo: u16, hi: u16) -> u16 {
        lo + (self.next_u32() % ((hi - lo) as u32 + 1)) as u16
    }

    fn i32_range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next_u32() % ((hi - lo) as u32 + 1)) as i32
    }
}

/// C: `constrain(int, int, int)` (maths.h:175).
fn constrain(amt: i32, low: i32, high: i32) -> i32 {
    amt.clamp(low, high)
}

/// Zustand, aus dem sowohl die erwarteten Bytes als auch die
/// `FlightView` gebaut werden. Die verarbeiteten Werte (`motors_ext`,
/// `gyro_dps`, `cells`, `vbat`, `amperage`, `mah`, `rssi`,
/// `battery_state`) liest der Test über die C-Funktionen zurück —
/// genau das, was der Aufrufer in die `FlightView` übernehmen würde.
struct CState {
    quaternion: [f32; 4],
    quaternion_reply: Vec<u8>,
    attitude: [i16; 3],
    rc_data: [f32; 18],
    channel_count: u8,
    acc: [f32; 3],
    motors_ext: [u16; 8],
    gyro_dps: [i16; 3],
    cells: u8,
    vbat: u16,
    amperage: i32,
    mah: i32,
    rssi: u16,
    battery_state: u8,
    flight_modes: u16,
    boxes: u64,
    armed: bool,
    arming_disable: u32,
}

/// Schreibt Zufallswerte in die C-Variablen und liest die von C
/// verarbeiteten Werte zurück.
fn set_random_state(fc: &Fc, rng: &mut Rng) -> CState {
    // Lage: Roll, Nick, Gier in 0,1°.
    let attitude = [
        rng.i16_range(-1800, 1800),
        rng.i16_range(-1800, 1800),
        rng.i16_range(-3600, 3600),
    ];
    fc.write::<[i16; 3]>("attitude", attitude);

    // Knüppel: rcData in -1..1.
    let mut rc_data = [0.0f32; 18];
    for v in rc_data.iter_mut() {
        *v = rng.f32_range(-1.0, 1.0);
    }
    fc.write::<[f32; 18]>("rcData", rc_data);
    let channel_count = 18u8;

    // Motoren: Rohwerte, motorConvertToExternal rechnet sie um.
    let mut motor = [0.0f32; 8];
    for v in motor.iter_mut() {
        *v = rng.f32_range(0.0, 2000.0);
    }
    fc.write::<[f32; 8]>("motor", motor);

    // Beschleunigung und Gyro über die Feld-Schnittstelle.
    let mut acc = [0.0f32; 3];
    for (i, v) in acc.iter_mut().enumerate() {
        *v = rng.f32_range(-20.0, 20.0);
        fc.set_field(&format!("acc.accADC.v[{i}]"), f64::from(*v));
    }
    let mut gyro_adc = [0.0f32; 3];
    for (i, v) in gyro_adc.iter_mut().enumerate() {
        *v = rng.f32_range(-2000.0, 2000.0);
        fc.set_field(&format!("gyro.gyroADCf[{i}]"), f64::from(*v));
    }

    // Batterie: voltageMeter.displayFiltered (Offset 0), currentMeter.
    let vbat = rng.u16_range(0, 2500);
    fc.write::<u16>("battery.c:voltageMeter", vbat);
    let cells = (rng.next_u32() % 8) as u8;
    fc.write::<u8>("battery.c:batteryCellCount", cells);
    let amperage = rng.i32_range(-40000, 40000);
    let mah = rng.i32_range(-1000, 5000);
    // `currentMeter_t`: amperage (i32) Offset 0, amperageLatest Offset 4,
    // mAhDrawn Offset 8.
    let mut cm = [0u8; 12];
    cm[0..4].copy_from_slice(&amperage.to_le_bytes());
    cm[8..12].copy_from_slice(&mah.to_le_bytes());
    fc.write::<[u8; 12]>("battery.c:currentMeter", cm);
    let battery_state = (rng.next_u32() % 5) as u8;
    fc.write::<u8>("battery.c:batteryState", battery_state);

    // RSSI: roher Wert, getRssi() skaliert ihn.
    let rssi_raw = rng.u16_range(0, 1023);
    fc.write::<u16>("rx.c:rssi", rssi_raw);

    // Flugzustand.
    let flight_modes = rng.next_u32() as u16;
    fc.write::<u16>("flightModeFlags", flight_modes);
    let boxes = u64::from(rng.next_u32()) | (u64::from(rng.next_u32()) << 32);
    fc.write::<u64>("rcModeActivationMask", boxes);
    let arming_flags = rng.next_u32() as u8;
    fc.write::<u8>("armingFlags", arming_flags);

    // Lage als Quaternion; Werte über 1 gibt es in C nicht.
    let mut quaternion = [0f32; 4];
    for v in quaternion.iter_mut() {
        *v = rng.next_u32() as f32 / u32::MAX as f32 * 2.0 - 1.0;
    }
    fc.write::<[f32; 4]>("imuAttitudeQuaternion", quaternion);

    // Jetzt die von C verarbeiteten Werte zurücklesen — genau das, was
    // der Aufrufer in die FlightView übernehmen würde.
    let gyro_rate_dps = unsafe { fc.func::<extern "C" fn(i32) -> i16>("gyroRateDps") };
    let mut gyro_dps = [0i16; 3];
    for (i, v) in gyro_dps.iter_mut().enumerate() {
        *v = gyro_rate_dps(i as i32);
    }

    let get_battery_voltage = unsafe { fc.func::<extern "C" fn() -> u16>("getBatteryVoltage") };
    let get_amperage = unsafe { fc.func::<extern "C" fn() -> i32>("getAmperage") };
    let get_mah_drawn = unsafe { fc.func::<extern "C" fn() -> i32>("getMAhDrawn") };
    let get_rssi = unsafe { fc.func::<extern "C" fn() -> u16>("getRssi") };
    let get_cell_count = unsafe { fc.func::<extern "C" fn() -> u8>("getBatteryCellCount") };
    let get_battery_state = unsafe { fc.func::<extern "C" fn() -> u8>("getBatteryState") };
    let get_arming_disable = unsafe { fc.func::<extern "C" fn() -> u32>("getArmingDisableFlags") };
    let motor_convert = unsafe { fc.func::<extern "C" fn(f32) -> u16>("motorConvertToExternal") };

    let mut motors_ext = [0u16; 8];
    for (i, v) in motors_ext.iter_mut().enumerate() {
        *v = motor_convert(motor[i]);
    }

    CState {
        attitude,
        quaternion,
        quaternion_reply: fc.msp(167, &[]).1,
        rc_data,
        channel_count,
        acc,
        motors_ext,
        gyro_dps,
        cells: get_cell_count(),
        vbat: get_battery_voltage(),
        amperage: get_amperage(),
        mah: get_mah_drawn(),
        rssi: get_rssi(),
        battery_state: get_battery_state(),
        flight_modes,
        boxes,
        armed: arming_flags & 1 != 0,
        arming_disable: get_arming_disable(),
    }
}

/// Füllt die `FlightView` aus dem C-Zustand — das, was der Aufrufer
/// in der Firmware tun würde.
fn fill_view(st: &CState) -> FlightView {
    let mut rc_us = [0u16; 18];
    for (i, v) in rc_us.iter_mut().enumerate() {
        // C: `rcNormToUs(rcGetChannel(i))` = rcData[i] * 500.0f + 1500.0f,
        // dann implizite Konvertierung zu uint16_t in sbufWriteU16.
        let us = st.rc_data[i] * 500.0 + 1500.0;
        *v = us as i32 as u16;
    }
    FlightView {
        attitude: st.attitude,
        quaternion: st.quaternion,
        rc_us,
        channels: st.channel_count,
        motors: st.motors_ext,
        acc: st.acc,
        gyro_dps: st.gyro_dps,
        cells: st.cells,
        vbat: st.vbat,
        amperage: st.amperage,
        mah: st.mah,
        rssi: st.rssi,
        battery_state: st.battery_state,
        flight_modes: st.flight_modes,
        boxes: st.boxes,
        armed: st.armed,
        arming_disable: st.arming_disable,
        ..FlightView::default()
    }
}

/// Baut die erwarteten Bytes für `MSP_RAW_IMU` nach msp.c:1250.
fn expected_raw_imu(st: &CState) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..3 {
        // `sbufWriteU16(dst, lrintf(acc.accADC.v[i]))`
        let v = libm::rintf(st.acc[i]) as i32;
        out.extend_from_slice(&(v as u16).to_le_bytes());
    }
    for i in 0..3 {
        // `sbufWriteU16(dst, gyroRateDps(i))`
        out.extend_from_slice(&(st.gyro_dps[i] as u16).to_le_bytes());
    }
    for _ in 0..3 {
        // `USE_MAG` nicht definiert: `sbufWriteU16(dst, 0)`
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

/// Baut die erwarteten Bytes für `MSP_MOTOR` nach msp.c:1303.
fn expected_motor(st: &CState) -> Vec<u8> {
    let mut out = Vec::new();
    for v in st.motors_ext {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Baut die erwarteten Bytes für `MSP_RC` nach msp.c:1422.
fn expected_rc(st: &CState) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..st.channel_count as usize {
        // `sbufWriteU16(dst, rcNormToUs(rcGetChannel(i)))`
        let us = st.rc_data[i] * 500.0 + 1500.0;
        out.extend_from_slice(&(us as i32 as u16).to_le_bytes());
    }
    out
}

/// Baut die erwarteten Bytes für `MSP_ATTITUDE` nach msp.c:1426.
fn expected_attitude(st: &CState) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(st.attitude[0] as u16).to_le_bytes());
    out.extend_from_slice(&(st.attitude[1] as u16).to_le_bytes());
    // `DECIDEGREES_TO_DEGREES(attitude.values.yaw)` = yaw / 10
    out.extend_from_slice(&((st.attitude[2] / 10) as u16).to_le_bytes());
    out
}

/// C: `getLegacyBatteryVoltage()` = `(vbat + 5) / 10` als uint16_t.
fn legacy_battery_voltage(vbat: u16) -> u16 {
    ((vbat as i32 + 5) / 10) as u16
}

/// Baut die erwarteten Bytes für `MSP_ANALOG` nach msp.c:850.
fn expected_analog(st: &CState) -> Vec<u8> {
    let mut out = Vec::new();
    // `(uint8_t)constrain(getLegacyBatteryVoltage(), 0, 255)`
    let legacy = legacy_battery_voltage(st.vbat);
    out.push(constrain(i32::from(legacy), 0, 255) as u8);
    // `(uint16_t)constrain(getMAhDrawn(), 0, 0xFFFF)`
    out.extend_from_slice(&(constrain(st.mah, 0, 0xFFFF) as u16).to_le_bytes());
    // `getRssi()`
    out.extend_from_slice(&st.rssi.to_le_bytes());
    // `(int16_t)constrain(getAmperage(), -0x8000, 0x7FFF)`
    let amp = constrain(st.amperage, -0x8000, 0x7FFF) as i16;
    out.extend_from_slice(&(amp as u16).to_le_bytes());
    // `getBatteryVoltage()`
    out.extend_from_slice(&st.vbat.to_le_bytes());
    out
}

/// Baut die erwarteten Bytes für `MSP_BATTERY_STATE` nach msp.c:882.
fn expected_battery_state(st: &CState, cfg: &Config) -> Vec<u8> {
    let mut out = Vec::new();
    // `(uint8_t)constrain(getBatteryCellCount(), 0, 255)`
    out.push(constrain(i32::from(st.cells), 0, 255) as u8);
    // `currentBatteryProfile->batteryCapacity` — aus der Konfiguration.
    let profile = match bf_config::pg::find(18) {
        Some(i) => cfg.u8_at(i, 16) as usize,
        None => 0,
    };
    let capacity = match bf_config::pg::find(561) {
        Some(i) => cfg.u16_at(i, profile * 22 + 8),
        None => 0,
    };
    out.extend_from_slice(&capacity.to_le_bytes());
    // `(uint8_t)constrain(getLegacyBatteryVoltage(), 0, 255)`
    let legacy = legacy_battery_voltage(st.vbat);
    out.push(constrain(i32::from(legacy), 0, 255) as u8);
    // `(uint16_t)constrain(getMAhDrawn(), 0, 0xFFFF)`
    out.extend_from_slice(&(constrain(st.mah, 0, 0xFFFF) as u16).to_le_bytes());
    // `(int16_t)constrain(getAmperage(), -0x8000, 0x7FFF)`
    let amp = constrain(st.amperage, -0x8000, 0x7FFF) as i16;
    out.extend_from_slice(&(amp as u16).to_le_bytes());
    // `(uint8_t)getBatteryState()`
    out.push(st.battery_state);
    // `getBatteryVoltage()`
    out.extend_from_slice(&st.vbat.to_le_bytes());
    out
}

#[test]
fn six_messages_and_mode_bits_match_c() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    // Konfiguration aus C zurücklesen: C prüft und ändert sie beim
    // Laden. Gruppen, die C nicht oder in anderer Länge hat, bleiben
    // unverändert.
    for (i, meta) in PG_META.iter().enumerate() {
        if let Some(bytes) = fc.pg(meta.pgn) {
            if bytes.len() == cfg.bytes(i).len() {
                cfg.bytes_mut(i).copy_from_slice(&bytes);
            }
        }
    }

    let mut rng = Rng::new(1);

    // Aktive Box-IDs aus dem C-Code lesen.
    let active_box_id_get = unsafe { fc.func::<extern "C" fn(i32) -> bool>("activeBoxIdGet") };
    let get_box_id_state = unsafe { fc.func::<extern "C" fn(i32) -> bool>("getBoxIdState") };
    let mut active_ids = Vec::new();
    for box_id in 0..51i32 {
        if active_box_id_get(box_id) {
            active_ids.push(box_id as u8);
        }
    }

    // Zähler, um sicherzustellen, dass alle Zweige vorkommen.
    let mut nonzero_attitude = 0;
    let mut nonzero_motors = 0;
    let mut nonzero_battery = 0;
    let mut boxes_set = 0;

    for state in 0..300 {
        let st = set_random_state(&fc, &mut rng);
        let view = fill_view(&st);

        if st.attitude.iter().any(|&v| v != 0) {
            nonzero_attitude += 1;
        }
        if st.motors_ext.iter().any(|&v| v != 0) {
            nonzero_motors += 1;
        }
        if st.vbat != 0 || st.amperage != 0 || st.mah != 0 {
            nonzero_battery += 1;
        }
        if st.boxes != 0 {
            boxes_set += 1;
        }

        let cases: &[(u16, Vec<u8>)] = &[
            (MSP_RAW_IMU, expected_raw_imu(&st)),
            (167, st.quaternion_reply.clone()),
            (MSP_MOTOR, expected_motor(&st)),
            (MSP_RC, expected_rc(&st)),
            (MSP_ATTITUDE, expected_attitude(&st)),
            (MSP_ANALOG, expected_analog(&st)),
            (MSP_BATTERY_STATE, expected_battery_state(&st, &cfg)),
        ];

        for (cmd, expected) in cases {
            let mut buf = [0u8; 512];
            let mut w = Writer::new(&mut buf);
            assert!(
                reply(*cmd, &view, &cfg, &mut w),
                "cmd {cmd} bei Zustand {state} nicht beantwortet"
            );
            assert_eq!(
                w.as_slice(),
                expected.as_slice(),
                "cmd {cmd} bei Zustand {state}"
            );
        }

        // Flugzustandsbits: `pack_modes` gegen das echte C-`getBoxIdState`
        // (msp_box.c:406) in der Reihenfolge von `packFlightModeFlags`
        // (msp_box.c:428).
        let mut expected_modes = 0u64;
        for (idx, &box_id) in active_ids.iter().enumerate() {
            if idx >= 64 {
                break;
            }
            if get_box_id_state(i32::from(box_id)) {
                expected_modes |= 1u64 << idx;
            }
        }
        let actual_modes = pack_modes(&view, &active_ids);
        assert_eq!(
            actual_modes, expected_modes,
            "pack_modes bei Zustand {state}"
        );
    }

    assert!(nonzero_attitude > 0, "attitude nie ungleich 0");
    assert!(nonzero_motors > 0, "motors nie ungleich 0");
    assert!(nonzero_battery > 0, "battery nie ungleich 0");
    assert!(boxes_set > 0, "boxes nie gesetzt");
    assert!(!active_ids.is_empty(), "keine aktiven Box-IDs");
}

#[test]
fn unknown_command_is_not_answered() {
    let cfg = Config::new();
    let view = FlightView::default();
    let mut buf = [0u8; 64];
    let mut w = Writer::new(&mut buf);
    assert!(!reply(999, &view, &cfg, &mut w));
    assert!(w.as_slice().is_empty());
}

#[test]
fn idle_view_produces_zero_bytes() {
    // Ruhezustand: Alle Werte 0, wie `App::new()` sie vorgibt.
    let cfg = Config::new();
    let view = FlightView::default();

    let mut buf = [0u8; 512];
    let mut w = Writer::new(&mut buf);
    assert!(reply(MSP_RAW_IMU, &view, &cfg, &mut w));
    // 3 x acc (0), 3 x gyro (0), 3 x mag (0) = 18 Byte Null.
    assert_eq!(w.as_slice(), &[0u8; 18]);

    let mut buf = [0u8; 512];
    let mut w = Writer::new(&mut buf);
    assert!(reply(MSP_MOTOR, &view, &cfg, &mut w));
    assert_eq!(w.as_slice(), &[0u8; 16]);

    let mut buf = [0u8; 512];
    let mut w = Writer::new(&mut buf);
    assert!(reply(MSP_ATTITUDE, &view, &cfg, &mut w));
    assert_eq!(w.as_slice(), &[0u8; 6]);

    let mut buf = [0u8; 512];
    let mut w = Writer::new(&mut buf);
    assert!(reply(MSP_ANALOG, &view, &cfg, &mut w));
    // legacy=(0+5)/10=0, mah=0, rssi=0, amperage=0, vbat=0
    assert_eq!(w.as_slice(), &[0u8; 9]);
}

#[test]
fn pack_modes_empty_active_set() {
    let view = FlightView {
        boxes: u64::MAX,
        ..FlightView::default()
    };
    assert_eq!(pack_modes(&view, &[]), 0);
}

#[test]
fn pack_modes_sparse_active_set() {
    // Nur Box-IDs 0, 5 und 50 sind aktiv. Box 0 (BOXARM) liest
    // `armed`, Box 5 (BOXHEADFREE) liest `flight_modes` Bit 6,
    // Box 50 (BOXLAUNCH) liest `boxes` Bit 50.
    let view = FlightView {
        armed: true,
        boxes: 1u64 << 50,
        ..FlightView::default()
    };
    // Aktive IDs in Reihenfolge: [0, 5, 50].
    // Index 0 -> Box 0 (armed=true) -> Bit 0
    // Index 1 -> Box 5 (flight_modes Bit 6 = 0) -> Bit 1 nicht
    // Index 2 -> Box 50 (boxes Bit 50 = 1) -> Bit 2
    assert_eq!(pack_modes(&view, &[0, 5, 50]), 0b101);
}

/// Startet einen Befehl und liefert die Antwortbytes.
/// Ein `false` von `reply` ist hier ein Testfehler.
fn run(cmd: u16, v: &FlightView, cfg: &Config) -> Vec<u8> {
    let mut buf = [0u8; 512];
    let mut w = Writer::new(&mut buf);
    assert!(reply(cmd, v, cfg, &mut w), "cmd {cmd} nicht beantwortet");
    w.as_slice().to_vec()
}

/// Konfiguration mit bekannter Batteriekapazitaet: `profile` steht in
/// systemConfig (PG 18, Offset 16 = `activeBatteryProfile`), `capacity`
/// an Offset 8 des 22 Byte grossen Profils in batteryProfiles (PG 561,
/// `batteryCapacity`). Vertrag aus src/main/config/config.h und
/// src/main/sensors/battery.h, gegen das C-Orakel geprueft (siehe
/// `battery_capacity_follows_active_profile_c`).
fn config_with_capacity(profile: u8, capacity: u16) -> Config {
    let mut cfg = Config::new();
    let idx_sys = bf_config::pg::find(18).expect("PG systemConfig (18)");
    let idx_bat = bf_config::pg::find(561).expect("PG batteryProfiles (561)");
    cfg.bytes_mut(idx_sys)[16] = profile;
    let off = profile as usize * 22 + 8;
    cfg.bytes_mut(idx_bat)[off] = capacity as u8;
    cfg.bytes_mut(idx_bat)[off + 1] = (capacity >> 8) as u8;
    cfg
}

/// Befehlsnummern nach src/main/msp/msp_protocol.h (Vorgabe der Aufgabe).
#[test]
fn command_numbers_match_msp_protocol() {
    assert_eq!(MSP_RAW_IMU, 102);
    assert_eq!(MSP_MOTOR, 104);
    assert_eq!(MSP_RC, 105);
    assert_eq!(MSP_ATTITUDE, 108);
    assert_eq!(MSP_ANALOG, 110);
    assert_eq!(MSP_BATTERY_STATE, 130);
}

/// Fremde Befehle — auch die Nachbarnummern der Flugbefehle — dürfen
/// nicht beantwortet werden und kein Byte schreiben.
#[test]
fn foreign_commands_are_not_answered() {
    let cfg = Config::new();
    let view = FlightView::default();
    for cmd in [101u16, 103, 106, 107, 109, 111, 131, 999] {
        let mut buf = [0u8; 64];
        let mut w = Writer::new(&mut buf);
        assert!(!reply(cmd, &view, &cfg, &mut w), "cmd {cmd} beantwortet");
        assert!(w.as_slice().is_empty(), "cmd {cmd} schreibt Bytes");
    }
}

/// (vbat, mah, rssi, amperage) mit den erwarteten MSP_ANALOG-Bytes.
type AnalogCase = ((u16, i32, u16, i32), [u8; 9]);

/// (cells, vbat, mah, amperage, battery_state) mit den erwarteten
/// MSP_BATTERY_STATE-Bytes.
type BatteryCase = ((u8, u16, i32, i32, u8), [u8; 11]);

/// Grenzwerte von MSP_ANALOG (msp.c:850), von Hand nach dem C-Quelltext
/// gerechnet: legacy = (vbat + 5) / 10 auf 0..255 begrenzt,
/// mah auf 0..0xFFFF, amperage auf -0x8000..0x7FFF (als u16 abgeschnitten).
/// Layout: [legacy, mah(2), rssi(2), amperage(2), vbat(2)].
#[test]
fn analog_boundary_values() {
    let cfg = Config::new();
    let cases: &[AnalogCase] = &[
        (
            (0, 0, 0, 0),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        ),
        // legacy = 0 fuer vbat 0..=4, 1 ab vbat 5
        (
            (4, 0, 0, 0),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00],
        ),
        (
            (5, 0, 0, 0),
            [0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00],
        ),
        // legacy = 255 ab vbat 2550; darueber bleibt es bei 255
        (
            (2550, 0, 0, 0),
            [0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF6, 0x09],
        ),
        (
            (2555, 0, 0, 0),
            [0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFB, 0x09],
        ),
        (
            (65535, 0, 0, 0),
            [0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF],
        ),
        // mah auf 0..0xFFFF begrenzt
        (
            (0, -1, 0, 0),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        ),
        (
            (0, 65534, 0, 0),
            [0x00, 0xFE, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        ),
        (
            (0, 65535, 0, 0),
            [0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        ),
        (
            (0, 65536, 0, 0),
            [0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        ),
        (
            (0, 100000, 0, 0),
            [0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        ),
        // rssi unveraendert
        (
            (0, 0, 1023, 0),
            [0x00, 0x00, 0x00, 0xFF, 0x03, 0x00, 0x00, 0x00, 0x00],
        ),
        (
            (0, 0, 65535, 0),
            [0x00, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00],
        ),
        // amperage auf -0x8000..0x7FFF begrenzt, als u16 abgeschnitten
        (
            (0, 0, 0, -40000),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00],
        ),
        (
            (0, 0, 0, -32769),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00],
        ),
        (
            (0, 0, 0, -32768),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00],
        ),
        (
            (0, 0, 0, -1),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00],
        ),
        (
            (0, 0, 0, 32767),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x7F, 0x00, 0x00],
        ),
        (
            (0, 0, 0, 32768),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x7F, 0x00, 0x00],
        ),
        (
            (0, 0, 0, 40000),
            [0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x7F, 0x00, 0x00],
        ),
    ];
    for (vals, expected) in cases {
        let (vbat, mah, rssi, amperage) = *vals;
        let view = FlightView {
            vbat,
            mah,
            rssi,
            amperage,
            ..FlightView::default()
        };
        assert_eq!(
            run(MSP_ANALOG, &view, &cfg),
            expected.to_vec(),
            "analog {vals:?}"
        );
    }
}

/// Grenzwerte von MSP_BATTERY_STATE (msp.c:882) mit fester Kapazitaet
/// 0x1234 aus Profil 0. Layout: [cells, capacity(2), legacy, mah(2),
/// amperage(2), state, vbat(2)].
#[test]
fn battery_state_boundary_values() {
    // Ruhezustand mit leerer Konfiguration: Kapazitaet 0, alles 0.
    assert_eq!(
        run(MSP_BATTERY_STATE, &FlightView::default(), &Config::new()),
        vec![0u8; 11]
    );

    let cfg = config_with_capacity(0, 0x1234);
    let cases: &[BatteryCase] = &[
        (
            (0, 0, 0, 0, 0),
            [
                0x00, 0x34, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            ],
        ),
        (
            (0, 4, 0, 0, 0),
            [
                0x00, 0x34, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00,
            ],
        ),
        (
            (0, 5, 0, 0, 0),
            [
                0x00, 0x34, 0x12, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00,
            ],
        ),
        (
            (0, 2550, 0, 0, 0),
            [
                0x00, 0x34, 0x12, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF6, 0x09,
            ],
        ),
        (
            (0, 2555, 0, 0, 0),
            [
                0x00, 0x34, 0x12, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFB, 0x09,
            ],
        ),
        (
            (0, 65535, 0, 0, 0),
            [
                0x00, 0x34, 0x12, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF,
            ],
        ),
        (
            (0, 0, 65535, 0, 0),
            [
                0x00, 0x34, 0x12, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00,
            ],
        ),
        (
            (0, 0, 65536, 0, 0),
            [
                0x00, 0x34, 0x12, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00,
            ],
        ),
        (
            (0, 0, -1, 0, 0),
            [
                0x00, 0x34, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            ],
        ),
        (
            (0, 0, 0, 40000, 0),
            [
                0x00, 0x34, 0x12, 0x00, 0x00, 0x00, 0xFF, 0x7F, 0x00, 0x00, 0x00,
            ],
        ),
        (
            (0, 0, 0, -40000, 0),
            [
                0x00, 0x34, 0x12, 0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00,
            ],
        ),
        (
            (7, 0, 0, 0, 4),
            [
                0x07, 0x34, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00,
            ],
        ),
        (
            (6, 2555, 65535, -40000, 2),
            [
                0x06, 0x34, 0x12, 0xFF, 0xFF, 0xFF, 0x00, 0x80, 0x02, 0xFB, 0x09,
            ],
        ),
    ];
    for (vals, expected) in cases {
        let (cells, vbat, mah, amperage, battery_state) = *vals;
        let view = FlightView {
            cells,
            vbat,
            mah,
            amperage,
            battery_state,
            ..FlightView::default()
        };
        assert_eq!(
            run(MSP_BATTERY_STATE, &view, &cfg),
            expected.to_vec(),
            "battery {vals:?}"
        );
    }
}

/// Die Kapazitaet folgt dem aktiven Batterieprofil — Vertrag und
/// C-Grundwahrheit. C-Seite: `loadBatteryProfile` (battery.c:394) setzt
/// `currentBatteryProfile` auf das durch `activeBatteryProfile`
/// ausgewaehlte Profil; die Zeigerdifferenz zum Array-Anfang muss
/// `profile * 22` sein (22 = sizeof(batteryProfile_t)). Das prueft
/// unabhaengig vom Rust-Code, dass PG 18 Offset 16 das Profil waehlt
/// und die Profile 22 Bytes gross sind.
#[test]
fn battery_capacity_follows_active_profile_c() {
    for profile in 0u8..3 {
        let mut cfg = test_config();
        let idx_sys = bf_config::pg::find(18).expect("PG systemConfig (18)");
        let idx_bat = bf_config::pg::find(561).expect("PG batteryProfiles (561)");
        // Eindeutiges Muster: jedes Byte anders, damit jeder Offset
        // einen anderen u16-Wert liefert.
        for (i, b) in cfg.bytes_mut(idx_bat).iter_mut().enumerate() {
            *b = (i as u8).wrapping_add(1);
        }
        cfg.bytes_mut(idx_sys)[16] = profile;

        let fc = Fc::new();
        fc.boot(&cfg);

        // C-Grundwahrheit zur Profilauswahl.
        let cur = fc.read::<*mut std::ffi::c_void>("currentBatteryProfile");
        assert!(!cur.is_null(), "currentBatteryProfile nicht gesetzt");
        let base = fc.addr("batteryProfiles_SystemArray") as usize;
        assert_eq!(
            (cur as usize).wrapping_sub(base),
            profile as usize * 22,
            "C-Profil {profile}"
        );

        // C kann Bytes validieren; die erwartete Kapazitaet kommt daher
        // aus dem tatsaechlichen C-Speicher (Offset 8 im Profil) und
        // muss ungleich 0 sein, sonst waere der Vergleich wirkungslos.
        let c_bat = fc.pg(561).expect("C batteryProfiles");
        let off = profile as usize * 22 + 8;
        let capacity = u16::from_le_bytes([c_bat[off], c_bat[off + 1]]);
        assert_ne!(capacity, 0, "Kapazitaet von Profil {profile} ist 0");

        // cfg auf die C-Bytes abgleichen, damit `reply` dieselben
        // Bytes sieht wie C.
        cfg.bytes_mut(idx_bat).copy_from_slice(&c_bat);

        let bytes = run(MSP_BATTERY_STATE, &FlightView::default(), &cfg);
        let expected = [
            0x00,
            capacity as u8,
            (capacity >> 8) as u8,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
        ];
        assert_eq!(bytes, expected.to_vec(), "Kapazitaet Profil {profile}");
    }
}

/// MSP_RAW_IMU (msp.c:1250): `lrintf` rundet zur geraden Zahl
/// (round-half-even), negative Werte werden wie in C zu u16
/// abgeschnitten, Magnetwerte sind 0 (USE_MAG nicht definiert).
#[test]
fn raw_imu_rounding_and_wrapping() {
    let cfg = Config::new();

    let view = FlightView {
        acc: [0.5, 1.5, 2.5],
        gyro_dps: [-1, 2, -3],
        ..FlightView::default()
    };
    let expected: [u8; 18] = [
        0x00, 0x00, // rintf(0.5) = 0
        0x02, 0x00, // rintf(1.5) = 2
        0x02, 0x00, // rintf(2.5) = 2 (gerade)
        0xFF, 0xFF, // gyro -1
        0x02, 0x00, // gyro 2
        0xFD, 0xFF, // gyro -3
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // mag
    ];
    assert_eq!(run(MSP_RAW_IMU, &view, &cfg), expected.to_vec());

    let view = FlightView {
        acc: [-0.5, -1.5, -2.5],
        ..FlightView::default()
    };
    let expected: [u8; 18] = [
        0x00, 0x00, // rintf(-0.5) = -0.0 -> 0
        0xFE, 0xFF, // rintf(-1.5) = -2
        0xFE, 0xFF, // rintf(-2.5) = -2 (gerade)
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // gyro
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // mag
    ];
    assert_eq!(run(MSP_RAW_IMU, &view, &cfg), expected.to_vec());

    let view = FlightView {
        acc: [100.6, -100.6, 0.4],
        ..FlightView::default()
    };
    let expected: [u8; 18] = [
        0x65, 0x00, // rintf(100.6) = 101
        0x9B, 0xFF, // rintf(-100.6) = -101 -> 0xFF9B
        0x00, 0x00, // rintf(0.4) = 0
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // gyro
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // mag
    ];
    assert_eq!(run(MSP_RAW_IMU, &view, &cfg), expected.to_vec());
}

/// MSP_ATTITUDE (msp.c:1426): Roll und Nick in 0,1° unveraendert,
/// Gier durch 10 geteilt (DECIDEGREES_TO_DEGREES) mit ganzzahliger
/// Division gegen Null wie in C.
#[test]
fn attitude_yaw_in_whole_degrees() {
    let cfg = Config::new();
    let cases: &[([i16; 3], [u8; 6])] = &[
        ([100, -200, 15], [0x64, 0x00, 0x38, 0xFF, 0x01, 0x00]),
        ([0, 0, 9], [0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        ([0, 0, -9], [0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        ([0, 0, -15], [0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF]),
        ([0, 0, 32767], [0x00, 0x00, 0x00, 0x00, 0xCC, 0x0C]),
        ([0, 0, -32768], [0x00, 0x00, 0x00, 0x00, 0x34, 0xF3]),
        (
            [i16::MAX, i16::MIN, 0],
            [0xFF, 0x7F, 0x00, 0x80, 0x00, 0x00],
        ),
    ];
    for (att, expected) in cases {
        let view = FlightView {
            attitude: *att,
            ..FlightView::default()
        };
        assert_eq!(
            run(MSP_ATTITUDE, &view, &cfg),
            expected.to_vec(),
            "attitude {att:?}"
        );
    }
}

/// MSP_RC (msp.c:1422): genau `channels` Kanaele in Reihenfolge,
/// jeder als u16 little-endian.
#[test]
fn rc_channel_count_and_order() {
    let cfg = Config::new();
    let mut rc_us = [0u16; 18];
    for (i, v) in rc_us.iter_mut().enumerate() {
        *v = 1000 + 10 * i as u16;
    }

    let view = FlightView {
        rc_us,
        channels: 0,
        ..FlightView::default()
    };
    assert_eq!(run(MSP_RC, &view, &cfg), Vec::<u8>::new());

    let view = FlightView {
        rc_us,
        channels: 3,
        ..FlightView::default()
    };
    // 1000, 1010, 1020 little-endian
    assert_eq!(
        run(MSP_RC, &view, &cfg),
        vec![0xE8, 0x03, 0xF2, 0x03, 0xFC, 0x03]
    );

    let view = FlightView {
        rc_us,
        channels: 18,
        ..FlightView::default()
    };
    let mut expected = Vec::new();
    for v in rc_us {
        expected.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(expected.len(), 36);
    assert_eq!(run(MSP_RC, &view, &cfg), expected);
}

/// MSP_MOTOR (msp.c:1303): immer acht u16 in Reihenfolge.
#[test]
fn motor_always_eight_values() {
    let cfg = Config::new();
    let view = FlightView {
        motors: [0, 1, 1000, 2000, 3000, 4000, 5000, 0xFFFF],
        ..FlightView::default()
    };
    let expected: [u8; 16] = [
        0x00, 0x00, 0x01, 0x00, 0xE8, 0x03, 0xD0, 0x07, 0xB8, 0x0B, 0xA0, 0x0F, 0x88, 0x13, 0xFF,
        0xFF,
    ];
    assert_eq!(run(MSP_MOTOR, &view, &cfg), expected.to_vec());
    assert_eq!(run(MSP_MOTOR, &FlightView::default(), &cfg), vec![0u8; 16]);
}

/// `packFlightModeFlags` (msp_box.c:428) mit genau 64 aktiven IDs:
/// Index 63 wird noch verarbeitet, Index 64 waere der erste
/// ausserhalb des 64-Bit-Ergebniswortes. Box-IDs 0..=11 lesen
/// `armed`/`flight_modes`, ab 12 `boxes`.
#[test]
fn pack_modes_exactly_64_active_ids() {
    let view = FlightView {
        armed: true,
        flight_modes: 0xFFFF,
        boxes: u64::MAX,
        ..FlightView::default()
    };
    let ids: Vec<u8> = (0..64).collect();
    assert_eq!(pack_modes(&view, &ids), u64::MAX);
}

/// Mehr als 64 aktive IDs: ab Index 64 wird abgebrochen. Bit 0 bleibt
/// dabei frei (`armed` = false) und der 65. Eintrag hat einen
/// aktiven Box-Zustand, damit ein Verarbeiten von Index 64 das
/// Ergebnis sichtbar veraendert (im Debug-Lauf waere `1u64 << 64`
/// ein Ueberlauf).
#[test]
fn pack_modes_stops_at_64_active_ids() {
    let view = FlightView {
        armed: false,
        flight_modes: 0xFFFF,
        boxes: u64::MAX,
        ..FlightView::default()
    };
    let mut ids: Vec<u8> = (0..64).collect();
    ids.push(12); // Box 12 liest `boxes` Bit 12 = 1
    assert_eq!(pack_modes(&view, &ids), 0xFFFF_FFFF_FFFF_FFFE);
}

/// Box-IDs ab 64 haben kein Bit in `rcModeActivationMask` (u64):
/// `checked_shr` liefert `None`, der Zustand ist 0. Bit 63 ist die
/// letzte existierende Grenze.
#[test]
fn pack_modes_box_id_beyond_u64_bits() {
    let view = FlightView {
        boxes: u64::MAX,
        ..FlightView::default()
    };
    assert_eq!(pack_modes(&view, &[63]), 1);
    assert_eq!(pack_modes(&view, &[64]), 0);
    assert_eq!(pack_modes(&view, &[200]), 0);
    let zero = FlightView::default();
    assert_eq!(pack_modes(&zero, &[64]), 0);
}

/// Gegenprobe zu `packFlightModeFlags` (msp_box.c:428) mit dem
/// echten C-`getBoxIdState` (msp_box.c:406). C liest den Box-Zustand
/// aus drei verschiedenen Quellen: BOXARM aus `armingFlags`,
/// Flugmodus-Boxen (1..=11) aus `flightModeFlags`, alle anderen aus
/// `rcModeActivationMask`. Der Test setzt die drei Quellen auf
/// unterschiedliche Werte, damit eine Vermischung sichtbar wird.
#[test]
fn pack_modes_matches_c_get_box_id_state() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);

    let get_box_id_state = unsafe { fc.func::<extern "C" fn(i32) -> bool>("getBoxIdState") };
    let active_box_id_get = unsafe { fc.func::<extern "C" fn(i32) -> bool>("activeBoxIdGet") };

    let mut active_ids = Vec::new();
    for box_id in 0..51i32 {
        if active_box_id_get(box_id) {
            active_ids.push(box_id as u8);
        }
    }
    assert!(!active_ids.is_empty(), "keine aktiven Box-IDs");

    // Drei Quellen bewusst widersprüchlich setzen:
    // - armingFlags = 0 (nicht scharf), aber rcModeActivationMask Bit 0 = 1
    // - flightModeFlags = 0 (keine Flugmodi), aber rcModeActivationMask Bits 1..=11 = 1
    // - rcModeActivationMask Bits ab 12 = abwechselndes Muster
    let arming_flags: u8 = 0;
    let flight_modes: u16 = 0;
    let mut boxes: u64 = 0;
    for box_id in 0..51u32 {
        if box_id <= 11 {
            boxes |= 1u64 << box_id; // alle Flugmodus-Bits in rcModeActivationMask gesetzt
        } else if box_id % 2 == 0 {
            boxes |= 1u64 << box_id; // ab BOXANTIGRAVITY jedes zweite Bit
        }
    }

    fc.write::<u8>("armingFlags", arming_flags);
    fc.write::<u16>("flightModeFlags", flight_modes);
    fc.write::<u64>("rcModeActivationMask", boxes);

    // Erwartetes Ergebnis nach C: packFlightModeFlags ruft für jede
    // aktive Box-ID getBoxIdState auf und setzt Bit mspBoxIdx.
    let mut expected: u64 = 0;
    for (idx, &box_id) in active_ids.iter().enumerate() {
        if idx >= 64 {
            break;
        }
        if get_box_id_state(i32::from(box_id)) {
            expected |= 1u64 << idx;
        }
    }

    // Rust-Seite mit denselben Quellwerten.
    let view = FlightView {
        armed: arming_flags & 1 != 0,
        flight_modes,
        boxes,
        ..FlightView::default()
    };
    let actual = pack_modes(&view, &active_ids);

    assert_eq!(
        actual, expected,
        "pack_modes weicht von C getBoxIdState ab (armed={}, flight_modes={:#06x}, boxes={:#018x})",
        view.armed, view.flight_modes, view.boxes
    );
}

/// Zweite Gegenprobe mit umgekehrten Vorzeichen: armed=1, alle
/// Flugmodi in flightModeFlags gesetzt, rcModeActivationMask = 0.
/// C meldet BOXARM und alle Flugmodus-Boxen als aktiv, obwohl
/// rcModeActivationMask keine Bits setzt.
#[test]
fn pack_modes_matches_c_get_box_id_state_inverted() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);

    let get_box_id_state = unsafe { fc.func::<extern "C" fn(i32) -> bool>("getBoxIdState") };
    let active_box_id_get = unsafe { fc.func::<extern "C" fn(i32) -> bool>("activeBoxIdGet") };

    let mut active_ids = Vec::new();
    for box_id in 0..51i32 {
        if active_box_id_get(box_id) {
            active_ids.push(box_id as u8);
        }
    }
    assert!(!active_ids.is_empty(), "keine aktiven Box-IDs");

    let arming_flags: u8 = 1; // ARMED
    let flight_modes: u16 = 0xFFFF; // alle Flugmodus-Flags gesetzt
    let boxes: u64 = 0; // rcModeActivationMask leer

    fc.write::<u8>("armingFlags", arming_flags);
    fc.write::<u16>("flightModeFlags", flight_modes);
    fc.write::<u64>("rcModeActivationMask", boxes);

    let mut expected: u64 = 0;
    for (idx, &box_id) in active_ids.iter().enumerate() {
        if idx >= 64 {
            break;
        }
        if get_box_id_state(i32::from(box_id)) {
            expected |= 1u64 << idx;
        }
    }

    let view = FlightView {
        armed: arming_flags & 1 != 0,
        flight_modes,
        boxes,
        ..FlightView::default()
    };
    let actual = pack_modes(&view, &active_ids);

    assert_eq!(
        actual, expected,
        "pack_modes weicht von C getBoxIdState ab (invertiert)"
    );
}

/// Gegenprobe für **jede** Box-ID 0..50 gegen das echte C-`getBoxIdState`
/// (msp_box.c:406), unabhängig davon, ob die ID auf dem Test-Board aktiv
/// ist. Die übrigen C-Vergleiche nutzen nur das aktive Set des Boards;
/// BOXMAG, BOXCHIRP, BOXPASSTHRU, BOXGPSRESCUE und BOXAUTOPILOT sind dort
/// nicht aktiv, wodurch ein falscher Eintrag in `BOX_ID_TO_FLIGHT_MODE_MAP`
/// oder ein falscher Grenzvergleich `box_id <= BOX_ID_FLIGHTMODE_LAST`
/// unbemerkt bliebe. Das Einzelbit-Muster in `flightModeFlags` legt jeden
/// Map-Eintrag eindeutig fest (C liest `FLIGHT_MODE(1 << map[boxId])`),
/// die Muster in `rcModeActivationMask` den Else-Zweig, und die
/// Kombinationen mit `armingFlags` decken Quellenvermischung auf.
#[test]
fn pack_modes_matches_c_get_box_id_state_every_box_id() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);

    let get_box_id_state = unsafe { fc.func::<extern "C" fn(i32) -> bool>("getBoxIdState") };

    for box_id in 0..51u8 {
        // (armingFlags, flightModeFlags, rcModeActivationMask)
        let mut patterns: Vec<(u8, u16, u64)> = Vec::new();
        // Jedes Flugmodus-Bit einzeln plus Grenzwerte.
        for b in 0..16u32 {
            patterns.push((0, 1u16 << b, 0));
        }
        patterns.push((0, 0, 0));
        patterns.push((0, 0xFFFF, 0));
        patterns.push((1, 0, 0));
        patterns.push((1, 0xFFFF, 0));
        // rcModeActivationMask: eigenes Bit und Nachbarn, 0 und MAX.
        for b in [box_id.saturating_sub(1), box_id, box_id.saturating_add(1)] {
            if b < 64 {
                patterns.push((0, 0, 1u64 << b));
            }
        }
        patterns.push((0, 0, u64::MAX));
        patterns.push((1, 0, u64::MAX));
        patterns.push((1, 0xFFFF, u64::MAX));

        for &(arming_flags, flight_modes, boxes) in &patterns {
            fc.write::<u8>("armingFlags", arming_flags);
            fc.write::<u16>("flightModeFlags", flight_modes);
            fc.write::<u64>("rcModeActivationMask", boxes);

            let expected = get_box_id_state(i32::from(box_id));
            let view = FlightView {
                armed: arming_flags & 1 != 0,
                flight_modes,
                boxes,
                ..FlightView::default()
            };
            let actual = pack_modes(&view, &[box_id]) & 1 != 0;
            assert_eq!(
                actual, expected,
                "Box-ID {box_id} bei armingFlags={arming_flags:#04x} \
                 flightModeFlags={flight_modes:#06x} rcModeActivationMask={boxes:#018x}"
            );
        }
    }
}

/// C: msp.c:1319: Anzahl, dann je Motor 13 Byte; die übrigen Plätze fehlen.
#[test]
fn motor_telemetry_layout() {
    let mut view = FlightView {
        motor_count: 4,
        ..FlightView::default()
    };
    view.esc[0] = EscView {
        rpm: 70_000,
        invalid_percent: 258,
        temperature: 31,
        voltage: 5,
        current: 6,
    };
    view.esc[3].rpm = 1;
    let got = run(139, &view, &Config::new());
    assert_eq!(got.len(), 1 + 4 * 13);
    assert_eq!(got[..14], [4, 0x70, 0x11, 1, 0, 2, 1, 31, 5, 0, 6, 0, 0, 0]);
    assert_eq!(got[1 + 3 * 13..][..5], [1, 0, 0, 0, 0]);
}
