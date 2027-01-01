// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/blackbox/blackbox.c

//! Datenrahmen des Flugschreibers: I-, P-, S-, H- und G-Rahmen.
//!
//! Der Aufrufer trägt den neuen Messpunkt über [`Frames::current`] ein und ruft dann
//! [`Frames::intra`] oder [`Frames::inter`]; die Rahmen entsprechen byteweise den
//! C-Funktionen `writeIntraframe` und `writeInterframe`. Flügelflugzeuge (`USE_WING`)
//! und Staurohr (`USE_PITOT`) gibt es in der Portierung nicht; der Abstandssensor
//! (`USE_RANGEFINDER`) ist dagegen immer dabei.

use super::encoding::{
    signed_16vb_array, signed_vb, signed_vb_array, tag2_3s32, tag8_4s16, tag8_8svb, unsigned_vb,
    Sink,
};
use super::{condition, Conditions, MainState, SlowState};
use crate::data::GpsData;
use crate::gps::time;
use crate::gps::DateTime;

/// Bleibt während einer Aufzeichnung gleich
#[derive(Clone, Copy, Debug, Default)]
pub struct Layout {
    pub conditions: Conditions,
    pub motor_count: u8,
    /// C: lrintf entfällt, C rechnet `motor[0] - getMotorOutputLow()` in f32
    pub motor_output_low: f32,
    /// Spannung beim Start. C: vbatReference
    pub vbat_reference: u16,
}

/// Gelöster Ort, wie ihn die GPS-Rahmen schreiben. C: `gpsLocation_t`.
/// C speichert auch `altCm` in `gpsHistory`, liest es aber nirgends; die Vergleiche
/// in `blackboxShouldLogGpsHomeFrame` und `blackboxLogIteration` prüfen nur lat/lon.
#[derive(Clone, Copy, Default)]
struct Point {
    lat: i32,
    lon: i32,
}

impl Point {
    const ZERO: Self = Self { lat: 0, lon: 0 };
}

/// Nullmesspunkt für die const-Erzeugung. C: statisch genullter `blackboxHistoryRing`
const EMPTY_STATE: MainState = MainState {
    time: 0,
    pid_p: [0; 3],
    pid_i: [0; 3],
    pid_d: [0; 3],
    pid_f: [0; 3],
    pid_s: [0; 3],
    rc_command: [0; 4],
    setpoint: [0; 4],
    gyro: [0; 3],
    gyro_unfiltered: [0; 3],
    acc: [0; 3],
    quaternion: [0; 3],
    debug: [0; 8],
    motor: [0; 8],
    servo: [0; 8],
    erpm: [0; 8],
    vbat: 0,
    amperage: 0,
    baro_alt: 0,
    mag: [0; 3],
    rssi: 0,
    surface: 0,
};

/// Die letzten drei Messpunkte und die zuletzt geschriebenen GPS-Daten
pub struct Frames {
    /// Ring der Messpunkte, `cur`/`prev1`/`prev2` zeigen hinein.
    /// C: `blackboxHistoryRing` und `blackboxHistory`
    history: [MainState; 3],
    cur: usize,
    prev1: usize,
    prev2: usize,
    /// Zuletzt geschriebener Startpunkt. C: `gpsHistory.GPS_home`
    gps_home: Point,
    /// Zuletzt geschriebene Position. C: `gpsHistory.GPS_coord`
    gps_coord: Point,
    /// C: `gpsHistory.GPS_numSat`
    gps_num_sat: u8,
}

impl Default for Frames {
    fn default() -> Self {
        Self::new()
    }
}

impl Frames {
    /// C: statische Initialisierung von `blackboxHistoryRing`, `blackboxHistory` und `gpsHistory`
    pub const fn new() -> Self {
        Self {
            history: [EMPTY_STATE; 3],
            cur: 0,
            prev1: 1,
            prev2: 2,
            gps_home: Point::ZERO,
            gps_coord: Point::ZERO,
            gps_num_sat: 0,
        }
    }

