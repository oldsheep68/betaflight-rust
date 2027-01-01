+++
id = "T-1706"
title = "MSP über SmartPort und FPort"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-MSP-001"]
targets = []
paths = ["crates/bf-io/src/telemetry/smartport_msp.rs", "crates/bf-io/tests/telemetry_smartport_msp.rs"]
context = [
  "ref/betaflight/src/main/telemetry/smartport.c:295-298",
  "ref/betaflight/src/main/telemetry/smartport.c:511-575",
  "ref/betaflight/src/main/telemetry/smartport.c:902-925",
  "crates/bf-io/src/telemetry/msp.rs:64-83",
  "crates/bf-io/src/telemetry/msp.rs:137-140",
  "crates/bf-io/src/telemetry/msp.rs:228-258",
  "crates/bf-io/src/telemetry/msp.rs:371-378",
  "crates/bf-io/src/telemetry/smartport.rs:10-30",
  "crates/bf-io/src/telemetry/smartport.rs:60-105",
  "crates/bf-io/src/telemetry/smartport.rs:626-657",
  "crates/bf-io/tests/telemetry_msp.rs:1-45",
  "crates/bf-io/tests/telemetry_msp.rs:123-175",
  "crates/bf-io/tests/c_side.rs:59-75",
  "crates/bf-io/tests/common/mod.rs:27-55",
]

[[test]]
id = "T-1706-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_smartport_msp'
measure = 'Gesendete Antwortrahmen gegen handleSmartPortTelemetry für zufällige Anfragen, Abfragen und Pausen'
expect = 'gleich'
verifies = ["REQ-MSP-001"]
+++

# MSP über SmartPort und FPort

## Ziel
Ein FrSky-Sender kann über SmartPort Einstellungen lesen und schreiben. Das Modul entscheidet bei jeder Abfrage, ob eine MSP-Antwort statt eines Messwerts gesendet wird.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Was mit dem Sendeplatz geschieht
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot { /// Messwert senden wie bisher
    Sensor, /// diesen Rahmen senden
    Reply(Payload), /// nichts senden
    Skip }
/// C: smartPortMspReplyPending und skipRequests
pub struct SmartPortMsp { … }
impl SmartPortMsp {
    pub const fn new() -> Self;
    /// Einmal je Durchlauf mit dem empfangenen Rahmen, falls es einen gab. Bei `Received::Request` führt der Aufrufer
    /// `tunnel.request()` aus und ruft `tunnel.set_reply(…)`. C: Anfang von processSmartPortTelemetry
    pub fn receive(&mut self, tunnel: &mut MspTunnel, payload: Option<&Payload>) -> Received;
    /// Nach `receive`, nur wenn der Empfänger den Sendeplatz freigibt (`clearToSend`)
    pub fn slot(&mut self, tunnel: &mut MspTunnel) -> Slot;
}
```

## Vorgaben
- `Payload` ist `[u8; 7]`: Art, dann 6 Bytes. Der Teilrahmen für den Tunnel sind die 6 Bytes ab Index 1.
- Nur die Arten 0x30 und 0x31 sind MSP; die Antwort hat 0x32. Ein letztes Stück mit weniger als 6 Bytes füllt Rust mit 0 auf (C lässt dort alte Bytes vom Stapel stehen: `// C-FIX(F-124)`).
- `skipRequests` zählt bei jedem Durchlauf herunter, auch ohne Rahmen; ein MSP-Rahmen in dieser Zeit wird nicht ausgewertet. Gesetzt wird es auf 5, wenn eine Anfrage vollständig ist und `skips_requests(command)` gilt. Solange es nicht 0 ist, liefert `slot` `Skip`.
- `// C-COMPAT`: Jeder MSP-Rahmen überschreibt das Merkmal «Antwort offen» mit dem Ergebnis von `receive`; ein unvollständiger Rahmen während einer laufenden Antwort bricht sie also ab.
- no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`. `smartport.rs` bleibt unverändert.

## Tests
C wie `smartport` in `c_side.rs`: `boot_telemetry(4, …)`, Bytes mit `fc.serial_rx(PORT, …)`, je Durchlauf `fc.call("handleSmartPortTelemetry")`, Antwort mit `fc.serial_tx(PORT)`. Anfrage: `0x7E 0x0D`, dann die 7 Bytes und die Prüfsumme, 0x7E und 0x7D als `0x7D` und Byte ^ 0x20; Sendeplatz: `0x7E 0x1B`. `smartport::write_frame` erzeugt genau diese Bytes ab der Art. Die Antwort für `set_reply` kommt aus `responsePacket` und `responseBuffer` wie `c_reply` in `telemetry_msp.rs`. Liefert C einen Rahmen mit 0x10 am Anfang, muss Rust `Sensor` liefern. Nur lesende Befehle, zum Beispiel 1, 2, 3, 4, 5, 101, 105, 109, 116, 119 und unbekannte (7, 195).
- 300 zufällige Anfragen in MSPv1 und MSPv2, auch in mehreren Teilrahmen, dazwischen Sendeplätze: gleiche Rahmen in gleicher Folge; im letzten Stück nur die gültigen Bytes vergleichen und prüfen, dass Rust mit 0 füllt
- Rahmen 0x31 wie 0x30, andere Arten (0x10, 0x32) ohne Wirkung
- Verlorener Teilrahmen, neue Anfrage und unvollständiger Rahmen während einer langen Antwort
- Falsche Version (3): Fehlerantwort gleich
- MSP_EEPROM_WRITE (250): In C den Zähler setzen mit `fc.write("smartport.c:skipRequests", 5u8)` statt den Befehl zu senden, in Rust die Anfrage 250 geben: gleiche Zahl ausgelassener Durchläufe, danach die Antwort

## Nicht im Umfang
- Einbau in `SmartPort::process` und FPort, Ausführen der MSP-Befehle

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
