// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/dshot_command.c

//! DShot-Befehle an die Regler: eine Warteschlange, die Befehle wie Drehrichtung oder
//! Piepton zwischen die normalen Motorwerte einfügt, mit den vorgeschriebenen Pausen
//! und Wiederholungen.
//!
//! Nur das Einfügen im laufenden Betrieb (C: `DSHOT_CMD_TYPE_INLINE`); blockierende
//! Befehle und die Weitergabe an die Hardware folgen mit dem Hardwareteil. Ob das
//! Motorprotokoll überhaupt DShot ist (C: `isMotorProtocolDshot`), prüft der Aufrufer.

/// Alle Motoren ansprechen (C: `ALL_MOTORS`).
///
/// C: src/main/drivers/motor_types.h:27
pub const ALL_MOTORS: u8 = 255;

/// Zahl der Motor-Ausgänge, für die ein Warteschlangeneintrag Befehle hält
/// (C: `MAX_SUPPORTED_MOTORS`).
///
/// C: src/main/target/common_defaults_post.h:434
pub const MAX_SUPPORTED_MOTORS: usize = 8;

/// Grösster Befehlswert (C: `DSHOT_MAX_COMMAND`).
///
/// C: src/main/drivers/dshot_command.h:23
pub const DSHOT_MAX_COMMAND: u8 = 47;

/// Motor aus (C: `DSHOT_CMD_MOTOR_STOP`).
///
/// C: src/main/drivers/dshot_command.h:35
pub const DSHOT_CMD_MOTOR_STOP: u8 = 0;
/// C: src/main/drivers/dshot_command.h:36
pub const DSHOT_CMD_BEACON1: u8 = 1;
/// C: src/main/drivers/dshot_command.h:37
pub const DSHOT_CMD_BEACON2: u8 = 2;
/// C: src/main/drivers/dshot_command.h:38
pub const DSHOT_CMD_BEACON3: u8 = 3;
/// C: src/main/drivers/dshot_command.h:39
pub const DSHOT_CMD_BEACON4: u8 = 4;
/// C: src/main/drivers/dshot_command.h:40
pub const DSHOT_CMD_BEACON5: u8 = 5;
/// C: src/main/drivers/dshot_command.h:42
pub const DSHOT_CMD_SPIN_DIRECTION_1: u8 = 7;
/// C: src/main/drivers/dshot_command.h:43
pub const DSHOT_CMD_SPIN_DIRECTION_2: u8 = 8;
/// C: src/main/drivers/dshot_command.h:44
pub const DSHOT_CMD_3D_MODE_OFF: u8 = 9;
/// C: src/main/drivers/dshot_command.h:45
pub const DSHOT_CMD_3D_MODE_ON: u8 = 10;
/// C: src/main/drivers/dshot_command.h:47
pub const DSHOT_CMD_SAVE_SETTINGS: u8 = 12;
/// C: src/main/drivers/dshot_command.h:48
pub const DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE: u8 = 13;
/// C: src/main/drivers/dshot_command.h:49
pub const DSHOT_CMD_EXTENDED_TELEMETRY_DISABLE: u8 = 14;
/// C: src/main/drivers/dshot_command.h:50
pub const DSHOT_CMD_SPIN_DIRECTION_NORMAL: u8 = 20;
/// C: src/main/drivers/dshot_command.h:51
pub const DSHOT_CMD_SPIN_DIRECTION_REVERSED: u8 = 21;

/// Nutzbare Plätze der Warteschlange (C: `DSHOT_MAX_COMMANDS`); ein Platz bleibt leer,
/// damit voll und leer unterscheidbar bleiben.
///
/// C: src/main/drivers/dshot_command.c:41
const DSHOT_MAX_COMMANDS: usize = 3;
/// Erkennungspause nach dem Einschalten der Motorausgabe (C: `DSHOT_PROTOCOL_DETECTION_DELAY_MS`).
///
/// C: src/main/drivers/dshot_command.c:36
const DSHOT_PROTOCOL_DETECTION_DELAY_MS: i32 = 3000;
/// Anfangspause vor einer Befehlsfolge (C: `DSHOT_INITIAL_DELAY_US`).
///
/// C: src/main/drivers/dshot_command.c:37
const DSHOT_INITIAL_DELAY_US: u32 = 10_000;
/// Pause zwischen zwei Wiederholungen und Nachlauf nach einem Befehl
/// (C: `DSHOT_COMMAND_DELAY_US`).
///
/// C: src/main/drivers/dshot_command.c:38
const DSHOT_COMMAND_DELAY_US: u32 = 1_000;

