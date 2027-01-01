// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/dshot.c und src/main/drivers/dshot.h

//! DShot-Telemetrie der Regler: Aus den Rohwerten der bidirektionalen DShot-Rahmen
//! werden Drehzahl (eRPM), Temperatur, Spannung und Strom dekodiert, dazu die
//! gefilterte Motordrehzahl für Features wie den RPM-Filter und die Güte-Statistik
//! der Rahmen.
//!
//! Der Empfang der Rahmen (GCR-Dekodierung im Interrupt) ist nicht Teil dieses
//! Moduls (C: Plattformcode, Aufgabe T-955); der Aufrufer schreibt die Rohwerte in
//! [`Telemetry::motors`] und setzt [`Telemetry::pending`]. Die DEBUG-Setzungen des
//! C-Codes (`DEBUG_DSHOT_RPM_TELEMETRY`, `DEBUG_RPM_FILTER`) entfallen, sie schreiben
//! nur in den Debug-Puffer.

use bf_common::filter::{pt1_filter_gain, Pt1Filter};

use crate::dshot_command::MAX_SUPPORTED_MOTORS;

/// Ungültiger Telemetriewert (C: `DSHOT_TELEMETRY_INVALID`): Mantisse 0 im eRPM-Rahmen.
///
/// C: src/main/drivers/dshot.h:40
pub const INVALID: u32 = 0xffff;

/// Telemetrie-Typ eRPM (C: `DSHOT_TELEMETRY_TYPE_eRPM`).
///
/// C: src/main/drivers/dshot.h:68
#[allow(non_upper_case_globals)]
pub const DSHOT_TELEMETRY_TYPE_eRPM: u8 = 0;
/// C: src/main/drivers/dshot.h:69
pub const DSHOT_TELEMETRY_TYPE_TEMPERATURE: u8 = 1;
/// C: src/main/drivers/dshot.h:70
pub const DSHOT_TELEMETRY_TYPE_VOLTAGE: u8 = 2;
/// C: src/main/drivers/dshot.h:71
pub const DSHOT_TELEMETRY_TYPE_CURRENT: u8 = 3;
/// C: src/main/drivers/dshot.h:72
pub const DSHOT_TELEMETRY_TYPE_DEBUG1: u8 = 4;
/// C: src/main/drivers/dshot.h:73
pub const DSHOT_TELEMETRY_TYPE_DEBUG2: u8 = 5;
/// C: src/main/drivers/dshot.h:74
pub const DSHOT_TELEMETRY_TYPE_DEBUG3: u8 = 6;
/// C: src/main/drivers/dshot.h:75
pub const DSHOT_TELEMETRY_TYPE_STATE_EVENTS: u8 = 7;

/// Nur eRPM (C: `DSHOT_NORMAL_TELEMETRY_MASK`).
///
/// C: src/main/drivers/dshot.h:64
pub const DSHOT_NORMAL_TELEMETRY_MASK: u8 = 1 << DSHOT_TELEMETRY_TYPE_eRPM;
/// Alle Typen ausser eRPM (C: `DSHOT_EXTENDED_TELEMETRY_MASK`, dort `~DSHOT_NORMAL_TELEMETRY_MASK`
/// als int-Maske; auf das u8 `telemetryTypes` angewendet dasselbe wie `!DSHOT_NORMAL_TELEMETRY_MASK`).
///
/// C: src/main/drivers/dshot.h:65
pub const DSHOT_EXTENDED_TELEMETRY_MASK: u8 = !DSHOT_NORMAL_TELEMETRY_MASK;

/// EDT-Modus "immer dekodieren" (C: `DSHOT_EDT_FORCE`, Wert von `useDshotEdt`).
///
/// C: src/main/pg/motor.h:68
pub const DSHOT_EDT_FORCE: u8 = 2;

/// Länge eines Güte-Abschnitts in ms (C: `DSHOT_TELEMETRY_QUALITY_BUCKET_MS`).
///
/// C: src/main/drivers/dshot.h:50
pub const DSHOT_TELEMETRY_QUALITY_BUCKET_MS: u32 = 100;
/// Zahl der Güte-Abschnitte über das 1-s-Fenster (C: `DSHOT_TELEMETRY_QUALITY_BUCKET_COUNT`).
///
/// C: src/main/drivers/dshot.h:51
pub const DSHOT_TELEMETRY_QUALITY_BUCKET_COUNT: usize = 10;

