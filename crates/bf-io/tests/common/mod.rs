// SPDX-License-Identifier: GPL-3.0-or-later
//! Gleiche Ausgangslage für Rust und C: Flugzustand und serielle Schnittstelle.
#![allow(dead_code)]

pub mod blackbox;
pub mod led;
pub mod osd;
pub mod range;
pub mod srxl;

use bf_config::gen_pg::{
    FeatureConfig, GpsConfig, MspConfig, TelemetryConfig, VtxSettingsConfig, VtxTableConfig,
};
use bf_config::pg::Config;
use bf_hal_api::serial::Serial;
use bf_io::data::{arming_flag, sensors, state_flag, EscData, EscReading, FlightData, GpsData};
use bf_io::gps::GpsState;
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use std::collections::VecDeque;
use std::ffi::c_void;

/// UART für die geprüfte Funktion: UART3 (Kennung 53), an `Fc::serial_tx` und `serial_rx` Nummer 2.
pub const UART: i8 = 53;
pub const PORT: i32 = 2;

/// Serielle Schnittstelle im Speicher: `rx` kommt an, `tx` wurde gesendet.
#[derive(Default)]
pub struct Pipe {
    pub rx: VecDeque<u8>,
    pub tx: Vec<u8>,
}

impl Serial for Pipe {
    fn read(&mut self) -> Option<u8> {
        self.rx.pop_front()
    }
    fn available(&self) -> usize {
        self.rx.len()
    }
    fn write(&mut self, data: &[u8]) -> usize {
        self.tx.extend(data);
        data.len()
    }
    fn write_all(&mut self, data: &[u8]) {
        self.tx.extend(data);
    }
    fn tx_free(&self) -> usize {
        1024
    }
    fn is_drained(&self) -> bool {
        true
    }
    fn is_connected(&self) -> bool {
        true
    }
}

/// Startet den C-Code mit Telemetrie `protocol` an [`UART`] (1 FrSky Hub, 2 HoTT, 3 LTM, 4 SmartPort, 5 MAVLink, 6 IBUS)
/// und öffnet die Schnittstelle. `change` ändert die Konfiguration; zurück kommt die, mit der C läuft.
pub fn boot_telemetry(protocol: u8, change: impl Fn(&mut Config)) -> (Fc, Config) {
    let mut cfg = test_config();
    let t = cfg.get_mut::<TelemetryConfig>();
    (t.providers_0_protocol, t.providers_0_uart) = (protocol, UART);
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= 1 << 10; // FEATURE_TELEMETRY
    change(&mut cfg);
    let fc = Fc::full();
    fc.boot(&cfg);
    fc.call("telemetryCheckState");
    assert!(
        fc.uart_settings(PORT).is_some(),
        "C hat UART3 nicht geöffnet"
    );
    fc.serial_tx(PORT);
    (fc, cfg)
}

/// Überträgt den Flugzustand in die C-Variablen. Die Uhr stellt `fc.set_time`.
pub fn apply(fc: &Fc, d: &FlightData) {
    // SAFETY: Signaturen und Aufbau aus shim/data.c; die Grösse wird geprüft.
    unsafe {
        let size = fc.func::<extern "C" fn() -> u32>("bf_data_size")();
        assert_eq!(size as usize, size_of::<FlightData>());
        fc.func::<extern "C" fn(*const FlightData)>("bf_data_apply")(d);
        let offset = fc.func::<extern "C" fn() -> u32>("bf_failsafe_active_offset")();
        fc.addr("failsafeState")
            .cast::<u8>()
            .add(offset as usize)
            .write(d.failsafe_active);
        assert_eq!(
            fc.func::<extern "C" fn() -> bool>("bf_throttle_low")(),
            d.throttle_low != 0,
            "throttle_low passt nicht zu rc_data[3]"
        );
    }
    fc.write("displayAltitudeCm", d.altitude_cm as f32);
    fc.write("estimatedVario", d.vario);
    fc.write("rx.c:rssi", d.rssi);
    fc.write("gyroSensorTemperature", d.gyro_temperature);
    fc.write("armingDisableFlags", d.arming_disable_flags);
    assert_eq!(d.motor_count, 4, "die Testkonfiguration hat vier Motoren");
    let b = &d.battery;
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct VoltageMeter(u16, u16, u32, u16, u16, u16, bool);
    fc.write(
        "voltageMeter",
        VoltageMeter(
            b.voltage,
            b.voltage,
            0,
            0,
            b.voltage_latest,
            b.voltage,
            false,
        ),
    );
    fc.write("currentMeter", [b.amperage, b.amperage, b.mah_drawn, 0]);
    fc.write("batteryCellCount", b.cell_count);
    fc.write("batteryState", b.state);
    fc.write("voltageState", b.voltage_state);
    fc.write("consumptionState", b.consumption_state);
    let e = &d.esc;
    // SAFETY: Signatur aus shim/data.c.
    unsafe {
        fc.func::<extern "C" fn(*const EscData, *mut c_void, *mut c_void)>("bf_esc_apply")(
            e,
            fc.addr("combinedEscSensorData"),
            fc.addr("escSensorData"),
        );
    }
    fc.write("airmodeEnabled", d.airmode != 0);
    fc.write("combinedDataNeedsUpdate", false);
    fc.write(
        "erpmToHz",
        100.0f32 / 60.0 / (f32::from(e.motor_poles) / 2.0),
    );
}

