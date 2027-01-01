// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd.c
//! Ablauf über die Bilder: der Zustandsautomat des OSD (`osdUpdateCheck`,
//! `osdUpdate`). Jeder Aufruf erledigt ein kleines Stück, damit die
//! Lageregelung nie lange wartet.
//!
//! Wie in C gehört der Zustand dem Aufrufer ([`Osd`]); die statischen
//! Variablen von `osd.c` sind seine Felder. Der Bildschirm kommt als
//! [`Display`] herein, die Uhr als Funktion, damit der Test sie gemeinsam
//! mit dem Bildschirm weiterstellen kann.

use super::prearm::{Limits, Prearm};
use super::render::Renderer;
use super::session::Session;
use super::{item, Display, Input, Totals};
use crate::data::sensors;

/// C: src/main/osd/osd.c:230 (`OSD_TASK_MARGIN`)
const OSD_TASK_MARGIN: i32 = 1;
/// C: src/main/osd/osd.c:231 (`OSD_ELEMENT_MARGIN`)
const OSD_ELEMENT_MARGIN: i32 = 4;
/// C: src/main/osd/osd.c:234 (`OSD_EXEC_TIME_SHIFT`)
const OSD_EXEC_TIME_SHIFT: u32 = 5;

/// C: src/main/fc/rc_modes.h (`boxId_e`): `BOXOSD`
const BOX_OSD: u8 = 18;

/// C: osdState_e (src/main/osd/osd.c:1377), gleiche Reihenfolge ab 0
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// C: OSD_STATE_INIT
    Init,
    /// C: OSD_STATE_IDLE
    Idle,
    /// C: OSD_STATE_CHECK
    Check,
    /// C: OSD_STATE_PROCESS_STATS1
    Stats1,
    /// C: OSD_STATE_REFRESH_STATS
    RefreshStats,
    /// C: OSD_STATE_PROCESS_STATS2
    Stats2,
    /// C: OSD_STATE_PROCESS_STATS3
    Stats3,
    /// C: OSD_STATE_UPDATE_ALARMS
    Alarms,
    /// C: OSD_STATE_REFRESH_PREARM
    Prearm,
    /// C: OSD_STATE_UPDATE_CANVAS
    Canvas,
    /// C: OSD_STATE_DRAW_ELEMENT
    Draw,
    /// C: OSD_STATE_DISPLAY_ELEMENT
    Display,
    /// C: OSD_STATE_UPDATE_HEARTBEAT
    Heartbeat,
    /// C: OSD_STATE_COMMIT
    Commit,
    /// C: OSD_STATE_TRANSFER
    Transfer,
}

impl State {
    /// C: OSD_STATE_COUNT
    pub const COUNT: usize = 15;
}

/// Vorgaben für die Aufgabenplanung nach einem Schritt
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Erwartete Dauer des nächsten Schritts in µs; `None`: unverändert.
    /// C: schedulerSetNextStateTime
    pub next_us: Option<i32>,
    /// C: schedulerIgnoreTaskExecRate
    pub ignore_rate: bool,
    /// C: schedulerIgnoreTaskExecTime
    pub ignore_time: bool,
}

/// Was ein Schritt braucht
pub struct Frame<'a> {
    pub input: &'a Input<'a>,
    pub totals: &'a Totals,
    pub limits: &'a Limits,
    pub positions: &'a [u16; item::COUNT],
    pub version: &'a str,
}

