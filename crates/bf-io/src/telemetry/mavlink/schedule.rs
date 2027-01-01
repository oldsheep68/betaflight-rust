// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/mavlink.c
//! Sendeplan der MAVLink-Telemetrie: wann jede Nachricht dran ist, wie die
//! Intervalle zur Laufzeit geändert werden und welche Gründe das Scharfschalten
//! sperren. Das Öffnen der Schnittstelle und der Empfang liegen beim Aufrufer
//! beziehungsweise in T-1628; die Nachrichten selbst schreibt `messages`.

use super::messages::{send, send_output, OUTPUTS};
use super::MavInput;
use crate::osd::warnings::ARMING_DISABLE_FLAG_NAMES;
use bf_common::mavlink::{Encoder, Kind};
use bf_config::gen_pg::TelemetryConfig;
use bf_hal_api::serial::Serial;

/// C: MIN_MAVLINK_TELEMETRY_UPDATE_INTERVAL_MS (src/main/telemetry/mavlink.h:25)
const MIN_UPDATE_INTERVAL_MS: u32 = 20;
/// C: TELEMETRY_MAVLINK_DELAY = (1000 * 1000) / TELEMETRY_MAVLINK_MAXRATE
/// (src/main/telemetry/mavlink.c:96)
const TELEMETRY_MAVLINK_DELAY_US: u32 = 20_000;
/// C: MAVLINK_MSG_ID_STATUSTEXT, MAVLINK_MSG_ID_STATUSTEXT_LEN, …_CRC
const STATUSTEXT: Kind = Kind {
    id: 253,
    len: 54,
    crc_extra: 83,
};
/// C: MAVLINK_MSG_STATUSTEXT_FIELD_TEXT_LEN
const STATUSTEXT_TEXT_LEN: usize = 50;
/// C: MAV_SEVERITY_NOTICE
const SEVERITY_NOTICE: u8 = 5;
/// C: ARMING_DISABLE_FLAGS_COUNT (src/main/fc/runtime_config.h:75)
const ARMING_DISABLE_FLAGS_COUNT: u32 = 30;

/// Datenströme, über die die Raten in der Konfiguration laufen.
/// C: MAV_DATA_STREAM_… (lib/modules/mavlink/common/common.h:1051)
mod stream {
    pub const EXTENDED_STATUS: u8 = 2;
    pub const RC_CHANNELS: u8 = 3;
    pub const POSITION: u8 = 6;
    pub const EXTRA1: u8 = 10;
    pub const EXTRA2: u8 = 11;
    pub const EXTRA3: u8 = 12;
}

/// Strom je Ausgabe in der Reihenfolge von [`OUTPUTS`].
/// C: mavTelemetryOutputMessages[].stream (src/main/telemetry/mavlink.c:1356)
const STREAMS: [u8; OUTPUTS.len()] = [
    stream::EXTENDED_STATUS, // 1   SYS_STATUS
    stream::RC_CHANNELS,     // 35  RC_CHANNELS_RAW
    stream::POSITION,        // 24  GPS_RAW_INT
    stream::POSITION,        // 33  GLOBAL_POSITION_INT
    stream::POSITION,        // 49  GPS_GLOBAL_ORIGIN
    stream::POSITION,        // 242 HOME_POSITION
    stream::EXTRA1,          // 30  ATTITUDE
    stream::EXTRA2,          // 0   HEARTBEAT
    stream::EXTRA2,          // 74  VFR_HUD
    stream::EXTRA3,          // 147 BATTERY_STATUS
];

/// Intervall eines Stroms aus der Konfiguration in ms; `u32::MAX` = abgeschaltet.
/// C: getConfigStreamUpdateInterval (src/main/telemetry/mavlink.c:1432)
fn config_stream_update_interval(stream: u8, cfg: &TelemetryConfig) -> u32 {
    let rate = match stream {
        stream::EXTENDED_STATUS => cfg.mavlink_extended_status_rate,
        stream::RC_CHANNELS => cfg.mavlink_rc_channels_rate,
        stream::POSITION => cfg.mavlink_position_rate,
        stream::EXTRA1 => cfg.mavlink_extra1_rate,
        stream::EXTRA2 => cfg.mavlink_extra2_rate,
        stream::EXTRA3 => cfg.mavlink_extra3_rate,
        _ => 0,
    };
    if rate == 0 {
        return u32::MAX;
    }
    // C: updateInterval = 1000 / rate, dann auf das Mindestintervall angehoben
    let interval = 1000u32.checked_div(u32::from(rate)).unwrap_or(0);
    interval.max(MIN_UPDATE_INTERVAL_MS)
}

