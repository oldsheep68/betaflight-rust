// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pos_hold_multirotor.c
//! Positions halten einschalten, Sensoren prüfen, nach Ausfall neu ankern.
//!
//! Ein Durchlauf entspricht `updatePosHold`: die Betriebsart POS HOLD (oder GPS
//! Rescue) schaltet den Regler ein und aus, die Knüppel werden gegen das Totband
//! geprüft, und die Sensoren entscheiden, ob geregelts oder waagrecht gestellt
//! wird. Kommen die Sensoren nach einem Ausfall zurück, ankert der Haltepunkt
//! neu an der aktuellen Position, statt gegen das Ziel von vor dem Ausfall zu
//! leanen. `posHoldUpdateCheck` (hier [`PosHold::due`]) plant den Task: er läuft
//! ereignisgesteuert mit jeder neuen Schätzung, fällt aber auf eine periodische
//! Folge zurück, wenn kein Schätzer läuft.
//!
//! Entfallen wie in `ap_position.rs`: `DEBUG_SET`, `setYawDisableReason` und
//! `autopilotSetSensorsOkStatus` — letzteres setzt nur Bits in `apStatusFlags`,
//! die kein portierter Code liest (nur Debug- und OSD-Ausgabe in C). Ohne
//! Flugplan entfallen außerdem `positionNavReset` und `apYawCourseValid` aus
//! `resetPositionControl`; der Aufruf selbst ist auf die Reihenfolge
//! `yaw.disable()`, `pos.enable_xy(gps)`, `ctl.reset(...)` verteilt, wie die
//! Aufgabe vorgibt. `USE_WING` ist auf allen Boards aus, der `#ifndef`-Zweig
//! entfällt.

use bf_config::gen_pg::{AutopilotConfig, PosHoldConfig};
use bf_flight::shared::{mode, Shared, PITCH, ROLL};

use crate::ap_position::{PosInputs, PositionControl};
use crate::ap_yaw::YawControl;
use crate::estimator::Position;
use crate::input::NavInputs;

/// C: `POSHOLD_FALLBACK_PERIOD_US` (`src/main/flight/pos_hold_multirotor.c:48`):
/// `2 * TASK_PERIOD_HZ(POSHOLD_TASK_RATE_HZ)` mit 100 Hz, also 20 000 µs.
const POSHOLD_FALLBACK_PERIOD_US: i32 = 20_000;

/// Eingaben eines Durchlaufs.
#[derive(Clone, Copy)]
pub struct PosHoldInputs<'a> {
    /// Messwerte des Schätzers; `nav.gps` speist auch `pos.enable_xy`.
    pub nav: NavInputs<'a>,
    pub sh: &'a Shared,
    pub ap: &'a AutopilotConfig,
    pub cfg: &'a PosHoldConfig,
    /// `task_interval_us(…, 10_000)`
    pub interval_us: u32,
    pub yaw_reversed: bool,
    /// `imuIsHeadingValid()`
    pub heading_valid: bool,
    /// `sensors(SENSOR_OPTICALFLOW)`, ohne Rücksicht auf Ausfall
    pub flow_present: bool,
}

/// Zustand der Betriebsart Positions halten.
/// C: `posHoldState_t posHold` (`src/main/flight/pos_hold_multirotor.c:50-55`)
/// und das funktionslokale `static bool gpsRescueWasActive` in `updatePosHold`
/// (`:111`).
#[derive(Clone, Debug)]
pub struct PosHold {
    /// C: `posHold.isEnabled`
    is_enabled: bool,
    /// C: `posHold.isControlOk`. Behält beim Ausschalten seinen Wert wie in C.
    is_control_ok: bool,
    /// C: `posHold.areSensorsOk`. Beginnt mit `false`, darum ankert der erste
    /// Durchlauf mit gesunden Sensoren zweimal (`reset`, dann `reanchor`).
    are_sensors_ok: bool,
    /// C: `posHold.deadband`, aus `posHoldInit`
    deadband: f32,
    /// C: `gpsRescueWasActive` in `updatePosHold`
    gps_rescue_was_active: bool,
}

/// C: `sensorsOk` (`src/main/flight/pos_hold_multirotor.c:74`).
/// `allow_heading_recovery`: `isHeadingRecoveryActive()`, also
/// [`PositionControl::pitch_forward`].
fn sensors_ok(inp: &PosHoldInputs, pos: &Position, allow_heading_recovery: bool) -> bool {
    // C: `positionEstimatorIsValidXY()` liest die aktuelle Schätzung.
    if !pos.estimate().valid_xy {
        return false;
    }
    // C: `positionEstimatorIsHeadingRequired()`; `gps_fix` ist
    // `sensors(SENSOR_GPS) && STATE(GPS_FIX)`, genau die Bedingung, unter der
    // `NavInputs::gps` `Some` ist.
    if pos.heading_required(inp.cfg, inp.flow_present, inp.nav.gps.is_some())
        && !inp.heading_valid
        && !allow_heading_recovery
    {
        return false;
    }
    true
}