    /// Beginn einer Aufzeichnung: C setzt Zeiger zurück und löscht gpsHistory, die Messpunkte bleiben.
    /// C: Teil von blackboxStart (src/main/blackbox/blackbox.c:1119)
    pub fn start(&mut self) {
        self.cur = 0;
        self.prev1 = 1;
        self.prev2 = 2;
        self.gps_home = Point::ZERO;
        self.gps_coord = Point::ZERO;
        self.gps_num_sat = 0;
    }

    /// Hier trägt der Aufrufer den neuen Messpunkt ein. C: *blackboxHistory[0]
    pub fn current(&mut self) -> &mut MainState {
        &mut self.history[self.cur]
    }

    /// C: writeIntraframe (src/main/blackbox/blackbox.c:678)
    pub fn intra(&mut self, out: &mut impl Sink, layout: &Layout, iteration: u32) {
        let cur = self.history[self.cur];
        let c = layout.conditions;

        out.write(b'I');

        unsigned_vb(out, iteration);
        unsigned_vb(out, cur.time);

        if c.has(condition::PID) {
            signed_vb_array(out, &cur.pid_p);
            signed_vb_array(out, &cur.pid_i);

            // Den aktuellen D-Anteil nicht schreiben, wenn die zugehörige PID-Einstellung 0 ist
            for (x, &d) in cur.pid_d.iter().enumerate() {
                if c.has(condition::NONZERO_PID_D_0 + x as u8) {
                    signed_vb(out, d);
                }
            }

            signed_vb_array(out, &cur.pid_f);
        }

        if c.has(condition::RC_COMMANDS) {
            // Roll, Pitch und Gier zuerst:
            signed_16vb_array(out, &cur.rc_command[..3]);

            /*
             * Das Gas getrennt vom Rest der RC-Daten schreiben, es ist vorzeichenlos.
             * Das Gas liegt im Bereich [PWM_RANGE_MIN..PWM_RANGE_MAX]:
             */
            unsigned_vb(out, i32::from(cur.rc_command[3]) as u32);
        }

        if c.has(condition::SETPOINT) {
            // Sollwert Roll, Pitch, Gier und Gas
            signed_16vb_array(out, &cur.setpoint);
        }

        if c.has(condition::VBAT) {
            /*
             * Die Spannung soll im Flugverlauf sinken, darum die Differenz zur Referenz
             * speichern:
             *
             * 14 Bit schreiben, auch wenn die Zahl negativ ist (sonst wären es 32 Bit)
             */
            unsigned_vb(
                out,
                ((i32::from(layout.vbat_reference) - i32::from(cur.vbat)) & 0x3FFF) as u32,
            );
        }

        if c.has(condition::AMPERAGE_ADC) {
            // 12-Bit-Wert direkt vom ADC
            signed_vb(out, cur.amperage);
        }

        if c.has(condition::MAG) {
            signed_16vb_array(out, &cur.mag);
        }

        if c.has(condition::BARO) {
            signed_vb(out, cur.baro_alt);
        }

        if c.has(condition::RANGEFINDER) {
            signed_vb(out, cur.surface);
        }

        if c.has(condition::RSSI) {
            unsigned_vb(out, u32::from(cur.rssi));
        }

        if c.has(condition::GYRO) {
            signed_16vb_array(out, &cur.gyro);
        }

        if c.has(condition::GYROUNFILT) {
            signed_16vb_array(out, &cur.gyro_unfiltered);
        }

        if c.has(condition::ACC) {
            signed_16vb_array(out, &cur.acc);
        }

        if c.has(condition::ATTITUDE) {
            signed_16vb_array(out, &cur.quaternion);
        }

        if c.has(condition::DEBUG_LOG) {
            signed_16vb_array(out, &cur.debug);
        }

        // C-FIX(F-084): C schreibt motor[0] schon bei eingeschalteter Feldgruppe Motoren,
        // auch ohne Motoren; hier entscheidet AT_LEAST_MOTORS_1 (mindestens ein Motor).
        if c.has(condition::AT_LEAST_MOTORS_1) {
            // Motoren können unter der Mindestausgabe liegen, wenn nicht scharf ist
            unsigned_vb(
                out,
                (f32::from(cur.motor[0]) - layout.motor_output_low) as u32,
            );

            // Motoren ähneln einander, darum sagt motor[0] die übrigen voraus
            for &m in cur
                .motor
                .iter()
                .skip(1)
                .take(layout.motor_count.saturating_sub(1) as usize)
            {
                signed_vb(out, i32::from(m) - i32::from(cur.motor[0]));
            }
        }

        if c.has(condition::SERVOS) {
            let mut values = [0i32; 8];
            for (v, &s) in values.iter_mut().zip(cur.servo.iter()) {
                *v = i32::from(s) - 1500;
            }
            tag8_8svb(out, &values);
        }

        for (x, &e) in cur
            .erpm
            .iter()
            .enumerate()
            .take(layout.motor_count as usize)
        {
            if c.has(condition::MOTOR_1_HAS_RPM + x as u8) {
                unsigned_vb(out, i32::from(e) as u32);
            }
        }

        // Rotate our history buffers:

        // The current state becomes the new "before" state
        self.prev1 = self.cur;
        // And since we have no other history, we also use it for the "before, before" state
        self.prev2 = self.cur;
        // And advance the current state over to a blank space ready to be filled
        self.cur = (self.cur + 1) % 3;
    }

