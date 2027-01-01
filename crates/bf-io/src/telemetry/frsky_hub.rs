// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/frsky_hub.c

//! Telemetrie für ältere FrSky-Empfänger der D-Reihe (Hub-Protokoll).
//! Das Öffnen, Teilen und Schliessen der Schnittstelle (`checkFrSkyHubTelemetryState`,
//! `configureFrSkyHubTelemetryPort`, `freeFrSkyHubTelemetryPort`) liegt beim Aufrufer.

use super::{sensor, sensor_enabled};
use crate::data::{sensors, state_flag, EscReading, FlightData};
use bf_config::gen_pg::TelemetryConfig;
use bf_hal_api::serial::Serial;

const FRSKY_HUB_CYCLETIME_US: u32 = 125000;

const PROTOCOL_HEADER: u8 = 0x5E;
const PROTOCOL_TAIL: u8 = 0x5E;

// Datenkennungen (bp = vor dem Komma, ap = nach dem Komma)
const ID_GPS_ALTIDUTE_BP: u8 = 0x01;
const ID_GPS_ALTIDUTE_AP: u8 = 0x09;
const ID_TEMPRATURE1: u8 = 0x02;
const ID_RPM: u8 = 0x03;
const ID_FUEL_LEVEL: u8 = 0x04;
const ID_TEMPRATURE2: u8 = 0x05;
const ID_VOLT: u8 = 0x06;
const ID_ALTITUDE_BP: u8 = 0x10;
const ID_ALTITUDE_AP: u8 = 0x21;
const ID_GPS_SPEED_BP: u8 = 0x11;
const ID_GPS_SPEED_AP: u8 = 0x19;
const ID_LONGITUDE_BP: u8 = 0x12;
const ID_LONGITUDE_AP: u8 = 0x1A;
const ID_E_W: u8 = 0x22;
const ID_LATITUDE_BP: u8 = 0x13;
const ID_LATITUDE_AP: u8 = 0x1B;
const ID_N_S: u8 = 0x23;
const ID_COURSE_BP: u8 = 0x14;
const ID_COURSE_AP: u8 = 0x1C;
const ID_HOUR_MINUTE: u8 = 0x17;
const ID_SECOND: u8 = 0x18;
const ID_ACC_X: u8 = 0x24;
const ID_VOLTAGE_AMP: u8 = 0x39;
const ID_VOLTAGE_AMP_BP: u8 = 0x3A;
const ID_VOLTAGE_AMP_AP: u8 = 0x3B;
const ID_CURRENT: u8 = 0x28;
const ID_VERT_SPEED: u8 = 0x30; // opentx vario

const GPS_BAD_QUALITY: u16 = 300;
const GPS_MAX_DOP_VAL: u16 = 9999;
const DELAY_FOR_BARO_INITIALISATION_US: u32 = 5000000;

/// C: `GPS_DEGREES_DIVIDER` in io/gps.h
const GPS_DEGREES_DIVIDER: i32 = 10_000_000;
/// C: `GPS_LATITUDE`, `GPS_LONGITUDE` in io/gps.h
const GPS_LATITUDE: usize = 0;
const GPS_LONGITUDE: usize = 1;

/// C: `FRSKY_FORMAT_DMS` in telemetry/telemetry.h
const FRSKY_FORMAT_DMS: u8 = 0;
/// C: `UNIT_IMPERIAL` in common/unit.h
const UNIT_IMPERIAL: u8 = 0;
/// C: `FRSKY_VFAS_PRECISION_HIGH` in telemetry/frsky_hub.h
const FRSKY_VFAS_PRECISION_HIGH: u8 = 1;

/// Sendet Messwerte im FrSky-Hub-Protokoll, acht Durchgänge je Sekunde.
#[derive(Default)]
pub struct FrskyHub {
    /// C: `frSkyHubLastCycleTime` in `processFrSkyHubTelemetry`
    last_cycle_us: u32,
    /// C: `cycleNum` in `processFrSkyHubTelemetry`
    cycle_num: u8,
    /// C: `gpsFixOccurred` in `sendGPSLatLong`
    gps_fix_occurred: u8,
    /// C: `currentCell` in `sendVoltageCells`
    current_cell: u16,
}

