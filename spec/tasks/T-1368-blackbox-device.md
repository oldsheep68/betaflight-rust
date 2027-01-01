+++
id = "T-1368"
title = "Flugschreiber: serielle Schnittstelle und Flash als Ziel"
status = "done"
layer = "core"
depends = ["T-1205", "T-1125"]
requirements = ["REQ-BBX-002"]
targets = []
paths = ["crates/bf-io/src/blackbox/device.rs", "crates/bf-io/tests/blackbox_device.rs"]
context = [
  "ref/betaflight/src/main/blackbox/blackbox_io.c:113-126",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:131-153",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:250-279",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:309-399",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:405-420",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:425-436",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:442-473",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:655-674",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:725-752",
  "ref/betaflight/src/main/blackbox/blackbox_io.c:772-822",
  "crates/bf-io/src/blackbox/mod.rs:123-181~",
  "crates/bf-hal-api/src/serial.rs",
  "crates/bf-io/tests/common/blackbox.rs",
]

[[test]]
id = "T-1368-1"
level = "host"
command = 'cargo test -p bf-io --test blackbox_device'
measure = 'Bytes, Budget und freie Plätze gegen C an UART; Flash gegen eigenen Speicher'
expect = 'gleich'
verifies = ["REQ-BBX-002"]
+++

# Flugschreiber: serielle Schnittstelle und Flash als Ziel

## Ziel
Zwei Ziele für den Flugschreiber: ein Aufzeichnungsgerät an der seriellen Schnittstelle (OpenLog, OpenLager) und der Flash-Speicher auf dem Board.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Gemeinsame Typen stehen in `crates/bf-io/src/blackbox/mod.rs`, die Zahlenkodierung in `encoding`, die Feldtabellen in `fields`. Diese Dateien nicht ändern. Fehlt dort etwas, als Befund melden.

## Schnittstelle
```rust
/// Bytes je Takt für Kopfzeilen. `baud` ist der Index in BlackboxConfig. C: Teil von blackboxDeviceOpen
pub fn header_bytes_per_iteration(baud: u8, pid_looptime_us: u32) -> u8;
/// OpenLog braucht bei 230400 Baud zwei Stoppbits. C: Teil von blackboxDeviceOpen
pub fn two_stop_bits(baud: u8) -> bool;

/// Aufzeichnung über eine offene serielle Schnittstelle
pub struct SerialLog<'a, S: Serial> { … }
impl<'a, S: Serial> SerialLog<'a, S> {
    pub fn new(port: &'a mut S, header_bytes: u8) -> Self;
}
impl<S: Serial> Sink for SerialLog<'_, S> { … }
impl<S: Serial> Device for SerialLog<'_, S> { … }

/// Was der Flugschreiber vom Flash-Dateisystem braucht; bf-drivers::flash::flashfs::FlashFs mit seinem Bus erfüllt es beim Aufrufer
pub trait FlashLogStore {
    /// C: flashfsIsSupported, flashfsIsEOF, flashfsIsReady
    fn is_supported(&self) -> bool;
    fn is_eof(&self) -> bool;
    fn is_ready(&mut self) -> bool;
    /// C: flashfsGetWriteBufferFreeSpace
    fn buffer_free(&self) -> u32;
    fn write_byte(&mut self, byte: u8);
    fn flush_async(&mut self, force: bool) -> bool;
    fn erase_all(&mut self);
    fn close(&mut self);
}
pub struct FlashLog<'a, F: FlashLogStore> { … }
impl<'a, F: FlashLogStore> FlashLog<'a, F> { pub fn new(store: &'a mut F) -> Self; }
impl<F: FlashLogStore> Sink for FlashLog<'_, F> { … }
impl<F: FlashLogStore> Device for FlashLog<'_, F> { … }
```

## Vorgaben
- Alle `#ifdef` gelten als eingeschaltet, ausser `USE_WING`, `USE_PITOT`, `USE_FLASH_TEST_PRBS`, `USE_BLACKBOX_VIRTUAL` und `UNIT_TEST`: diese Zweige entfallen.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Seriell: Ist der Sendepuffer voll (`tx_free() == 0`), geht das Byte still verloren, wie in C. `flush_force` ist `is_drained()`, `is_full` immer `false`, `open` und `begin_log` und `end_log` immer `true`, `close` tut nichts: Schnittstelle öffnen und schliessen macht der Aufrufer.
- Flash: `open` ist `is_supported() && !is_eof()`; 64 Bytes je Takt für Kopfzeilen; `flush` ruft `flush_async(false)`, `flush_force` ruft `flush_async(true)`. In C ruft `blackboxEraseAll` zuerst `blackboxInit`; das macht der Aufrufer.
- Baudraten-Index (C: `baudRate_e`): 0 AUTO, 1 9600, 2 19200, 3 38400, 4 57600, 5 115200, 6 230400, 7 250000, 8 400000, 9 460800, 10 500000, 11 921600, 12 1000000, 13 1500000, 14 2000000, 15 2470000. Ab 1000000 gilt keine Begrenzung.
- `bf-io` hängt nicht von `bf-drivers` ab und soll es auch nicht.

## Tests
Testdatei beginnt mit `mod common;`. `common::blackbox::boot` startet C mit Aufzeichnung an UART3, `open` öffnet nur die Schnittstelle; was C schreibt, liefert `fc.serial_tx(PORT)`. C-Funktionen in `blackbox.c` heissen `"blackbox.c:name"`, auch die Variablen (`fc.read`, `fc.write`); sie sind alle `static`. Nach höchstens 1000 Bytes mit `fc.serial_tx` abholen.
- `header_bytes_per_iteration`: alle 16 Baudraten mal `targetPidLooptime` (`u32`) 0, 31, 62, 125, 250, 500, 1000, 10000, 100000: `BlackboxConfig` setzen, `blackboxDeviceOpen`, `blackbox_io.c:blackboxMaxHeaderBytesPerIteration` lesen. Dazwischen `blackboxDeviceClose`. `fc.uart_settings(PORT)` zeigt Baudrate, Modus und Optionen; daran `two_stop_bits` prüfen (Bit für zwei Stoppbits: `SERIAL_STOPBITS_2`, `1 << 1`).
- Budget: 5000 Takte `Budget::replenish` und `reserve` an `SerialLog` mit `common::Pipe` gegen `blackboxReplenishHeaderBudget` und `blackboxDeviceReserveBufferSpace(i32) -> u8` (0 = Erfolg); freie Plätze in C mit `fc.func::<extern "C" fn(*const c_void) -> u32>("serialTxBytesFree")` an `blackbox_io.c:blackboxPort` (Zeiger) lesen und in einer eigenen `Serial` nachbilden.
- Flash: eigener `FlashLogStore` im Test, der Aufrufe mitschreibt; jede Methode von `Device` und `Sink` einmal gegen die erwarteten Aufrufe, dazu Speicher voll, nicht vorhanden, noch beschäftigt. `Budget::reserve` bei zu wenig Platz ruft genau einmal `flush_async(true)`.

## Nicht im Umfang
- Speicherkarte, `blackboxVirtual…`, `DEBUG_BB_OUTPUT`
- `FlashFs` selbst (T-1125)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
