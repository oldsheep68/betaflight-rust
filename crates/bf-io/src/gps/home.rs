// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/gps.c
//! Startpunkt, Entfernung, Richtung und geflogene Strecke.

use bf_common::maths::{atan2_approx, cos_approx};
use bf_common::vector::Vector2;
use bf_config::gen_pg::GpsConfig;

use super::GpsState;

/// C: `GPS_DEGREES_DIVIDER` (src/main/io/gps.h:34)
const GPS_DEGREES_DIVIDER: i32 = 10_000_000;

/// C: `EARTH_ANGLE_TO_CM` (src/main/io/gps.h:35), 1.113195 cm je Längeneinheit am Äquator
const EARTH_ANGLE_TO_CM: f32 = 111.3195f32 * 1000.0 * 100.0 / GPS_DEGREES_DIVIDER as f32;

/// C: `GPS_DISTANCE_FLOWN_MIN_SPEED_THRESHOLD_CM_S` (src/main/io/gps.c:81)
const GPS_DISTANCE_FLOWN_MIN_SPEED_THRESHOLD_CM_S: u16 = 15;

/// C: `DEGREES_TO_RADIANS` (src/main/common/maths.h:44); `RAD` ist bitgleich 0.0174532925f32
#[allow(clippy::excessive_precision)] // Literal wie in C, bitgleich zu `M_PIf / 180.0f`
fn degrees_to_radians(x: f32) -> f32 {
    x * 0.0174532925f32
}

/// C: `RADIANS_TO_DEGREES` (src/main/common/maths.h:45)
#[allow(clippy::excessive_precision)] // Literal wie in C, bitgleich zu `M_PIf / 180.0f`
fn radians_to_degrees(x: f32) -> f32 {
    x / 0.0174532925f32
}

/// C: `gpsLocation_t` (src/main/io/gps.h:226)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Location {
    /// Grad mal 10^7
    pub lat: i32,
    pub lon: i32,
    /// Höhe in cm. C: `altCm`
    pub alt_cm: i32,
}

/// Startpunkt und die daraus abgeleiteten Werte. Der Aufrufer besitzt den Zustand,
/// in C sind das Modulvariablen und `static`-Variablen in Funktionen.
pub struct Home {
    /// Skalierung der Längengrade zu den Polen hin. C: `GPS_cosLat` (src/main/io/gps.c:2988), Anfang 1.0
    cos_lat: f32,
    /// C: `STATE(GPS_FIX_HOME)`
    home_set: bool,
    /// Letzte Lösung für die Strecke. C: `lastLLH` in `GPS_calculateDistanceFlown` (src/main/io/gps.c:3002)
    last_llh: Location,
    /// C: `GPS_distanceFlownInCm` (src/main/io/gps.c:79)
    distance_flown_cm: u32,
    /// C: `GPS_distanceToHomeCm` (src/main/io/gps.c:77)
    distance_to_home_cm: u32,
    /// C: `currentGpsStamp` (src/main/io/gps.c:109)
    stamp: u16,
    /// C: `gpsDataIntervalSeconds` (src/main/io/gps.c:107), Anfang 0.1
    interval_s: f32,
    /// C: `gpsDataFrequencyHz` (src/main/io/gps.c:108), Anfang 10
    frequency_hz: f32,
}

impl Default for Home {
    fn default() -> Self {
        Self::new()
    }
}

impl Home {
    pub fn new() -> Self {
        Self {
            cos_lat: 1.0,
            home_set: false,
            last_llh: Location::default(),
            distance_flown_cm: 0,
            distance_to_home_cm: 0,
            stamp: 0,
            interval_s: 0.1,
            frequency_hz: 10.0,
        }
    }

    /// Beim Scharfschalten und Abgleich des Kreisels. `min_sats`: C `gnssGetMinSats`.
    /// C: src/main/io/gps.c:3018 (`GPS_reset_home_position`) ohne die UBLOX-Abfrage
    pub fn reset(&mut self, gps: &mut GpsState, cfg: &GpsConfig, min_sats: u8) {
        if (!self.home_set || cfg.gps_set_home_point_once == 0)
            && gps.fix
            && gps.data.num_sat >= min_sats
        {
            // those checks are always true for tryArm, but may not be true for gyro cal
            gps.data.home_lat = gps.data.lat;
            gps.data.home_lon = gps.data.lon;
            gps.data.home_alt_cm = gps.data.alt_cm;
            self.calc_longitude_scaling(gps.data.lat);
            self.home_set = true;
        }
        self.calculate_distance_flown(true, gps, cfg, false); // Initialize
    }

