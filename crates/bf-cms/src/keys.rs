// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms.c
//! Tasten aus den Knüppeln, Pausen dazwischen, Wiederholung bei langem Druck.

use bf_config::pg::Config;

use crate::engine::{Cms, Env};
use crate::menu::{Info, MenuScreen, Requests};
use crate::row::Key;

/// C: `CMS_STICK_DEFLECTION` (src/main/cms/cms.c:1049)
const STICK_DEFLECTION: f32 = 0.5;
/// C: `BUTTON_TIME` (src/main/cms/cms.c:1054)
const BUTTON_TIME: i16 = 250;
/// C: `BUTTON_PAUSE` (src/main/cms/cms.c:1055)
const BUTTON_PAUSE: i16 = 500;

/// `IS_HI(X)`: Knüppel über der Schwelle. C: src/main/cms/cms.c:1050
fn is_hi(x: f32) -> bool {
    x > STICK_DEFLECTION
}

/// `IS_LO(X)`: Knüppel unter der Schwelle. C: src/main/cms/cms.c:1051
fn is_lo(x: f32) -> bool {
    x < -STICK_DEFLECTION
}

/// `IS_MID(X)`: Knüppel in der Mitte. C: src/main/cms/cms.c:1052
fn is_mid(x: f32) -> bool {
    libm::fabsf(x) < STICK_DEFLECTION
}

/// Tasten von aussen, Pausen und Wiederholung. C: `externKey`, die Statiken in `cmsScanKeys` und `cmsUpdate`
#[derive(Debug)]
pub struct Keys {
    /// Taste von aussen, die noch verarbeitet werden muss. C: `externKey`
    extern_key: Key,
    /// Zahl der Durchläufe, die eine Taste schon gehalten wird. C: `holdCount` in `cmsScanKeys`
    hold_count: i32,
    /// Wie oft die Taste je Durchlauf verarbeitet wird. C: `repeatCount` in `cmsScanKeys`
    repeat_count: i32,
    /// Haltezahl, ab der die Wiederholung beschleunigt. C: `repeatBase` in `cmsScanKeys`
    repeat_base: i32,
    /// Pause bis zur nächsten Taste in ms. C: `rcDelayMs` in `cmsUpdate`
    rc_delay_ms: i16,
    /// Zeit des letzten Durchlaufs in ms. C: `lastCalledMs` in `cmsUpdate`
    last_called_ms: u32,
    /// Zeit des letzten Heartbeats in ms. C: `lastCmsHeartBeatMs` in `cmsUpdate`
    last_cms_heart_beat_ms: u32,
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            extern_key: Key::None,
            hold_count: 1,
            repeat_count: 1,
            repeat_base: 0,
            rc_delay_ms: BUTTON_TIME,
            last_called_ms: 0,
            last_cms_heart_beat_ms: 0,
        }
    }
}

impl Cms {
    /// Taste von aussen (CRSF, HoTT); eine noch nicht verarbeitete bleibt. C: `cmsSetExternKey` (src/main/cms/cms.c:1380)
    pub fn press(&mut self, key: Key) {
        if self.keys.extern_key == Key::None {
            self.keys.extern_key = key;
        }
    }

    /// TASK_CMS, 20 Hz. `now_us` ist die Startzeit des Tasks, `millis` die laufende Uhr. C: `cmsHandler` (src/main/cms/cms.c:1532)
    pub fn update(
        &mut self,
        now_us: u32,
        millis: &dyn Fn() -> u32,
        screens: &mut [&mut dyn MenuScreen],
        config: &mut Config,
        info: &Info,
    ) -> Requests {
        let mut ask = Requests::default();

        // C: `IS_RC_MODE_ACTIVE(BOXPARALYZE) || rcdeviceInMenu || cdcDeviceIsMayBeActive()`
        if info.paralyze || info.sticks_taken {
            return ask;
        }

        // C-FIX(F-099): C rechnet mit `millis()`, nicht mit `currentTimeUs / 1000`.
        let current_time_ms = millis();

        if !self.in_menu() {
            // Menüaufruf erkennen. C: `IS_MID(THROTTLE) && IS_LO(YAW) && IS_HI(PITCH) && !ARMING_FLAG(ARMED) && !IS_RC_MODE_ACTIVE(BOXSTICKCOMMANDDISABLE)`
            if is_mid(info.rc[3])
                && is_lo(info.rc[2])
                && is_hi(info.rc[1])
                && !info.armed
                && !info.stick_commands_off
            {
                let mut env = Env {
                    screens,
                    config,
                    info,
                    ask: &mut ask,
                };
                self.open(&mut env);
                self.keys.rc_delay_ms = BUTTON_PAUSE;
            }
        } else {
            let device = self.screen();
            let mut env = Env {
                screens,
                config,
                info,
                ask: &mut ask,
            };

            // C: `displayBeginTransaction(pCurrentDisplay, DISPLAY_TRANSACTION_OPT_RESET_DRAWING)`
            if let Some(screen) = env.screens.get_mut(device) {
                screen.begin();
            }

            // C: `rcDelayMs = cmsScanKeys(currentTimeMs, lastCalledMs, rcDelayMs)`
            let rc_delay_ms = self.scan_keys(current_time_ms, &mut env);
            self.keys.rc_delay_ms = rc_delay_ms;

            // C: `cmsDrawMenu(pCurrentDisplay, currentTimeUs)`; zeichnen mit dem Wert vom Anfang.
            self.draw(now_us, current_time_ms, &mut env);

            // C: `if (currentTimeMs > lastCmsHeartBeatMs + 500)` — C-FIX(F-099): Differenz mit Überlauf.
            if current_time_ms.wrapping_sub(self.keys.last_cms_heart_beat_ms) > 500 {
                if let Some(screen) = env.screens.get_mut(device) {
                    screen.heartbeat();
                }
                self.keys.last_cms_heart_beat_ms = current_time_ms;
            }

            // C: `displayCommitTransaction(pCurrentDisplay)` — auch wenn die Taste das Menü geschlossen hat.
            if let Some(screen) = env.screens.get_mut(device) {
                screen.commit();
            }
        }

        // C: `lastCalledMs = millis()` — eine Taste kann lange dauern, darum hier noch einmal lesen.
        self.keys.last_called_ms = millis();

        ask
    }