/// C: src/main/drivers/dshot.c:55
const ERPM_PER_LSB: f32 = 100.0;
/// C: src/main/common/time.h:46
const SECONDS_PER_MINUTE: f32 = 60.0;

/// Lookup-Tabelle für die erweiterten Telemetrie-Typen; eRPM wird über die Bedingung
/// behandelt. Die Tabellenwerte sind die Typ-Nummern selbst.
///
/// C: src/main/drivers/dshot.c:165 (extendedTelemetryLookup)
const EXTENDED_TELEMETRY_LOOKUP: [u8; 8] = [
    DSHOT_TELEMETRY_TYPE_eRPM,
    DSHOT_TELEMETRY_TYPE_TEMPERATURE,
    DSHOT_TELEMETRY_TYPE_VOLTAGE,
    DSHOT_TELEMETRY_TYPE_CURRENT,
    DSHOT_TELEMETRY_TYPE_DEBUG1,
    DSHOT_TELEMETRY_TYPE_DEBUG2,
    DSHOT_TELEMETRY_TYPE_DEBUG3,
    DSHOT_TELEMETRY_TYPE_STATE_EVENTS,
];

/// Zustand eines Motors (C: `dshotTelemetryMotorState_t`) plus die in C eigenen
/// Variablen `dshotRpm` und `motorFrequencyHz`, die bei `clean` erhalten bleiben.
#[derive(Clone, Copy, Default)]
pub struct MotorTelemetry {
    /// Rohwert des letzten Rahmens (C: `rawValue`).
    pub raw: u16,
    /// Dekodierte Werte je Typ, auf 16 Bit abgeschnitten (C: `telemetryData`).
    pub data: [u16; 8],
    /// Gesetzte Typ-Bits (C: `telemetryTypes`).
    pub types: u8,
    /// Höchste gemeldete Temperatur, auf 8 Bit abgeschnitten (C: `maxTemp`).
    pub max_temp: u8,
    /// Drehzahl in U/min (C: `dshotRpm`, eigene Variable in C).
    pub rpm: f32,
    /// Gefilterte Drehzahl in Hz (C: `motorFrequencyHz`, eigene Variable in C).
    pub frequency_hz: f32,
}

/// Telemetrie-Zustand aller Motoren (C: `dshotTelemetryState` zusammen mit den
/// statischen Variablen `erpmToHz`, `edtAlwaysDecode`, `motorFreqLpf`, `dshotRpm`,
/// `motorFrequencyHz`, `minMotorFrequencyHz` und `dshotRpmAverage` aus dshot.c).
pub struct Telemetry {
    pub motors: [MotorTelemetry; MAX_SUPPORTED_MOTORS],
    /// Kleinste gefilterte Motordrehzahl (C: `minMotorFrequencyHz`); ohne Motoren
    /// nach `update` f32::MAX, initial 0 wie die C-Statik.
    pub min_frequency_hz: f32,
    /// Mittlere Drehzahl über die Motoren mit eRPM-Wert (C: `dshotRpmAverage`).
    pub rpm_average: f32,
    /// Ein Rahmen ist unverarbeitet (C: `rawValueState == DSHOT_RAW_VALUE_STATE_NOT_PROCESSED`).
    pub pending: bool,
    motor_count: usize,
    erpm_to_hz: f32,
    edt_always_decode: bool,
    lpf: [Pt1Filter; MAX_SUPPORTED_MOTORS],
}

