+++
id = "T-1390"
title = "Kamera: Protokoll RunCam Device"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-CAM-001"]
targets = []
paths = ["crates/bf-io/src/camera/device.rs", "crates/bf-io/tests/camera_device.rs"]
context = [
  "ref/betaflight/src/main/io/rcdevice.c:42-85",
  "ref/betaflight/src/main/io/rcdevice.c:134-528",
  "ref/betaflight/src/main/io/rcdevice.h:29-46",
  "ref/betaflight/src/main/io/rcdevice.h:62-72",
  "crates/bf-config/src/gen_pg.rs:342-350",
  "crates/bf-hal-api/src/serial.rs:8-26",
  "crates/bf-io/tests/c_side.rs:683-689",
  "crates/bf-io/tests/c_side.rs:692-696",
  "crates/bf-io/tests/c_side.rs:705-725",
  "crates/bf-io/tests/c_side.rs:729-735",
  "crates/bf-io/tests/c_side.rs:750-771",
  "crates/bf-io/tests/common/mod.rs:32-55",
]

[[test]]
id = "T-1390-1"
level = "host"
command = 'cargo test -p bf-io --test camera_device'
measure = 'Gesendete Bytes, Bereitschaft und Antworten gegen rcdevice.c über 300 zufällige Abläufe'
expect = 'gleich, ausser bei F-088, F-089 und F-090'
verifies = ["REQ-CAM-001"]
+++

# Kamera: Protokoll RunCam Device

## Ziel
Fragen an die Kamera senden, Antworten mit Wiederholung und Zeitgrenze auswerten, Lageanfragen erkennen, wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Fähigkeiten. C: rcdevice_features_e
pub mod feature { pub const POWER_BUTTON: u16 = 1; pub const WIFI_BUTTON: u16 = 2; pub const CHANGE_MODE: u16 = 4; pub const ATTITUDE: u16 = 1 << 9; }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome { Success, WrongCrc, Timeout }              // C: rcdeviceResponseStatus_e
/// Antwort auf eine Menütaste, geht an `control.rs`. C: Aufruf von `parserFunc`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer { pub command: u8, /// gesendeter Parameter, sonst 0. C: paramData[0]
    pub parameter: u8, pub outcome: Outcome, /// C: recvBuf[1]
    pub data: u8 }