/// Zufälliger, in sich stimmiger Flugzustand. Grenzwerte (0, Maximum) kommen gehäuft vor.
pub fn random_data(rng: &mut Rng) -> FlightData {
    let mut r = |lo: i64, hi: i64| -> i64 {
        match rng.next_u32() % 8 {
            0 => lo,
            1 => hi,
            2 if lo <= 0 && hi >= 0 => 0,
            _ => lo + ((u64::from(rng.next_u32()) * (hi - lo + 1) as u64) >> 32) as i64,
        }
    };
    let mut d = FlightData {
        features: 1 << 3 | 1 << 7 | 1 << 10 | (r(0, 1) as u32) << 27 | (r(0, 1) as u32) << 4,
        sensors: sensors::GYRO | (r(0, 31) as u32) << 1,
        arming_disable_flags: r(0, (1 << 27) - 1) as u32,
        // f32 trägt Ganzzahlen bis 2^24 genau
        altitude_cm: r(-100_000, 1_000_000) as i32,
        baro_pressure: r(30_000, 110_000) as i32,
        baro_temperature: r(-4000, 8500) as i32,
        baro_altitude: r(-100_000, 1_000_000) as f32 / 8.0,
        acc_adc: core::array::from_fn(|_| r(-32768, 32767) as f32),
        acc_1g_rec: 1.0 / 2048.0,
        mag_adc: core::array::from_fn(|_| r(-8000, 8000) as f32),
        rc_data: core::array::from_fn(|_| r(-1100, 1100) as f32 / 1000.0),
        rc_command: core::array::from_fn(|i| {
            r(if i == 3 { 0 } else { -1000 }, 1000) as f32 / 1000.0
        }),
        attitude: [
            r(-1800, 1800) as i16,
            r(-900, 900) as i16,
            r(0, 3599) as i16,
        ],
        vario: r(-3000, 3000) as i16,
        rssi: r(0, 1023) as u16,
        flight_mode_flags: r(0, 0x3FFF) as u16 & 0x3FEF,
        gyro_temperature: r(-40, 85) as i16,
        arming_flags: r(0, 3) as u8,
        state_flags: r(0, 7) as u8,
        failsafe_active: r(0, 1) as u8,
        throttle_low: 0,
        motor_count: 4,
        channel_count: 16,
        ..Default::default()
    };
    // Nur ein Modus auf einmal in der Hälfte der Fälle, damit jeder für sich vorkommt
    if r(0, 1) == 0 {
        d.flight_mode_flags =
            [0, 1, 2, 4, 8, 32, 64, 128, 256, 1024, 2048, 4096, 8192][r(0, 12) as usize];
    }
    d.throttle_low = u8::from(d.rc_data[3] < -0.9); // mincheck 1050
    let g = &mut d.gps;
    (g.lat, g.lon) = (
        r(-900_000_000, 900_000_000) as i32,
        r(-1_800_000_000, 1_800_000_000) as i32,
    );
    (g.home_lat, g.home_lon) = (
        r(-900_000_000, 900_000_000) as i32,
        r(-1_800_000_000, 1_800_000_000) as i32,
    );
    (g.alt_cm, g.home_alt_cm) = (r(-50_000, 900_000) as i32, r(-50_000, 900_000) as i32);
    (g.h_acc, g.v_acc, g.s_acc) = (
        r(0, 100_000) as u32,
        r(0, 100_000) as u32,
        r(0, 100_000) as u32,
    );
    (g.pdop, g.hdop, g.vdop) = (
        r(0, 12_000) as u16,
        r(0, 12_000) as u16,
        r(0, 12_000) as u16,
    );
    g.velocity = core::array::from_fn(|_| r(-5000, 5000) as i16);
    (g.speed_3d, g.ground_speed) = (r(0, 20_000) as u16, r(0, 20_000) as u16);
    (g.ground_course, g.distance_to_home) = (r(0, 3599) as u16, r(0, 65_535) as u16);
    (g.direction_to_home, g.num_sat) = (r(0, 3599) as i16, r(0, 40) as u8);
    let b = &mut d.battery;
    (b.amperage, b.mah_drawn) = (r(-500, 25_000) as i32, r(0, 70_000) as i32);
    (b.voltage, b.voltage_latest) = (r(0, 4000) as u16, r(0, 4000) as u16);
    (b.capacity, b.cell_count) = (r(0, 20_000) as u16, r(0, 8) as u8);
    (b.state, b.voltage_state, b.consumption_state) = (r(0, 4) as u8, r(0, 4) as u8, r(0, 2) as u8);
    (b.voltage_configured, b.amperage_configured) = (r(0, 1) as u8, r(0, 1) as u8);
    (b.vbat_min_cell, b.vbat_max_cell) = (330, 430);
    g.time = r(0, 604_800_000) as u32;
    g.head_acc = r(0, 18_000_000) as u32;
    (g.year, g.month, g.day) = (r(2020, 2099) as u16, r(1, 12) as u8, r(1, 31) as u8);
    (g.hour, g.min, g.sec) = (r(0, 23) as u8, r(0, 59) as u8, r(0, 59) as u8);
    (g.millis, g.date_valid) = (r(0, 999) as u16, r(0, 1) as u8);
    let mut reading = || EscReading {
        current: r(0, 25_000) as i32,
        consumption: r(0, 20_000) as i32,
        voltage: r(0, 4000) as u16,
        rpm: r(0, 32_767) as i16,
        temperature: r(0, 150) as u8,
        data_age: if r(0, 3) == 0 {
            EscReading::INVALID
        } else {
            r(0, 254) as u8
        },
        _pad: [0; 2],
    };
    d.esc = EscData {
        combined: reading(),
        motors: core::array::from_fn(|_| reading()),
        enabled: (d.features >> 27 & 1) as u8,
        motor_poles: 14,
        _pad: [0; 2],
    };
    d.airmode = r(0, 1) as u8;
    // Schalter meist aus, damit jede Wirkung einzeln vorkommt
    if r(0, 2) == 0 {
        d.boxes = 1 << r(1, 47);
    }
    if d.armed() {
        d.arming_flags |= arming_flag::WAS_EVER_ARMED;
    }
    d
}