impl Telemetry {
    /// Legt die Telemetrie an wie C `initDshotTelemetry` (dshot.c:183) die statischen
    /// Variablen initialisiert: Umrechnungsfaktor `erpmToHz`, EDT-Modus
    /// (`edtAlwaysDecode`) und die PT1-Filter der Motordrehzahl. `edt` ist
    /// `useDshotEdt` (2 = [`DSHOT_EDT_FORCE`]), `lpf_hz` die Grenzfrequenz des
    /// RPM-Filters (`rpm_filter_lpf_hz`), `looptime_us` die Taktzeit des Reglers.
    ///
    /// `motor_count` wird auf [`MAX_SUPPORTED_MOTORS`] begrenzt (C liefe in der
    /// zweiten Schleife von `updateDshotTelemetry` bei mehr Motoren über das Array
    /// hinaus, das ist undefiniert). `pole_count` 0 ergäbe in C einen unendlichen
    /// Faktor und wird hier wie 2 behandelt. C initialisiert die Filter nur mit
    /// `USE_RPM_FILTER`; dieses Modul initialisiert sie immer, da der Aufrufer die
    /// Grenzfrequenz übergibt.
    ///
    /// C: src/main/drivers/dshot.c:183 (initDshotTelemetry)
    pub fn new(motor_count: usize, pole_count: u8, edt: u8, lpf_hz: u16, looptime_us: u32) -> Self {
        let poles = if pole_count == 0 { 2 } else { pole_count };
        let erpm_to_hz = ERPM_PER_LSB / SECONDS_PER_MINUTE / (f32::from(poles) / 2.0);
        let k = pt1_filter_gain(f32::from(lpf_hz), looptime_us as f32 * 1e-6);
        let motor_count = motor_count.min(MAX_SUPPORTED_MOTORS);
        let mut lpf = [Pt1Filter::default(); MAX_SUPPORTED_MOTORS];
        for filter in lpf.iter_mut().take(motor_count) {
            *filter = Pt1Filter::new(k);
        }
        Self {
            motors: [MotorTelemetry::default(); MAX_SUPPORTED_MOTORS],
            min_frequency_hz: 0.0,
            rpm_average: 0.0,
            pending: false,
            motor_count,
            erpm_to_hz,
            edt_always_decode: edt == DSHOT_EDT_FORCE,
            lpf,
        }
    }

    /// Wertet die Rohwerte aus wie C `updateDshotTelemetry` (dshot.c:264). Tut nichts,
    /// wenn `pending` nicht gesetzt ist (C: `rawValueState != NOT_PROCESSED`); danach
    /// ist `pending` falsch (C: `rawValueState = PROCESSED`). Dass Telemetrie
    /// überhaupt aktiviert ist (C: globale Variable `useDshotTelemetry`), prüft
    /// der Aufrufer, der dieses Objekt nur bei aktivierter Telemetrie besitzt.
    ///
    /// C: src/main/drivers/dshot.c:264 (updateDshotTelemetry)
    pub fn update(&mut self) {
        if !self.pending {
            return;
        }

        let mut erpm_total: u32 = 0;
        let mut rpm_samples: u32 = 0;

        // Alle Telemetriewerte jetzt dekodieren, um den Interrupt zu entlasten.
        for k in 0..self.motor_count {
            let (value, ty) = self.decode(k);
            if value != INVALID {
                self.update_data(k, ty, value);
                if ty == DSHOT_TELEMETRY_TYPE_eRPM {
                    let rpm = self.erpm_to_rpm(value);
                    self.motors[k].rpm = rpm;
                    erpm_total += value;
                    rpm_samples += 1;
                }
            }
        }

        // Mittelwert aktualisieren
        if rpm_samples > 0 {
            self.rpm_average = self.erpm_to_rpm(erpm_total) / rpm_samples as f32;
        }

        // Gefilterte Motordrehzahl für Features (z. B. RPM-Filter) aktualisieren.
        self.min_frequency_hz = f32::MAX;
        for motor in 0..self.motor_count {
            let erpm = f32::from(self.motors[motor].data[usize::from(DSHOT_TELEMETRY_TYPE_eRPM)]);
            let frequency_hz = self.lpf[motor].apply(self.erpm_to_hz * erpm);
            self.motors[motor].frequency_hz = frequency_hz;
            // C: MIN(minMotorFrequencyHz, motorFrequencyHz[motor]) als Makro,
            // nicht f32::min (NaN-Verhalten).
            self.min_frequency_hz = if self.min_frequency_hz < frequency_hz {
                self.min_frequency_hz
            } else {
                frequency_hz
            };
        }

        self.pending = false;
    }