/// Der Zustandsautomat des OSD. C: die statischen Variablen von `osd.c`
/// (`osdState`, `osdUpdateDueUs`, `osdStateDurationFractionUs`,
/// `osdElementDurationFractionUs`, `moreElementsToDraw`,
/// `lastGpsSensorState`) zusammen mit [`Session`], [`Renderer`] und
/// [`Prearm`].
pub struct Osd {
    /// C: die statischen Variablen von `osd.c`, die über Bilder hinaus bestehen
    pub session: Session,
    /// C: die statischen Variablen von `osd_elements.c`
    renderer: Renderer,
    /// C: `specState` und `currentRow` in `osdDrawSpec`
    prearm: Prearm,
    /// C: `osdState`
    state: State,
    /// C: `static timeUs_t osdUpdateDueUs` in `osdUpdateCheck`; 0 = noch kein Termin
    due_us: u32,
    /// C: `static uint16_t osdStateDurationFractionUs[OSD_STATE_COUNT]` in `osdUpdate`
    state_duration: [u16; State::COUNT],
    /// C: `static uint32_t osdElementDurationFractionUs[OSD_ITEM_COUNT]` in `osdUpdate`;
    /// wie in C nach dem Platz in der aktiven Liste indiziert, nicht nach der Elementnummer
    element_duration: [u32; item::COUNT],
    /// C: `static bool moreElementsToDraw` in `osdUpdate`
    more_elements: bool,
    /// C: `static bool lastGpsSensorState` in `OSD_STATE_UPDATE_CANVAS`
    last_gps_sensor_state: bool,
}

impl Osd {
    /// Neuer Ablauf; `armed` ist der Zustand beim Start.
    /// C: die Initialisierung der statischen Variablen und `osdState = OSD_STATE_INIT`
    pub fn new(armed: bool, framerate_hz: u16) -> Self {
        Self {
            session: Session::new(armed),
            renderer: Renderer::new(framerate_hz),
            prearm: Prearm::default(),
            state: State::Init,
            due_us: 0,
            state_duration: [0; State::COUNT],
            element_duration: [0; item::COUNT],
            more_elements: false,
            last_gps_sensor_state: false,
        }
    }

    /// C: `osdState`
    pub fn state(&self) -> State {
        self.state
    }

    /// Gibt es etwas zu tun? C: src/main/osd/osd.c:1403 (`osdUpdateCheck`)
    pub fn due(&mut self, screen: &dyn Display, framerate_hz: u16, now_us: u32) -> bool {
        // C: OSD_UPDATE_INTERVAL_US (1000000 / framerate_hz); 0 gilt wie 1
        let hz = if framerate_hz == 0 { 1 } else { framerate_hz };
        let interval = 1_000_000u32 / u32::from(hz);

        if self.state == State::Idle {
            // C: cmpTimeUs(currentTimeUs, osdUpdateDueUs) > 0
            if (now_us.wrapping_sub(self.due_us) as i32) > 0 {
                self.state = State::Check;
                if self.due_us != 0 {
                    // C: while (cmpTimeUs(osdUpdateDueUs, currentTimeUs) < 0)
                    //        osdUpdateDueUs += OSD_UPDATE_INTERVAL_US;
                    // Rechnen statt schleifen: wie oft passt das Intervall
                    // in die Differenz? Gleiches Ergebnis, auch über den Überlauf.
                    let diff = now_us.wrapping_sub(self.due_us) as i32;
                    if diff > 0 {
                        let n = (diff as u32).wrapping_add(interval - 1) / interval;
                        self.due_us = self.due_us.wrapping_add(n.wrapping_mul(interval));
                    }
                } else {
                    self.due_us = now_us.wrapping_add(interval);
                }
            }
        }

        // Frühe Prüfung, ob der Bildschirm den OSD blockiert
        if matches!(self.state, State::Check | State::Transfer) && screen.busy() {
            return false;
        }

        self.state != State::Idle
    }