/// Zeigt bei einem Unterschied die Stelle statt aller Bytes.
pub fn assert_bytes(rust: &[u8], c: &[u8], what: &str) {
    let n = rust.iter().zip(c).take_while(|(a, b)| a == b).count();
    assert!(
        n == rust.len() && n == c.len(),
        "{what}: Byte {n} weicht ab (Rust {} Byte, C {} Byte)\n  Rust: {:02x?}\n  C:    {:02x?}",
        rust.len(),
        c.len(),
        &rust[n.saturating_sub(4)..rust.len().min(n + 12)],
        &c[n.saturating_sub(4)..c.len().min(n + 12)]
    );
}

/// Rahmen, der bei CRSF und Ghost auf den nächsten Sendezeitpunkt wartet; leert den Puffer.
/// `rx_module` ist `rx/crsf.c` oder `rx/ghst.c`, beide nennen ihn `telemetryBuf`.
pub fn take_rx_telemetry(fc: &Fc, file: &str) -> Vec<u8> {
    let len: u8 = fc.read(&format!("{file}:telemetryBufLen"));
    let buf: [u8; 64] = fc.read(&format!("{file}:telemetryBuf"));
    fc.write(&format!("{file}:telemetryBufLen"), 0u8);
    buf[..len.into()].to_vec()
}

/// Startet C mit einem Videosender an [`UART`]: `vtx_type` 3 SmartAudio, 4 Tramp.
/// Aufgerufen wird er mit `vtx_process`.
pub fn boot_vtx(vtx_type: u8, table: impl Fn(&mut VtxTableConfig)) -> (Fc, Config) {
    let mut cfg = test_config();
    let v = cfg.get_mut::<VtxSettingsConfig>();
    (v.vtx_type, v.vtx_uart) = (vtx_type, UART);
    table(cfg.get_mut::<VtxTableConfig>());
    let fc = Fc::full();
    fc.boot(&cfg);
    assert!(
        fc.uart_settings(PORT).is_some(),
        "C hat UART3 nicht geöffnet"
    );
    fc.serial_tx(PORT);
    (fc, cfg)
}

