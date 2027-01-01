+++
id = "T-1243"
title = "GPS: Startpunkt, Entfernung und Richtung"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-GPS-001"]
targets = []
paths = ["crates/bf-io/src/gps/home.rs", "crates/bf-io/tests/gps_home.rs"]
context = [
  "ref/betaflight/src/main/io/gps.h:33-42",
  "ref/betaflight/src/main/io/gps.c:411-418",
  "ref/betaflight/src/main/io/gps.c:81-81",
  "ref/betaflight/src/main/io/gps.c:2988-3126",
  "crates/bf-io/src/gps/mod.rs",
  "crates/bf-io/src/data.rs:62-104",
  "crates/bf-io/tests/common/mod.rs:348-357",
  "crates/bf-io/tests/common/mod.rs:360-363",
  "crates/bf-io/tests/common/mod.rs:366-430",
  "crates/bf-common/src/maths.rs:130-162",
  "crates/bf-common/src/vector.rs:8-11",
]

[[test]]
id = "T-1243-1"
level = "host"
command = 'cargo test -p bf-io --test gps_home'
measure = 'Entfernung, Richtung und Strecke gegen C'
expect = 'gleich'
verifies = ["REQ-GPS-001"]
+++

# GPS: Startpunkt, Entfernung und Richtung

## Ziel
Merkt sich den Startpunkt und berechnet Entfernung, Richtung und geflogene Strecke.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// C: gpsLocation_t
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Location { pub lat: i32, pub lon: i32, pub alt_cm: i32 }
pub struct Home { … }           // GPS_cosLat (Anfang 1.0), STATE(GPS_FIX_HOME), lastLLH, Strecke, currentGpsStamp, Abstand der Lösungen
impl Home {
    pub fn new() -> Self;
    /// Beim Scharfschalten und Abgleich des Kreisels. `min_sats`: C gnssGetMinSats. C: GPS_reset_home_position ohne die UBLOX-Abfrage
    pub fn reset(&mut self, gps: &mut GpsState, cfg: &GpsConfig, min_sats: u8);
    /// Nach jeder neuen Lösung; schreibt `distance_to_home`, `direction_to_home`. C: onGpsNewData
    pub fn update(&mut self, gps: &mut GpsState, cfg: &GpsConfig, armed: bool);
    pub fn is_set(&self) -> bool;                         // C: STATE(GPS_FIX_HOME)
    pub fn distance_cm(&self) -> u32;                     // C: GPS_distanceToHomeCm
    pub fn flown_cm(&self) -> u32;                        // C: GPS_distanceFlownInCm
    pub fn interval_s(&self) -> f32;                      // C: getGpsDataIntervalSeconds, Anfang 0.1
    pub fn frequency_hz(&self) -> f32;                    // C: getGpsDataFrequencyHz, Anfang 10
    pub fn stamp(&self) -> u16;                           // C: currentGpsStamp
    pub fn cos_lat(&self) -> f32;                         // C: getGpsCosLat
    /// Entfernung in cm und Richtung in 0,01 Grad. C: GPS_distance_cm_bearing
    pub fn distance_bearing(&self, from: &Location, to: &Location, with_altitude: bool) -> (u32, i32);
    /// Osten und Norden in cm. C: GPS_distance2d
    pub fn distance_2d(&self, from: &Location, to: &Location) -> Vector2;
}
```

## Vorgaben
- `f32` bitgleich, Reihenfolge wie in C: `EARTH_ANGLE_TO_CM` ist `111.3195f32 * 1000.0 * 100.0 / 10_000_000.0`. Die Differenz der Koordinaten ist `i32` (`wrapping_sub`), erst danach `f32`.
- `RADIANS_TO_DEGREES(x)` ist `x / 0.0174532925f32`, `DEGREES_TO_RADIANS(x)` ist `x * 0.0174532925f32`.
- Startpunkt in `gps.data.home_lat`, `home_lon`, `home_alt_cm` ablegen, nur dort.
- `C-COMPAT(F-068)`: `distance_bearing` berücksichtigt den 180. Längengrad nicht, `distance_2d` schon.
- Entfernung in m ist `u16` und wird mit `as` gekürzt, Richtung `i16`.
- `update` ohne Fix ändert nichts. Die Strecke wächst nur mit Startpunkt, scharf und schneller als 15 cm/s.
- `lastLLH` wird auch beim Zurücksetzen der Strecke übernommen.
- Der Rundenzähler (`gpsLapTimerNewGpsData`) entfällt.

## Tests
Testdatei beginnt mit `mod common;`. Start mit `boot_gps(0, …)`; Lösung in C über `fc.write("gpsSol", [lat, lon, alt])`, `stateFlags`, `armingFlags`; dann `GPS_reset_home_position` oder `onGpsNewData` rufen.
- `distance_bearing` und `distance_2d` gegen `GPS_distance_cm_bearing` und `GPS_distance2d`: 100000 Paare, nah (bis 5 km) und fern, alle Breiten −85 bis 85 Grad, beide Seiten des 180. Längengrads, gleiche Punkte; `GPS_cosLat` vorher mit `GPS_calc_longitude_scaling` setzen und über `reset` in Rust
- 200 Abläufe mit je 300 Lösungen: Fix kommt und geht, Satelliten 0 bis 20, scharf und unscharf, Geschwindigkeit 0 bis 5000 cm/s, `gps_set_home_point_once`, `gps_use_3d_speed`, Abstand 50 bis 2500 ms
- nach jedem Schritt gleich: `GPS_distanceToHome`, `GPS_distanceToHomeCm`, `GPS_directionToHome`, `GPS_distanceFlownInCm`, `GPS_home_llh`, `gps.c:currentGpsStamp`, `getGpsDataIntervalSeconds`, `getGpsDataFrequencyHz`, `getGpsCosLat`
- `minSats` steht in C in `gpsRescueConfig`; den Wert mit `gnssGetMinSats` abfragen

## Nicht im Umfang
- GPS-Rettung, Rundenzähler, Abschalten der Satellitenliste beim Scharfschalten

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