    /// Startpunkt verwerfen. C: `DISABLE_STATE(GPS_FIX_HOME)` in `gpsUpdate` (src/main/io/gps.c:1661)
    pub fn clear(&mut self) {
        self.home_set = false;
    }

    /// Nach jeder neuen Lösung; schreibt `distance_to_home`, `direction_to_home`.
    /// C: src/main/io/gps.c:3100 (`onGpsNewData`)
    pub fn update(&mut self, gps: &mut GpsState, cfg: &GpsConfig, armed: bool) {
        if !gps.fix {
            // if we don't have a 3D fix don't give data to GPS rescue
            return;
        }
        self.stamp = self.stamp.wrapping_add(1); // new GPS data available
                                                 // range for navIntervalMs is constrained to 50 - 2500
        self.interval_s = gps.nav_interval_ms as f32 * 0.001f32;
        self.frequency_hz = 1.0f32 / self.interval_s;
        self.calculate_distance_and_direction_to_home(gps);
        if armed {
            self.calculate_distance_flown(false, gps, cfg, armed);
        }
    }

    /// C: `STATE(GPS_FIX_HOME)`
    pub fn is_set(&self) -> bool {
        self.home_set
    }

    /// C: `GPS_distanceToHomeCm` (src/main/io/gps.c:77)
    pub fn distance_cm(&self) -> u32 {
        self.distance_to_home_cm
    }

    /// C: `GPS_distanceFlownInCm` (src/main/io/gps.c:79)
    pub fn flown_cm(&self) -> u32 {
        self.distance_flown_cm
    }

    /// C: src/main/io/gps.c:3145 (`getGpsDataIntervalSeconds`)
    pub fn interval_s(&self) -> f32 {
        self.interval_s
    }

    /// C: src/main/io/gps.c:3150 (`getGpsDataFrequencyHz`)
    pub fn frequency_hz(&self) -> f32 {
        self.frequency_hz
    }

    /// C: `currentGpsStamp` (src/main/io/gps.c:109)
    pub fn stamp(&self) -> u16 {
        self.stamp
    }

    /// C: src/main/io/gps.c:3155 (`getGpsCosLat`)
    pub fn cos_lat(&self) -> f32 {
        self.cos_lat
    }

    /// Skalierung der Längengrade aus der Breite des Startpunkts.
    /// C: src/main/io/gps.c:2992 (`GPS_calc_longitude_scaling`)
    fn calc_longitude_scaling(&mut self, lat: i32) {
        // this is used to offset the shrinking longitude as we go towards the poles
        // longitude difference * scale is approximate distance in degrees
        self.cos_lat = cos_approx(degrees_to_radians(lat as f32 / GPS_DEGREES_DIVIDER as f32));
    }

    /// Geflogene Strecke seit dem Scharfschalten; `initialize` setzt sie zurück.
    /// C: src/main/io/gps.c:3000 (`GPS_calculateDistanceFlown`)
    fn calculate_distance_flown(
        &mut self,
        initialize: bool,
        gps: &GpsState,
        cfg: &GpsConfig,
        armed: bool,
    ) {
        let llh = Location {
            lat: gps.data.lat,
            lon: gps.data.lon,
            alt_cm: gps.data.alt_cm,
        };
        if initialize {
            self.distance_flown_cm = 0;
        } else if self.home_set && armed {
            let speed = if cfg.gps_use_3d_speed != 0 {
                gps.data.speed_3d
            } else {
                gps.data.ground_speed
            };
            // Only add up movement when speed is faster than minimum threshold
            if speed > GPS_DISTANCE_FLOWN_MIN_SPEED_THRESHOLD_CM_S {
                let (dist, _) =
                    self.distance_bearing(&llh, &self.last_llh, cfg.gps_use_3d_speed != 0);
                self.distance_flown_cm = self.distance_flown_cm.wrapping_add(dist);
            }
        }
        self.last_llh = llh;
    }