/// C: `vtxCommonDevice()`
pub fn vtx_device(fc: &Fc) -> *mut c_void {
    // SAFETY: Signatur aus drivers/vtx_common.h.
    unsafe { fc.func::<extern "C" fn() -> *mut c_void>("vtxCommonDevice")() }
}

/// Ein Durchgang des Videosenders zur Zeit `us`.
pub fn vtx_process(fc: &Fc, us: u32) {
    fc.set_time(us.into());
    // SAFETY: Signatur aus drivers/vtx_common.h.
    unsafe {
        fc.func::<extern "C" fn(*mut c_void, u32)>("vtxCommonProcess")(vtx_device(fc), us);
    }
}

/// Videosendertabelle mit fünf Bändern zu acht Kanälen und vier Leistungsstufen.
/// `factory`: Bänder, die das Gerät selbst kennt; `powers`: Werte, die an das Gerät gehen.
pub fn vtx_table(t: &mut VtxTableConfig, factory: [u8; 5], powers: [u16; 4]) {
    const FREQ: [[u16; 8]; 5] = [
        [5865, 5845, 5825, 5805, 5785, 5765, 5745, 5725],
        [5733, 5752, 5771, 5790, 5809, 5828, 5847, 5866],
        [5705, 5685, 5665, 0, 5885, 5905, 0, 0],
        [5740, 5760, 5780, 5800, 5820, 5840, 5860, 5880],
        [5658, 5695, 5732, 5769, 5806, 5843, 5880, 5917],
    ];
    (t.bands, t.channels, t.powerLevels) = (5, 8, 4);
    for (row, freq) in t.frequency.chunks_mut(8).zip(FREQ) {
        row.copy_from_slice(&freq);
    }
    for (i, name) in ["BOSCAM_A", "BOSCAM_B", "BOSCAM_E", "FATSHARK", "RACEBAND"]
        .iter()
        .enumerate()
    {
        t.bandNames[i * 9..i * 9 + 8].copy_from_slice(name.as_bytes());
    }
    t.bandLetters[..5].copy_from_slice(b"ABEFR");
    for (i, c) in (b'1'..=b'8').enumerate() {
        t.channelNames[i * 2] = c;
    }
    t.isFactoryBand[..5].copy_from_slice(&factory);
    t.powerValues[..4].copy_from_slice(&powers);
    for (i, label) in [b"25 ", b"200", b"500", b"MAX"].iter().enumerate() {
        t.powerLabels[i * 4..i * 4 + 3].copy_from_slice(*label);
    }
}

/// Ein einzelner CRSF-Rahmen aus C, etwa `crsfFrameAltitude`, mit Adresse, Länge und Prüfsumme.
pub fn c_crsf_frame(fc: &Fc, function: &str) -> Vec<u8> {
    #[repr(C)]
    struct Sbuf(*mut u8, *mut u8);
    let mut buf = Sbuf(std::ptr::null_mut(), std::ptr::null_mut());
    for name in ["crsfInitializeFrame", function, "crsfFinalize"] {
        // SAFETY: alle drei nehmen `sbuf_t *`, siehe telemetry/crsf.c.
        unsafe { fc.func::<extern "C" fn(*mut Sbuf)>(name)(&mut buf) };
    }
    take_rx_telemetry(fc, "crsf.c")
}

/// Startet C mit einem GPS-Empfänger: `provider` 0 NMEA, 1 UBLOX.
pub fn boot_gps(provider: u8, change: impl Fn(&mut GpsConfig)) -> (Fc, Config) {
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= 1 << 7; // FEATURE_GPS
    let g = cfg.get_mut::<GpsConfig>();
    (g.provider, g.gps_uart) = (provider, UART);
    change(g);
    let fc = Fc::full();
    fc.boot(&cfg);
    (fc, cfg)
}

/// Gibt ein Byte an den Protokollleser in C. `true`: neue Lösung. C: `gpsNewFrame`
pub fn gps_byte(fc: &Fc, byte: u8) -> bool {
    // SAFETY: Signatur aus io/gps.h.
    unsafe { fc.func::<extern "C" fn(u8) -> bool>("gpsNewFrame")(byte) }
}