    /// C: writeInterframe (src/main/blackbox/blackbox.c:851)
    pub fn inter(&mut self, out: &mut impl Sink, layout: &Layout) {
        let cur = self.history[self.cur];
        let last = self.history[self.prev1];
        let before = self.history[self.prev2];
        let c = layout.conditions;

        out.write(b'P');

        // No need to store iteration count since its delta is always 1

        /*
         * Da die Differenz der Differenzen aufeinanderfolgender Zeiten fast null ist
         * (wegen des gleichmässigen Takts), second-order Differenzen verwenden.
         */
        signed_vb(
            out,
            cur.time
                .wrapping_sub(2u32.wrapping_mul(last.time))
                .wrapping_add(before.time) as i32,
        );

        if c.has(condition::PID) {
            let mut deltas = [0i32; 3];
            for (d, (&a, &b)) in deltas
                .iter_mut()
                .zip(cur.pid_p.iter().zip(last.pid_p.iter()))
            {
                *d = a.wrapping_sub(b);
            }
            signed_vb_array(out, &deltas);

            /*
             * Das PID-I-Feld ändert sich sehr langsam, meist +-2, darum eine Kodierung,
             * die alle drei Felder in einem Byte unterbringen kann.
             */
            for (d, (&a, &b)) in deltas
                .iter_mut()
                .zip(cur.pid_i.iter().zip(last.pid_i.iter()))
            {
                *d = a.wrapping_sub(b);
            }
            tag2_3s32(out, &deltas);

            /*
             * Der D-Anteil ist bei Gier häufig null, dann ist das Ergebnis der Rechnung
             * immer null. Also D-Ergebnisse nicht aufzeichnen, wenn die D-Anteile null sind.
             */
            for (x, (&a, &b)) in cur.pid_d.iter().zip(last.pid_d.iter()).enumerate() {
                if c.has(condition::NONZERO_PID_D_0 + x as u8) {
                    signed_vb(out, a.wrapping_sub(b));
                }
            }

            for (d, (&a, &b)) in deltas
                .iter_mut()
                .zip(cur.pid_f.iter().zip(last.pid_f.iter()))
            {
                *d = a.wrapping_sub(b);
            }
            signed_vb_array(out, &deltas);
        }

        /*
         * RC bleibt viele Rahmen gleich oder ziemlich klein, darum eine Kodierung,
         * die mehrere Werte pro Byte unterbringen kann:
         */
        let mut rc_deltas = [0i32; 4];
        let mut setpoint_deltas = [0i32; 4];
        for x in 0..4 {
            rc_deltas[x] = i32::from(cur.rc_command[x]) - i32::from(last.rc_command[x]);
            setpoint_deltas[x] = i32::from(cur.setpoint[x]) - i32::from(last.setpoint[x]);
        }

        if c.has(condition::RC_COMMANDS) {
            tag8_4s16(out, &rc_deltas);
        }
        if c.has(condition::SETPOINT) {
            tag8_4s16(out, &setpoint_deltas);
        }

        // Sensoren prüfen, die periodisch aktualisiert werden (Differenzen sind normalerweise null)
        let mut deltas = [0i32; 8];
        let mut count = 0usize;

        if c.has(condition::VBAT) {
            deltas[count] = i32::from(cur.vbat) - i32::from(last.vbat);
            count += 1;
        }

        if c.has(condition::AMPERAGE_ADC) {
            deltas[count] = cur.amperage.wrapping_sub(last.amperage);
            count += 1;
        }

        if c.has(condition::MAG) {
            for x in 0..3 {
                deltas[count] = i32::from(cur.mag[x]) - i32::from(last.mag[x]);
                count += 1;
            }
        }

        if c.has(condition::BARO) {
            deltas[count] = cur.baro_alt.wrapping_sub(last.baro_alt);
            count += 1;
        }

        if c.has(condition::RANGEFINDER) {
            deltas[count] = cur.surface.wrapping_sub(last.surface);
            count += 1;
        }

        if c.has(condition::RSSI) {
            deltas[count] = i32::from(cur.rssi) - i32::from(last.rssi);
            count += 1;
        }

        tag8_8svb(out, &deltas[..count]);

        // Gyros, Beschleunigung und Motoren rauschen, darum sagt der Mittelwert der
        // Geschichte ihre Werte voraus:
        if c.has(condition::GYRO) {
            average_predictor(out, &cur.gyro, &last.gyro, &before.gyro, 3);
        }
        if c.has(condition::GYROUNFILT) {
            average_predictor(
                out,
                &cur.gyro_unfiltered,
                &last.gyro_unfiltered,
                &before.gyro_unfiltered,
                3,
            );
        }

        if c.has(condition::ACC) {
            average_predictor(out, &cur.acc, &last.acc, &before.acc, 3);
        }

        if c.has(condition::ATTITUDE) {
            average_predictor(
                out,
                &cur.quaternion,
                &last.quaternion,
                &before.quaternion,
                3,
            );
        }

        if c.has(condition::DEBUG_LOG) {
            average_predictor(out, &cur.debug, &last.debug, &before.debug, 8);
        }

        // C-FIX(F-084): wie im I-Rahmen entscheidet AT_LEAST_MOTORS_1, nicht die Feldgruppe
        if c.has(condition::AT_LEAST_MOTORS_1) {
            average_predictor(
                out,
                &cur.motor,
                &last.motor,
                &before.motor,
                layout.motor_count as usize,
            );
        }

        if c.has(condition::SERVOS) {
            let mut values = [0i32; 8];
            for (v, (&a, &b)) in values
                .iter_mut()
                .zip(cur.servo.iter().zip(last.servo.iter()))
            {
                *v = i32::from(a) - i32::from(b);
            }
            tag8_8svb(out, &values);
        }

        for (x, (&a, &b)) in cur
            .erpm
            .iter()
            .zip(last.erpm.iter())
            .enumerate()
            .take(layout.motor_count as usize)
        {
            if c.has(condition::MOTOR_1_HAS_RPM + x as u8) {
                signed_vb(out, i32::from(a) - i32::from(b));
            }
        }

        // Rotate our history buffers
        self.prev2 = self.prev1;
        self.prev1 = self.cur;
        self.cur = (self.cur + 1) % 3;
    }