pub struct Camera { … }
impl Camera {
    /// Nicht bereit, nichts offen
    pub const fn new() -> Self;
    /// Nach dem Öffnen mit 115200 Baud. C: runcamDeviceInit
    pub fn init(&mut self, cfg: &RcdeviceConfig, now_ms: u32, port: &mut dyn Serial);
    /// C: rcdeviceReceive. `on_answer` wird für jede Antwort auf eine Menütaste gerufen, auch bei Fehlern.
    pub fn receive(&mut self, cfg: &RcdeviceConfig, now_ms: u32, port: &mut dyn Serial, on_answer: &mut dyn FnMut(Answer));
    /// `true`: Die Kamera fragt nach der Lage; quittiert die Anfrage. C: rcdeviceGetRequest
    pub fn take_attitude_request(&mut self) -> bool;
    pub fn is_ready(&self) -> bool;
    pub fn features(&self) -> u16;
    /// C: runcamDeviceSimulateCameraButton
    pub fn button(&mut self, operation: u8, port: &mut dyn Serial) -> bool;
    /// C: runcamDeviceOpen5KeyOSDCableConnection und …Close…
    pub fn connect_menu(&mut self, open: bool, now_ms: u32, port: &mut dyn Serial);
    /// C: runcamDeviceSimulate5KeyOSDCableButtonPress; 0 sendet nichts
    pub fn press(&mut self, operation: u8, now_ms: u32, port: &mut dyn Serial);
    /// C: runcamDeviceSimulate5KeyOSDCableButtonRelease
    pub fn release(&mut self, now_ms: u32, port: &mut dyn Serial);
    /// Lage in Zehntelgrad. C: runcamDeviceSendAttitude
    pub fn send_attitude(&self, roll: i16, pitch: i16, yaw: i16, port: &mut dyn Serial);
}
```

## Vorgaben
- Es gibt höchstens eine offene Anfrage (`MAX_WAITING_RESPONSES` 1): ein `Option`, keine Warteschlange. Ist eine offen, wird eine neue Anfrage verworfen und **nicht** gesendet; der Eingang wird trotzdem vorher geleert, wie in C.
- Ablauf in C genau lesen: Nach einer Wiederholung liefert `getWaitingResponse` nichts, dann läuft im selben Aufruf die zweite Schleife (Anfragen der Kamera) mit den wartenden Bytes.
- Abgelaufen ist eine Anfrage bei `jetzt > Zeitpunkt`; mit `now_ms.wrapping_sub(zeitpunkt) as i32 > 0`. `initDeviceAttempts` und `initDeviceAttemptInterval` gelten wie in C.
- `// C-FIX(F-088)`: Läuft die Suche nach Protokoll 1.0 ab, wird sie entfernt und danach die Suche nach der alten Kamera eingereiht: Frage `55 01 FF crc AA`, Wiederholungen und Abstand aus der Konfiguration, Antwort 5 Bytes. Danach sind Protokoll 0 und die drei ersten Fähigkeiten gesetzt.
- `// C-FIX(F-089)`: Nach einer falschen Prüfsumme beginnt der Empfang derselben Anfrage neu (Zähler 0); die Zeitgrenze bleibt. Bei der Suche nach der Kamera folgt sonst nichts, C schickt dort zusätzlich einmal die Frage für alte Kameras. Bei Menütasten wird `on_answer` mit `WrongCrc` gerufen.
- `// C-FIX(F-090)`: Nach einem unbekannten Befehl und nach 200 ms Pause wartet der Empfänger auf das Kopfbyte.
- Die Zustände `WAITING_DATA_LENGTH` und `WAITING_DATA` sind unerreichbar und entfallen; ebenso `userInfo`.
- Prüfsumme mit `bf_common::crc::crc8_dvb_s2_update(0, &bytes)`; für alte Kameras `crc8HighFirst` selbst schreiben.
- Senden mit `port.write_all`.

## Tests
`boot_camera` und `camera` in `crates/bf-io/tests/c_side.rs` zeigen den C-Aufruf; ohne die Beweise für die Funde übernehmen. `rcdeviceReceive` nutzt `millis()`, das stellt `fc.set_time`. C sucht die Kamera schon beim Start: Zeitpunkt und gesendete Bytes des Starts am ersten Aufruf ablesen, Rust mit derselben Zeit starten.
- C-Werte: `"rcdevice_cam.c:runcamDevice"` mit `CDevice`. Menütasten in C über `runcamDeviceSimulate5KeyOSDCableButtonPress` usw. mit einer eigenen `extern "C"`-Funktion als letztem Argument; sie erhält einen Zeiger, dessen erstes Byte der Befehl ist, Antworten in einem `thread_local` sammeln
- Kamera antwortet richtig: Bereitschaft, Fähigkeiten, danach Tasten mit Protokoll 1; Antwort in Stücken von 1 Byte und mit Müll davor
- Keine Antwort: Zeitpunkt jeder Wiederholung gleich, auf die Millisekunde; ab dem Ende der Suche nur noch Rust prüfen (F-088)
- Protokoll 0, 1 und 2 aus der Konfiguration: `button` 0 bis 4
- 300 zufällige Abläufe zu 60 Schritten ohne falsche Prüfsummen und ohne unbekannte Befehle: Tasten, richtige Antworten, Lageanfragen, Pausen 0 bis 1500 ms; nach jedem Schritt gesendete Bytes und Antworten gleich
- F-088: alte Kamera antwortet auf die 1. und auf die letzte Wiederholung und ist danach bereit; `button` sendet das alte Format
- F-089: 300 Bytes nach einer falschen Prüfsumme, danach die richtige Antwort: angenommen
- F-090: unbekannter Befehl, danach Lageanfrage sofort und nach 300 ms: erkannt
- `send_attitude`: 1000 zufällige Lagen; in C steht die Lage in `attitude` (drei `i16`)

## Nicht im Umfang
- Schalter und Knüppel (T-1392), Öffnen der Schnittstelle

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
