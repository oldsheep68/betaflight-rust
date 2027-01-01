// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/config/config_eeprom.c

/// Speicherbereich für ein EEPROM-Abbild. Die Implementierung besitzt
/// den Bereich und meldet Fehler beim Schreiben, wenn ein Wort nicht
/// gelöscht wurde.
///
/// C: src/main/config/config_streamer.c:48
pub trait Storage {
    type Error;

    /// Ganzer Speicherbereich, wie er aktuell gespeichert ist.
    fn image(&self) -> &[u8];

    /// Entsperren. Löscht den Bereich vor dem ersten Wort.
    fn begin(&mut self) -> Result<(), Self::Error>;

    /// Ein Wort an `offset` schreiben. `offset % 4 == 0`.
    fn write_word(&mut self, offset: usize, word: u32) -> Result<(), Self::Error>;

    /// Sperren.
    fn finish(&mut self) -> Result<(), Self::Error>;
}
