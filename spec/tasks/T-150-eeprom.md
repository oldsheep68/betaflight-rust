+++
id = "T-150"
title = "EEPROM-Abbild lesen und schreiben"
status = "done"
layer = "core"
depends = ["T-140"]
requirements = ["REQ-CFG-002", "REQ-CFG-003"]
targets = []
paths = ["crates/bf-config/src/eeprom.rs", "crates/bf-config/tests/eeprom.rs", "crates/bf-hal-api/src/storage.rs"]
context = [
  "ref/betaflight/src/main/config/config_eeprom.c:40-86",
  "ref/betaflight/src/main/config/config_eeprom.c:326-449",
  "ref/betaflight/src/main/config/config_eeprom.c:491-576",
]

[[test]]
id = "T-150-T1"
level = "host"
command = 'cargo test -p bf-config --test eeprom roundtrip'
measure = 'contracts/golden/f405-config.bin laden, Zustand als geändert markieren, schreiben'
expect = 'die ersten 4760 Byte sind bytegleich'
verifies = ["REQ-CFG-002"]

[[test]]
id = "T-150-T2"
level = "host"
command = 'cargo test -p bf-config --test eeprom corrupt'
measure = '100000 Abbilder mit 1 bis 8 zufällig geänderten Bytes und auf 0 bis 4759 Byte gekürzte Abbilder'
expect = 'kein Panic; jedes Abbild mit einer Änderung in den ersten 4760 Byte und jedes gekürzte wird abgelehnt; höchstens 10 Ausnahmen durch CRC-Kollision'
verifies = ["REQ-CFG-003"]
+++

# EEPROM-Abbild lesen und schreiben

## Ziel
Eine vom C-Original gespeicherte Konfiguration bleibt beim Wechsel auf Rust erhalten und umgekehrt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// bf-hal-api/src/storage.rs
pub trait Storage {
    type Error;
    fn image(&self) -> &[u8];                                       // ganzer Bereich
    fn begin(&mut self) -> Result<(), Self::Error>;                 // entsperren; Löschen vor dem ersten Wort
    fn write_word(&mut self, offset: usize, word: u32) -> Result<(), Self::Error>; // offset % 4 == 0
    fn finish(&mut self) -> Result<(), Self::Error>;                // sperren
}
// bf-config/src/eeprom.rs
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Invalid { Version(u8), Magic, Structure, Crc }
pub fn check(img: &[u8]) -> Result<usize, Invalid>;                 // Ok(Nutzlänge)
pub fn load(img: &[u8], cfg: &mut Config) -> Result<bool, Invalid>; // Ok(false): mindestens eine Gruppe fehlte
pub enum SaveError<E> { Storage(E), Verify }
/// Schreibt nur bei Änderung oder ungültigem Abbild, höchstens 3 Versuche, prüft danach mit check().
pub fn save<S: Storage>(st: &mut S, cfg: &mut Config) -> Result<bool, SaveError<S::Error>>; // Ok(true): geschrieben
```

## Vorgaben
- Format: Kopf `[178, 0xBE]`; je Gruppe `size u16, pgn u16, version u8, flags u8 = 0`, dann Daten, ohne Füllbytes; Abschluss `u16 0`; CRC-16/CCITT ab 0xFFFF über alles davor, invertiert, high byte zuerst. CRC über alles einschliesslich CRC ergibt 0x1D0F.
- Gruppen im Zustand `Unported` **weglassen**, nie Nullen schreiben (Begründung in architecture.md).
- Letztes Wort mit 0 auffüllen wie `config_streamer_flush`.
- F-011: jeden Zugriff mit `get(..)` prüfen.
- Bei `SaveError` entscheidet der Aufrufer; hier kein Panic.
- Der Test benutzt einen `Storage` im RAM, der Schreiben auf nicht gelöschte Wörter als Fehler meldet.

## Nicht im Umfang
- Flash-Hardware (T-340)
- SD-Karte, externes Flash

## Fertig wenn
- Beide Tests bestanden
