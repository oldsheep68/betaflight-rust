+++
id = "T-440"
title = "F411: Pilotfirmware zusammenbauen"
status = "done"
layer = "system"
depends = ["T-420", "T-430", "T-435"]
requirements = ["REQ-MEM-002", "REQ-MEM-003", "REQ-SAFE-001", "REQ-SAFE-003"]
targets = []
paths = ["crates/bf-fw-stm32/src", "firmware/f411/Cargo.toml", "firmware/f411/src"]
context = [
  "crates/bf-fw-stm32/src/board.rs",
  "crates/bf-fw-stm32/src/crash.rs",
  "crates/bf-fw-stm32/src/lib.rs",
  "firmware/f411/Cargo.toml",
  "firmware/f411/src/main.rs",
  "firmware/f411/src/board.rs",
  "crates/bf-core/src/app.rs:109-156",
]

[[test]]
id = "T-440-T1"
level = "host"
command = 'cargo xtask build --board STM32F411 --features pilot-diag --out dist/bp_diag.hex --report-size && cargo xtask check-layout --board STM32F411 --hex dist/bp_diag.hex && cargo xtask build --board STM32F411 --features pilot-diag,hse8 --out dist/bp_diag_hse8.hex && cargo xtask build --board STM32F411 --report-size && cargo xtask check-layout --board STM32F411'
measure = 'Hex mit und ohne Diagnose, Layout, Flash höchstens 204800 Byte, RAM höchstens 65536 Byte'
expect = 'Exitcode 0'
verifies = ["REQ-MEM-002", "REQ-MEM-003"]

[[test]]
id = "T-440-T2"
level = "host"
command = 'cargo test -p bf-fw-stm32 && cargo clippy -p bf-fw-stm32 --release --target thumbv7em-none-eabihf --features stm32f405 -- -D warnings && cargo clippy -p fw-f411 --release --target thumbv7em-none-eabihf --features pilot-diag -- -D warnings && cargo xtask check-gpio'
measure = 'gemeinsamer Ablauf baut auch für den F405, kein GPIO-Zugriff ausserhalb gpio.rs'
expect = 'Exitcode 0'
verifies = ["REQ-SAFE-001"]

[[test]]
id = "T-440-T3"
level = "host"
command = 'arm-none-eabi-nm -S ${CARGO_TARGET_DIR:-target}/thumbv7em-none-eabihf/release/fw-f411 | grep -E "^[0-9a-f]+ 00000008 b .*CRASH"'
measure = 'Absturzzähler ist 8 Byte gross und nicht wegoptimiert'
expect = 'genau eine Zeile'
+++

# F411: Pilotfirmware zusammenbauen

## Ziel
Aus den fertigen Teilen wird eine Firmware, die sich am PC wie Betaflight meldet: MSP, CLI, Einstellungen im Flash, Weg in den Bootloader. Was auf der Black Pill geprüft ist, läuft später unverändert auf dem F405.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Vorlage für die Schleife ist `crates/bf-sitl/src/main.rs`.

## Schnittstelle
```rust
// crates/bf-fw-stm32/src/run.rs, #[cfg(feature = "stm32f4")]
pub fn run(def: &'static BoardDef) -> !;   // einzige Funktion, die main aufruft
pub fn on_crash() -> !;                    // aus Panic und Fault
```
```rust
// firmware/f411/src/main.rs, vollständiger Inhalt ausser Kopf und use
#[panic_handler] fn panic(_: &PanicInfo) -> ! { run::on_crash() }
#[exception] unsafe fn HardFault(_: &ExceptionFrame) -> ! { run::on_crash() }
#[exception] unsafe fn DefaultHandler(_: i16) { run::on_crash() }
#[exception] fn SysTick() { bf_hal_stm32::time::on_systick() }
#[interrupt] fn OTG_FS() { bf_hal_stm32::usb::on_irq() }
#[entry] fn main() -> ! { run::run(&board::BOARD) }
```

## Vorgaben
**`run`**, genau in dieser Reihenfolge:
1. `persistent::init()`, `boot::check_bootloader_request()`.
2. `crash::needs_bootloader(crash::load())`: `crash::store(CLEARED)`, dann `boot::reset_to_bootloader()`.
3. `CHIP.accepts(device_id())` falsch: Endlosschleife mit `wfi`, sonst nichts.
4. `clock::init(def.hse_mhz, 0)`, `time::init_time(clocks.sysclk_hz)`. `clock::init` startet beim allerersten Mal neu, das ist kein Absturz.
5. `Gpio::new(def.allowed_pins)`, LED als Ausgang.
6. `ConfigFlash::new(HwFlashRegs)`, `load_config(image, def)`.
7. `App` mit `cfg` und `board_data(def, uid)`; UID aus drei Worten ab `0x1FFF_7A10`, nur lesen, `read_volatile`.
8. `usb::init(&gpio, clocks.sysclk_hz, def.usb_product)`. Kommt `None`, weiter ohne USB ist sinnlos: `on_crash()`.
9. `Port` einmal anlegen, dann Endlosschleife: `run_once`, LED mit `led_on`, nach 10 000 ms Laufzeit einmal `crash::store(CLEARED)`.

- `SysRequest::Reboot`: `crash::store(CLEARED)`, dann `boot::reset()`. `BootloaderRom`: ebenso, dann `boot::reset_to_bootloader()`. **Gewollte Neustarts zählen nie als Absturz**, sonst landet das Board nach drei `save` im Bootloader.
- `on_crash`: `crash::store(after_crash(load()))`, dann `boot::reset()`.
- `led_on` und LED-Pegel: Pegel High bei `true`. Ob die LED dabei leuchtet oder dunkel ist, spielt keine Rolle.
- Ungültige Konfiguration: Standardwerte nur im RAM. Nur `save` schreibt.
- `board.rs` des F411: ein `pub static BOARD: BoardDef` mit `hse_mhz` 25 (Feature `hse8`: 8), `STM32F411`, `*b"F411"`, `STM32F411xE`, `BLACKPILLF411`, `CUST`, `Betaflight (BLACKPILLF411)`, LED PC13, Pins PA11, PA12, PC13. Die bisherigen Konstanten bleiben, das Beispiel `usb_echo` benutzt sie.
- `firmware/f411/Cargo.toml`: `bf-fw-stm32` mit Feature `stm32f411`; `pilot-diag = ["bf-fw-stm32/pilot-diag"]`.
- Kein `static mut`. `App` und `Port` liegen auf dem Stapel von `run`, das reicht: Der Stapel hat über 60 KiB.

## Nicht im Umfang
- Sensoren, Motoren, UARTs
- `firmware/f405` (T-360)

## Fertig wenn
- Alle Tests bestanden
