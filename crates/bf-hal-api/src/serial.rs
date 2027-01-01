// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/serial.h

/// Serielle Schnittstelle (USB, UART).
///
/// C: src/main/drivers/serial.h (`serialPort_t`, `serialRead`,
/// `serialTxBytesFree`, `serialWriteBuf`, `isSerialTransmitBufferEmpty`).
pub trait Serial {
    /// Nächstes Eingangsbyte, oder `None`, wenn nichts wartet.
    fn read(&mut self) -> Option<u8>;
    /// Anzahl wartender Eingangsbytes.
    fn available(&self) -> usize;
    /// Nimmt so viel an, wie Platz ist; Rückgabe: Anzahl angenommener Bytes.
    fn write(&mut self, data: &[u8]) -> usize;
    /// Schreibt alles und wartet dabei auf Platz (C: `serialWriteBuf`).
    /// Nimmt die Gegenseite 50 ms lang nichts ab (`USB_TIMEOUT`), wird der
    /// Rest verworfen, und weitere Aufrufe verwerfen ohne erneutes Warten,
    /// bis wieder etwas abfliesst.
    fn write_all(&mut self, data: &[u8]);
    /// Freier Platz im Ausgangspuffer.
    fn tx_free(&self) -> usize;
    /// Alles gesendet. Ohne Verbindung `true`, damit niemand wartet.
    fn is_drained(&self) -> bool;
    /// Schnittstelle verbunden.
    fn is_connected(&self) -> bool;
    /// Neue Baudrate; verwirft wartende Bytes. Ohne Baudrate (USB) ohne Wirkung. C: `serialSetBaudRate`
    fn set_baud(&mut self, _baud: u32) {}
}