    /// Ein Schritt; `micros` liest die Uhr. C: src/main/osd/osd.c:1435 (`osdUpdate`)
    pub fn update(
        &mut self,
        screen: &mut dyn Display,
        frame: &Frame,
        now_us: u32,
        micros: &dyn Fn() -> u32,
    ) -> Plan {
        let mut plan = Plan::default();
        let osd_current_state = self.state;

        // C: if (osdState != OSD_STATE_UPDATE_CANVAS) schedulerIgnoreTaskExecRate();
        if self.state != State::Canvas {
            plan.ignore_rate = true;
        }

        match self.state {
            State::Init => {
                if !screen.ready() {
                    // Frsky-OSD entfällt; C: schedulerIgnoreTaskExecTime(); return
                    plan.ignore_time = true;
                    return plan;
                }
                // C: osdCompleteInitialization; das Zeichnen macht die Session.
                self.session
                    .start_screen(screen, frame.input, frame.version, now_us);
                // C: osdElementsInit (osd_elements.c:2770) initialisiert den
                // Effizienzfilter mit der Bildrate, die jetzt in den Einstellungen
                // steht, nicht mit der bei der Erzeugung. INIT läuft genau einmal
                // und vor allem Zeichnen, darum ist der Renderer hier noch frisch;
                // ihn mit der aktuellen Rate neu zu bauen setzt genau diesen Filter.
                self.renderer = Renderer::new(frame.input.cfg.framerate_hz);
                // C: osdResetAlarms in osdCompleteInitialization
                self.renderer.reset_alarms();
                // C: osdAnalyzeActiveElements ruft schedulerIgnoreTaskExecTime()
                self.renderer.set_active(frame.positions, frame.input);
                plan.ignore_time = true;
                screen.redraw();
                self.state = State::Commit;
            }

            State::Check => {
                // C: don't touch buffers if DMA transaction is in progress
                if !screen.busy() {
                    self.state = State::Heartbeat;
                }
            }

            State::Heartbeat => {
                if screen.heartbeat() {
                    // C: Extraordinary action was taken, so return without
                    // allowing osdStateDurationFractionUs table to be updated
                    return plan;
                }
                self.state = State::Stats1;
            }

            State::Stats1 => {
                let refresh =
                    self.session
                        .step1(screen, frame.positions, frame.input, frame.totals, now_us);
                self.state = if refresh {
                    State::RefreshStats
                } else {
                    State::Stats2
                };
            }

            State::RefreshStats => {
                if self.session.refresh(screen, frame.input, frame.totals) {
                    self.state = State::Stats2;
                }
            }

            State::Stats2 => {
                // C: osdProcessStats2; meldet die Pause zu Ende, gilt ignore_time
                if self.session.step2(screen, frame.input, now_us) {
                    plan.ignore_time = true;
                }
                self.state = State::Stats3;
            }

            State::Stats3 => {
                self.session
                    .step3(frame.positions, frame.input, frame.totals);
                // C: USE_CMS ist im Vergleichsbau eingeschaltet
                self.state = if !screen.grabbed() {
                    State::Alarms
                } else {
                    State::Commit
                };
            }

            State::Alarms => {
                self.renderer.update_alarms(frame.input);
                self.state = State::Canvas;
            }

            State::Canvas => {
                if self.session.paused() {
                    self.state = State::Transfer;
                } else if frame.input.data.active(BOX_OSD) {
                    // C: Hide OSD when OSDSW mode is active
                    screen.clear(false);
                    self.state = State::Commit;
                } else {
                    // C: backgroundLayerSupported ist falsch, darum löschen
                    screen.clear(false);
                    // C: USE_GPS ist im Vergleichsbau eingeschaltet
                    let gps = frame.input.data.has(sensors::GPS);
                    if self.last_gps_sensor_state != gps {
                        self.last_gps_sensor_state = gps;
                        // C: osdAnalyzeActiveElements ruft schedulerIgnoreTaskExecTime()
                        self.renderer.set_active(frame.positions, frame.input);
                        plan.ignore_time = true;
                    }
                    self.renderer.sync_blink(now_us);
                    self.state = State::Draw;
                }
            }

            State::Draw => {
                let old_slot = self.renderer.number();
                let start = micros();
                self.more_elements = self
                    .renderer
                    .draw_next(screen, frame.positions, frame.input);
                let execute_time = micros().wrapping_sub(start);

                // C: Dauer je Element; der Index ist der Platz in der aktiven
                // Liste vor dem Zeichnen, wie `osdGetActiveElement()` dort liest.
                if let Some(d) = self.element_duration.get_mut(old_slot) {
                    if execute_time > (*d >> OSD_EXEC_TIME_SHIFT) {
                        *d = execute_time << OSD_EXEC_TIME_SHIFT;
                    } else if *d > 0 {
                        // C: Slowly decay the max time
                        *d -= 1;
                    }
                }

                if self.renderer.pending() {
                    self.state = State::Display;
                } else if self.more_elements {
                    // C: There are more elements to draw; Zustand bleibt Draw
                } else if !frame.input.data.armed() && frame.input.cfg.osd_show_spec_prearm != 0 {
                    self.state = State::Prearm;
                } else {
                    self.state = State::Commit;
                }
            }

            State::Display => {
                let pending = self.renderer.display(screen);
                if !pending {
                    if self.more_elements {
                        self.state = State::Draw;
                    } else if !frame.input.data.armed() && frame.input.cfg.osd_show_spec_prearm != 0
                    {
                        self.state = State::Prearm;
                    } else {
                        self.state = State::Commit;
                    }
                }
            }

            State::Prearm => {
                let size = screen.size();
                if self
                    .prearm
                    .draw(screen, size, frame.input, frame.limits, frame.version)
                {
                    self.state = State::Commit;
                }
            }

            State::Commit => {
                screen.commit();
                self.state = if self.session.paused() {
                    State::Idle
                } else {
                    State::Transfer
                };
            }

            State::Transfer => {
                // C: Wait for any current transfer to complete
                if !screen.busy() && !screen.draw() {
                    self.state = State::Idle;
                }
            }

            State::Idle => {
                self.state = State::Idle;
            }
        }

        // C: if (!schedulerGetIgnoreTaskExecTime()) { … Duration merken … }
        if !plan.ignore_time {
            let execute_time = micros().wrapping_sub(now_us);
            if let Some(d) = self.state_duration.get_mut(osd_current_state as usize) {
                if execute_time > (u32::from(*d) >> OSD_EXEC_TIME_SHIFT) {
                    // C: uint16_t; die Kürzung auf 16 Bit nachbilden
                    *d = (execute_time << OSD_EXEC_TIME_SHIFT) as u16;
                } else if *d > 0 {
                    // C: Slowly decay the max time
                    *d -= 1;
                }
            }
        }

        // C: schedulerSetNextStateTime(…)
        plan.next_us = Some(match self.state {
            State::Idle => {
                let d = self
                    .state_duration
                    .get(State::Check as usize)
                    .copied()
                    .unwrap_or(0);
                i32::from(d >> OSD_EXEC_TIME_SHIFT)
            }
            State::Draw => {
                let d = self
                    .element_duration
                    .get(self.renderer.number())
                    .copied()
                    .unwrap_or(0);
                (d >> OSD_EXEC_TIME_SHIFT) as i32 + OSD_ELEMENT_MARGIN
            }
            s => {
                let d = self.state_duration.get(s as usize).copied().unwrap_or(0);
                i32::from(d >> OSD_EXEC_TIME_SHIFT) + OSD_TASK_MARGIN
            }
        });

        plan
    }

    /// `true` seit der letzten Abfrage: sichtbaren Pieper ausschalten (aus `Renderer`)
    pub fn take_beeper_shown(&mut self) -> bool {
        self.renderer.take_beeper_shown()
    }

    /// Baut die Liste der aktiven Elemente neu auf, wie `osdAnalyzeActiveElements`
    /// in C (osd.c:333). Der Aufrufer ruft dies nach einer Änderung der
    /// Einstellungen oder Lagen auf, so wie C es aus `changeOsdProfileIndex`
    /// oder der Konfiguration heraus tut.
    pub fn refresh_active(&mut self, positions: &[u16; item::COUNT], input: &Input) {
        self.renderer.set_active(positions, input);
    }
}