impl FrskyHub {
    /// C: src/main/telemetry/frsky_hub.c:512 (`processFrSkyHubTelemetry`)
    pub fn process(
        &mut self,
        now_us: u32,
        now_ms: u32,
        d: &FlightData,
        cfg: &TelemetryConfig,
        port: &mut impl Serial,
    ) {
        // Vorzeichenlose vergangene Zeit bleibt auch nach Lücken über 2^31 µs korrekt
        if now_us.wrapping_sub(self.last_cycle_us) < FRSKY_HUB_CYCLETIME_US {
            return;
        }
        self.last_cycle_us = now_us;
        self.cycle_num = self.cycle_num.wrapping_add(1);

        // Alle 125 ms
        if d.has(sensors::ACC) && sensor_enabled(cfg, sensor::ACC_X | sensor::ACC_Y | sensor::ACC_Z)
        {
            send_accel(d, port);
        }

        if d.has(sensors::BARO | sensors::RANGEFINDER | sensors::GPS) {
            // Vertikalgeschwindigkeit für opentx, Einheit cm/s
            if sensor_enabled(cfg, sensor::VARIO) {
                write_frame(port, ID_VERT_SPEED, d.vario);
            }
            // Alle 500 ms
            if self.cycle_num.is_multiple_of(4) && sensor_enabled(cfg, sensor::ALTITUDE) {
                let mut altitude_cm = d.altitude_cm;
                /* 5 s warten, damit OpenTX nach warmem Start keine Sensorverlust-
                 * Meldung zeigt */
                if self.last_cycle_us < DELAY_FOR_BARO_INITIALISATION_US {
                    altitude_cm = 0;
                }
                write_frame(port, ID_ALTITUDE_BP, (altitude_cm / 100) as i16);
                write_frame(port, ID_ALTITUDE_AP, (altitude_cm % 100) as i16);
            }
        }

        if d.has(sensors::MAG)
            && sensor_enabled(cfg, sensor::HEADING)
            && self.cycle_num.is_multiple_of(4)
        {
            // Alle 500 ms
            send_heading(d, port);
        }

        // Alle 1 s
        if self.cycle_num.is_multiple_of(8) {
            send_temperature1(d, port);
            send_throttle_or_battery_size_as_rpm(d, port);

            if d.battery.voltage_configured != 0 {
                if sensor_enabled(cfg, sensor::VOLTAGE) {
                    self.send_voltage_cells(d, port);
                    send_voltage_amp(d, cfg, port);
                }
                if d.battery.amperage_configured != 0 {
                    if sensor_enabled(cfg, sensor::CURRENT) {
                        send_amperage(d, port);
                    }
                    if sensor_enabled(cfg, sensor::FUEL) {
                        send_fuel_level(d, port);
                    }
                }
            }

            if d.has(sensors::GPS) {
                if sensor_enabled(cfg, sensor::GROUND_SPEED) {
                    send_speed(d, port);
                }
                if sensor_enabled(cfg, sensor::ALTITUDE) {
                    send_gps_altitude(d, port);
                }
                send_satallite_signal_quality_as_temperature2(d, cfg, self.cycle_num, port);
                if sensor_enabled(cfg, sensor::LAT_LONG) {
                    self.send_gps_lat_long(d, cfg, port);
                }
            } else if d.has(sensors::MAG) {
                send_fake_lat_long_that_allows_heading_display(cfg, port);
            }
        }

        // Alle 5 s
        if self.cycle_num == 40 {
            self.cycle_num = 0;
            send_time(now_ms, port);
        }

        port.write_all(&[PROTOCOL_TAIL]);
    }

    /// Sendet die Spannung über ID_VOLT, geteilt durch die Zellzahl; für die echte
    /// Akkuspannung muss der Empfänger mit der Zellzahl multiplizieren.
    ///
    /// C: src/main/telemetry/frsky_hub.c:351 (`sendVoltageCells`)
    fn send_voltage_cells(&mut self, d: &FlightData, port: &mut impl Serial) {
        let cell_count = d.battery.cell_count;
        let mut cell_voltage = 0u32;
        if cell_count != 0 {
            self.current_cell %= u16::from(cell_count);
            // Der gesendete Wert hat 0,002 V Auflösung (C: Kommentar in `sendVoltageCells`)
            cell_voltage = (u32::from(d.battery.voltage) * 100 + u32::from(cell_count))
                / (u32::from(cell_count) * 2);
        } else {
            self.current_cell = 0;
        }

        let mut data = self.current_cell << 4;
        data |= ((cell_voltage & 0x0ff) << 8) as u16;
        data |= ((cell_voltage & 0xf00) >> 8) as u16;
        write_frame(port, ID_VOLT, data as i16);

        self.current_cell = self.current_cell.wrapping_add(1);
    }