impl PosHold {
    /// C: `posHoldInit` (`src/main/flight/pos_hold_multirotor.c:59`). In C setzt
    /// die Initialisierung nur das Totband; die Flags stehen als Statics auf 0,
    /// darum startet ein frischer Wert mit allen Flags `false`.
    pub fn new(cfg: &PosHoldConfig) -> Self {
        Self {
            is_enabled: false,
            is_control_ok: false,
            are_sensors_ok: false,
            deadband: cfg.deadband as f32 * 0.01,
            gps_rescue_was_active: false,
        }
    }

    /// C: `posHoldUpdateCheck` (`src/main/flight/pos_hold_multirotor.c:91`).
    /// `updated` ist `Position::take_update(Consumer::PosHold)`; läuft kein
    /// Schätzer, fällt die Planung auf das Doppelte der Taskperiode zurück.
    pub fn due(updated: bool, since_last_us: i32) -> bool {
        if updated {
            return true;
        }
        since_last_us >= POSHOLD_FALLBACK_PERIOD_US
    }

    /// C: `updatePosHold` (`src/main/flight/pos_hold_multirotor.c:103`).
    /// Die Reihenfolge in `resetPositionControl` ist wie in C verteilt auf
    /// `yaw.disable()`, `pos.enable_xy(gps)` und `ctl.reset(...)`.
    pub fn update(
        &mut self,
        inp: &PosHoldInputs,
        pos: &mut Position,
        ctl: &mut PositionControl,
        yaw: &mut YawControl,
    ) {
        let sh = inp.sh;
        let gps_rescue_active = sh.in_mode(mode::GPS_RESCUE);
        let gps_rescue_starting = gps_rescue_active && !self.gps_rescue_was_active;

        if gps_rescue_starting && self.is_enabled {
            // C: `initPositionHold()` liest die aktuelle Schätzung.
            ctl.init_hold(pos.estimate(), inp.ap);
        }

        if sh.in_mode(mode::POS_HOLD) || gps_rescue_active {
            if !self.is_enabled {
                // C: `resetPositionControl(POSHOLD_TASK_RATE_HZ)`
                yaw.disable();
                pos.enable_xy(inp.nav.gps.as_ref());
                ctl.reset(pos.estimate(), inp.ap);
                self.is_control_ok = true;
                self.is_enabled = true;
            }
        } else {
            if self.is_enabled {
                ctl.set_sticks_active(false);
                // positionControl() wird von hier an nicht mehr gerufen, darum
                // steht der Gierregler hier ab, wie in C.
                yaw.disable();
            }
            self.is_enabled = false;
        }
        self.gps_rescue_was_active = gps_rescue_active;

        if self.is_enabled {
            // C: `posHoldCheckSticks` (`src/main/flight/pos_hold_multirotor.c:64`)
            if sh.failsafe_active || gps_rescue_active {
                ctl.set_sticks_active(false);
            } else {
                let sticks_deflected = sh.rc_deflection_abs[ROLL] > self.deadband
                    || sh.rc_deflection_abs[PITCH] > self.deadband;
                ctl.set_sticks_active(sticks_deflected);
            }
            let sensors_were_ok = self.are_sensors_ok;
            self.are_sensors_ok = sensors_ok(inp, pos, ctl.pitch_forward());
            if self.are_sensors_ok {
                if !sensors_were_ok {
                    // Sensoren nach einem Ausfall zurück: während des Blinden
                    // fliegens ist der Kopter abgedriftet, darum neu an der
                    // aktuellen Position ankern statt gegen das alte Ziel.
                    // `autopilotSetSensorsOkStatus(true)` entfällt (nur
                    // `apStatusFlags`/`DEBUG_SET`, siehe Modulkopf).
                    ctl.reanchor(pos.estimate(), inp.ap);
                }
                let pos_inp = PosInputs {
                    est: pos.estimate(),
                    sh,
                    cfg: inp.ap,
                    interval_us: inp.interval_us,
                    yaw_reversed: inp.yaw_reversed,
                    heading_valid: inp.heading_valid,
                };
                self.is_control_ok = ctl.update(&pos_inp, yaw);
            } else {
                // C: der Sensors-not-ok-Zweig; `autopilotAngle[i] = 0.0f` für
                // beide Achsen ist `ctl.level()`, `positionControl()` bleibt
                // ungerufen, der Gierregler wird abgestellt.
                ctl.level();
                yaw.disable();
            }
        }
    }

