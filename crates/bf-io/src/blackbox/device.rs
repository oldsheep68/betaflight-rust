// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/blackbox/blackbox_io.c

//! Ziele des Flugschreibers: die serielle Schnittstelle (OpenLog, OpenLager) und der
//! Flash-Speicher auf dem Board. Die serielle Schnittstelle öffnet und schliesst der
//! Aufrufer, ebenso ruft er vor dem Löschen des Flashs `blackboxInit` auf.

use bf_hal_api::serial::Serial;

use super::encoding::Sink;
use super::{Budget, Device};

/// Baudraten nach dem Index aus `BlackboxConfig::blackbox_baud`.
/// C: `baudRates` (src/main/io/serial.c:258), Indizes wie `baudRate_e` (src/main/io/serial.h:62)
const BAUD_RATES: [u32; 16] = [
    0, 9600, 19200, 38400, 57600, 115200, 230400, 250000, 400000, 460800, 500000, 921600,
    1_000_000, 1_500_000, 2_000_000, 2_470_000,
];

/// C: `BAUD_1000000` (src/main/io/serial.h:74), erster Index ohne Begrenzung der Schreibrate
const BAUD_1000000: u8 = 12;
/// C: `BAUD_2470000` (src/main/io/serial.h:77), letzter Index der Tabelle
const BAUD_2470000: u8 = 15;

/// Bytes je Takt für Kopfzeilen. `baud` ist der Index in `BlackboxConfig`.
///
/// C: Teil von `blackboxDeviceOpen` (src/main/blackbox/blackbox_io.c:353-364)
pub fn header_bytes_per_iteration(baud: u8, pid_looptime_us: u32) -> u8 {
    match baud {
        // OpenLager angenommen, darum keine Begrenzung der Schreibrate
        BAUD_1000000..=BAUD_2470000 => Budget::PER_ITERATION as u8,
        _ => {
            // Die langsamsten MicroSD-Karten brauchen fast 400 ms, der Puffer des OpenLog
            // fasst etwa 900 Bytes; damit er die Wartezeit abfedern kann, wird höchstens
            // mit 6000 B/s geschrieben: Bytes je Takt = (Looptime * 3) / 500.
            (pid_looptime_us.wrapping_mul(3) / 500).clamp(1, Budget::PER_ITERATION as u32) as u8
        }
    }
}

/// OpenLog braucht bei 230400 Baud zwei Stoppbits. `baud` ist der Index in `BlackboxConfig`.
///
/// C: Teil von `blackboxDeviceOpen` (src/main/blackbox/blackbox_io.c:325-334)
pub fn two_stop_bits(baud: u8) -> bool {
    // Ausserhalb der Tabelle liesse C undefiniert lesen; hier gilt dann: kein OpenLog.
    BAUD_RATES.get(usize::from(baud)) == Some(&230400)
}

/// Aufzeichnung über eine offene serielle Schnittstelle (OpenLog, OpenLager).
/// C: Zweig `BLACKBOX_DEVICE_SERIAL` in blackbox_io.c
pub struct SerialLog<'a, S: Serial> {
    port: &'a mut S,
    /// C: `blackboxMaxHeaderBytesPerIteration`
    header_bytes: u8,
}

impl<'a, S: Serial> SerialLog<'a, S> {
    /// `header_bytes` stammt aus [`header_bytes_per_iteration`].
    /// C: `blackboxDeviceOpen` setzt `blackboxMaxHeaderBytesPerIteration`
    pub fn new(port: &'a mut S, header_bytes: u8) -> Self {
        Self { port, header_bytes }
    }
}

impl<S: Serial> Sink for SerialLog<'_, S> {
    /// C: `blackboxWrite`, Zweig `BLACKBOX_DEVICE_SERIAL` (src/main/blackbox/blackbox_io.c:135-153)
    fn write(&mut self, byte: u8) {
        // Ist der Sendepuffer voll, geht das Byte still verloren.
        if self.port.tx_free() == 0 {
            return;
        }
        let _ = self.port.write(&[byte]);
    }
}

impl<S: Serial> Device for SerialLog<'_, S> {
    /// C: `blackboxDeviceOpen`, Zweig `BLACKBOX_DEVICE_SERIAL` (blackbox_io.c:312);
    /// die Schnittstelle öffnet der Aufrufer
    fn open(&mut self) -> bool {
        true
    }

    /// C: `blackboxDeviceBeginLog`, Standardzweig (blackbox_io.c:598-612)
    fn begin_log(&mut self) -> bool {
        true
    }

    /// C: `blackboxDeviceEndLog`, Standardzweig (blackbox_io.c:622-652)
    fn end_log(&mut self, _retain: bool) -> bool {
        true
    }

    /// C: `blackboxDeviceClose`, Zweig `BLACKBOX_DEVICE_SERIAL` (blackbox_io.c:445-457);
    /// das Schliessen macht der Aufrufer
    fn close(&mut self) {}

    /// C: `blackboxDeviceFlush`, Standardzweig (blackbox_io.c:222-247):
    /// an der seriellen Schnittstelle gibt es nichts nachzuschieben
    fn flush(&mut self) {}

    /// C: `blackboxDeviceFlushForce`, Zweig `BLACKBOX_DEVICE_SERIAL` (blackbox_io.c:253-256)
    fn flush_force(&mut self) -> bool {
        self.port.is_drained()
    }

    /// C: `isBlackboxDeviceFull`, Zweig `BLACKBOX_DEVICE_SERIAL` (blackbox_io.c:658-659)
    fn is_full(&self) -> bool {
        false
    }

    /// C: `serialTxBytesFree(blackboxPort)` in `blackboxReplenishHeaderBudget` (blackbox_io.c:730-731)
    fn free_space(&mut self) -> i32 {
        self.port.tx_free() as i32
    }

    /// C: `blackboxMaxHeaderBytesPerIteration`
    fn header_bytes_per_iteration(&self) -> u8 {
        self.header_bytes
    }
}

