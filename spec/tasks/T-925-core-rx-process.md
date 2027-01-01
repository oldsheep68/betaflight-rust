+++
id = "T-925"
title = "Verarbeitung eines Empfängerpakets, Teil 1"
status = "done"
layer = "core"
depends = ["T-790", "T-820", "T-895", "T-898", "T-910", "T-920"]
requirements = ["REQ-ARM-001", "REQ-FS-001"]
targets = []
paths = ["crates/bf-core/src/rx_process.rs", "crates/bf-core/tests/rx_process.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:216-300",
  "crates/bf-core/src/arm.rs:pub",
  "crates/bf-core/src/failsafe.rs:pub",
  "crates/bf-rx/src/signal.rs:pub",
  "crates/bf-rx/src/link.rs:pub",
  "crates/bf-flight/src/rc_smoothing.rs:pub",
  "crates/bf-flight/src/pid.rs:pub",
  "ref/betaflight/src/main/fc/core.c:872-932",
  "ref/betaflight/src/main/fc/core.c:1000-1024",
]

[[test]]
id = "T-925-1"
level = "host"
command = 'cargo test -p bf-core --test rx_process'
measure = '20 s Paketfolge gegen C'
expect = 'bitgleich'
verifies = ["REQ-ARM-001", "REQ-FS-001"]
+++

# Verarbeitung eines Empfängerpakets, Teil 1

## Ziel
Der erste der drei Schritte bei jedem Paket: Kanäle, Failsafe, Funkstärke, Regler freigeben.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Alles, was `processRx` anfasst
pub struct RxCtx<'a> { pub sh: &'a mut Shared, pub signal: &'a mut Signal, pub channels: &'a mut Channels, pub link: &'a mut Link, pub failsafe: &'a mut Failsafe,
    pub arm: &'a mut ArmControl, pub pid: &'a mut Pid, pub rate: &'a mut RxRate, pub rssi_adc: Option<u16> }
pub struct RxProcess { … }                         // isAirmodeActive
impl RxProcess {
    pub fn new() -> Self;
    /// `false`: nichts zu tun. `frame_us` = Rahmenzeit des Empfängers
    pub fn run(&mut self, c: &mut RxCtx, rx: &Receiver, cfg: &Config, now_us: u32, now_ms: u32, frame_us: u32) -> bool;
}
```

## Vorgaben
- `run` macht zuerst `calculateRxChannelsAndUpdateFailsafe`: Kanäle lesen, Signalverlust, danach `failsafe.on_valid_data` oder `on_failed_data` je nach `flight_channels_valid`.
- Failsafe-Überwachung beginnt nach 5 s (`FAILSAFE_POWER_ON_DELAY_US`).
- Schreibt `sh.throttle_raised`; `isAirmodeActive` bleibt stehen, solange Airmode aus oder Startkontrolle aktiv ist.
- Bei scharfem Kopter mit Gas über 0, aktivem Airmode oder aktiver Startkontrolle (`sh.launch_control` vor `launch_update` gelesen): `pid.set_iterm_reset(false)`, Stabilisierung ein. Sonst I-Reset ein und Stabilisierung nach `pidAtMinThrottle`.
- Bei ausgelöster Startkontrolle die I-Anteile auf 0.
- Im 3D-Betrieb entschärft der Schalter sofort.
- `Config` liefert die Gruppen über `cfg.get::<RxConfig>()`; das aktive Profil steht in `SystemConfig::pidProfileIndex`.
- Test gegen C: ganze Folge über `fc.serial_rx` und `processRx(u32) -> bool`, 20 s mit Scharfschalten, Gas, Airmode, Verlust. Verglichen nach jedem Paket: `rcData`, `throttleRaised`, `armingFlags`, `armingDisableFlags`, `pidRuntime.zeroThrottleItermReset`, `pidRuntime.pidStabilisationEnabled`, `launchControlState`. Das Scharfschalten übernimmt der Test auf beiden Seiten durch Setzen der Flags.

## Nicht im Umfang
- Betriebsarten (T-930)

## Fertig wenn
- Alle Tests bestanden
