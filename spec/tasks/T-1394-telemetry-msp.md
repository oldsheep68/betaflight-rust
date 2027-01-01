+++
id = "T-1394"
title = "MSP über Telemetrie"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-TLM-020"]
targets = []
paths = ["crates/bf-io/src/telemetry/msp.rs", "crates/bf-io/tests/telemetry_msp.rs"]
context = [
  "ref/betaflight/src/main/telemetry/msp_shared.c:77-121",
  "ref/betaflight/src/main/telemetry/msp_shared.c:131-335",
  "ref/betaflight/src/main/telemetry/crsf.c:186-230",
  "ref/betaflight/src/main/telemetry/crsf.c:991-1003",
  "crates/bf-io/tests/common/mod.rs:59-74",
]

[[test]]
id = "T-1394-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_msp'
measure = 'Zusammengesetzte Anfragen und zerlegte Antworten gegen msp_shared.c über 20000 Teilrahmen'
expect = 'gleich'
verifies = ["REQ-TLM-020"]
+++

# MSP über Telemetrie

## Ziel
MSP-Anfragen aus Teilrahmen zusammensetzen und Antworten zerlegen wie im C-Original; dazu der kleine Zwischenspeicher für CRSF.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const REQUEST_SIZE: usize = 192;   // C: MSP_TLM_INBUF_SIZE
pub const REPLY_SIZE: usize = 512;     // C: MSP_TLM_OUTBUF_SIZE
/// Grösster Teilrahmen über alle Protokolle
pub const CHUNK_MAX: usize = 64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Received { /// weiter warten oder verworfen. C: handleMspFrame liefert false
    Nothing, /// `request()` lesen, ausführen, `set_reply` aufrufen
    Request, /// Fehlerantwort liegt bereit
    Error }
pub struct Request<'a> { pub command: u16, pub flags: u8, pub payload: &'a [u8] }
/// C: msp_shared.c
pub struct MspTunnel { … }
impl MspTunnel {
    pub const fn new() -> Self;
    /// Ein Teilrahmen ab dem Statusbyte. C: handleMspFrame ohne processMspPacket
    pub fn receive(&mut self, frame: &[u8]) -> Received;
    pub fn request(&self) -> Request<'_>;
    /// Antwort übernehmen. `error`: das Ergebnis ist negativ. Mehr als REPLY_SIZE Bytes werden abgeschnitten. C: Ende von processMspPacket
    pub fn set_reply(&mut self, command: u16, error: bool, payload: &[u8]);
    /// Nächster Teilrahmen mit höchstens `max` Bytes nach `out`; Länge und ob noch etwas folgt. C: sendMspReply
    pub fn send(&mut self, max: u8, out: &mut [u8; CHUNK_MAX]) -> (usize, bool);
}
/// `true`: Die Antwort auf MSP_EEPROM_WRITE (250) lässt fünf Telemetrieanfragen aus. C: skipsBeforeResponse
pub fn skips_requests(command: u16) -> bool;
/// Wartende Teilrahmen von CRSF. C: mspRxBuffer (96 Bytes)
pub struct CrsfQueue { … }
impl CrsfQueue {
    pub const fn new() -> Self;
    /// `false`: voll. C: bufferCrsfMspFrame
    pub fn push(&mut self, frame: &[u8]) -> bool;
    pub fn is_empty(&self) -> bool;
    /// Alle wartenden Teilrahmen der Reihe nach; danach leer. C: Schleife in handleCrsfMspFrameBuffer
    pub fn drain(&mut self, each: &mut dyn FnMut(&[u8]));
}
/// Rahmen um einen Teil der Antwort; `payload` höchstens 58 Bytes. C: crsfSendMspResponse
pub fn crsf_frame(origin: u8, payload: &[u8], out: &mut [u8; CHUNK_MAX]) -> usize;
```

## Vorgaben
- Das Ausführen der Anfrage (`mspFcProcessCommand`) macht der Aufrufer zwischen `receive` und `set_reply`.
- C liest Version 0 und 2 gleich (MSP V2); nur 1 ist MSP V1. Version 3 ergibt die Fehlerantwort mit Befehl 0 und Byte 0.
- Zu grosse Anfrage: Fehlerantwort mit dem Befehl aus dem Rahmen und Byte 3 (`TELEMETRY_MSP_REQUEST_IS_TOO_BIG`).
- `flags` der Antwort bleibt 0. Bei V1 bleiben die `flags` der letzten V2-Anfrage stehen, wie in C.
- `lastRequestVersion` ändert sich bei jedem Teilrahmen ab 2 Bytes, auch bei verworfenen; eine laufende Antwort wechselt dann das Format der weiteren Rahmen.
- Passt der Rest genau in den Teilrahmen, liefert C `true` und schickt danach noch einen Rahmen ohne Nutzdaten. `// C-COMPAT`: der Sender ist darauf eingestellt.
- Die laufende Nummer zählt über alle Antworten weiter.
- Eine neue Antwort während des Sendens beginnt wieder mit dem Startrahmen (`headerSent`).
- Reicht `max` nicht für den Kopf, liefert `send` (0, false); C schriebe über das Feld hinaus. `max` über 64 gilt als 64.
- `push` rechnet wie C mit der Länge und einem Byte dazu; Rahmen über 95 Bytes werden abgelehnt.

## Tests
Der Vergleichsbuild enthält `handleMspFrame(uint8_t*, uint8_t, uint8_t*)`, `sendMspReply(uint8_t, fn)`, `bufferCrsfMspFrame`, `initSharedMsp`; mit `grep` prüfen, dass `initSharedMsp` beim Start läuft, sonst selbst rufen. Start mit `boot_telemetry(3, |_| {})`.
- Anfrage: C führt sie gleich aus; die Antwort steht in `responsePacket` (`mspPacket_t`, Aufbau in `src/main/msp/msp.h`) und `responseBuffer`. Befehl, Ergebnis und Inhalt an `set_reply` geben, dann `send` mit `sendMspReply` vergleichen; die Rückruffunktion sammelt in einem `thread_local`
- Zusammengesetzte Anfrage: `requestPacket.cmd`, `flags` und die Bytes in `requestBuffer` gleich
- Befehle nur lesend: 1, 2, 3, 4, 5, 100, 101, 105, 109, 112, 116 (lange Antwort), 119, dazu ein unbekannter
- Formate V1, V1 lang (0xFF) und V2; Anfragen von 0, 1, 191, 192 und 193 Bytes in Teilen zu 5, 7 und 57 Bytes
- Fehler: fehlender Teil, falsche Nummer, zu kurze Rahmen je Format, Teil ohne Start, Version 3
- `max` 6, 8, 14 und 58; Antwort, deren Rest genau passt
- 20000 zufällige Teilrahmen, davon die Hälfte gestört; danach Zustand über die nächste Antwort vergleichen
- `CrsfQueue` und `crsf_frame` gegen `bufferCrsfMspFrame`, `"crsf.c:mspRxBuffer"` und `"crsf.c:crsfSendMspResponse"`

## Nicht im Umfang
- Zeitplan in crsf.c, SmartPort und GHST rufen dies später auf; Ausführen der Befehle

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
