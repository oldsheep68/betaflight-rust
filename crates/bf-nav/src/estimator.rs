// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/position.c und position_estimator.c
//! Der Schätzer als Ganzes: Höhe und Ebene zusammensetzen, dazu die geglättete
//! Höhe und Steigrate für Anzeige und Regler.
//!
//! Ein Durchlauf entspricht `positionUpdate` in `position.c`: bei einem Wechsel
//! des Scharfschalters wird die Höhe vor dem Durchlauf zurückgesetzt, dann läuft
//! `positionEstimatorUpdate` (Z-Achse aus [`Vertical`], XY-Achsen aus
//! [`Horizontal`], gemeinsame Schätzung und Update-Maske) und zuletzt
//! `updateAltitudeFromEstimate` mit den PT2-Filtern aus `position.c`.
//!
//! Die Achsen arbeiten voneinander unabhängig (siehe `vertical.rs` und
//! `horizontal.rs`): Keine Seite liest Filterzustand der anderen, darum ist die
//! Reihenfolge der beiden Schritte für das Ergebnis egal. Die GPS-Haltezeit
//! fragt C genau einmal je Durchlauf ab; das übernimmt hier [`Position`].
//!
//! `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD`
//! und `USE_VARIO` sind auf allen Boards an, `USE_WING` und `USE_FLIGHT_PLAN` aus;
//! die `#ifdef`-Zweige dafür entfallen.

use bf_common::filter::{pt2_filter_gain, Pt2Filter};
use bf_common::maths::apply_deadband;
use bf_config::gen_pg::{PosHoldConfig, PositionConfig};
use bf_flight::shared::Shared;

use crate::gates::GpsHold;
use crate::horizontal::Horizontal;
use crate::input::{Estimate, GpsInput, NavInputs, EAST, NORTH, UP};
use crate::vertical::Vertical;

/// C: `POS_EST_CONSUMER_COUNT` (`src/main/flight/position_estimator.h:64`)
const POS_EST_CONSUMER_COUNT: u8 = 2;

/// C: `POSHOLD_SOURCE_OPTICALFLOW_ONLY` (`src/main/pg/pos_hold_multirotor.h:33`)
const POSHOLD_SOURCE_OPTICALFLOW_ONLY: u8 = 2;

/// Abnehmer der Schätzung, jeder mit eigenem Bit in der Update-Maske, damit
/// einer dem anderen das Ereignis nicht wegnimmt.
/// C: `positionEstimatorConsumer_e` (`src/main/flight/position_estimator.h:62`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consumer {
    /// C: `POS_EST_CONSUMER_ALTHOLD`
    AltHold = 0,
    /// C: `POS_EST_CONSUMER_POSHOLD`
    PosHold = 1,
}

/// Höhe und Ebene zusammen mit der Höhenaufbereitung für Anzeige und Regler.
/// C: die `static`-Variablen aus `src/main/flight/position.c` und die
/// schätzereigenen aus `src/main/flight/position_estimator.c`.
///
/// Die Reglerwerte `controlAltitudeCm`, `controlAltitudeDerivative` und
/// `controlAltitudeAcceleration` aus `position.c` führt Rust nicht als eigene
/// Felder: `updateAltitudeFromEstimate` übernimmt sie aus der UP-Achse von
/// `estimate`, und beide Reset-Pfade (`positionEstimatorResetZ` und
/// `positionResetAltitudeState`) gehen in C stets gemeinsam. Darum ist die
/// UP-Achse von [`Position::estimate`] zu jedem Zeitpunkt bitgleich mit ihnen
/// (durch den Vergleichstest gegen C abgesichert).
#[derive(Clone, Debug)]
pub struct Position {
    /// C: die Z-Achse in `position_estimator.c` (`kfUp` mit ihren Nullpunkten)
    vertical: Vertical,
    /// C: die XY-Achsen in `position_estimator.c` (`kfEast`, `kfNorth`, GPS-Ursprung)
    horizontal: Horizontal,
    /// C: `gpsStamp`, `gpsDataAvailable`, `gpsDataReceivedAtUs`, `gpsDataHoldDurationUs`
    gps_hold: GpsHold,
    /// C: `estimate` (`src/main/flight/position_estimator.c:430`)
    estimate: Estimate,
    /// C: `pendingUpdateMask` (`src/main/flight/position_estimator.c:441`)
    pending_update_mask: u8,
    /// C: `displayAltitudeCm` (`src/main/flight/position.c:52`)
    display_altitude_cm: f32,
    /// C: `altitudeLpf` (`src/main/flight/position.c:54`)
    altitude_lpf: Pt2Filter,
    /// C: `altitudeDerivativeLpf` (`src/main/flight/position.c:55`)
    altitude_derivative_lpf: Pt2Filter,
    /// C: `filteredAltitudeCm` (`src/main/flight/position.c:57`)
    filtered_altitude_cm: f32,
    /// C: `filteredAltitudeDerivative` (`src/main/flight/position.c:58`)
    filtered_altitude_derivative: f32,
    /// C: `wasArmed` (`src/main/flight/position.c:64`)
    was_armed: bool,
    /// C: `estimatedVario` (`src/main/flight/position.c:67`)
    estimated_vario: i16,
}