    /// C: src/main/telemetry/frsky_hub.c:325 (`sendGPSLatLong`)
    fn send_gps_lat_long(&mut self, d: &FlightData, cfg: &TelemetryConfig, port: &mut impl Serial) {
        if d.state(state_flag::GPS_FIX) || self.gps_fix_occurred == 1 {
            // Gab es je einen Fix, die letzte bekannte Position senden
            self.gps_fix_occurred = 1;
            send_lat_long([d.gps.lat, d.gps.lon], cfg, port);
        } else {
            // sonst eine erfundene Position, damit OpenTX den Kompasswert anzeigt
            send_fake_lat_long(cfg, port);
        }
    }
}

fn push(buf: &mut [u8; 6], len: &mut usize, byte: u8) {
    if let Some(slot) = buf.get_mut(*len) {
        *slot = byte;
        *len += 1;
    }
}

/// C: src/main/telemetry/frsky_hub.c:147 (`serializeFrSkyHub`)
/// Byte-Stuffing: 0x5E wird 0x5D 0x3E, 0x5D wird 0x5D 0x3D. Nur die zwei
/// Datenbytes werden gestopft, nicht Kennung und Rahmenkopf.
fn serialize(buf: &mut [u8; 6], len: &mut usize, data: u8) {
    match data {
        0x5e => {
            push(buf, len, 0x5d);
            push(buf, len, 0x3e);
        }
        0x5d => {
            push(buf, len, 0x5d);
            push(buf, len, 0x3d);
        }
        _ => push(buf, len, data),
    }
}

/// C: src/main/telemetry/frsky_hub.c:161 (`frSkyHubWriteFrame`)
fn write_frame(port: &mut impl Serial, id: u8, data: i16) {
    let mut buf = [0u8; 6];
    let mut len = 0;
    push(&mut buf, &mut len, PROTOCOL_HEADER);
    push(&mut buf, &mut len, id);
    serialize(&mut buf, &mut len, data as u8);
    serialize(&mut buf, &mut len, (data >> 8) as u8);
    port.write_all(buf.get(..len).unwrap_or(&[]));
}

/// C: src/main/telemetry/frsky_hub.c:181 (`sendAccel`)
fn send_accel(d: &FlightData, port: &mut impl Serial) {
    for (i, axis) in d.acc_adc.iter().enumerate() {
        // C-FIX(F-046): C castete `(int16_t)(acc * acc_1G_rec)` vor dem Multiplizieren
        // mit 1000, wodurch Bruchteile von g verloren gingen (0,5 g ergaben 0 statt 500).
        let milli_g = (*axis * d.acc_1g_rec * 1000.0) as i16;
        write_frame(port, ID_ACC_X.wrapping_add(i as u8), milli_g);
    }
}

/// C: src/main/telemetry/frsky_hub.c:189 (`sendThrottleOrBatterySizeAsRpm`)
fn send_throttle_or_battery_size_as_rpm(d: &FlightData, port: &mut impl Serial) {
    // USE_ESC_SENSOR_TELEMETRY: Drehzahl aus dem Regler; ohne ESC-Sensor oder mit
    // ungültigen Daten bleibt der Wert 0 (C: `getEscSensorData` liefert NULL).
    let data = if d.esc.enabled != 0 && d.esc.combined.data_age < EscReading::INVALID {
        libm::rintf(d.esc.rpm(&d.esc.combined) / 10.0) as i32 as i16
    } else {
        0
    };
    write_frame(port, ID_RPM, data);
}

/// C: src/main/telemetry/frsky_hub.c:213 (`sendTemperature1`)
fn send_temperature1(d: &FlightData, port: &mut impl Serial) {
    // USE_ESC_SENSOR_TELEMETRY: die Temperatur kommt vom Regler, nicht vom Barometer
    let data = if d.esc.enabled != 0 && d.esc.combined.data_age < EscReading::INVALID {
        i16::from(d.esc.combined.temperature)
    } else {
        0
    };
    write_frame(port, ID_TEMPRATURE1, data);
}

