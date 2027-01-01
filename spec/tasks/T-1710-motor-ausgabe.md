+++
id = "T-1710"
title = "Motorausgabe: Werte, DShot-Befehle und Telemetrie über dem Treiber"
status = "done"
layer = "core"
depends = ["T-1684", "T-1686", "T-1680"]
requirements = ["REQ-DSHOT-001", "REQ-MOT-003"]
targets = []
paths = ["crates/bf-fw-stm32/src/motor_out.rs", "crates/bf-fw-stm32/src/lib.rs", "crates/bf-fw-stm32/tests/motor_out.rs"]
context = [
  "crates/bf-hal-stm32/src/motor.rs:pub",
  "crates/bf-hal-stm32/src/dshot_timer.rs:pub",
  "crates/bf-hal-stm32/src/dshot_port.rs:pub",
  "crates/bf-drivers/src/dshot_command.rs:pub",
  "crates/bf-drivers/src/dshot_telemetry.rs:pub",
  "crates/bf-oracle-hw/src/lib.rs:pub",
  "ref/betaflight/src/main/drivers/motor.c:79-133",
  "ref/betaflight/src/main/drivers/motor.c:353-367",
  "ref/betaflight/src/platform/common/stm32/pwm_output_dshot_shared.c:78-126",
  "ref/betaflight/src/platform/STM32/pwm_output_dshot.c:153-161",
  "ref/betaflight/src/platform/STM32/dshot_bitbang.c:531-740",
]

[[test]]
id = "T-1710-1"
level = "host"
command = 'cargo test -p bf-fw-stm32 --test motor_out'
measure = 'Register, übertragene Wörter und Telemetrie nach jedem Takt gegen das C-Original, F405 und F411'
expect = 'gleich'
verifies = ["REQ-DSHOT-001", "REQ-MOT-003"]

[[test]]
id = "T-1710-2"
level = "host"
command = 'cargo clippy -p bf-fw-stm32 --all-targets -- -D warnings'
measure = 'Meldungen'
expect = 'keine'
+++

# Motorausgabe: Werte, DShot-Befehle und Telemetrie über dem Treiber

## Ziel
Aus acht Motorwerten des Mischers wird ein DShot-Takt: Befehl aus der Warteschlange statt Wert, Prüfsumme, Treiber, Antworten auswerten. Das ist `motorWriteAll` samt den DShot-Teilen darunter, ohne Interrupt-Verwaltung.

## Kontext
Die Treiber `DshotTimer` und `DshotPort`, die Warteschlange `CommandQueue`, die Freigabe `StreamingReady` und die Auswertung `Telemetry` sind fertig und gegen C geprüft. Lies sie, dazu `crates/bf-hal-stm32/tests/dshot_timer.rs` und `tests/dshot_port.rs` als Muster für den Test. Rohflanken dekodiert der Timer-Treiber selbst; Abtastwerte des Port-Treibers dekodiert `bf_drivers::dshot_bitbang::Decoder` (einer je Motor, siehe dessen Kommentar).

## Schnittstelle
In `lib.rs` nur `pub mod motor_out;` ergänzen (ohne `cfg`).
```rust
pub struct Buffers { pub timer: dshot_timer::Buffers, pub port: dshot_port::Buffers }  // Default
pub struct MotorOut<M: Mmio> { /* … */ }
impl<M: Mmio> MotorOut<M> {
    /// `None`: Treiber lässt sich nicht einrichten. Danach ausgeschaltet, sendet nichts. C: motorDevInit
    pub fn new(mmio: M, setup: &Setup, count: usize, cfg: &Config, pid_loop_us: u32,
               buffers: &'static mut Buffers) -> Option<Self>;
    /// C: motorEnable, motorDisable, motorIsEnabled
    pub fn enable(&mut self, now_ms: u32);
    pub fn disable(&mut self);
    pub fn is_enabled(&self) -> bool;
    /// Vor `write` wiederholt fragen, `waited_us` ab dem ersten Aufruf. Timer: immer true. C: bbTelemetryWait
    pub fn ready(&mut self, waited_us: u32) -> bool;
    /// Ein Takt. C: motorWriteAll
    pub fn write(&mut self, values: &[f32; MAX_MOTORS], now_us: u32);
    /// C: dshotCommandWrite (nur inline). `motor` 255 = alle. false: nicht angenommen
    pub fn command(&mut self, motor: u8, command: u8, now_ms: u32) -> bool;
    /// C: dshotStreamingCommandsAreEnabled
    pub fn commands_ready(&mut self, now_ms: u32) -> bool;
    /// Telemetriebit im nächsten Paket. C: motorRequestTelemetry
    pub fn request_telemetry(&mut self, motor: usize);
    /// C: motor_DMA_IRQHandler, bbDMAIrqHandler
    pub fn on_interrupt(&mut self, stream: Stream, now_us: u32);
    /// None ohne `dev_useDshotTelemetry`
    pub fn telemetry(&mut self) -> Option<&mut Telemetry>;
}
```

