+++
id = "T-770"
title = "Lageschätzung: Quaternion, Mahony-Filter, Winkel"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-ATT-001"]
targets = []
paths = ["crates/bf-flight/src/imu.rs", "crates/bf-flight/tests/imu.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "ref/betaflight/src/main/flight/imu.c:72-81",
  "ref/betaflight/src/main/flight/imu.c:135-203",
  "ref/betaflight/src/main/flight/imu.c:243-350",
  "ref/betaflight/src/main/flight/imu.c:1005-1052",
  "crates/bf-config/src/gen_pg.rs:2427-2433",
  "crates/bf-config/src/gen_pg.rs:372-376",
  "crates/bf-common/src/vector.rs:158-185",
  "crates/bf-common/src/maths.rs:105-190",
]

[[test]]
id = "T-770-1"
level = "host"
command = 'cargo test -p bf-flight --test imu'
measure = 'Quaternion, Drehmatrix und Winkel über 20000 Schritte gleich C, Headfree gleich C'
expect = 'alle bestanden'
verifies = ["REQ-ATT-001"]
+++

# Lageschätzung: Quaternion, Mahony-Filter, Winkel

## Ziel
Der Rechenkern der Lageschätzung: aus Drehrate und Beschleunigung entsteht die Lage als Quaternion, Drehmatrix und Winkel.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq)] pub struct Quaternion { pub w: f32, pub x: f32, pub y: f32, pub z: f32 }   // Start: 1, 0, 0, 0
pub struct Imu {
    pub q: Quaternion, pub headfree: Quaternion, pub offset: Quaternion,
    pub r_mat: Matrix33,              // m[Zeile][Spalte]: Zeile = Erdachse N/W/U, Spalte = Körperachse X/Y/Z
    pub established: bool,            // attitudeIsEstablished
    …
}
impl Imu {
    pub fn new(cfg: &ImuConfig, throttle: &ThrottleCorrectionConfig) -> Self;   // imuConfigure + imuInit
    /// `gyro` in rad/s, `acc` nur Richtung, `heading_err` = Summe der beiden Kursfehler
    pub fn mahony(&mut self, dt: f32, gyro: [f32; 3], use_acc: bool, acc: [f32; 3], heading_err: f32, kp: f32);
    pub fn update_euler(&self, sh: &mut Shared);                                // schreibt sh.attitude
    pub fn cos_tilt(&self) -> f32;                                              // m[2][2]
    pub fn sin_pitch(&self) -> f32;                                             // -m[2][0]
    pub fn headfree_offset_set(&mut self, sh: &Shared) -> bool;
    pub fn headfree_transform(&mut self, v: &mut [f32; 3]);
}
```

## Vorgaben
- Weglassen: Zweige unter `ENABLE_SIMULATOR` und `USE_WING`, Magnetreferenz `north_ef`, `imuIsHeadingValid`.
- `north_ef`-frei heisst: `mag_declination` wird gelesen, aber noch nicht benutzt; kein Feld dafür anlegen.
- Die drei Integralanteile sind `static` in der Funktion und werden Felder. `spin_rate` begrenzt nur ihr Aufsummieren.
- `invSqrt(x)` ist `1.0 / libm::sqrtf(x)`. `sq(x)` ist `x * x`.
- `qP` gehört zum aktuellen `q`; `headfree_offset_set` liest es. Als Feld halten und nur in der Drehmatrix-Berechnung neu setzen.
- `lrintf` rundet zur geraden Zahl: `libm::rintf(x) as i16`. Gier ist 0..3599: nach dem Runden 3600 addieren, wenn negativ.
- `update_euler` benutzt bei `mode::HEADFREE` das Quaternion `headfree`.
- Tests: 20000 Zufallsschritte mit `dt` 1..20 ms, Drehraten bis 35 rad/s, mit und ohne `use_acc`, `kp` 0,25 und 25, `imu_dcm_ki` 0 und 300. Nach jedem Schritt sind `q` (C-Variable `q`, vier `f32`), `rMat` und `attitude` (`[i16; 3]`) gleich C. C-Seite: `imuMahonyAHRSupdate(f32 dt, f32 gx, gy, gz, bool, f32 ax, ay, az, f32 mag, f32 cog, f32 kp)`, danach `imuUpdateEulerAngles`. Ein Schritt mit Beschleunigung 0 gehört dazu.
- Headfree: `imuQuaternionHeadfreeOffsetSet` und `imuQuaternionHeadfreeTransformVectorEarthToBody(*mut [f32; 3])` gegen C, Neigung unter und über 45°.

## Nicht im Umfang
- Wahl der Verstärkung und Aufruf im Takt (T-775)
- Kompass und GPS-Kurs

## Fertig wenn
- Alle Tests bestanden
