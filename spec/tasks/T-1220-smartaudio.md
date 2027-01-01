+++
id = "T-1220"
title = "Videosender SmartAudio"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-VTX-001"]
targets = []
paths = ["crates/bf-io/src/vtx/smartaudio.rs", "crates/bf-io/tests/vtx_smartaudio.rs"]
context = [
  "ref/betaflight/src/main/io/vtx_smartaudio.c:54-160",
  "ref/betaflight/src/main/io/vtx_smartaudio.c:195-420",
  "ref/betaflight/src/main/io/vtx_smartaudio.c:440-735",
  "ref/betaflight/src/main/io/vtx_smartaudio.c:738-1085",
  "ref/betaflight/src/main/io/vtx_smartaudio.h:30-85",
  "crates/bf-io/src/vtx/mod.rs",
  "crates/bf-io/src/vtx/table.rs:1-90",
  "crates/bf-io/tests/common/mod.rs:14-47",
  "crates/bf-io/tests/common/mod.rs:262-330",
  "crates/bf-hal-api/src/serial.rs",
]

[[test]]
id = "T-1220-1"
level = "host"
command = 'cargo test -p bf-io --test vtx_smartaudio'
measure = 'Befehle, Baudrate, Zähler und Gerätezustand gegen C'
expect = 'gleich'
verifies = ["REQ-VTX-001"]
+++

# Videosender SmartAudio

## Ziel
Steuert Videosender mit SmartAudio 1, 2 und 2.1.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct SmartAudio { … }
impl SmartAudio {
    pub fn new() -> Self;
    /// Baudrate, die der Aufrufer nach jedem `process` einstellt. C: sa_smartbaud
    pub fn baud(&self) -> u32;
    /// C: saStat: pktsent, pktrcvd, badpre, badlen, crc, ooopresp, badcode
    pub fn stats(&self) -> [u16; 7];
}
impl VtxDevice for SmartAudio { … }
```

## Vorgaben
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Zweige mit `USE_SMARTAUDIO_DPRINTF`, `!USE_VTX_TABLE`, `USE_AKK_SMARTAUDIO`, CMS und vorangestellter 0 entfallen. `vtxTable…` kommt aus `VtxTable`.
- Die Warteschlange merkt sich in C Zeiger auf feste Puffer. Ein später geänderter Puffer ändert also auch den wartenden Befehl. Deshalb: sieben Puffer (Einstellungen, Frequenz, Umschaltfrequenz, Betriebsart, Kanal, Leistung, Leistung für Pit), die Schlange speichert die Nummer. `// C-COMPAT`-Marke ohne Fundnummer nicht nötig, ein Kommentar genügt.
- `sa_queue` fasst 5 Einträge (`SA_QSIZE - 1`), volle Schlange verwirft.
- `buf` in `saProcessResponse` ist der ganze Empfangspuffer mit 25 Byte; bei kurzen Antworten der Version 3 gelten die alten Bytes dahinter.
- Sind in der Tabelle 0 Kanäle, nicht teilen: Band und Kanal 1.
- mW der Stufe: `libm::powf(10.0, stufe / 10.0)`, über 14 auf 50 gerundet; zu grosse Werte begrenzt `as u16`.
- `set_pit_mode` in Version 3 ohne Pit beim Einschalten: Leistung 0 dBm statt Betriebsart.
- Zeiten aus `input.now_ms`.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- Start mit `boot_vtx(3, …)`, ein Durchgang mit `vtx_process`; Rust mit denselben Zeiten und Bytes.
- Nachgebauter Videosender im Test für die Versionen 1, 2 und 2.1: beantwortet gesendete Befehle, manchmal gar nicht, mit falscher Prüfsumme, falscher Länge oder mit Störbytes davor. Seine Antwort geht an beide Seiten.
- 300 Abläufe mit je 200 Durchgängen im Abstand von 1 bis 60 ms, dazwischen zufällig Band und Kanal, Leistung, Pit-Modus, Frequenz setzen (in C über `vtxCommonDevice()` und die Funktionen `vtxSASet…`)
- nach jedem Durchgang gleich: gesendete Bytes, Baudrate (`fc.uart_settings`), `stats` (`fc.read::<[u16; 7]>("saStat")`), alle Abfragen des Geräts (`vtxSAGet…`)
- Stufen der Version 2.1 nur 0 bis 48 dBm; darüber ist das Ergebnis in C undefiniert
- BOXVTXCONTROLDISABLE: Bit 42 über `apply` mit `FlightData { boxes: 1 << 42, throttle_low: 1, motor_count: 4, rc_data: [-1.0; 18], …}`

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