/// Zustand eines Warteschlangeneintrags (C: `dshotCommandState_e`).
///
/// C: src/main/drivers/dshot_command.c:44
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum CommandState {
    /// Auf ruhende Motoren warten (C: `DSHOT_COMMAND_STATE_IDLEWAIT`).
    #[default]
    IdleWait,
    /// Anfangspause vor einer Befehlsfolge (C: `DSHOT_COMMAND_STATE_STARTDELAY`).
    StartDelay,
    /// Befehl senden, mit Wiederholungen (C: `DSHOT_COMMAND_STATE_ACTIVE`).
    Active,
    /// Nachlauf nach dem Befehl (C: `DSHOT_COMMAND_STATE_POSTDELAY`).
    PostDelay,
}

/// Ein Warteschlangeneintrag (C: `dshotCommandControl_t`).
///
/// C: src/main/drivers/dshot_command.c:51
#[derive(Clone, Copy, Default)]
struct CommandControl {
    state: CommandState,
    next_command_cycle_delay: u32,
    delay_after_command_us: u32,
    repeats: u8,
    command: [u8; MAX_SUPPORTED_MOTORS],
}

/// Mindestzahl der Motor-Ausgabezyklen, die mindestens `delay_us` Wartezeit ergeben.
///
/// C: src/main/drivers/dshot_command.c:120 (dshotCommandCyclesFromTime)
fn cycles_from_time(pid_loop_us: u32, delay_us: u32) -> u32 {
    delay_us
        .wrapping_add(pid_loop_us)
        .wrapping_sub(1)
        .checked_div(pid_loop_us)
        .unwrap_or(0) // C: Division durch 0 ist undefiniert; der Standard 125 soll sie verhindern
}

/// Warteschlange für DShot-Befehle im laufenden Betrieb.
///
/// Bildet die Modulvariablen `commandQueue`, `commandQueueHead`, `commandQueueTail` und
/// `dshotCommandPidLoopTimeUs` aus C ab; der Aufrufer besitzt den Zustand.
///
/// C: src/main/drivers/dshot_command.c:59-69
pub struct CommandQueue {
    queue: [CommandControl; DSHOT_MAX_COMMANDS + 1],
    head: u8,
    tail: u8,
    pid_loop_us: u32,
}

impl CommandQueue {
    /// Neue leere Warteschlange. `pid_loop_us` ist die Zykluszeit der Motor-Ausgabe
    /// (C: `dshotSetPidLoopTime`, Voreinstellung 125 µs gegen Division durch 0).
    ///
    /// C: src/main/drivers/dshot_command.c:71 (dshotSetPidLoopTime)
    pub fn new(pid_loop_us: u32) -> Self {
        Self {
            queue: [CommandControl::default(); DSHOT_MAX_COMMANDS + 1],
            head: 0,
            tail: 0,
            pid_loop_us,
        }
    }

    /// C: src/main/drivers/dshot_command.c:76 (dshotCommandQueueFull)
    fn queue_full(&self) -> bool {
        (self.head + 1) % (DSHOT_MAX_COMMANDS as u8 + 1) == self.tail
    }

    /// C: src/main/drivers/dshot_command.c:81 (dshotCommandQueueEmpty)
    pub fn is_empty(&self) -> bool {
        self.head == self.tail
    }

    /// C: src/main/drivers/dshot_command.c:86 (isLastDshotCommand)
    fn is_last(&self) -> bool {
        (self.tail + 1) % (DSHOT_MAX_COMMANDS as u8 + 1) == self.head
    }

    /// C: src/main/drivers/dshot_command.c:91 (dshotCommandIsProcessing)
    pub fn is_processing(&self) -> bool {
        if self.is_empty() {
            return false;
        }
        let state = self.queue[self.tail as usize].state;
        state == CommandState::StartDelay
            || state == CommandState::Active
            || (state == CommandState::PostDelay && !self.is_last())
    }

    /// Nächsten Befehl in der Reihe bereit machen; `true`, wenn danach noch einer folgt.
    ///
    /// C: src/main/drivers/dshot_command.c:103 (dshotCommandQueueUpdate)
    fn queue_update(&mut self) -> bool {
        if !self.is_empty() {
            self.tail = (self.tail + 1) % (DSHOT_MAX_COMMANDS as u8 + 1);
            if !self.is_empty() {
                // Es folgt ein weiterer Befehl: er kann direkt auf ACTIVE springen und
                // überspringt IDLEWAIT und STARTDELAY.
                let next = &mut self.queue[self.tail as usize];
                next.state = CommandState::Active;
                next.next_command_cycle_delay = 0;
                return true;
            }
        }
        false
    }

