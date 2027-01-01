+++
id = "T-1704"
title = "MSP über Ghost-Telemetrie"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-MSP-001"]
targets = []
paths = ["crates/bf-io/src/telemetry/ghst_msp.rs", "crates/bf-io/src/telemetry/ghst.rs", "crates/bf-io/tests/telemetry_ghst_msp.rs"]
context = [
  "ref/betaflight/src/main/telemetry/ghst.c:219-248",
  "ref/betaflight/src/main/telemetry/ghst.c:341-368",
  "ref/betaflight/src/main/rx/ghst.c:353-364",
  "crates/bf-io/src/telemetry/msp.rs:64-83",
  "crates/bf-io/src/telemetry/msp.rs:137-140",
  "crates/bf-io/src/telemetry/msp.rs:228-258",
  "crates/bf-io/src/telemetry/mod.rs:57-84",
  "crates/bf-io/src/telemetry/ghst.rs:10-130",
  "crates/bf-io/tests/telemetry_msp.rs:1-45",
  "crates/bf-io/tests/telemetry_msp.rs:123-175",
  "crates/bf-io/tests/c_side.rs:125-139",
  "crates/bf-io/tests/common/mod.rs:27-55",
]

[[test]]
id = "T-1704-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_ghst_msp'
measure = 'Antwortrahmen und Sendezeitpunkte gegen telemetry/ghst.c für zufällige Anfragen und Antworten'
expect = 'gleich'
verifies = ["REQ-MSP-001"]
+++

# MSP über Ghost-Telemetrie

## Ziel
Ein Ghost-Sender kann Einstellungen über MSP lesen und schreiben; die Antwort geht in Stücken zu 6 Bytes zurück.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Offene Antwort. C: mspReplyPending
pub struct GhstMsp { … }
impl GhstMsp {
    pub const fn new() -> Self;
    /// Nutzdaten eines Rahmens GHST_UL_MSP_REQ oder GHST_UL_MSP_WRITE. Bei `Received::Request` führt der Aufrufer
    /// `tunnel.request()` aus, ruft `tunnel.set_reply(…)` und danach `reply_ready` auf. `Received::Error` merkt die
    /// fertige Fehlerantwort selbst vor. C: Zweig in ghstProcessFrame
    pub fn receive(&mut self, tunnel: &mut MspTunnel, payload: &[u8]) -> Received;
    /// C: ghstScheduleMspResponse
    pub fn reply_ready(&mut self);
    /// `true`: Eine Antwort ist offen, der normale Sendeplan pausiert.
    pub fn pending(&self) -> bool;
    /// Nächster Rahmen; nur aufrufen, wenn der Sendepuffer des Empfängers leer ist. C: sendMspReply mit ghstSendMspResponse
    pub fn next(&mut self, tunnel: &mut MspTunnel) -> Option<Frame>;
}
```
Dazu in `ghst.rs`: `impl Ghst { /// C: ghstLastCycleTime = currentTimeUs, solange eine Antwort offen ist
pub fn hold(&mut self, now_us: u32); }`

## Vorgaben
- Rahmen mit `Frame::new(GHST_ADDR_RX, GHST_DL_MSP_RESP, …)`: 10 Bytes Nutzdaten, das Stück hat höchstens 6, der Rest ist 0. Die Werte der Konstanten in `ref/betaflight/src/main/rx/ghst_protocol.h` nachsehen, nicht raten.
- Solange eine Antwort offen ist, ruft der Aufrufer bei jedem Durchlauf `hold` auf, auch wenn der Puffer noch belegt ist, und nicht `process`.
- `ghst.rs` sonst nicht ändern, ausser Konstanten `pub(crate)` zu machen. `mspFrameCounter` und `DEBUG_SET` entfallen.
- no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
C wie `ghst` in `c_side.rs`: `Fc::full()`, `serialrx_provider` 14, `apply`, `initGhstTelemetry`, `setGhstTelemetryState(true)`. Anfragen gehen in C direkt an `handleMspFrame(*mut u8, u8, *mut u8 = null) -> bool`, bei `true` danach `ghstScheduleMspResponse()` aufrufen. Die Antwort für `set_reply` kommt aus `responsePacket` und `responseBuffer` wie `c_reply` in `telemetry_msp.rs`. `take_rx_telemetry(&fc, "ghst.c")` nimmt den gesendeten Rahmen und leert den Puffer. Nur lesende Befehle senden, zum Beispiel 1, 2, 3, 4, 5, 101, 105, 109, 116, 119 und unbekannte (7, 195), in MSPv1 und MSPv2.
- 300 zufällige Anfragen, auch in mehreren Teilrahmen: alle Antwortrahmen Byte für Byte gleich, gleich viele
- Falsche Version (3) und zu grosse Anfrage: Fehlerantwort gleich
- Puffer noch belegt: in C geht nichts verloren, Rust liefert dieselbe Folge, wenn der Aufrufer `next` erst später ruft
- Zeitpunkte: Durchläufe alle 5 ms über 2 s, dazwischen Anfragen: Beide Seiten senden in denselben Durchläufen dieselben Rahmen, also auch der normale Plan nach der Antwort

## Nicht im Umfang
- Ausführen der MSP-Befehle, Empfang der Rahmen in `bf-rx`

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