/// C: src/main/telemetry/frsky_hub.c:229 (`sendTime`)
fn send_time(now_ms: u32, port: &mut impl Serial) {
    let seconds = now_ms / 1000;
    let minutes = ((seconds / 60) % 60) as u8;
    // Wenn wir länger als eine Stunde fliegen, stimmt ohnehin etwas nicht
    write_frame(port, ID_HOUR_MINUTE, i16::from(minutes) << 8);
    write_frame(port, ID_SECOND, (seconds % 60) as i16);
}

/// Frsky pdf: dddmm.mmmm — .mmmm ist der Dezimalbruch der Minuten.
///
/// C: src/main/telemetry/frsky_hub.c:242 (`GPStoDDDMM_MMMM`)
fn gps_to_dddmm_mmmm(mwiigps: i32, cfg: &TelemetryConfig) -> (i16, i16) {
    let mut absgps = mwiigps.wrapping_abs();
    let deg = absgps / GPS_DEGREES_DIVIDER;
    absgps = (absgps - deg * GPS_DEGREES_DIVIDER) * 60; // übrig gebliebene Minuten * 10^7
    let min = absgps / GPS_DEGREES_DIVIDER;
    let dddmm = if cfg.frsky_coordinate_format == FRSKY_FORMAT_DMS {
        deg * 100 + min
    } else {
        deg * 60 + min
    };
    let mmmm = (absgps - min * GPS_DEGREES_DIVIDER) / 1000;
    (dddmm as i16, mmmm as i16)
}

/// C: src/main/telemetry/frsky_hub.c:260 (`sendLatLong`)
fn send_lat_long(coord: [i32; 2], cfg: &TelemetryConfig, port: &mut impl Serial) {
    let (dddmm, mmmm) = gps_to_dddmm_mmmm(coord[GPS_LATITUDE], cfg);
    write_frame(port, ID_LATITUDE_BP, dddmm);
    write_frame(port, ID_LATITUDE_AP, mmmm);
    let n_s = if coord[GPS_LATITUDE] < 0 { b'S' } else { b'N' };
    write_frame(port, ID_N_S, i16::from(n_s));

    let (dddmm, mmmm) = gps_to_dddmm_mmmm(coord[GPS_LONGITUDE], cfg);
    write_frame(port, ID_LONGITUDE_BP, dddmm);
    write_frame(port, ID_LONGITUDE_AP, mmmm);
    let e_w = if coord[GPS_LONGITUDE] < 0 { b'W' } else { b'E' };
    write_frame(port, ID_E_W, i16::from(e_w));
}

/// C: src/main/telemetry/frsky_hub.c:275 (`sendGpsAltitude`)
fn send_gps_altitude(d: &FlightData, port: &mut impl Serial) {
    // Reale GPS-Höhe nur senden, wenn die Position zuverlässig ist (GPS-Fix)
    let altitude_cm = if d.state(state_flag::GPS_FIX) {
        d.gps.alt_cm
    } else {
        0
    };
    write_frame(port, ID_GPS_ALTIDUTE_BP, (altitude_cm / 100) as i16); // Meter, ganzzahlig
    write_frame(port, ID_GPS_ALTIDUTE_AP, (altitude_cm % 100) as i16); // Meter, Nachkommateil
}

/// C: src/main/telemetry/frsky_hub.c:287 (`sendSatalliteSignalQualityAsTemperature2`)
fn send_satallite_signal_quality_as_temperature2(
    d: &FlightData,
    cfg: &TelemetryConfig,
    cycle_num: u8,
    port: &mut impl Serial,
) {
    let mut satellite = u16::from(d.gps.num_sat);
    if d.gps.pdop > GPS_BAD_QUALITY && cycle_num % 16 < 8 {
        // Jede Sekunde die Genauigkeit statt der Satellitenzahl senden
        satellite = d.gps.pdop.clamp(0, GPS_MAX_DOP_VAL);
    }
    let data = if cfg.frsky_unit == UNIT_IMPERIAL {
        libm::rintf((i32::from(satellite) - 32) as f32 / 1.8f32) as i32 as i16
    } else {
        satellite as i16
    };
    write_frame(port, ID_TEMPRATURE2, data);
}

