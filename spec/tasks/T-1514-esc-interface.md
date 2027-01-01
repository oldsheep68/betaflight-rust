+++
id = "T-1514"
title = "ESC-Durchleitung: Protokoll zum Rechner"
status = "done"
layer = "core"
depends = ["T-1510", "T-1512"]
requirements = ["REQ-4WAY-001"]
targets = []
paths = ["crates/bf-io/src/esc4way/interface.rs", "crates/bf-io/tests/esc4way_interface.rs"]
context = [
  "ref/betaflight/src/main/io/serial_4way.c:71-87",
  "ref/betaflight/src/main/io/serial_4way.c:196-295",
  "ref/betaflight/src/main/io/serial_4way.c:329-341",
  "ref/betaflight/src/main/io/serial_4way.c:344-398",
  "ref/betaflight/src/main/io/serial_4way.c:445-945",
  "crates/bf-hal-api/src/esc.rs",
  "crates/bf-io/src/esc4way/mod.rs",
  "crates/bf-hal-api/src/serial.rs:8-26",
  "spec/c-findings.md:670-674",
  "crates/bf-io/src/esc4way/blheli.rs:1-400~",
  "crates/bf-io/src/esc4way/simonk.rs:1-400~",
  "crates/bf-oracle-fc/src/esc4way.rs:19-33",
  "crates/bf-oracle-fc/src/esc4way.rs:36-43",
  "crates/bf-oracle-fc/src/esc4way.rs:47-59",
  "crates/bf-oracle-fc/src/esc4way.rs:461-466",
  "crates/bf-oracle-fc/src/esc4way.rs:481-487",
  "crates/bf-oracle-fc/src/esc4way.rs:490-493",
  "crates/bf-oracle-fc/src/esc4way.rs:553-556",
  "crates/bf-oracle-fc/tests/esc4way.rs:11-15",
  "crates/bf-oracle-fc/tests/esc4way.rs:18-54",
]

[[test]]
id = "T-1514-1"
level = "host"
command = 'cargo test -p bf-io --test esc4way_interface'
measure = 'Antworten an den Rechner, Flanken mit Zeit und Speicher der Regler gegen esc4wayProcess'
expect = 'gleich'
verifies = ["REQ-4WAY-001"]
+++

# ESC-Durchleitung: Protokoll zum Rechner

## Ziel
Befehle des ESC-Konfigurators annehmen, an den gewählten Regler weitergeben und beantworten, bis der Befehl zum Verlassen kommt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Bleibt über mehrere Sitzungen bestehen. C: DeviceInfo, CurrentInterfaceMode, selected_esc
#[derive(Default)] pub struct Interface { … }
impl Interface {
    /// Bedient `port`, bis der Rechner die Durchleitung verlässt. `esc_count`: Zahl der Motorleitungen,
    /// `with_simonk`: `USE_SERIAL_4WAY_SK_BOOTLOADER`. Der Aufrufer hat die Motoren angehalten und die Leitungen auf
    /// Eingang gestellt und gibt sie danach zurück. C: esc4wayProcess
    pub fn process(&mut self, port: &mut dyn Serial, line: &mut dyn EscLine, esc_count: u8, with_simonk: bool);
}
```

## Vorgaben
- `USE_TIMEOUT_4WAYIF` ist im Original nicht gesetzt: Es wartet ohne Grenze auf jedes Byte, auch mitten im Rahmen. Keine Zeitgrenze einbauen und keine Uhr abfragen (`// C-COMPAT`: ESC-Konfigurator und BLHeliSuite lassen lange Pausen). Warten mit `port.read()` in einer Schleife.
- Länge 0 bedeutet beim Lesen, Schreiben und in den Antworten 256 Bytes. Eine Antwort trägt immer mindestens ein Byte.
- Adresse in der Antwort: die empfangene, nach dem Löschen einer Seite die berechnete Seitenadresse.
- `SET_DISCONNECTED` löscht nur die ersten beiden Bytes von `info`. Nach misslungenem Verbinden gehen die vier Bytes trotzdem zurück.
- Mit SimonK zuerst `Simonk::connect`, dann BLHeli, je dreimal, ausser die Betriebsart ist ARM; ohne SimonK nur BLHeli. Reihenfolge und Merken der Betriebsart wie in `Connect`.
- Ohne SimonK antworten `cmd_DeviceEraseAll` und alle SimonK-Zweige wie in C ohne `USE_SERIAL_4WAY_SK_BOOTLOADER`; `cmd_InterfaceSetMode` prüft dann andere Grenzen.
- `// C-FIX(F-091)`: Schreiben in unbekannter Betriebsart liefert `ACK_I_INVALID_CMD`.
- Beide Leuchten des Originals sind dieselbe (`LED1` ist nie definiert): `line.led` an nach dem Rahmenanfang, noch einmal an vor der Ausführung, aus vor der Antwort, noch einmal aus danach.
- Beim Neustart eines Reglers (`cmd_DeviceReset`, Adresse 1) liegt die Leitung 300 ms tief: `millis()` einmal davor, dann in jedem Durchlauf.
- Antwort mit `port.write_all` in Stücken; Prüfsumme CRC-16/XMODEM über Rahmenanfang bis Status, hohes Byte zuerst.
- Kein Zustand darf hängen bleiben oder abbrechen: keine Indexzugriffe ausserhalb, kein Überlauf.

## Tests
Beide Seiten mit gleichem `Bench::new(start, escs, &eingabe)`: C `c.run()`, Rust `Interface::default().process(&mut b.host, &mut b.line, n, with_simonk)`, dann `b.assert_same(&c.bench)`. Nach der Eingabe schickt `Host` von selbst den Befehl zum Verlassen.
- Jeder Befehl 0x30 bis 0x40 und einige unbekannte, in jeder Betriebsart, vor und nach dem Verbinden, `with_simonk` ja und nein. Ausnahme F-091 nur in Rust
- Verbinden mit Kennung 0xE8B2, 0x930A, 0x1F06, 0x1234 (unbekannt), SimonK 0x930A, ohne Regler; Regler 0 bis 3 und ein zu grosser
- Löschen, Schreiben, Vergleichen und Zurücklesen von 1024 Bytes in Blöcken zu 256 und 128
- Rahmen mit falscher Prüfsumme, Müll und einzelnen 0x2F davor
- Störungen der Regler (`Fault`) bei jeder Anfrage
- Neustart eines Reglers mit Adresse 0 und 1
- Zwei Sitzungen hintereinander mit derselben `Interface` gegen zweimal `c.run()`
- 100 zufällige Abläufe aus 15 Befehlen über 4 Regler verschiedener Art mit zufälligen Störungen

## Nicht im Umfang
- MSP-Befehl zum Einstieg, Motorpins

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