/// Sendeplan und Merker der MAVLink-Telemetrie. Die C-`static`-Variablen sind
/// Felder; die Startwerte entsprechen einem frisch konfigurierten C-Modul.
pub struct Schedule {
    /// C: mavTelemetryOutputMessages[].updateInterval (ms, `u32::MAX` = aus)
    intervals: [u32; OUTPUTS.len()],
    /// C: mavTelemetryOutputMessages[].updateTime (ms)
    next: [u32; OUTPUTS.len()],
    /// C: lastMavlinkMessageTime (µs)
    last_message_time_us: u32,
    /// C: lastArmingDisableFlags
    last_arming_flags: u32,
}

impl Schedule {
    /// Stellt die Intervalle aus der Konfiguration ein und verteilt die ersten
    /// Sendzeitpunkte mit dem Phasenversatz 3*i über ~15 ms.
    /// C: configureMAVLinkOutputMessagesIntervals (src/main/telemetry/mavlink.c:1469)
    pub fn new(cfg: &TelemetryConfig, now_ms: u32) -> Self {
        let mut s = Self {
            intervals: [u32::MAX; OUTPUTS.len()],
            next: [0; OUTPUTS.len()],
            last_message_time_us: 0,
            last_arming_flags: 0,
        };
        for (i, &stream) in STREAMS.iter().enumerate() {
            let interval = config_stream_update_interval(stream, cfg);
            s.intervals[i] = interval;
            // C: Phase offset (3*i) staggers transmissions across ~15ms
            if interval != u32::MAX {
                s.next[i] = now_ms.wrapping_add(interval).wrapping_add(3 * i as u32);
            }
        }
        s
    }

    /// Intervall der Nachricht in µs; -1: abgeschaltet, 0: unbekannte Nummer.
    /// C: getMessageUpdateInterval (src/main/telemetry/mavlink.c:1483)
    ///
    /// C-FIX(F-109): C rechnet `updateIntervalMs * 1000` in 32 Bit und läuft über;
    /// hier in 64 Bit auf `i32::MAX` begrenzt.
    pub fn interval_us(&self, id: u32) -> i32 {
        for (i, &output) in OUTPUTS.iter().enumerate() {
            if output == id {
                let ms = self.intervals[i];
                if ms == u32::MAX {
                    return -1;
                }
                let us = u64::from(ms) * 1000;
                return if us <= i32::MAX as u64 {
                    us as i32
                } else {
                    i32::MAX
                };
            }
        }
        0
    }

    /// Setzt das Intervall in ms; 0: Wert aus der Konfiguration, `u32::MAX`:
    /// abschalten. Rückgabe `false`: unbekannte Nummer.
    /// C: setMessageUpdateInterval (src/main/telemetry/mavlink.c:1504)
    ///
    /// C-FIX(F-109): C ändert nur das Intervall, nicht den nächsten Zeitpunkt.
    /// Hier liegt der nächste Zeitpunkt danach höchstens ein neues Intervall
    /// voraus; eine wieder eingeschaltete Nachricht kommt nach einem Intervall.
    pub fn set_interval(
        &mut self,
        id: u32,
        interval_ms: u32,
        cfg: &TelemetryConfig,
        now_ms: u32,
    ) -> bool {
        for (i, &output) in OUTPUTS.iter().enumerate() {
            if output != id {
                continue;
            }
            let mut ms = interval_ms;
            if ms == 0 {
                // C: Set default value
                ms = config_stream_update_interval(STREAMS[i], cfg);
            }
            if ms < MIN_UPDATE_INTERVAL_MS {
                ms = MIN_UPDATE_INTERVAL_MS;
            }
            let was_off = self.intervals[i] == u32::MAX;
            self.intervals[i] = ms;
            if ms != u32::MAX {
                let candidate = now_ms.wrapping_add(ms);
                // Nur vorziehen, wenn der bisherige Zeitpunkt weiter voraus liegt;
                // war die Nachricht aus, kommt sie nach genau einem Intervall.
                if was_off || (self.next[i].wrapping_sub(candidate)) as i32 > 0 {
                    self.next[i] = candidate;
                }
            }
            return true;
        }
        false
    }