/// C: src/main/telemetry/frsky_hub.c:303 (`sendSpeed`)
fn send_speed(d: &FlightData, port: &mut impl Serial) {
    if !d.state(state_flag::GPS_FIX) {
        return;
    }
    // Geschwindigkeit in Knoten senden (GPS-Geschwindigkeit ist in cm/s):
    // 1 cm/s = 0,0194384449 kn
    let speed = i32::from(d.gps.ground_speed) * 1944;
    write_frame(port, ID_GPS_SPEED_BP, (speed / 100000) as i16);
    write_frame(port, ID_GPS_SPEED_AP, ((speed / 100) % 100) as i16);
}

/// C: src/main/telemetry/frsky_hub.c:314 (`sendFakeLatLong`)
fn send_fake_lat_long(cfg: &TelemetryConfig, port: &mut impl Serial) {
    // Heading wird in OpenTX nur angezeigt, wenn auch eine Position gesendet wird
    let coord = [
        (0.01f32 * f32::from(cfg.gpsNoFixLatitude) * GPS_DEGREES_DIVIDER as f32) as i32,
        (0.01f32 * f32::from(cfg.gpsNoFixLongitude) * GPS_DEGREES_DIVIDER as f32) as i32,
    ];
    send_lat_long(coord, cfg, port);
}

/// C: src/main/telemetry/frsky_hub.c:392 (`sendVoltageAmp`)
fn send_voltage_amp(d: &FlightData, cfg: &TelemetryConfig, port: &mut impl Serial) {
    let cell_count = d.battery.cell_count;
    let legacy = u32::from(d.battery.legacy_voltage());
    if cfg.frsky_vfas_precision == FRSKY_VFAS_PRECISION_HIGH {
        // Neue Kennung 0x39 sendet die Spannung direkt in 0,1 V Auflösung
        let mut voltage = legacy;
        if cfg.report_cell_voltage != 0 && cell_count != 0 {
            voltage /= u32::from(cell_count);
        }
        write_frame(port, ID_VOLTAGE_AMP, voltage as i16);
    } else {
        // In 0,2 V Auflösung senden
        // C-FIX(F-047): C rechnete `voltage *= 110 / 21` mit Ganzzahldivision, also mit
        // Faktor 5 statt 5,238 — die Spannung kam 4,5 % zu tief an.
        let mut voltage = legacy * 110 / 21;
        if cfg.report_cell_voltage != 0 && cell_count != 0 {
            voltage /= u32::from(cell_count);
        }
        write_frame(port, ID_VOLTAGE_AMP_BP, (voltage / 100) as i16);
        write_frame(port, ID_VOLTAGE_AMP_AP, (((voltage % 100) + 5) / 10) as i16);
    }
}

/// C: src/main/telemetry/frsky_hub.c:415 (`sendAmperage`)
fn send_amperage(d: &FlightData, port: &mut impl Serial) {
    write_frame(port, ID_CURRENT, (d.battery.amperage / 10) as u16 as i16);
}

/// C: src/main/telemetry/frsky_hub.c:420 (`sendFuelLevel`)
fn send_fuel_level(d: &FlightData, port: &mut impl Serial) {
    let data = if d.battery.capacity > 0 {
        i16::from(d.battery.percentage_remaining())
    } else {
        d.battery.mah_drawn.clamp(0, 0xFFFF) as u16 as i16
    };
    write_frame(port, ID_FUEL_LEVEL, data);
}

/// C: src/main/telemetry/frsky_hub.c:432 (`sendFakeLatLongThatAllowsHeadingDisplay`)
fn send_fake_lat_long_that_allows_heading_display(cfg: &TelemetryConfig, port: &mut impl Serial) {
    // Heading wird in OpenTX nur angezeigt, wenn auch eine Position gesendet wird
    send_lat_long([GPS_DEGREES_DIVIDER, GPS_DEGREES_DIVIDER], cfg, port);
}

/// C: src/main/telemetry/frsky_hub.c:443 (`sendHeading`)
fn send_heading(d: &FlightData, port: &mut impl Serial) {
    let [_, _, yaw] = d.attitude;
    write_frame(port, ID_COURSE_BP, yaw / 10);
    write_frame(port, ID_COURSE_AP, 0);
}
