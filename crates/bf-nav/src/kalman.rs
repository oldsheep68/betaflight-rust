// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/position_filter.c
//! Kalman-Filter je Achse mit den Zuständen Position, Geschwindigkeit und Beschleunigung.
//! Das Prozessrauschen modelliert unbekannten Ruck (Jerk); Position, Geschwindigkeit und
//! Beschleunigung werden als Messungen angenommen.
//!
//! Vier Messwertaktualisierungen unterscheiden sich darin, wie weit jede Innovation
//! sich ausbreiten darf. Keine korrigiert den Beschleunigungszustand aus einer Positions-
//! oder Geschwindigkeitsmessung; die Beschleunigung kommt allein von der IMU.
//!
//!   `update_position`               Position     -> nur Position
//!   `update_position_to_velocity`   Position     -> Position + Geschwindigkeit
//!   `update_velocity_to_position`   Geschwindigkeit -> Geschwindigkeit + Position
//!   `update_acceleration`           Beschleunigung -> nur Beschleunigung
//!
//! Die Wahl hängt je Sensor davon ab, was er sonst liefert: GPS-Position bleibt schmal,
//! weil GPS die Geschwindigkeit direkt mitmisst; Baro und Rangefinder melden Höhe ohne
//! Vertikalgeschwindigkeit und nehmen darum die breite Form. Baro und Rangefinder
//! müssen diese Wahl gemeinsam treffen, nie jeder für sich: Sie messen Höhe gegen
//! Ursprünge, die relativ zueinander driften, und würden eine stehende
//! Positionsdifferenz sonst in eine unbegrenzte Geschwindigkeitsvorspannung
//! gleichrichten. Optischer Fluss und GPS-Geschwindigkeit sind die einzigen
//! XY-Geschwindigkeitsquellen; der optische Fluss trägt keine Positionsmessung, darum
//! speist `update_velocity_to_position` K[POSITION] — der einzige Pfad, der die
//! XY-Position ohne GPS korrigiert.
//!
//! Die beiden breiten Aktualisierungen benutzen die Joseph-Form; die beiden schmalen
//! skalieren die betroffenen Kovarianzterme direkt, was für ihre genullten
//! Verstärkungen gleichwertig ist.

/// C: `KF_POSITION` (`src/main/flight/position_filter.c:27`)
const KF_POSITION: usize = 0;
/// C: `KF_VELOCITY` (`src/main/flight/position_filter.c:28`)
const KF_VELOCITY: usize = 1;
/// C: `KF_ACCELERATION` (`src/main/flight/position_filter.c:29`)
const KF_ACCELERATION: usize = 2;

/// C: `positionKalman_t` (`src/main/flight/position_filter.h:29`). Aufbau wie in C,
/// damit der Test ihn direkt übergeben kann.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Kalman {
    pub x: [f32; 3],
    pub p: [[f32; 3]; 3],
    /// Kontinuierliche Ruck-Spektraldichte
    pub q_jerk: f32,
}

impl Kalman {
    /// `x`: Position, Geschwindigkeit, Beschleunigung; `var`: ihre Anfangsvarianzen.
    /// C: `kalmanInit` (`src/main/flight/position_filter.c:33`)
    pub fn new(x: [f32; 3], var: [f32; 3], q_jerk: f32) -> Self {
        let mut p = [[0.0f32; 3]; 3];
        p[KF_POSITION][KF_POSITION] = var[KF_POSITION];
        p[KF_VELOCITY][KF_VELOCITY] = var[KF_VELOCITY];
        p[KF_ACCELERATION][KF_ACCELERATION] = var[KF_ACCELERATION];
        Self { x, p, q_jerk }
    }