    /// C: `isAutopilotInControl` (`src/main/flight/pos_hold_multirotor.c:162`)
    pub fn in_control(&self) -> bool {
        self.is_enabled && self.is_control_ok && self.are_sensors_ok
    }

    /// C: `posHoldFailure` (`src/main/flight/pos_hold_multirotor.c:167`)
    pub fn failure(&self, sh: &Shared) -> bool {
        sh.in_mode(mode::POS_HOLD) && (!self.is_control_ok || !self.are_sensors_ok)
    }

    /// C: `posHoldReady` (`src/main/flight/pos_hold_multirotor.c:172`):
    /// die Eintrittsbedingungen allein, ohne die Fehlerprüfungen aus
    /// [`PosHold::failure`]; `allowHeadingRecovery` ist hier `false`.
    pub fn ready(&self, inp: &PosHoldInputs, pos: &Position) -> bool {
        sensors_ok(inp, pos, false)
    }
}

#[cfg(test)]
mod tests {
    //! Verträge an den internen Zustand, die über die öffentliche Schnittstelle
    //! nicht sichtbar sind — gleiches Muster wie in `estimator.rs`. Mehrere
    //! Felder sind über [`PosHold::in_control`], [`PosHold::failure`] und
    //! [`PosHold::ready`] maskiert: `is_control_ok` wirkt nur, solange
    //! `are_sensors_ok` falsch ist, und dort ist `failure` ohnehin wahr;
    //! `are_sensors_ok` und `gps_rescue_was_active` überschreibt der erste
    //! Durchlauf. Darum prüft dieser Test die Felder direkt gegen den C-Code.
    use super::*;
    use bf_common::vector::Vector3;
    use bf_config::gen_pg::PositionConfig;

    fn configs() -> (AutopilotConfig, PosHoldConfig, PositionConfig) {
        let cfg = bf_oracle_fc::flight::test_config();
        (
            *cfg.get::<AutopilotConfig>(),
            *cfg.get::<PosHoldConfig>(),
            *cfg.get::<PositionConfig>(),
        )
    }