impl Position {
    /// C: `positionInit` (`src/main/flight/position.c:90`): erst
    /// `positionResetAltitudeState`, dann `wasArmed`, dann `positionEstimatorInit`.
    pub fn new(cfg: &PositionConfig, armed: bool) -> Self {
        let mut position = Self {
            vertical: Vertical::new(),
            horizontal: Horizontal::new(),
            gps_hold: GpsHold::default(),
            estimate: Estimate::default(),
            pending_update_mask: 0,
            display_altitude_cm: 0.0,
            altitude_lpf: Pt2Filter::default(),
            altitude_derivative_lpf: Pt2Filter::default(),
            filtered_altitude_cm: 0.0,
            filtered_altitude_derivative: 0.0,
            was_armed: armed,
            estimated_vario: 0,
        };
        position.reset_altitude_state(cfg);
        position
    }

    /// Alle 10 ms. C: `positionUpdate` (`src/main/flight/position.c:162`)
    pub fn update(
        &mut self,
        inp: &NavInputs<'_>,
        sh: &Shared,
        cfg: &PositionConfig,
        hold: &PosHoldConfig,
    ) {
        let is_armed = sh.armed();
        if is_armed != self.was_armed {
            // Höhe zurücksetzen vor dem Durchlauf. C: `positionEstimatorResetZ`
            // (`src/main/flight/position_estimator.c:1481`), das auch die UP-Achse
            // von `estimate` auf 0 und `isValidZ` auf false setzt — in Rust zugleich
            // die Reglerwerte (`getAltitude…Control`).
            self.vertical.reset();
            self.estimate.position[UP] = 0.0;
            self.estimate.velocity[UP] = 0.0;
            self.estimate.acceleration[UP] = 0.0;
            self.estimate.valid_z = false;
            // C: `positionResetAltitudeState` (`src/main/flight/position.c:70`)
            self.reset_altitude_state(cfg);
            self.was_armed = is_armed;
        }

        self.estimator_update(inp, sh, cfg, hold);
        self.update_altitude_from_estimate();
    }

    /// C: `positionEstimatorGetEstimate`
    /// (`src/main/flight/position_estimator.c:1419`), dazu `getAltitudeCmControl`,
    /// `getAltitudeDerivativeControl` und `getAltitudeAccelerationControl`
    /// (`src/main/flight/position.c:188`, `:193`, `:197`): Die UP-Achse der
    /// Schätzung führt dieselben Werte wie diese Reglerwerte, siehe [`Position`].
    /// Geliefert werden die Werte vom letzten [`Position::update`]; nach einem
    /// Reset der Höhe sind sie 0.
    pub fn estimate(&self) -> &Estimate {
        &self.estimate
    }

    /// Einmal `true` je Durchlauf und Abnehmer.
    /// C: `positionEstimatorTakeUpdate` (`src/main/flight/position_estimator.c:1409`)
    pub fn take_update(&mut self, consumer: Consumer) -> bool {
        let bit = 1u8 << consumer as u8;
        if self.pending_update_mask & bit != 0 {
            self.pending_update_mask &= !bit;
            true
        } else {
            false
        }
    }

    /// C: `positionEstimatorEnableXY(true)`
    /// (`src/main/flight/position_estimator.c:594`), für den Beginn von Positionshalten.
    /// Beim Übergang von aus zu an setzt C die Ost/Nord-Felder von `estimate`
    /// sofort auf 0 und `isValidXY` auf false — das muss auch zwischen zwei
    /// Durchläufen stimmen.
    pub fn enable_xy(&mut self, gps: Option<&GpsInput<'_>>) {
        if !self.horizontal.xy_enabled {
            self.estimate.position[EAST] = 0.0;
            self.estimate.position[NORTH] = 0.0;
            self.estimate.velocity[EAST] = 0.0;
            self.estimate.velocity[NORTH] = 0.0;
            self.estimate.acceleration[EAST] = 0.0;
            self.estimate.acceleration[NORTH] = 0.0;
            self.estimate.valid_xy = false;
        }
        self.horizontal.enable(true, gps);
    }