    /// Prediction mit konstanter Beschleunigung und kontinuierlichem weißem
    /// Ruck-Prozessrauschen.
    ///
    /// ```text
    ///       [1  dt  dt^2/2]
    /// F  =  [0   1  dt    ]
    ///       [0   0   1    ]
    /// ```
    ///
    /// C: `kalmanPredict` (`src/main/flight/position_filter.c:56`)
    pub fn predict(&mut self, dt: f32) {
        let dt2 = dt * dt;
        let half_dt2 = 0.5 * dt2;

        self.x[KF_POSITION] += self.x[KF_VELOCITY] * dt + half_dt2 * self.x[KF_ACCELERATION];
        self.x[KF_VELOCITY] += self.x[KF_ACCELERATION] * dt;

        let f = [[1.0, dt, half_dt2], [0.0, 1.0, dt], [0.0, 0.0, 1.0]];
        let mut fp = [[0.0f32; 3]; 3];
        let mut predicted_p = [[0.0f32; 3]; 3];

        for (row, fp_row) in fp.iter_mut().enumerate() {
            let f_row = &f[row];
            for (column, cell) in fp_row.iter_mut().enumerate() {
                for (i, &f_val) in f_row.iter().enumerate() {
                    *cell += f_val * self.p[i][column];
                }
            }
        }
        for (row, fp_row) in fp.iter().enumerate() {
            for (column, cell) in predicted_p[row].iter_mut().enumerate() {
                for (i, &fp_val) in fp_row.iter().enumerate() {
                    *cell += fp_val * f[column][i];
                }
            }
        }

        let dt3 = dt2 * dt;
        let dt4 = dt3 * dt;
        let dt5 = dt4 * dt;
        let q = self.q_jerk;
        let process_noise = [
            [q * dt5 / 20.0, q * dt4 / 8.0, q * dt3 / 6.0],
            [q * dt4 / 8.0, q * dt3 / 3.0, q * dt2 / 2.0],
            [q * dt3 / 6.0, q * dt2 / 2.0, q * dt],
        ];

        for (row, pp_row) in predicted_p.iter().enumerate() {
            for (column, cell) in self.p[row].iter_mut().enumerate() {
                *cell = pp_row[column] + process_noise[row][column];
            }
        }
    }

    /// Verschiebt den Ursprung, gegen den der Positionszustand gemessen wird.
    /// Geschwindigkeit und Beschleunigung sind Raten und bleiben bei einem
    /// Ursprungswechsel unverändert; die Kovarianz beschreibt Streuungen statt
    /// absoluter Werte, darum bewegt sich nur der Positionszustand.
    ///
    /// Das ist keine Messwertaktualisierung und darf nicht mit einer verwechselt
    /// werden. Sie ist für den Fall da, dass eine bessere absolute Referenz ankommt
    /// und sich der Nullpunkt des Schätzers als falsch herausstellt: Würde die
    /// Korrektur stattdessen durch `update_position_to_velocity` gejagt, differenzierte
    /// sie sich zu einer Phantomgeschwindigkeit, was ein Rahmenwechsel gerade nicht
    /// erzeugen darf. Der Offset jeder anderen Quelle muss um denselben Betrag
    /// verschoben werden, sonst ziehen sie den Zustand zurück.
    ///
    /// C: `kalmanShiftPosition` (`src/main/flight/position_filter.c:151`)
    pub fn shift_position(&mut self, delta: f32) {
        self.x[KF_POSITION] += delta;
    }

    /// C: `kalmanUpdatePosition` (`src/main/flight/position_filter.c:156`)
    pub fn update_position(&mut self, measured: f32, r: f32) {
        let s = self.p[KF_POSITION][KF_POSITION] + r;
        if s < 1e-9f32 {
            return;
        }

        let gain = self.p[KF_POSITION][KF_POSITION] / s;
        let innovation = measured - self.x[KF_POSITION];

        self.x[KF_POSITION] += gain * innovation;

        let scale = 1.0 - gain;

        self.p[KF_POSITION][KF_POSITION] *= scale;

        self.p[KF_POSITION][KF_VELOCITY] *= scale;
        self.p[KF_VELOCITY][KF_POSITION] = self.p[KF_POSITION][KF_VELOCITY];

        self.p[KF_POSITION][KF_ACCELERATION] *= scale;
        self.p[KF_ACCELERATION][KF_POSITION] = self.p[KF_POSITION][KF_ACCELERATION];
    }

    /// C: `kalmanJosephCovarianceUpdate` (`src/main/flight/position_filter.c:184`)
    fn joseph_covariance_update(&mut self, a: &[[f32; 3]; 3], k: &[f32; 3], r: f32) {
        let mut ap = [[0.0f32; 3]; 3];
        let mut new_p = [[0.0f32; 3]; 3];

        for (row, ap_row) in ap.iter_mut().enumerate() {
            let a_row = &a[row];
            for (column, cell) in ap_row.iter_mut().enumerate() {
                for (i, &a_val) in a_row.iter().enumerate() {
                    *cell += a_val * self.p[i][column];
                }
            }
        }

        for (row, ap_row) in ap.iter().enumerate() {
            for (column, cell) in new_p[row].iter_mut().enumerate() {
                for (i, &ap_val) in ap_row.iter().enumerate() {
                    *cell += ap_val * a[column][i];
                }
                *cell += k[row] * r * k[column];
            }
        }

        for (row, np_row) in new_p.iter().enumerate() {
            for (column, cell) in self.p[row].iter_mut().enumerate() {
                *cell = np_row[column];
            }
        }
    }