    /// Eingaben ohne Sensoren: Die XY-Schätzung bleibt ungültig, der Kurs ist
    /// damit für `sensors_ok` unerreicht.
    fn inputs<'a>(
        sh: &'a Shared,
        ap: &'a AutopilotConfig,
        cfg: &'a PosHoldConfig,
    ) -> PosHoldInputs<'a> {
        PosHoldInputs {
            nav: NavInputs {
                now_us: 0,
                accel: Vector3::default(),
                gps: None,
                baro: None,
                range: None,
                flow: None,
            },
            sh,
            ap,
            cfg,
            interval_us: 10_000,
            yaw_reversed: false,
            heading_valid: true,
            flow_present: false,
        }
    }

    struct Rig {
        pos: Position,
        ctl: PositionControl,
        yaw: YawControl,
        hold: PosHold,
    }

    fn rig(ap: &AutopilotConfig, hold_cfg: &PosHoldConfig, pos_cfg: &PositionConfig) -> Rig {
        let mut yaw = YawControl::new(ap);
        yaw.disable();
        Rig {
            pos: Position::new(pos_cfg, false),
            ctl: PositionControl::new(ap),
            yaw,
            hold: PosHold::new(hold_cfg),
        }
    }

    /// C: `posHoldInit` setzt nur das Totband (`pos_hold_multirotor.c:59-62`);
    /// die Statics `posHold` (`:57`) und `gpsRescueWasActive` (`:107`) stehen
    /// auf 0.
    #[test]
    fn new_matches_c_statics() {
        let (_, hold_cfg, _) = configs();
        let hold = PosHold::new(&hold_cfg);
        assert!(!hold.is_enabled);
        assert!(!hold.is_control_ok);
        assert!(!hold.are_sensors_ok);
        assert!(!hold.gps_rescue_was_active);
        assert!(!hold.in_control());
        assert_eq!(
            hold.deadband.to_bits(),
            (hold_cfg.deadband as f32 * 0.01).to_bits(),
            "C: posHold.deadband = posHoldConfig()->deadband * 0.01f"
        );
    }

    /// C: `currentDeltaTimeUs >= POSHOLD_FALLBACK_PERIOD_US`
    /// (`pos_hold_multirotor.c:100`) mit 20 000 µs, Grenze inklusive; ein
    /// genommenes Update schlägt jeden Fallback (`:95-97`).
    #[test]
    fn due_boundaries() {
        assert!(!PosHold::due(false, 19_999));
        assert!(PosHold::due(false, 20_000));
        assert!(PosHold::due(false, 20_001));
        assert!(!PosHold::due(false, -1));
        assert!(!PosHold::due(false, i32::MIN));
        assert!(PosHold::due(true, 0));
        assert!(PosHold::due(true, -1));
        assert!(PosHold::due(true, 19_999));
    }

    /// Einschalten bei schlechten Sensoren: C setzt beim Enable
    /// `posHold.isControlOk = true; posHold.isEnabled = true;`
    /// (`pos_hold_multirotor.c:119-120`), danach blockieren die Sensoren
    /// (`:147-158`: Winkel waagrecht, Gierregler aus, `areSensorsOk` falsch).
    #[test]
    fn engage_with_bad_sensors_sets_control_ok() {
        let (ap, hold_cfg, pos_cfg) = configs();
        let mut sh = Shared::new();
        sh.flight_mode = mode::POS_HOLD;
        let mut r = rig(&ap, &hold_cfg, &pos_cfg);
        r.hold.update(
            &inputs(&sh, &ap, &hold_cfg),
            &mut r.pos,
            &mut r.ctl,
            &mut r.yaw,
        );

        assert!(r.hold.is_enabled);
        assert!(
            r.hold.is_control_ok,
            "C setzt isControlOk beim Einschalten auf true, auch bei schlechten Sensoren"
        );
        assert!(!r.hold.are_sensors_ok);
        assert!(!r.hold.in_control());
        assert!(r.hold.failure(&sh));
        assert!(!r.hold.gps_rescue_was_active);
        assert_eq!(r.ctl.angle(), [0.0, 0.0]);
        assert!(!r.yaw.yaw_active);
    }

    /// Ausschalten: C setzt nur `posHold.isEnabled = false`
    /// (`pos_hold_multirotor.c:129`); `isControlOk` und `areSensorsOk`
    /// behalten ihren Wert. Wieder Einschalten setzt `isControlOk` erneut.
    #[test]
    fn disengage_retains_flags() {
        let (ap, hold_cfg, pos_cfg) = configs();
        let mut sh = Shared::new();
        sh.flight_mode = mode::POS_HOLD;
        let mut r = rig(&ap, &hold_cfg, &pos_cfg);
        r.hold.update(
            &inputs(&sh, &ap, &hold_cfg),
            &mut r.pos,
            &mut r.ctl,
            &mut r.yaw,
        );
        assert!(r.hold.is_control_ok);

        sh.flight_mode = 0;
        r.hold.update(
            &inputs(&sh, &ap, &hold_cfg),
            &mut r.pos,
            &mut r.ctl,
            &mut r.yaw,
        );
        assert!(!r.hold.is_enabled);
        assert!(
            r.hold.is_control_ok,
            "isControlOk behält beim Ausschalten seinen Wert"
        );
        assert!(
            !r.hold.are_sensors_ok,
            "areSensorsOk behält beim Ausschalten seinen Wert"
        );
        assert!(!r.hold.in_control());
        assert!(!r.hold.failure(&sh), "ohne POS_HOLD kein Fehler");

        sh.flight_mode = mode::POS_HOLD;
        r.hold.update(
            &inputs(&sh, &ap, &hold_cfg),
            &mut r.pos,
            &mut r.ctl,
            &mut r.yaw,
        );
        assert!(r.hold.is_enabled);
        assert!(r.hold.is_control_ok);
        assert!(!r.hold.are_sensors_ok);
    }

    /// C: `gpsRescueWasActive = gpsRescueActive;` am Ende jedes Durchlaufs
    /// (`pos_hold_multirotor.c:131`); GPS Rescue schaltet den Regler wie
    /// POS_HOLD ein (`:116`).
    #[test]
    fn gps_rescue_was_active_tracks_mode() {
        let (ap, hold_cfg, pos_cfg) = configs();
        let mut sh = Shared::new();
        let mut r = rig(&ap, &hold_cfg, &pos_cfg);
        r.hold.update(
            &inputs(&sh, &ap, &hold_cfg),
            &mut r.pos,
            &mut r.ctl,
            &mut r.yaw,
        );
        assert!(!r.hold.gps_rescue_was_active);
        assert!(!r.hold.is_enabled);

        sh.flight_mode = mode::GPS_RESCUE;
        r.hold.update(
            &inputs(&sh, &ap, &hold_cfg),
            &mut r.pos,
            &mut r.ctl,
            &mut r.yaw,
        );
        assert!(r.hold.gps_rescue_was_active);
        assert!(r.hold.is_enabled);
        assert!(r.hold.is_control_ok);

        sh.flight_mode = 0;
        r.hold.update(
            &inputs(&sh, &ap, &hold_cfg),
            &mut r.pos,
            &mut r.ctl,
            &mut r.yaw,
        );
        assert!(!r.hold.gps_rescue_was_active);
        assert!(!r.hold.is_enabled);
    }
}
