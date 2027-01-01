+++
id = "T-1392"
title = "Kamera: Schalter und Kameramenü"
status = "done"
layer = "core"
depends = ["T-1390"]
requirements = ["REQ-CAM-001"]
targets = []
paths = ["crates/bf-io/src/camera/control.rs", "crates/bf-io/tests/camera_control.rs"]
context = [
  "ref/betaflight/src/main/io/rcdevice_cam.c:43-316",
  "ref/betaflight/src/main/io/rcdevice.h:76-104",
  "ref/betaflight/src/main/rx/rx.h:28-40",
  "ref/betaflight/src/main/rx/rx.h:96-99",
  "ref/betaflight/src/main/io/rcdevice_cam.h:28-45",
  "crates/bf-io/tests/c_side.rs:683-689",
  "crates/bf-io/tests/c_side.rs:692-696",
]

[[test]]
id = "T-1392-1"
level = "host"
command = 'cargo test -p bf-io --test camera_control'
measure = 'Gesendete Bytes, Menüzustand und Töne gegen rcdevice_cam.c über 300 zufällige Abläufe'
expect = 'gleich'
verifies = ["REQ-CAM-001"]
+++

# Kamera: Schalter und Kameramenü

## Ziel
Schalter für die Kamera und das Kameramenü mit den Knüppeln bedienen wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Eingaben eines Durchlaufs
#[derive(Clone, Copy, Debug)]
pub struct ControlInput {
    /// C: IS_RC_MODE_ACTIVE(BOXCAMERA1..3)
    pub switches: [bool; 3],
    pub armed: bool,
    /// Sperrgrund Durchgehen oder Absturz. C: ARMING_DISABLED_RUNAWAY_TAKEOFF, …_CRASH_DETECTED
    pub locked: bool,
    /// C: IS_RC_MODE_ACTIVE(BOXSTICKCOMMANDDISABLE)
    pub stick_commands_disabled: bool,
    /// C: cmsInMenu
    pub in_cms: bool,
    /// Roll, Nick, Gier, Gas, normiert. C: rcData
    pub sticks: [f32; 4],
    /// Zehntelgrad: Roll, Nick, Gier. C: attitude
    pub attitude: [i16; 3],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraBeep { Open, Close }   // C: BEEPER_CAM_CONNECTION_OPEN, …_CLOSE
pub struct CameraControl { … }
impl CameraControl {
    /// C: rcdeviceInit: Schalter gelten als schon betätigt
    pub const fn new() -> Self;
    /// C: rcdeviceUpdate
    pub fn update(&mut self, camera: &mut Camera, cfg: &RcdeviceConfig, input: &ControlInput, now_ms: u32, port: &mut dyn Serial, beep: &mut dyn FnMut(CameraBeep));
    /// Das Kameramenü ist offen; das OSD wartet dann. C: rcdeviceInMenu
    pub fn in_menu(&self) -> bool;
}
```

Aus `crate::camera::device` (T-1390):
```rust
pub mod feature { pub const POWER_BUTTON: u16; pub const WIFI_BUTTON: u16; pub const CHANGE_MODE: u16; pub const ATTITUDE: u16; }
pub enum Outcome { Success, WrongCrc, Timeout }
pub struct Answer { pub command: u8, pub parameter: u8, pub outcome: Outcome, pub data: u8 }   // data: recvBuf[1]
impl Camera {
    pub const fn new() -> Self;
    pub fn init(&mut self, cfg: &RcdeviceConfig, now_ms: u32, port: &mut dyn Serial);
    pub fn receive(&mut self, cfg: &RcdeviceConfig, now_ms: u32, port: &mut dyn Serial, on_answer: &mut dyn FnMut(Answer));
    pub fn take_attitude_request(&mut self) -> bool;
    pub fn features(&self) -> u16;
    pub fn button(&mut self, operation: u8, port: &mut dyn Serial) -> bool;
    pub fn connect_menu(&mut self, open: bool, now_ms: u32, port: &mut dyn Serial);
    pub fn press(&mut self, operation: u8, now_ms: u32, port: &mut dyn Serial);
    pub fn release(&mut self, now_ms: u32, port: &mut dyn Serial);
    pub fn send_attitude(&self, roll: i16, pitch: i16, yaw: i16, port: &mut dyn Serial);
}
```

## Vorgaben
- Reihenfolge wie `rcdeviceUpdate`: empfangen, Schalter, Knüppel, Lageanfrage. Eine Lageanfrage wird nur quittiert, wenn die Fähigkeit vorhanden ist.
- Fähigkeit vorhanden: in `camera.features()` oder in `cfg.feature`.
- Ein Schalter gilt erst als betätigt, wenn wirklich gesendet wurde; sonst versucht C es in jedem Durchlauf wieder.
- `errorCode` ist in C ein `bool`: jede Zahl ungleich 0 gilt als 1.
- `isButtonPressed` und `waitingDeviceResponse` genau wie in C setzen, auch in der Antwort auf das Schliessen und bei Fehlern.
- Grenzen mit `rcUsToNorm` in `f32` rechnen: `(us - 1500.0) * 2.0 / 1000.0`. Vergleiche streng (`<`, `>`).
- `rcdeviceSimulationOSDCableFailed` hat keine weitere Wirkung als `waitingDeviceResponse`.

## Tests
C: `rcdeviceUpdate`. Schalter über `rcModeActivationMask` (Bitnummer = `boxId_e`, aus `src/main/fc/rc_modes.h` abzählen und im Test prüfen, dass `IsRcModeActive` stimmt), Knüppel über `rcData`, `armingFlags`, `armingDisableFlags`, `cmsInMenu`. Zustand: `rcdeviceInMenu`, `isButtonPressed`, `waitingDeviceResponse`, `switchStates`. Der Ton steht nach `beeper()` in `"beeper.c:currentBeeperEntry"`; ist das nicht lesbar, die Töne gegen die eigene Erwartung aus dem C-Text prüfen und das im Test sagen.
- Jeder Schalter mit und ohne Fähigkeit, scharf, gesperrt; Schalter beim Start schon ein
- Menü öffnen, alle fünf Tasten, schliessen; Antwort mit Ergebnis 0, 1 und 5
- Zeitüberschreitung mitten im Menü
- Knüppel genau auf jeder Grenze und einen `f32`-Schritt daneben
- 300 zufällige Abläufe zu 80 Schritten mit einer Kamera, die richtig oder gar nicht antwortet: Bytes und Zustand nach jedem Schritt gleich

## Nicht im Umfang
- Aufruf als Aufgabe des Schedulers, CMS

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