    /// Ein Durchgang der Sendeseite. Der Aufrufer hat die Telemetrie aktiviert
    /// und den Empfang behandelt; beides ist hier nicht mehr zu prüfen.
    /// `tx_free`: freier Sendepuffer im Funkmodul in Prozent, `None` ohne solche
    /// Meldung. Ohne `tx_free` höchstens alle 20 ms, sonst bei jedem Aufruf mit
    /// mehr freiem Puffer als `cfg.mavlink_min_txbuff`.
    /// C: handleMAVLinkTelemetry nach dem Empfang (src/main/telemetry/mavlink.c:1591)
    pub fn process(
        &mut self,
        input: &MavInput,
        tx_free: Option<u8>,
        encoder: &mut Encoder,
        port: &mut dyn Serial,
    ) {
        // C: isValidMavlinkTxBuffer() ? shouldSendMavlinkTelemetry()
        //   : (now - lastMavlinkMessageTime) >= TELEMETRY_MAVLINK_DELAY
        let should_send = match tx_free {
            Some(free) => free > input.cfg.mavlink_min_txbuff,
            None => {
                input.now_us.wrapping_sub(self.last_message_time_us) >= TELEMETRY_MAVLINK_DELAY_US
            }
        };
        if !should_send {
            return;
        }
        self.process_outputs(input, encoder, port);
        self.process_arming_status_text(input, encoder, port);
        self.last_message_time_us = input.now_us;
    }

    /// Sendet alle fälligen Nachrichten in der Reihenfolge von [`OUTPUTS`].
    /// C: processMAVLinkTelemetry (src/main/telemetry/mavlink.c:1521)
    ///
    /// C-FIX(F-109): C vergleicht Zeitpunkte mit `>=`, was nach 49,7 Tagen
    /// versagt; hier ist fällig bei `now_ms.wrapping_sub(next) as i32 >= 0`.
    fn process_outputs(&mut self, input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
        let now_ms = input.now_ms;
        for (i, &id) in OUTPUTS.iter().enumerate() {
            let interval = self.intervals[i];
            if interval == u32::MAX {
                continue;
            }
            if (now_ms.wrapping_sub(self.next[i])) as i32 >= 0 {
                send_output(id, input, encoder, port);
                self.next[i] = now_ms.wrapping_add(interval);
            }
        }
    }

    /// Meldet geänderte Startsperren als STATUSTEXT; wenn alle weg sind, nichts.
    /// C: mavlinkProcessArmingStatusText (src/main/telemetry/mavlink.c:191)
    fn process_arming_status_text(
        &mut self,
        input: &MavInput,
        encoder: &mut Encoder,
        port: &mut dyn Serial,
    ) {
        let flags = input.data.arming_disable_flags;
        if flags == self.last_arming_flags {
            return;
        }
        self.last_arming_flags = flags;
        if flags == 0 {
            return;
        }
        // Text wie in C aufbauen: "Arming disabled:" plus die Namen der
        // gesetzten Bits, höchstens 49 Zeichen.
        let mut text = [0u8; STATUSTEXT_TEXT_LEN];
        let prefix = b"Arming disabled:";
        text[..prefix.len()].copy_from_slice(prefix);
        let mut pos = prefix.len();
        for bit in 0..ARMING_DISABLE_FLAGS_COUNT {
            // C: bit < ARMING_DISABLE_FLAGS_COUNT && pos < sizeof(text) - 1
            if pos >= STATUSTEXT_TEXT_LEN - 1 {
                break;
            }
            if flags & (1u32 << bit) == 0 {
                continue;
            }
            let Some(name) = ARMING_DISABLE_FLAG_NAMES.get(bit as usize) else {
                continue;
            };
            // C: Need room for " " + at least one char of the name; otherwise stop.
            if STATUSTEXT_TEXT_LEN - 1 - pos < 2 {
                break;
            }
            text[pos] = b' ';
            pos += 1;
            let name = name.as_bytes();
            let max_copy = STATUSTEXT_TEXT_LEN - 1 - pos;
            let copy_len = name.len().min(max_copy);
            text[pos..pos + copy_len].copy_from_slice(&name[..copy_len]);
            pos += copy_len;
        }
        send_status_text(SEVERITY_NOTICE, &text, encoder, port);
    }
}

/// Sendet einen STATUSTEXT; der Text ist auf die Feldbreite mit Nullen aufgefüllt.
/// C: mavlinkSendStatusText (src/main/telemetry/mavlink.c:180)
fn send_status_text(
    severity: u8,
    text: &[u8; STATUSTEXT_TEXT_LEN],
    encoder: &mut Encoder,
    port: &mut dyn Serial,
) {
    // C: strncpy kopiert den Text und füllt mit Nullen auf die Feldbreite auf
    send(STATUSTEXT, 0, encoder, port, |w| {
        w.u8(severity);
        w.data(text);
        w.u16(0); // id
        w.u8(0); // chunk_seq
    });
}