/// Was der Flugschreiber vom Flash-Dateisystem braucht; `bf-drivers::flash::flashfs::FlashFs`
/// mit seinem Bus erfüllt es beim Aufrufer. C: src/main/io/flashfs.c
pub trait FlashLogStore {
    /// C: `flashfsIsSupported`
    fn is_supported(&self) -> bool;
    /// C: `flashfsIsEOF`
    fn is_eof(&self) -> bool;
    /// C: `flashfsIsReady`
    fn is_ready(&mut self) -> bool;
    /// C: `flashfsGetWriteBufferFreeSpace`
    fn buffer_free(&self) -> u32;
    /// C: `flashfsWriteByte`
    fn write_byte(&mut self, byte: u8);
    /// C: `flashfsFlushAsync`
    fn flush_async(&mut self, force: bool) -> bool;
    /// C: `flashfsEraseCompletely`
    fn erase_all(&mut self);
    /// C: `flashfsClose`
    fn close(&mut self);
}

/// Aufzeichnung in den Flash-Speicher des Boards.
/// C: Zweig `BLACKBOX_DEVICE_FLASH` in blackbox_io.c
pub struct FlashLog<'a, F: FlashLogStore> {
    store: &'a mut F,
}

impl<'a, F: FlashLogStore> FlashLog<'a, F> {
    /// C: Zweig `BLACKBOX_DEVICE_FLASH` in blackbox_io.c; den Speicher besitzt der Aufrufer
    pub fn new(store: &'a mut F) -> Self {
        Self { store }
    }
}

impl<F: FlashLogStore> Sink for FlashLog<'_, F> {
    /// C: `blackboxWrite`, Zweig `BLACKBOX_DEVICE_FLASH` (src/main/blackbox/blackbox_io.c:121-123)
    fn write(&mut self, byte: u8) {
        self.store.write_byte(byte);
    }
}

impl<F: FlashLogStore> Device for FlashLog<'_, F> {
    /// C: `blackboxDeviceOpen`, Zweig `BLACKBOX_DEVICE_FLASH` (blackbox_io.c:370-378)
    fn open(&mut self) -> bool {
        self.store.is_supported() && !self.store.is_eof()
    }

    /// C: `blackboxDeviceBeginLog`, Standardzweig (blackbox_io.c:598-612)
    fn begin_log(&mut self) -> bool {
        true
    }

    /// C: `blackboxDeviceEndLog`, Standardzweig (blackbox_io.c:622-652)
    fn end_log(&mut self, _retain: bool) -> bool {
        true
    }

    /// C: `blackboxDeviceClose`, Zweig `BLACKBOX_DEVICE_FLASH` (blackbox_io.c:460-463):
    /// manche Flash-Bausteine, etwa NAND, müssen zum Flushen explizit geschlossen werden
    fn close(&mut self) {
        self.store.close();
    }

    /// C: `blackboxDeviceFlush`, Zweig `BLACKBOX_DEVICE_FLASH` (blackbox_io.c:230-233):
    /// der einzige Ausgang, der erst durch Aufruf etwas schreibt
    fn flush(&mut self) {
        let _ = self.store.flush_async(false);
    }

    /// C: `blackboxDeviceFlushForce`, Zweig `BLACKBOX_DEVICE_FLASH` (blackbox_io.c:258-260)
    fn flush_force(&mut self) -> bool {
        self.store.flush_async(true)
    }

    /// C: `isBlackboxDeviceFull`, Zweig `BLACKBOX_DEVICE_FLASH` (blackbox_io.c:662-663)
    fn is_full(&self) -> bool {
        self.store.is_eof()
    }

    /// C: `flashfsGetWriteBufferFreeSpace` in `blackboxReplenishHeaderBudget` (blackbox_io.c:734-735)
    fn free_space(&mut self) -> i32 {
        self.store.buffer_free() as i32
    }

    /// C: `BLACKBOX_TARGET_HEADER_BUDGET_PER_ITERATION` in `blackboxDeviceOpen` (blackbox_io.c:375)
    fn header_bytes_per_iteration(&self) -> u8 {
        Budget::PER_ITERATION as u8
    }

    /// C: `blackboxEraseAll` (blackbox_io.c:405-420); das vorherige `blackboxInit` macht der Aufrufer
    fn erase_all(&mut self) {
        self.store.erase_all();
    }

    /// C: `isBlackboxErased`, Zweig `BLACKBOX_DEVICE_FLASH` (blackbox_io.c:428-429)
    fn is_erased(&mut self) -> bool {
        self.store.is_ready()
    }
}