/// Zustand in C nach dem Lesen, ohne Startpunkt, Entfernung und Richtung.
pub fn gps_state(fc: &Fc) -> GpsState {
    // C: `gpsSolutionData_t`
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Sol {
        llh: [i32; 3],
        dop: [u16; 3],
        acc: [u32; 4],
        velocity: [i16; 3],
        speed_3d: u16,
        ground_speed: u16,
        ground_course: u16,
        num_sat: u8,
        _in_view: u8,
        time: u32,
        nav_interval_ms: u32,
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        min: u8,
        sec: u8,
        millis: u16,
        valid: u8,
    }
    assert_eq!(size_of::<Sol>(), 72);
    let s: Sol = fc.read("gpsSol");
    let flags: u8 = fc.read("stateFlags");
    let mut state = GpsState::new();
    state.data = GpsData {
        lat: s.llh[0],
        lon: s.llh[1],
        alt_cm: s.llh[2],
        h_acc: s.acc[0],
        v_acc: s.acc[1],
        s_acc: s.acc[2],
        head_acc: s.acc[3],
        time: s.time,
        pdop: s.dop[0],
        hdop: s.dop[1],
        vdop: s.dop[2],
        velocity: s.velocity,
        speed_3d: s.speed_3d,
        ground_speed: s.ground_speed,
        ground_course: s.ground_course,
        num_sat: s.num_sat,
        year: s.year,
        month: s.month,
        day: s.day,
        hour: s.hour,
        min: s.min,
        sec: s.sec,
        millis: s.millis,
        date_valid: s.valid,
        ..GpsData::default()
    };
    state.nav_interval_ms = s.nav_interval_ms;
    // C: `gpsData_t`; danach folgt `platformVersion` als Byte 44
    state.last_nav_ts = fc.read::<[u32; 11]>("gpsData")[10];
    state.fix = flags & state_flag::GPS_FIX != 0;
    state.fix_ever = flags & state_flag::GPS_FIX_EVER != 0;
    state.sat_count = fc.read("GPS_numCh");
    state.sats = fc.read("GPS_svinfo");
    state
}

/// NMEA-Satz mit Prüfsumme und Zeilenende; `body` ohne `$`, etwa `GNGGA,…`.
pub fn nmea_sentence(body: &str) -> String {
    let sum = body.bytes().fold(0, |a, b| a ^ b);
    format!("${body}*{sum:02X}\r\n")
}

/// UBX-Meldung mit Vorspann, Länge und Prüfsumme.
pub fn ubx_message(class: u8, id: u8, payload: &[u8]) -> Vec<u8> {
    let mut m = vec![0xB5, 0x62, class, id];
    m.extend((payload.len() as u16).to_le_bytes());
    m.extend(payload);
    let (mut a, mut b) = (0u8, 0u8);
    for byte in &m[2..] {
        a = a.wrapping_add(*byte);
        b = b.wrapping_add(a);
    }
    m.extend([a, b]);
    m
}

/// Ein Aufruf von `gpsUpdate` in C zur Zeit `ms`; zuvor kommen `rx` an. Liefert die gesendeten Bytes.
pub fn gps_task(fc: &Fc, ms: u32, rx: &[u8]) -> Vec<u8> {
    fc.set_time(u64::from(ms) * 1000);
    assert!(fc.serial_rx(PORT, rx));
    fc.serial_tx(PORT);
    fc.task("GPS");
    fc.serial_tx(PORT)
}

/// Verbindungszustand in C: `state`, `state_position`, `ackState`, `platformVersion`.
pub fn gps_link(fc: &Fc) -> (u8, u32, u8, u8) {
    let b: [u8; 48] = fc.read("gpsData");
    (
        b[28],
        u32::from_le_bytes([b[20], b[21], b[22], b[23]]),
        b[32],
        b[44],
    )
}

/// Startet C mit einem Videosender, der auf dem MSP-Port [`UART`] antwortet, und meldet ihn bereit.
pub fn boot_vtx_msp(change: impl Fn(&mut VtxSettingsConfig)) -> (Fc, Config) {
    let mut cfg = test_config();
    cfg.get_mut::<MspConfig>().msp_uart[0] = UART;
    let v = cfg.get_mut::<VtxSettingsConfig>();
    (v.vtx_type, v.vtx_uart) = (5, UART);
    change(v);
    vtx_table(cfg.get_mut::<VtxTableConfig>(), [0; 5], [14, 20, 27, 30]);
    let fc = Fc::full();
    fc.boot(&cfg);
    fc.write("mspVtxStatus", 1u32); // MSP_VTX_STATUS_READY
    fc.serial_tx(PORT);
    (fc, cfg)
}
