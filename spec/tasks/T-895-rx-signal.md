+++
id = "T-895"
title = "Empfänger: Signalverlust und Ersatzwerte"
status = "done"
layer = "core"
depends = ["T-890"]
requirements = ["REQ-RX-002", "REQ-FS-001"]
targets = []
paths = ["crates/bf-rx/src/signal.rs", "crates/bf-rx/tests/signal.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:400-430",
  "crates/bf-rx/src/channels.rs:1-40~",
  "crates/bf-config/src/gen_pg.rs:362-365",
  "crates/bf-config/src/gen_pg.rs:688-698",
  "crates/bf-config/src/gen_pg.rs:2153-2162",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "ref/betaflight/src/main/rx/rx.c:125-160",
  "ref/betaflight/src/main/rx/rx.c:566-646",
  "ref/betaflight/src/main/rx/rx.c:676-708",
  "ref/betaflight/src/main/rx/rx.c:748-862",
]

[[test]]
id = "T-895-1"
level = "host"
command = 'cargo test -p bf-rx --test signal'
measure = 'Folge mit Ausfällen, Schaltern und Failsafe über 60 s Laufzeit: rcData, Empfang, gültige Flugkanäle nach jedem Schritt gegen C'
expect = 'bitgleich'
verifies = ["REQ-RX-002", "REQ-FS-001"]
+++

# Empfänger: Signalverlust und Ersatzwerte

## Ziel
Fehlen Pakete oder sind Kanäle ungültig, gelten zuerst die letzten Werte und danach die eingestellten Ersatzwerte.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct SignalConfig<'a> { pub rx: &'a RxConfig, pub rxfail: &'a [RxFailsafeChannelConfigs; 18], pub failsafe: &'a FailsafeConfig, pub flight3d: &'a Flight3DConfig }
pub struct Signal { pub receiving: bool, pub flight_channels_valid: bool, pub processing_required: bool, pub aux_required: bool, … }
impl Signal {
    pub fn new(now_ms: u32) -> Self;
    /// `rxFrameCheck` nach dem Lesen des Status; `status` aus `frame::status`. Rückgabe: neuer guter Rahmen
    pub fn check(&mut self, now_us: u32, status: u8) -> bool;
    /// `detectAndApplySignalLossBehaviour`; schreibt sh.rc_data. Danach ruft der Aufrufer den Failsafe je nach `flight_channels_valid`.
    pub fn apply(&mut self, now_ms: u32, sh: &mut Shared, raw: &[f32; 18], count: usize, cfg: &SignalConfig);
}
```

## Vorgaben
- `check`: `receiving` fällt 150 ms nach dem letzten guten Rahmen, danach alle 50 ms erneut `processing_required`. `needRxSignalBefore` startet bei 0.
- `flight_channels_valid` kann **innerhalb** der Schleife falsch werden; die folgenden Kanäle sehen dann den neuen Wert.
- `sh.failsafe_active` ist `failsafeIsActive()`, `BoxId::Failsafe` der Schalter.
- `getRxfailValue` im Modus AUTO für Kanäle ab 4 fällt durch zu HOLD. Stufe zu µs: `750 + 25 * step` (`RXFAIL_STEP_TO_CHANNEL_VALUE`, in `rx.h` prüfen).
- Grenzen `PWM_PULSE_MIN` 750 und `PWM_PULSE_MAX` 2250.
- Nicht enthalten: PPM- und PWM-Mittelwert, `suspendRxSignal`, MSP-Übersteuerung.
- `sh.rx_receiving` aus `receiving` setzen.
- C-Seite: Rahmen über `fc.serial_rx(0, …)`, dann `rxFrameCheck(u32, i32)` und `calculateRxChannelsAndUpdateFailsafe(u32) -> bool`; Zeit mit `set_time`. Failsafe in C wirkt mit: `failsafeState.active` nach Rust übertragen. Die Schalterstellung `rcModeActivationMask` in beide schreiben.
- Folge: Pause 100 ms, 200 ms, 1 s, 3 s; Schalter Failsafe in Ruhe und bei Pausen; ein Kanal ungültig (unter `rx_min_usec`) für 200 und 400 ms; alle vier Arten von `rxfail`; 3D.

## Nicht im Umfang
- Failsafe-Ablauf (T-910)

## Fertig wenn
- Alle Tests bestanden
