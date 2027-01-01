+++
id = "T-1668"
title = "ExpressLRS: Suche, Verbindung und Verlust"
status = "done"
layer = "core"
depends = ["T-1660", "T-1662"]
requirements = ["REQ-ELRS-001"]
targets = []
paths = ["crates/bf-elrs/src/connection.rs", "crates/bf-elrs/tests/connection.rs"]
context = [
  "crates/bf-elrs/src/lib.rs:255-345",
  "crates/bf-elrs/src/lib.rs:221-255",
  "crates/bf-elrs/src/lib.rs:198-216",
  "ref/betaflight/src/main/rx/expresslrs.c:305-319",
  "ref/betaflight/src/main/rx/expresslrs.c:331-375",
  "ref/betaflight/src/main/rx/expresslrs.c:591-617",
  "ref/betaflight/src/main/rx/expresslrs.c:635-651",
  "ref/betaflight/src/main/rx/expresslrs.c:653-713",
  "ref/betaflight/src/main/rx/expresslrs.c:955-973",
  "ref/betaflight/src/main/rx/expresslrs.c:1063-1080",
  "ref/betaflight/src/main/rx/expresslrs.c:1093-1198",
  "ref/betaflight/src/main/rx/expresslrs.c:1220-1230",
  "ref/betaflight/src/main/rx/expresslrs.c:1244-1267",
  "ref/betaflight/src/main/rx/expresslrs.c:1296-1300",
  "crates/bf-elrs/tests/common/mod.rs:270-315",
]

[[test]]
id = "T-1668-1"
level = "host"
command = 'cargo test -p bf-elrs --test connection'
measure = 'Jeder Durchgang der Hauptschleife in 30 Funkstrecken gegen das C-Original, dazu Start und Koppeln'
expect = 'gleich'
verifies = ["REQ-ELRS-001"]
+++

# ExpressLRS: Suche, Verbindung und Verlust

## Ziel
Der Teil in der Hauptschleife: starten, Betriebsarten durchsuchen, Verbindung feststellen und verlieren, Messwerte melden.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl<H: Hardware> Link<H> {
    /// Einmal nach dem Start des Bausteins. C: expressLrsSpiInit ab dem Kopplungszustand
    pub fn init(&mut self);
    /// Hauptschleife, mindestens alle 10 ms. `ready`: Das System ist hochgefahren (C: SYSTEM_STATE_READY).
    /// C: expressLrsDataReceived
    pub fn poll(&mut self, ready: bool) -> Poll;
    /// Beim nächsten `poll` koppeln. C: rxSpiBind
    pub fn bind(&mut self);
    /// C: expressLrsStop
    pub fn stop(&mut self);
    /// Betriebsart für die Anzeige. C: Argument von rxSetRfMode
    pub fn mode(&self) -> u8;
    /// C: OtaUpdateCrcInitFromUid
    pub fn update_crc_init(&mut self);
}
```

## Vorgaben
- `init` in dieser Reihenfolge: Kennung aus `cfg.UID` oder Koppeln mit `[0, 1, 2, 3, 4, 5]`, wenn alle sechs Bytes 0 sind; Startwert der Prüfsumme; `phase.reset()`; Timer mit dem eingestellten Abstand einrichten (`timer.set_interval(20000)`, `hw.timer_setup`), dann anhalten; Prüfsummentabelle; `initializeReceiver`. `Sender`, `Receiver` und `tlm_denom` haben ihre Anfangswerte schon.
- Timer anhalten heisst immer `self.timer.stop()` und `self.hw.timer_stop()`.
- `initializeReceiver` nimmt `cfg.rateIndex`; Werte über 5 kommen von `rate`-Einstellungen für andere Bänder und werden zu 5 (C läse hinter der Tabelle).
- Die Frequenzkorrektur (`freqOffset`) ist beim SX1280 immer 0 und entfällt. `domainIsTeam24` ist immer wahr. `cfg.domain == 1` heisst CE2400, dann nach dem Einrichten 10 dBm.
- `Setup::iq_inverted` ist `binding || uid[5] & 1 != 0`. `sync_word` ist die Saat aus `base::seed`.
- `cycle_ms`: Rechnung in `u32`, dann 16 Bit wie in C.
- Zeitvergleiche: `now.wrapping_sub(then) > …` in `u32`; das Alter des letzten Pakets mit Vorzeichen, unter 0 gilt 0.
- `minLqForChaos` mit 80 Frequenzen.
- `Poll::report`: C ruft die `set…`-Funktionen auf; entsteht in einem Durchgang zweimal ein Satz, zählt der letzte. `power: None` mit 0, -130, -30, 0, wenn C die `…Direct`-Fassungen für „keine Verbindung" aufruft.
- `Poll::packet` ist `received`, danach gelöscht. Leuchte, Knopf, `DEBUG_SET` und die Diagnosezähler (`lostConnectionReason`, `resync…`) entfallen.
- `poll` liest `hw.millis()` einmal nach `initializeReceiver` und dem Koppeln, `initializeReceiver` liest selbst. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
Oben in die Testdatei: `mod common; use common::*;`. `World::new(v4, rate, seed)` ist eine simulierte Funkstrecke mit Sender, Verlusten, Uhrabweichung und Telemetrie, der Empfänger darin ist das C-Original. Ablauf je Schritt:
```rust
let step = w.next();          // nächstes Ereignis, die Uhr steht darauf
let mut r = w.rust();         // Link<Sim> im selben Zustand wie C, hw.events ist leer
let out = w.apply(step);      // derselbe Schritt in C
```
Danach den Schritt in Rust ausführen, falls er zu dieser Aufgabe gehört, und vergleichen: Rückgabe mit `out`, `r.hw.events == out.events`, dann `same(&r, &w.c, "…")` für den ganzen Zustand. Andere Schritte nur in C ausführen. `w.connect()` läuft bis zur Verbindung.
- `Step::Poll`: `let p = r.poll(true)`; `p.packet == out.flag`, `p.save == out.save`, `p.report == out.report`; ist `out.mode` gesetzt, dann `r.mode()` gleich. Beide Versionen, alle sechs Betriebsarten, je 20000 Schritte
- Verluste: `w.tx.on = false` für 6 s, dann wieder ein; `w.tx.rate` wechseln, während verbunden; `w.loss = 600`; `w.jitter = 900`
- `w.tx.set_model(7)` nach der Verbindung: `Connection::Pending` führt zum Verlust, `save` kommt, die Verbindung steht mit neuer Nummer wieder
- Koppeln: `w.c.bind()` und im selben Schritt `w.rust()` (übernimmt `bind_requested`); dann `w.tx.bind = true; w.tx.rate = 5; w.tx.uid = …`
- `init`: für beide Versionen, mit und ohne Kennung, `domain` 0 und 1: `let c = CElrs::new(v4, false); c.set_time(1_000_000); c.start(settings, true)`, in Rust `Link::new(Sim { us: 1_000_000, ms: 1000, ..Default::default() }, version, cfg)` und `init()`; `hw.events` gleich `c.take_log().radio()`, dann `same`
- `poll(false)` schaltet den Empfang nicht ein

## Nicht im Umfang
- Verarbeiten von Paketen (T-1670), Knopf und Leuchte (T-1678), Speichern der Einstellungen

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-elrs --all-targets -- -D warnings` ohne Meldung