    /// C: writeSlowFrame ohne den Zähler (src/main/blackbox/blackbox.c:1021)
    pub fn slow(out: &mut impl Sink, state: &SlowState) {
        out.write(b'S');

        unsigned_vb(out, state.flight_mode_flags);
        unsigned_vb(out, u32::from(state.state_flags));

        /*
         * Meistens können diese drei Werte in einem Byte untergebracht werden:
         */
        tag2_3s32(
            out,
            &[
                i32::from(state.failsafe_phase),
                if state.rx_signal { 1 } else { 0 },
                if state.rx_channels_valid { 1 } else { 0 },
            ],
        );
    }

    /// C: writeGPSHomeFrame (src/main/blackbox/blackbox.c:1230)
    pub fn gps_home(&mut self, out: &mut impl Sink, gps: &GpsData) {
        out.write(b'H');

        signed_vb(out, gps.home_lat);
        signed_vb(out, gps.home_lon);
        signed_vb(out, gps.home_alt_cm / 10); // Höhe des Startpunkts in Schritten von 0,1 m
        unsigned_vb(out, epoch(gps));

        self.gps_home = Point {
            lat: gps.home_lat,
            lon: gps.home_lon,
        };
    }

    /// `use_3d`: GpsConfig::gps_use_3d_speed. C: writeGPSFrame (src/main/blackbox/blackbox.c:1242)
    pub fn gps(
        &mut self,
        out: &mut impl Sink,
        layout: &Layout,
        gps: &GpsData,
        use_3d: bool,
        now_us: u32,
    ) {
        out.write(b'G');

        /*
         * Wenn jede Runde aufgezeichnet wird, steht ein GPS-Rahmen immer direkt nach einem
         * Rahmen mit dem currentTime-Zeitstempel im Log, der Leser kann also dessen
         * Zeitstempel verwenden.
         *
         * Wenn nicht jede Runde aufgezeichnet wird, muss die Zeit dieses GPS-Rahmens
         * gespeichert werden.
         */
        if layout.conditions.has(condition::NOT_LOGGING_EVERY_FRAME) {
            // Die Zeit des letzten Rahmens im Hauptlog vorhersagen
            unsigned_vb(out, now_us.wrapping_sub(self.history[self.prev1].time));
        }

        unsigned_vb(out, u32::from(gps.num_sat));
        signed_vb(out, gps.lat.wrapping_sub(self.gps_home.lat));
        signed_vb(out, gps.lon.wrapping_sub(self.gps_home.lon));
        signed_vb(out, gps.alt_cm / 10); // Höhe in Schritten von 0,1 m

        if use_3d {
            unsigned_vb(out, u32::from(gps.speed_3d));
        } else {
            unsigned_vb(out, u32::from(gps.ground_speed));
        }

        unsigned_vb(out, u32::from(gps.ground_course));

        signed_vb(out, i32::from(gps.velocity[0]));
        signed_vb(out, i32::from(gps.velocity[1]));
        signed_vb(out, i32::from(gps.velocity[2]));

        unsigned_vb(out, gps.time);

        self.gps_num_sat = gps.num_sat;
        self.gps_coord = Point {
            lat: gps.lat,
            lon: gps.lon,
        };
    }