    /// `flow_present`: `sensors(SENSOR_OPTICALFLOW)`, `gps_fix`:
    /// `sensors(SENSOR_GPS) && STATE(GPS_FIX)`.
    /// C: `positionEstimatorIsHeadingRequired`
    /// (`src/main/flight/position_estimator.c:1459`)
    pub fn heading_required(
        &self,
        hold: &PosHoldConfig,
        flow_present: bool,
        gps_fix: bool,
    ) -> bool {
        // Nur optischer Fluss konfiguriert: Kurs ist nicht nötig.
        if hold.positionSource == POSHOLD_SOURCE_OPTICALFLOW_ONLY {
            return false;
        }
        // Optischer Fluss aktiv und räumliche Verfolgung gesund: Kurs ist optional.
        if flow_present && self.estimate.valid_xy {
            return false;
        }
        // Sonst strikt einen gültigen Kurs verlangen, um ein Davonfliegen zu verhindern.
        gps_fix
    }

    /// Geglättet. C: `getAltitudeCm` (`src/main/flight/position.c:178`)
    pub fn altitude_cm(&self) -> f32 {
        self.filtered_altitude_cm
    }

    /// Geglättet. C: `getAltitudeDerivative` (`src/main/flight/position.c:183`)
    pub fn altitude_rate(&self) -> f32 {
        self.filtered_altitude_derivative
    }

    /// C: `getEstimatedAltitudeCm` (`src/main/flight/position.c:208`)
    pub fn display_altitude_cm(&self) -> i32 {
        libm::rintf(self.display_altitude_cm) as i32
    }

    /// C: `getEstimatedVario` (`src/main/flight/position.c:221`)
    pub fn vario(&self) -> i16 {
        self.estimated_vario
    }

    /// C: `positionResetAltitudeState` (`src/main/flight/position.c:70`).
    /// Setzt die geglätteten Werte und die Filter zurück; die Reglerwerte sind
    /// in Rust die UP-Achse von `estimate`, die der begleitende Z-Reset auf 0
    /// setzt (siehe [`Position::update`]).
    fn reset_altitude_state(&mut self, cfg: &PositionConfig) {
        // C: `HZ_TO_INTERVAL(TASK_POSITION_RATE_HZ)` = `1.0f / 100`
        let sample_time_s = 1.0f32 / 100.0;

        let altitude_cutoff_hz = cfg.altitude_lpf as f32 / 100.0;
        let altitude_gain = pt2_filter_gain(altitude_cutoff_hz, sample_time_s);
        self.altitude_lpf = Pt2Filter::new(altitude_gain);

        let altitude_derivative_cutoff_hz = cfg.altitude_d_lpf as f32 / 100.0;
        let altitude_derivative_gain =
            pt2_filter_gain(altitude_derivative_cutoff_hz, sample_time_s);
        self.altitude_derivative_lpf = Pt2Filter::new(altitude_derivative_gain);

        self.filtered_altitude_cm = 0.0;
        self.display_altitude_cm = 0.0;
        self.filtered_altitude_derivative = 0.0;
    }

    /// C: `positionEstimatorUpdate` (`src/main/flight/position_estimator.c:1303`):
    /// erst die Z-Achse, dann die XY-Achsen, dann die gemeinsame Schätzung und
    /// zuletzt die Update-Maske.
    fn estimator_update(
        &mut self,
        inp: &NavInputs<'_>,
        sh: &Shared,
        cfg: &PositionConfig,
        hold: &PosHoldConfig,
    ) {
        // C: `feedGPSMeasurements` fragt die Haltezeit genau einmal je Durchlauf
        // ab und setzt `gpsDataAvailable` ohne GPS oder Fix zurück
        // (`src/main/flight/position_estimator.c:775`).
        let gps_ready = match &inp.gps {
            Some(gps) => self.gps_hold.ready(inp.now_us, gps),
            None => {
                self.gps_hold.lost();
                false
            }
        };

        self.vertical.step(inp, gps_ready, sh, cfg);
        self.horizontal.step(inp, gps_ready, sh, cfg, hold);

        // C: Zustand aus den Filtern in die gemeinsame Schätzung übernehmen
        // (`src/main/flight/position_estimator.c:1368`). Auch bei abgeschalteter
        // Ebene bleiben Ost und Nord so die Werte aus den Filtern stehen.
        self.estimate.position = [
            self.horizontal.east.position(),
            self.horizontal.north.position(),
            self.vertical.kf.position(),
        ];
        self.estimate.velocity = [
            self.horizontal.east.velocity(),
            self.horizontal.north.velocity(),
            self.vertical.kf.velocity(),
        ];
        self.estimate.acceleration = [
            self.horizontal.east.acceleration(),
            self.horizontal.north.acceleration(),
            self.vertical.kf.acceleration(),
        ];
        // C: Gültigkeit nach der letzten Messung (`:1390`), Vertrauen aus der
        // Positionskovarianz (`:1401`); beides rechnen die Achs-Schritte am
        // Ende bereits aus, nachdem alle ihre Messungen eingeflogen sind.
        self.estimate.valid_xy = self.horizontal.valid();
        self.estimate.valid_z = self.vertical.valid();
        self.estimate.trust_xy = self.horizontal.trust();
        self.estimate.trust_z = self.vertical.trust();

        // Zuletzt veröffentlichen, damit ein Abnehmer eine vollständige
        // Schätzung liest. C: `pendingUpdateMask = (1 << POS_EST_CONSUMER_COUNT) - 1`
        // (`src/main/flight/position_estimator.c:1406`)
        self.pending_update_mask = (1 << POS_EST_CONSUMER_COUNT) - 1;
    }