    /// Tasten abfragen und verarbeitet, Pause fortschreiben. C: `cmsScanKeys` (src/main/cms/cms.c:1397)
    fn scan_keys(&mut self, current_time_ms: u32, env: &mut Env) -> i16 {
        let mut rc_delay_ms = self.keys.rc_delay_ms;

        if self.keys.extern_key != Key::None {
            // Taste von aussen: einmal verarbeiten, Pause übernehmen, Wiederholung bleibt unverändert.
            let key = self.keys.extern_key;
            self.keys.extern_key = Key::None;
            rc_delay_ms = self.handle(key, current_time_ms, env) as i16;
        } else {
            // Knüppel abfragen. C: Reihenfolge wie in `cmsScanKeys`.
            let rc = &env.info.rc;
            let key = if is_mid(rc[3]) && is_lo(rc[2]) && is_hi(rc[1]) && !env.info.armed {
                Key::Menu
            } else if is_hi(rc[1]) {
                Key::Up
            } else if is_lo(rc[1]) {
                Key::Down
            } else if is_lo(rc[0]) {
                Key::Left
            } else if is_hi(rc[0]) {
                Key::Right
            } else if is_lo(rc[2]) {
                Key::Esc
            } else if is_hi(rc[2]) {
                Key::SaveMenu
            } else {
                Key::None
            };

            if key == Key::None {
                // Keine Taste: Wiederholung zurücksetzen.
                self.keys.hold_count = 1;
                self.keys.repeat_count = 1;
                self.keys.repeat_base = 0;
            } else {
                // Die Taste wird gehalten; weiter zählen.
                self.keys.hold_count += 1;
            }

            if rc_delay_ms > 0 {
                // Pause laufen lassen. C: `rcDelayMs -= (currentTimeMs - lastCalledMs)` mit `int16_t`.
                let elapsed = current_time_ms.wrapping_sub(self.keys.last_called_ms);
                rc_delay_ms = ((rc_delay_ms as u32).wrapping_sub(elapsed)) as i16;
            } else if key != Key::None {
                // Taste verarbeiten, bei Wiederholung mehrmals. C: `cmsHandleKeyWithRepeat`
                let repeat_count = self.keys.repeat_count;
                let mut ret = 0u16;
                for _ in 0..repeat_count {
                    ret = self.handle(key, current_time_ms, env);
                }
                rc_delay_ms = ret as i16;

                // Beschleunigung bei langem Druck auf Links/Rechts. C: zwei Phasen, siehe cms.c.
                if (key == Key::Left || key == Key::Right) && self.keys.hold_count > 20 {
                    // Pause umgekehrt zur Haltedauer verkleinern.
                    rc_delay_ms = (rc_delay_ms as i32 / (self.keys.hold_count - 20)) as i16;

                    // Wenn die Plantaktgrenze erreicht ist, die Taste mehrmals aufrufen.
                    if rc_delay_ms <= 50 {
                        if self.keys.repeat_base == 0 {
                            self.keys.repeat_base = self.keys.hold_count;
                        }

                        self.keys.repeat_count +=
                            (self.keys.hold_count - self.keys.repeat_base) / 5;

                        if self.keys.repeat_count > 5 {
                            self.keys.repeat_count = 5;
                        }
                    }
                }
            }
        }

        rc_delay_ms
    }
}