    /// Dekodiert den Rohwert eines Motors wie C `dshot_decode_telemetry_value`
    /// (dshot.c:223): eRPM oder erweiterter Typ mit Datenbyte. Ein EDT-Rahmen ohne
    /// bekannten Typ kann nicht vorkommen, weil der Tabellenindex höchstens 7 ist
    /// (C liesse `*pType` in dem Fall unverändert).
    ///
    /// C: src/main/drivers/dshot.c:223 (dshot_decode_telemetry_value)
    fn decode(&self, motor: usize) -> (u32, u8) {
        let m = &self.motors[motor];
        let value = u32::from(m.raw);
        let is_edt_enabled =
            self.edt_always_decode || (m.types & DSHOT_EXTENDED_TELEMETRY_MASK) != 0;

        // https://github.com/bird-sanctuary/extended-dshot-telemetry
        // Typfeld auslesen und eRPM-Bedingungen in einer Operation prüfen.
        let telemetry_type = (value & 0x0f00) >> 8; // 3 Bits Typ + Telemetrie-Marker
        let is_erpm = !is_edt_enabled || (telemetry_type & 0x01) != 0 || telemetry_type == 0;

        if is_erpm {
            (decode_erpm(m.raw), DSHOT_TELEMETRY_TYPE_eRPM)
        } else {
            // Typ über die Lookup-Tabelle (Tag-Bit mit Null verwerfen)
            let type_index = (telemetry_type >> 1) as usize;
            let ty = EXTENDED_TELEMETRY_LOOKUP
                .get(type_index)
                .copied()
                .unwrap_or(DSHOT_TELEMETRY_TYPE_eRPM);
            // Datenfeld auslesen
            (value & 0x00ff, ty)
        }
    }

    /// Übernimmt einen dekodierten Wert wie C `dshotUpdateTelemetryData` (dshot.c:252):
    /// Datenfeld (C: uint32_t auf uint16_t, schneidet ab), Typ-Bit und maximale
    /// Temperatur (C: uint32_t auf uint8_t, schneidet ab). `ty` stammt aus `decode`
    /// und ist höchstens 7, wie der C-Index in `telemetryData[DSHOT_TELEMETRY_TYPE_COUNT]`.
    ///
    /// C: src/main/drivers/dshot.c:252 (dshotUpdateTelemetryData)
    fn update_data(&mut self, motor: usize, ty: u8, value: u32) {
        let m = &mut self.motors[motor];
        if let Some(slot) = m.data.get_mut(usize::from(ty)) {
            *slot = value as u16;
        }
        if let Some(bit) = 1u8.checked_shl(u32::from(ty)) {
            m.types |= bit;
        }
        if ty == DSHOT_TELEMETRY_TYPE_TEMPERATURE && value > u32::from(m.max_temp) {
            m.max_temp = value as u8;
        }
    }

    /// Drehzahl aus eRPM (C: `erpmToRpm`): rpm = (erpm * ERPM_PER_LSB) / (motorPoleCount / 2).
    ///
    /// C: src/main/drivers/dshot.c:393 (erpmToRpm)
    fn erpm_to_rpm(&self, erpm: u32) -> f32 {
        erpm as f32 * self.erpm_to_hz * SECONDS_PER_MINUTE
    }

    /// Alle Motoren melden eRPM (C: `isDshotTelemetryActive`); ohne Motoren falsch.
    ///
    /// C: src/main/drivers/dshot.c:347 (isDshotTelemetryActive)
    pub fn all_active(&self) -> bool {
        self.motor_count > 0
            && self
                .motors
                .iter()
                .take(self.motor_count)
                .all(|m| m.types & DSHOT_NORMAL_TELEMETRY_MASK != 0)
    }

    /// Setzt die Rohdaten zurück wie C `dshotCleanTelemetryData` (dshot.c:361), das
    /// nur `dshotTelemetryState` nullt: `raw`, `data`, `types`, `max_temp` werden 0
    /// und `pending` falsch. `rpm`, `frequency_hz`, `rpm_average`, `min_frequency_hz`
    /// und die Filter sind in C eigene Variablen und bleiben erhalten.
    ///
    /// C: src/main/drivers/dshot.c:361 (dshotCleanTelemetryData)
    pub fn clean(&mut self) {
        for m in self.motors.iter_mut() {
            m.raw = 0;
            m.data = [0; 8];
            m.types = 0;
            m.max_temp = 0;
        }
        self.pending = false;
    }

    /// Gespeicherter eRPM-Wert des Motors (C: `getDshotErpm`), auf 16 Bit abgeschnitten
    /// wie `telemetryData`. Ausserhalb 0..8 ergibt 0 (in C undefiniert).
    ///
    /// C: src/main/drivers/dshot.c:317 (getDshotErpm)
    pub fn erpm(&self, motor: usize) -> u16 {
        self.motors
            .get(motor)
            .map_or(0, |m| m.data[usize::from(DSHOT_TELEMETRY_TYPE_eRPM)])
    }
}