    /// C: `updateAltitudeFromEstimate` (`src/main/flight/position.c:118`)
    fn update_altitude_from_estimate(&mut self) {
        // Rohwerte der Z-Achse aus der Schätzung; C liest sie über
        // `positionEstimatorGetAltitudeCm` usw. und macht sie dort zugleich zu
        // den Reglerwerten.
        let kf_alt_cm = self.estimate.position[UP];
        let kf_vel_z_cm = self.estimate.velocity[UP];

        // Die Höhe läuft auch entschärft weiter, damit Sensoren und Debug-Ansichten
        // live Daten zeigen.
        self.filtered_altitude_cm = self.altitude_lpf.apply(kf_alt_cm);
        self.display_altitude_cm = self.filtered_altitude_cm;

        self.filtered_altitude_derivative = self.altitude_derivative_lpf.apply(kf_vel_z_cm);

        // C: `estimatedVario = lrintf(filteredAltitudeDerivative);` — die Zuweisung
        // an `int16_t` schneidet auf 16 Bit zu — danach `applyDeadband(…, 10)`.
        let vario = libm::rintf(self.filtered_altitude_derivative) as i32 as i16;
        self.estimated_vario = apply_deadband(i32::from(vario), 10) as i16;
    }
}

#[cfg(test)]
mod tests {
    //! Verträge an den internen Zustand, die über die öffentliche Schnittstelle
    //! nicht sichtbar sind: die Update-Maske und die Anfangswerte nach `new`.
    //! Die Vergleichstests gegen C in `tests/estimator.rs` prüfen dieselben
    //! Werte über das Verhalten; hier stehen sie direkt am Feld, damit auch
    //! Bits der Maske geprüft sind, die kein Abnehmer abfragt.
    use super::*;
    use bf_common::vector::Vector3;

    /// C: `pendingUpdateMask = (1 << POS_EST_CONSUMER_COUNT) - 1` mit
    /// `POS_EST_CONSUMER_COUNT = 2` (`position_estimator.h:62-64`), also genau
    /// die Bits der beiden Abnehmer — nach `positionEstimatorInit` gelöscht
    /// (`position_estimator.c:526`), nach jedem Durchlauf gesetzt
    /// (`position_estimator.c:1406`) und von `positionEstimatorTakeUpdate`
    /// bitweise gelöscht (`position_estimator.c:1409`).
    #[test]
    fn update_mask_contract() {
        let cfg = bf_oracle_fc::flight::test_config();
        let pos_cfg = *cfg.get::<PositionConfig>();
        let hold_cfg = *cfg.get::<PosHoldConfig>();

        // Wie `positionInit`: alles genullt, keine Updates ausstehend.
        let mut pos = Position::new(&pos_cfg, false);
        assert_eq!(pos.pending_update_mask, 0, "Maske nach positionInit");
        assert_eq!(pos.estimated_vario, 0, "Vario nach positionInit");
        assert_eq!(
            pos.estimate,
            Estimate::default(),
            "Schätzung nach positionInit"
        );

        // Ein Durchlauf ohne Sensoren, entschärft.
        let inp = NavInputs {
            now_us: 0,
            accel: Vector3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            gps: None,
            baro: None,
            range: None,
            flow: None,
        };
        let sh = Shared::new();
        pos.update(&inp, &sh, &pos_cfg, &hold_cfg);

        assert_eq!(
            pos.pending_update_mask, 0b11,
            "Maske nach einem Durchlauf: genau die Bits beider Abnehmer"
        );
        assert!(pos.take_update(Consumer::AltHold));
        assert_eq!(
            pos.pending_update_mask, 0b10,
            "AltHold nimmt nur sein eigenes Bit"
        );
        assert!(pos.take_update(Consumer::PosHold));
        assert_eq!(pos.pending_update_mask, 0, "beide Bits genommen");
        assert!(!pos.take_update(Consumer::AltHold));
        assert!(!pos.take_update(Consumer::PosHold));
    }
}