    /// Platz für einen neuen Eintrag reserveren; `None`, wenn die Warteschlange voll ist.
    ///
    /// C: src/main/drivers/dshot_command.c:128 (addCommand)
    fn add_command(&mut self) -> Option<usize> {
        let new_head = (self.head + 1) % (DSHOT_MAX_COMMANDS as u8 + 1);
        if new_head == self.tail {
            return None;
        }
        let slot = self.head as usize;
        self.head = new_head;
        Some(slot)
    }

    /// Befehl in die Warteschlange stellen. `enabled` ist das Ergebnis von
    /// `dshotStreamingCommandsAreEnabled` (siehe [`StreamingReady`]); `false` nimmt den
    /// Befehl nicht an. `motors_idle` steht für `allMotorsAreIdle()` beim Schreiben.
    /// Liefert `true`, wenn der Befehl angenommen wurde.
    ///
    /// C: src/main/drivers/dshot_command.c:185 (dshotCommandWrite, nur DSHOT_CMD_TYPE_INLINE)
    pub fn write(
        &mut self,
        motor: u8,
        motor_count: usize,
        command: u8,
        enabled: bool,
        motors_idle: bool,
    ) -> bool {
        if !enabled || command > DSHOT_MAX_COMMAND || self.queue_full() {
            return false;
        }

        let mut repeats = 1;
        match command {
            DSHOT_CMD_SPIN_DIRECTION_1
            | DSHOT_CMD_SPIN_DIRECTION_2
            | DSHOT_CMD_3D_MODE_OFF
            | DSHOT_CMD_3D_MODE_ON
            | DSHOT_CMD_SAVE_SETTINGS
            | DSHOT_CMD_SPIN_DIRECTION_NORMAL
            | DSHOT_CMD_SPIN_DIRECTION_REVERSED
            | DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE
            | DSHOT_CMD_EXTENDED_TELEMETRY_DISABLE => repeats = 10,
            _ => {}
        }

        let Some(slot) = self.add_command() else {
            return false;
        };
        let pid_loop_us = self.pid_loop_us;
        let control = &mut self.queue[slot];
        control.repeats = repeats;
        // C-COMPAT(F-016): C berechnet für die Pieptöne 1..5 delayAfterCommandUs = 100 ms,
        // trägt in die Warteschlange aber fest DSHOT_COMMAND_DELAY_US (1 ms) ein; der
        // berechnete Wert wirkt nur bei blockierenden Befehlen, die hier nicht portiert sind.
        control.delay_after_command_us = DSHOT_COMMAND_DELAY_US;
        let motor_count = motor_count.min(MAX_SUPPORTED_MOTORS);
        for (i, slot) in control.command.iter_mut().enumerate().take(motor_count) {
            *slot = if motor == i as u8 || motor == ALL_MOTORS {
                command
            } else {
                DSHOT_CMD_MOTOR_STOP
            };
        }
        if motors_idle {
            // Die Motoren sind ruhend, die Wartezeit darauf entfällt.
            control.state = CommandState::StartDelay;
            control.next_command_cycle_delay =
                cycles_from_time(pid_loop_us, DSHOT_INITIAL_DELAY_US);
        } else {
            control.state = CommandState::IdleWait;
            control.next_command_cycle_delay = 0; // wird nach der Wartezeit gesetzt
        }
        true
    }

    /// Befehlswert für einen Motor im aktuellen Eintrag (C: liest auch bei leerer
    /// Warteschlange den stehenden Eintrag). Ein Index ab 8 ist in C undefiniert und
    /// liefert hier `DSHOT_CMD_MOTOR_STOP`.
    ///
    /// C: src/main/drivers/dshot_command.c:292 (dshotCommandGetCurrent)
    pub fn current(&self, motor: usize) -> u8 {
        self.queue[self.tail as usize]
            .command
            .get(motor)
            .copied()
            .unwrap_or(DSHOT_CMD_MOTOR_STOP)
    }