## Vorgaben
- Ausgeschaltet macht `write` nichts, auch keine Registerzugriffe. `enable` merkt sich `now_ms` für `commands_ready`; nach `disable` ist die Zeit 0.
- Wert je Motor: `libm`-Rundung wie `lrintf` (zur geraden Zahl). `C-FIX(F-123)`: Ist einer der ersten `count` Werte nicht endlich oder ausserhalb 0 bis 2047, gilt für alle Motoren dieses Takts 0 (Stopp).
- Steht ein Befehl an (`is_processing`), ersetzt `current(motor)` den Wert, und ist er nicht 0, wird Telemetrie angefordert. Das Telemetriebit gilt für ein Paket, dann ist es gelöscht.
- «Motoren ruhen» (`motors_idle`) heisst: Der zuletzt geschriebene Wert aller `count` Motoren ist 0, der Wert schliesst einen ersetzenden Befehl ein. Er gilt schon als geschrieben, wenn danach das Senden ausgelassen wird.
- Liefert `output_enabled` false, sendet dieser Takt nichts. Achtung: In C sind dann die Puffer schon beschrieben, die Ströme aber je nach Treiber schon eingeschaltet. Was der Rust-Treiber dafür braucht, im Quelltext von C und Rust nachsehen; auf der Leitung und in der Reihenfolge der späteren Pakete muss es gleich sein. Kleine Unterschiede in Registern ausgelassener Takte sind erlaubt, wenn der Test sie ausdrücklich benennt und das nächste gesendete Paket wieder ganz gleich ist.
- Reihenfolge bei Antworten wie in C: beim Timer erst auswerten, dann senden; beim Port-Treiber siehe `motorWriteAll` und die Kommentare von `DshotPort::reply` und `write`. Rohwerte in `Telemetry` ablegen, `pending` setzen; ungültige und fehlende Antworten ändern den Rohwert nicht. `Telemetry::update` ruft der Aufrufer.
- Zeiten nur mit `wrapping_sub`; `now_ms` nie aus `now_us` ableiten. Kein `unsafe`, kein `unwrap`, kein Heap.

## Tests
Hilfen aus `bf-hal-stm32` einbinden: `#[path = "../../bf-hal-stm32/tests/common/mod.rs"] mod common;`. C: `Hw::motor_write`, `command(motor, 4, befehl, 0)`, `request_telemetry`, `telemetry`; vorher `motor_init(4)`, `motor_post_init()`, `motor_enable()` und `hw.set("bf_time", us)`. Prüfe zuerst, welche Uhr `millis()` im C-Teil liefert (`crates/bf-oracle-hw/shim/bench.c`), sonst nimmt C keine Befehle an.
- `values_match_c`: beide Chips, DShot150/300/600, Kanäle, Burst, Port, mit und ohne Telemetrie: 40 Takte im Abstand 500 µs mit zufälligen Werten (0 und 48 bis 2047) gleich in Wörtern und Registern
- `commands_match_c`: je Betriebsart Befehl 7, 13 und 20 an Motor 2 und an alle, aus Ruhe und mit drehenden Motoren (danach auf 0), 200 Takte: gleiche Folge gesendeter und ausgelassener Takte, gleiche Wörter
- `command_refused_before_3s`: 3000 ms nach `enable` nein, ab 3001 ms ja; nach `disable` nein
- `telemetry_matches_c`: gültige, verfälschte, fehlende Antworten je Takt und Motor zufällig, Rohwerte gleich
- `telemetry_request_lasts_one_packet`
- `bad_value_stops_all`: NaN, unendlich, -1.0, 2048.0 bei je einem Motor: alle Pakete tragen Wert 0; der nächste gültige Takt sendet normal
- `disabled_writes_nothing`: vor `enable` und nach `disable` kein Registerzugriff

## Nicht im Umfang
- NVIC, statische Speicherplätze, Hauptschleife (T-1712)
- blockierende DShot-Befehle, PWM und Oneshot

## Fertig wenn
- Alle Tests bestanden, `cargo fmt` gelaufen, `cargo clippy -p bf-fw-stm32 --all-targets -- -D warnings` ohne Meldung