    /// Entfernung in cm und Richtung in 0,01 Grad.
    /// C: src/main/io/gps.c:3047 (`GPS_distance_cm_bearing`)
    ///
    /// C-COMPAT(F-068): Wie in C bleibt der Sprung am 180. Längengrad hier unberücksichtigt
    /// (dort "TO DO : handle crossing the 180 degree meridian"), `distance_2d` behandelt ihn.
    pub fn distance_bearing(
        &self,
        from: &Location,
        to: &Location,
        with_altitude: bool,
    ) -> (u32, i32) {
        // Get distance between two points in cm using spherical to Cartesian transform
        // One latitude unit, or one longitude unit at the equator, equals 1.113195 cm.
        // Get bearing from pos1 to pos2, returns values with 0.01 degree precision
        let d_lat = to.lat.wrapping_sub(from.lat) as f32 * EARTH_ANGLE_TO_CM;
        // convert to local angle
        let d_lon = to.lon.wrapping_sub(from.lon) as f32 * self.cos_lat * EARTH_ANGLE_TO_CM;
        let d_alt = if with_altitude {
            to.alt_cm.wrapping_sub(from.alt_cm) as f32
        } else {
            0.0
        };
        let dist = libm::sqrtf(d_lat * d_lat + d_lon * d_lon + d_alt * d_alt) as u32;
        // Convert the output to 100xdeg / adjust to clockwise from North
        let mut bearing =
            (9000.0f32 - radians_to_degrees(atan2_approx(d_lat, d_lon)) * 100.0f32) as i32;
        if bearing < 0 {
            bearing += 36000;
        }
        (dist, bearing)
    }

    /// Entfernung und Richtung zum Startpunkt in die Lösung schreiben.
    /// C: src/main/io/gps.c:3065 (`GPS_calculateDistanceAndDirectionToHome`)
    fn calculate_distance_and_direction_to_home(&mut self, gps: &mut GpsState) {
        if self.home_set {
            let from = Location {
                lat: gps.data.lat,
                lon: gps.data.lon,
                alt_cm: gps.data.alt_cm,
            };
            let home = Location {
                lat: gps.data.home_lat,
                lon: gps.data.home_lon,
                alt_cm: gps.data.home_alt_cm,
            };
            let (dist, dir) = self.distance_bearing(&from, &home, false);
            gps.data.distance_to_home = (dist / 100) as u16; // m
            self.distance_to_home_cm = dist; // cm
            gps.data.direction_to_home = (dir / 10) as i16; // degrees * 10 or decidegrees
        } else {
            // If we don't have home set, do not display anything
            gps.data.distance_to_home = 0;
            self.distance_to_home_cm = 0;
            gps.data.direction_to_home = 0;
        }
    }

    /// Siehe [`distance_2d`], mit dem zuletzt berechneten `cos_lat`.
    pub fn distance_2d(&self, from: &Location, to: &Location) -> Vector2 {
        distance_2d(self.cos_lat, from, to)
    }
}

/// Osten und Norden in cm als lokaler, kartesischer ENU-Vektor; Parameterreihenfolge from, to.
/// `cos_lat`: siehe [`Home::cos_lat`]. C: src/main/io/gps.c:3084 (`GPS_distance2d`)
pub fn distance_2d(cos_lat: f32, from: &Location, to: &Location) -> Vector2 {
    // return distance vector in local, cartesian ENU coordinates
    let mut delta_lon = to.lon.wrapping_sub(from.lon);
    // In case we crossed the 180° meridian
    // Anzahl der Längengrad-Schritte in 180 Grad. C: `deg180`
    const DEG180: i32 = 180 * GPS_DEGREES_DIVIDER;
    if delta_lon > DEG180 {
        // 360 * GPS_DEGREES_DIVIDER overflows int32_t, so use 180 twice
        delta_lon = delta_lon.wrapping_sub(DEG180).wrapping_sub(DEG180);
    } else if delta_lon <= -DEG180 {
        delta_lon = delta_lon.wrapping_add(DEG180).wrapping_add(DEG180);
    }
    Vector2 {
        // East-West distance, positive East
        x: delta_lon as f32 * cos_lat * EARTH_ANGLE_TO_CM,
        // North-South distance, positive North
        y: to.lat.wrapping_sub(from.lat) as f32 * EARTH_ANGLE_TO_CM,
    }
}