    /// C: `kalmanUpdateVelocityToPosition` (`src/main/flight/position_filter.c:217`)
    pub fn update_velocity_to_position(&mut self, measured: f32, r: f32) {
        let pvv = self.p[KF_VELOCITY][KF_VELOCITY];
        let s = pvv + r;

        if s < 1e-9f32 {
            return;
        }

        let innovation = measured - self.x[KF_VELOCITY];

        // Velocity innovation corrects velocity and position, but *not* acceleration
        let k = [self.p[KF_POSITION][KF_VELOCITY] / s, pvv / s, 0.0];

        self.x[KF_POSITION] += k[KF_POSITION] * innovation;
        self.x[KF_VELOCITY] += k[KF_VELOCITY] * innovation;

        // A = (I - K H) for a velocity measurement, H = [0 1 0]
        let a = [
            [1.0, -k[KF_POSITION], 0.0],
            [0.0, 1.0 - k[KF_VELOCITY], 0.0],
            [0.0, -k[KF_ACCELERATION], 1.0],
        ];

        self.joseph_covariance_update(&a, &k, r);
    }

    /// C: `kalmanUpdatePositionToVelocity` (`src/main/flight/position_filter.c:253`)
    pub fn update_position_to_velocity(&mut self, measured: f32, r: f32) {
        let ppp = self.p[KF_POSITION][KF_POSITION];
        let s = ppp + r;

        if s < 1e-9f32 {
            return;
        }

        let innovation = measured - self.x[KF_POSITION];

        // Updates position and velocity from position innovation, but not acceleration.
        let k = [ppp / s, self.p[KF_VELOCITY][KF_POSITION] / s, 0.0];

        self.x[KF_POSITION] += k[KF_POSITION] * innovation;
        self.x[KF_VELOCITY] += k[KF_VELOCITY] * innovation;

        // A = (I - K H) for a position measurement, H = [1 0 0]
        let a = [
            [1.0 - k[KF_POSITION], 0.0, 0.0],
            [-k[KF_VELOCITY], 1.0, 0.0],
            [-k[KF_ACCELERATION], 0.0, 1.0],
        ];

        self.joseph_covariance_update(&a, &k, r);
    }

    /// C: `kalmanUpdateAcceleration` (`src/main/flight/position_filter.c:285`)
    pub fn update_acceleration(&mut self, measured: f32, r: f32) {
        let paa = self.p[KF_ACCELERATION][KF_ACCELERATION];
        let s = paa + r;

        if s < 1e-9f32 {
            return;
        }

        let gain = paa / s;
        let innovation = measured - self.x[KF_ACCELERATION];

        self.x[KF_ACCELERATION] += gain * innovation;

        let scale = 1.0 - gain;

        self.p[KF_ACCELERATION][KF_ACCELERATION] *= scale;

        self.p[KF_POSITION][KF_ACCELERATION] *= scale;
        self.p[KF_ACCELERATION][KF_POSITION] = self.p[KF_POSITION][KF_ACCELERATION];

        self.p[KF_VELOCITY][KF_ACCELERATION] *= scale;
        self.p[KF_ACCELERATION][KF_VELOCITY] = self.p[KF_VELOCITY][KF_ACCELERATION];
    }

    /// C: `kalmanGetPosition` (`src/main/flight/position_filter.h:44`)
    pub fn position(&self) -> f32 {
        self.x[KF_POSITION]
    }

    /// C: `kalmanGetVelocity` (`src/main/flight/position_filter.h:45`)
    pub fn velocity(&self) -> f32 {
        self.x[KF_VELOCITY]
    }

    /// C: `kalmanGetAcceleration` (`src/main/flight/position_filter.h:46`)
    pub fn acceleration(&self) -> f32 {
        self.x[KF_ACCELERATION]
    }

    /// C: `kalmanGetPositionVariance` (`src/main/flight/position_filter.h:47`)
    pub fn position_variance(&self) -> f32 {
        self.p[KF_POSITION][KF_POSITION]
    }
}
