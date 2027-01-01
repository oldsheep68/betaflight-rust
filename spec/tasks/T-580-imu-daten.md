+++
id = "T-580"
title = "Sensordaten: Kennwerte und Zerlegen der Messwerte"
status = "done"
layer = "core"
depends = ["T-020"]
requirements = ["REQ-GYRO-003"]
targets = []
paths = ["crates/bf-drivers/src/imu.rs", "crates/bf-drivers/tests/imu.rs"]
context = [
  "ref/betaflight/src/main/drivers/accgyro/gyro_sync.c:49-108",
  "ref/betaflight/src/main/sensors/gyro_init.c:814-824",
  "ref/betaflight/src/main/drivers/accgyro/accgyro.h:36-40",
]

[[test]]
id = "T-580-T1"
level = "host"
command = 'cargo test -p bf-drivers --test imu'
measure = 'jede Zeile der Tabelle, Zerlegen mit eindeutigen Mustern, zu kurze Puffer'
expect = 'alle bestanden'
verifies = ["REQ-GYRO-003"]
+++

# Sensordaten: Kennwerte und Zerlegen der Messwerte

## Ziel
Alles, was sich zwischen den unterstützten Sensoren nur in Zahlen unterscheidet, steht an einer Stelle.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum ImuKind { Mpu6000, Bmi270, Icm42605, Icm42622p, Icm42686p, Icm42688p, Iim42652, Iim42653 }
#[derive(Clone, Copy, Debug, PartialEq)] pub struct ImuInfo { pub name: &'static str, pub gyro_rate_hz: u16, pub acc_rate_hz: u16, pub scale: f32, pub acc_1g: u16, pub has_overflow_protection: bool, pub max_clock_hz: u32, pub short_period_us: u32 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct FrameLayout { pub start_reg: u8, pub len: usize, pub acc_at: usize, pub gyro_at: usize, pub temp_at: Option<usize>, pub big_endian: bool }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct Frame { pub acc: [i16; 3], pub gyro: [i16; 3], pub temp_c: Option<i16> }
impl ImuKind { pub fn info(self) -> ImuInfo;  pub fn layout(self) -> FrameLayout;  pub fn decode(self, rx: &[u8]) -> Option<Frame>; }
/// (Abtastzeit, Zykluszeit der Regelung) in µs, gyroSetTargetLooptime
pub fn looptimes(gyro_rate_hz: u16, pid_denom: u8) -> (u32, u32);
```

## Vorgaben
| Art | Name | Gyro Hz | Acc Hz | Skalierung °/s | acc_1g | Takt MHz | kurze Periode µs | Start | Länge | temp | acc | gyro | Bytefolge |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Mpu6000 | MPU6000 | 8000 | 1000 | 2000 | 2048 | 20 | 82 | 0x3B | 15 | 7 | 1 | 9 | big |
| Bmi270 | BMI270 | 3200 | 800 | 2000 | 2048 | 10 | 0 | 0x0C | 14 | – | 2 | 8 | little |
| Icm426xx/Iim42652 | ICM42605, ICM42622P, ICM42686P, ICM42688P, IIM42652 | 8000 | 1000 | 2000 | 2048 | 24 | 0 | 0x1D | 15 | 1 | 3 | 9 | big |
| Iim42653 | IIM42653 | 8000 | 1000 | 4000 | 1024 | 24 | 0 | 0x1D | 15 | 1 | 3 | 9 | big |

- `rx` enthält alle empfangenen Bytes einer Übertragung. Byte 0 kommt, während die Registeradresse gesendet wird, und ist ohne Bedeutung; beim BMI270 auch Byte 1. Die Offsets der Tabelle zählen ab `rx[0]`.
- `scale` = `2000.0 / 32768.0` bzw. `4000.0 / 32768.0`. Alle Sensoren dieser Liste haben den eingebauten Überlaufschutz.
- Temperatur, auf `i16` abgeschnitten: MPU6000 `raw * (1.0 / 340.0) + 36.53`, ICM und IIM `raw * (1.0 / 132.48) + 25.0`, BMI270 `None`.
- `decode`: `rx` kürzer als `len` → `None`.
- `looptimes`: getrennt mit `f32` rechnen und abschneiden, beide aus der Rate: (8000, 2) → (125, 250); (3200, 1) → (312, 312); (3200, 2) → (312, **625**); (6664, 1) → (150, 150). Rate 0 → (0, 0); Teiler 0 zählt wie 1.
- Tests: Muster `rx[i] = i` prüft jeden Offset und beide Bytefolgen; negative Werte; Temperatur bei 0, 25 °C-Punkt, negativ.

## Nicht im Umfang
- Registerzugriffe (T-585 ff.), übrige Sensoren

## Fertig wenn
- Alle Tests bestanden