/// Dekodiert einen eRPM-Rahmen wie C `dshot_decode_eRPM_telemetry_value` (dshot.c:206).
/// `INVALID` steht für Mantisse 0; 0x0fff ergibt 0.
///
/// C: src/main/drivers/dshot.c:206 (dshot_decode_eRPM_telemetry_value)
fn decode_erpm(raw: u16) -> u32 {
    // eRPM-Bereich
    if raw == 0x0fff {
        return 0;
    }

    // Aus dem GCR-Telemetrieformat (eeem mmmm mmmm) 16 Bit machen. C schiebt hier
    // ein int um bis zu 127 Bits, was in C undefiniert ist; die übersetzte Bibliothek
    // maskiert auf x86 die Schiebeweite auf 5 Bit und schneidet auf 16 Bit zu.
    // wrapping_shl bildet genau das ab (C-Fund, siehe Bericht).
    let value = (u32::from(raw) & 0x01ff).wrapping_shl((u32::from(raw) & 0xfe00) >> 9) as u16;
    if value == 0 {
        return INVALID;
    }

    // Periode in eRPM * 100 umrechnen
    let value = u32::from(value);
    (1_000_000 * 60 / 100 + value / 2) / value
}

/// Güte der Telemetrie über 1 s in zehn Abschnitten von 100 ms
/// (C: `dshotTelemetryQuality_t`).
///
/// C: src/main/drivers/dshot.h:53
#[derive(Clone, Copy, Default)]
pub struct Quality {
    pub packet_count_sum: u32,
    pub invalid_count_sum: u32,
    pub packet_count_array: [u32; DSHOT_TELEMETRY_QUALITY_BUCKET_COUNT],
    pub invalid_count_array: [u32; DSHOT_TELEMETRY_QUALITY_BUCKET_COUNT],
    pub last_bucket_index: u8,
}

impl Quality {
    /// Bucht ein Paket wie C `updateDshotTelemetryQuality` (dshot.c:421): Beim
    /// Wechsel des 100-ms-Abschnitts wird der Eintrag des neuen Abschnitts aus den
    /// Summen entfernt und genullt (rollendes Fenster).
    ///
    /// C: src/main/drivers/dshot.c:421 (updateDshotTelemetryQuality)
    pub fn update(&mut self, valid: bool, now_ms: u32) {
        let index = ((now_ms / DSHOT_TELEMETRY_QUALITY_BUCKET_MS)
            % DSHOT_TELEMETRY_QUALITY_BUCKET_COUNT as u32) as u8;
        if index != self.last_bucket_index {
            if let Some(slot) = self.packet_count_array.get_mut(usize::from(index)) {
                self.packet_count_sum = self.packet_count_sum.wrapping_sub(*slot);
                *slot = 0;
            }
            if let Some(slot) = self.invalid_count_array.get_mut(usize::from(index)) {
                self.invalid_count_sum = self.invalid_count_sum.wrapping_sub(*slot);
                *slot = 0;
            }
            self.last_bucket_index = index;
        }
        self.packet_count_sum = self.packet_count_sum.wrapping_add(1);
        if let Some(slot) = self.packet_count_array.get_mut(usize::from(index)) {
            *slot = slot.wrapping_add(1);
        }
        if !valid {
            self.invalid_count_sum = self.invalid_count_sum.wrapping_add(1);
            if let Some(slot) = self.invalid_count_array.get_mut(usize::from(index)) {
                *slot = slot.wrapping_add(1);
            }
        }
    }

    /// Anteil ungültiger Pakete in 1/100 % (C: `getDshotTelemetryMotorInvalidPercent`).
    /// `active` sagt, ob der Motor eRPM meldet (C: `isDshotMotorTelemetryActive`);
    /// inaktiv ergibt 10000 (100.00 %), ohne Pakete 0.
    ///
    /// C: src/main/drivers/dshot.c:405 (getDshotTelemetryMotorInvalidPercent)
    pub fn invalid_percent(&self, active: bool) -> i16 {
        if !active {
            return 10000; // 100.00%
        }
        let total_count = self.packet_count_sum;
        if total_count > 0 {
            libm::rintf(self.invalid_count_sum as f32 * 10000.0 / total_count as f32) as i32 as i16
        } else {
            0
        }
    }
}