    /// Startpunkt hat sich seit dem letzten H-Rahmen geändert.
    /// C: erster Teil von blackboxShouldLogGpsHomeFrame (src/main/blackbox/blackbox.c:2064)
    pub fn home_changed(&self, gps: &GpsData) -> bool {
        gps.home_lat != self.gps_home.lat || gps.home_lon != self.gps_home.lon
    }

    /// Satellitenzahl oder Position haben sich seit dem letzten G-Rahmen geändert.
    /// C: Bedingung in blackboxLogIteration (src/main/blackbox/blackbox.c:2124)
    pub fn position_changed(&self, gps: &GpsData) -> bool {
        gps.num_sat != self.gps_num_sat
            || gps.lat != self.gps_coord.lat
            || gps.lon != self.gps_coord.lon
    }
}

/// C: blackboxWriteMainStateArrayUsingAveragePredictor (src/main/blackbox/blackbox.c:836)
fn average_predictor(out: &mut impl Sink, cur: &[i16], prev1: &[i16], prev2: &[i16], count: usize) {
    for i in 0..count {
        let (Some(&c), Some(&a), Some(&b)) = (cur.get(i), prev1.get(i), prev2.get(i)) else {
            break;
        };
        // Prädiktor ist der Mittelwert der beiden vorherigen Messpunkte; C rechnet int16_t in int
        let predictor = (i32::from(a) + i32::from(b)) / 2;

        signed_vb(out, i32::from(c) - predictor);
    }
}

/// Sekunden seit 1970 für den H-Rahmen; 0 bei unbrauchbarem Datum.
/// C: gpsDateTimeToEpoch (src/main/io/gps.c:2419), das `valid` prüft hier der Aufrufer
fn epoch(gps: &GpsData) -> u32 {
    if gps.date_valid == 0 {
        return 0;
    }
    time::to_epoch(&DateTime {
        year: gps.year,
        month: gps.month,
        day: gps.day,
        hour: gps.hour,
        min: gps.min,
        sec: gps.sec,
        millis: gps.millis,
    })
}