    /// Je Ausgabetakt: `true` = jetzt senden, `false` = Takt auslassen. `motors_idle`
    /// steht für `allMotorsAreIdle()`. Eine leere Warteschlange liefert `true` und
    /// ändert nichts; in C ruft der Aufrufer die Funktion nur bei nicht leerer
    /// Warteschlange auf.
    ///
    /// C: src/main/drivers/dshot_command.c:302 (dshotCommandOutputIsEnabled)
    pub fn output_enabled(&mut self, motors_idle: bool) -> bool {
        if self.is_empty() {
            return true;
        }
        let pid_loop_us = self.pid_loop_us;
        let is_last = self.is_last();
        let tail = self.tail as usize;
        match self.queue[tail].state {
            CommandState::IdleWait => {
                if motors_idle {
                    let command = &mut self.queue[tail];
                    command.state = CommandState::StartDelay;
                    command.next_command_cycle_delay =
                        cycles_from_time(pid_loop_us, DSHOT_INITIAL_DELAY_US);
                }
                true
            }
            CommandState::StartDelay => {
                let command = &mut self.queue[tail];
                if command.next_command_cycle_delay != 0 {
                    command.next_command_cycle_delay -= 1;
                    return false; // Ausgabe bis zum Start der Befehlsfolge aufschieben
                }
                command.state = CommandState::Active;
                command.next_command_cycle_delay = 0; // erste Wiederholung jetzt
                active_step(command, pid_loop_us, is_last)
            }
            CommandState::Active => {
                let command = &mut self.queue[tail];
                active_step(command, pid_loop_us, is_last)
            }
            CommandState::PostDelay => {
                {
                    let command = &mut self.queue[tail];
                    if command.next_command_cycle_delay != 0 {
                        command.next_command_cycle_delay -= 1;
                        return false; // Ausgabe bis zum Ende des Nachlaufs aufschieben
                    }
                }
                // true, wenn ein weiterer Befehl folgt und dieser Takt ausfallen muss.
                !self.queue_update()
            }
        }
    }
}

/// Ein Ausgabetakt im Zustand ACTIVE (mit dem Fallthrough aus STARTDELAY in C).
/// Liefert `true`, wenn in diesem Takt ausgegeben wird.
///
/// C: src/main/drivers/dshot_command.c:324 (Fall DSHOT_COMMAND_STATE_ACTIVE)
fn active_step(command: &mut CommandControl, pid_loop_us: u32, is_last: bool) -> bool {
    if command.next_command_cycle_delay != 0 {
        command.next_command_cycle_delay -= 1;
        return false; // Ausgabe bis zur nächsten Wiederholung aufschieben
    }

    command.repeats = command.repeats.wrapping_sub(1);
    if command.repeats != 0 {
        command.next_command_cycle_delay = cycles_from_time(pid_loop_us, DSHOT_COMMAND_DELAY_US);
    } else {
        command.state = CommandState::PostDelay;
        command.next_command_cycle_delay =
            cycles_from_time(pid_loop_us, command.delay_after_command_us);
        if !is_last && command.next_command_cycle_delay > 0 {
            // Den einen zusätzlichen Motor-Ausgabezyklus zwischen zwei Befehlen
            // einrechnen, sonst wäre die Pause um einen Zyklus länger.
            command.next_command_cycle_delay -= 1;
        }
    }
    true
}

/// Bereitschaft für Streaming-Befehle nach dem Einschalten der Motorausgabe.
///
/// Bildet die Funktion `dshotStreamingCommandsAreEnabled` mit ihrem statischen
/// `firstCommand` ab: Die Erkennungspause von 3 s gilt nur für den ersten Befehl,
/// danach bleibt die Bereitschaft erfüllt.
///
/// C: src/main/drivers/dshot_command.c:150
#[derive(Default)]
pub struct StreamingReady {
    ready: bool,
}

impl StreamingReady {
    /// `now_ms` ist `millis()`, `enabled_at_ms` die Einschaltzeit der Motorausgabe
    /// (`motorGetMotorEnableTimeMs()`, 0 = nie eingeschaltet), `motors_enabled` ist
    /// `motorIsEnabled()`. Liefert das Ergebnis von `dshotStreamingCommandsAreEnabled`.
    ///
    /// C: src/main/drivers/dshot_command.c:150 (dshotStreamingCommandsAreEnabled)
    pub fn check(&mut self, now_ms: u32, enabled_at_ms: u32, motors_enabled: bool) -> bool {
        let good_motor_detect_delay = if !self.ready {
            // C: motorGetMotorEnableTimeMs() && cmpTimeMs(millis(), motorGetMotorEnableTimeMs()) > 3000
            let elapsed_ms = now_ms.wrapping_sub(enabled_at_ms) as i32;
            let good = enabled_at_ms != 0 && elapsed_ms > DSHOT_PROTOCOL_DETECTION_DELAY_MS;
            if good {
                self.ready = true;
            }
            good
        } else {
            true
        };
        motors_enabled && good_motor_detect_delay
    }
}
