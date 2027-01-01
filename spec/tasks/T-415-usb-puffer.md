+++
id = "T-415"
title = "USB: Ringpuffer und Sendelogik"
status = "done"
layer = "driver"
depends = ["T-345", "T-400"]
requirements = ["REQ-USB-001"]
targets = []
paths = ["crates/bf-hal-stm32/src/usb_ring.rs", "crates/bf-hal-stm32/src/lib.rs", "crates/bf-hal-stm32/tests/usb_ring.rs"]
context = [
  "crates/bf-hal-stm32/src/lib.rs",
  "crates/bf-hal-api/src/serial.rs",
  "crates/bf-hal-api/src/clock.rs:1-25",
  "ref/betaflight/src/platform/STM32/serial_usb_vcp.c:98-154",
]

[[test]]
id = "T-415-T1"
level = "host"
command = 'cargo test -p bf-hal-stm32 --test usb_ring'
measure = 'Fälle nach der Tabelle unter Vorgaben'
expect = 'alle bestanden'

[[test]]
id = "T-415-T2"
level = "host"
command = 'cargo clippy -p bf-hal-stm32 --release --target thumbv7em-none-eabihf --features stm32f411 -- -D warnings'
measure = 'Übersetzung für den Chip'
expect = 'Exitcode 0'
+++

# USB: Ringpuffer und Sendelogik

## Ziel
Alles an der USB-Schnittstelle, was ohne Hardware prüfbar ist: Datenaustausch zwischen Interrupt und Hauptschleife, Rückstau und das Verhalten bei einem PC, der nichts abnimmt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. T-420 schliesst die Hardware an.

## Schnittstelle
```rust
// usb_ring.rs, in lib.rs als `pub mod usb_ring;`. Kein unsafe, keine cfg-Zeilen.
pub struct Ring<const N: usize> { /* [AtomicU8; N], head, tail: AtomicU32 */ }   // N ist eine Zweierpotenz
impl<const N: usize> Ring<N> {
    pub const fn new() -> Self;
    pub fn push(&self, data: &[u8]) -> usize;        // so viel wie Platz ist
    pub fn pop(&self) -> Option<u8>;
    pub fn peek(&self, buf: &mut [u8]) -> usize;     // kopieren, nicht entfernen
    pub fn discard(&self, n: usize);                 // höchstens len()
    pub fn len(&self) -> usize; pub fn free(&self) -> usize; pub fn is_empty(&self) -> bool;
}
pub struct Shared { pub rx: Ring<2048>, pub tx: Ring<2048>, /* configured, rx_blocked, tx_idle: AtomicBool */ }
impl Shared { pub const fn new() -> Self; }

/// Der USB-Endpunkt aus Sicht der Puffer.
pub trait CdcPort {
    fn read(&mut self, buf: &mut [u8]) -> usize;     // 0 = nichts da
    fn write(&mut self, data: &[u8]) -> usize;       // 0 = kein Platz
    fn flush(&mut self) -> bool;                     // true = nichts mehr unterwegs
}
/// Aus dem USB-Interrupt.
pub fn pump(sh: &Shared, configured: bool, port: &mut dyn CdcPort);

/// Hauptschleifenseite. `kick` löst den USB-Interrupt aus.
pub struct RingSerial<C: Clock, K: Fn()> { /* … */ }
impl<C: Clock, K: Fn()> RingSerial<C, K> { pub fn new(sh: &'static Shared, clock: C, kick: K) -> Self; }
impl<C: Clock, K: Fn()> Serial for RingSerial<C, K> { /* alle Methoden */ }
```

## Vorgaben
- `head` und `tail` laufen frei über `u32` (`wrapping_add`), Index ist `wert as usize & (N - 1)`. So sind alle `N` Plätze nutzbar. Schreiber: Daten ablegen, dann `head` mit `Release`; Leser: `head` mit `Acquire`.
- **`pump`:**
  1. `configured` merken. Nicht verbunden: `tx` leeren, `tx_idle = true`, zurück.
  2. Empfang: solange `rx.free() > 0`, höchstens `min(64, rx.free())` Byte lesen und ablegen, Ende bei 0. Ist `rx` voll: `rx_blocked = true` und **nicht** lesen. Nie Daten verwerfen; der Endpunkt lässt den PC warten.
  3. Senden: bis 64 Byte mit `peek`, `port.write`, genau die angenommene Zahl mit `discard`. Ende bei 0 oder leerem `tx`.
  4. `tx_idle = port.flush() && tx.is_empty()`; `flush` immer aufrufen.
- **`read`:** Nach dem Entnehmen `rx_blocked` mit `swap(false)` prüfen und bei `true` `kick` aufrufen. Ohne das bliebe der Empfang nach einem vollen Puffer für immer stehen, denn es kommt kein Interrupt mehr.
- **`write`:** nicht verbunden: alles annehmen, verwerfen, `data.len()` zurückgeben. Sonst zuerst `tx_idle = false`, dann `push`, dann `kick`.
- **`write_all`:** nicht verbunden: verwerfen. Sonst `write` wiederholen. Jedes angenommene Byte beginnt die Frist neu. 50 ms ohne Fortschritt (`USB_TIMEOUT`, Zeit aus `clock.millis()`, Differenz mit `wrapping_sub`): Rest verwerfen und den Zustand "steht" merken. Im Zustand "steht" nimmt `write_all` nur, was sofort passt, und verwirft den Rest **ohne zu warten**. Sobald ein Aufruf wieder alles unterbringt, endet der Zustand.
- `is_drained`: nicht verbunden oder (`tx` leer und `tx_idle`). `is_connected`: `configured`.
- Tests: `CdcPort` als Attrappe mit einstellbarer Annahmemenge; `Clock` als Attrappe, die bei jedem `millis()`-Aufruf um 1 weiterzählt; `kick` als Closure, die einen Zähler erhöht oder `pump` aufruft. `Shared` je Test mit `Box::leak`.

| Fall | Erwartung |
|---|---|
| Ring füllen: 2048 Byte passen, das 2049. nicht; leeren; Reihenfolge | gleich |
| 1 000 000 Byte in zufälligen Stücken von 1 bis 512 durch einen Ring | jedes Byte richtig |
| `head` nahe `u32::MAX` (Hilfsfunktion `with_start(u32)`, nur für Tests, `#[doc(hidden)]`) | Umlauf ohne Fehler |
| `rx` voll, Port hat noch 100 Byte | nichts gelesen, nichts verloren; nach einem `read` genau ein `kick`; nach `pump` kommt der Rest |
| `rx` hat 10 Plätze frei | `port.read` bekommt einen Puffer von höchstens 10 |
| Port nimmt nur 7 Byte je Aufruf | alles kommt in richtiger Reihenfolge an |
| `write_all` mit 5000 Byte, `kick` ruft `pump` | alle 5000 kommen an |
| `write_all` mit 5000 Byte, Port nimmt nichts | kehrt nach 50 bis 60 ms zurück |
| danach nochmals `write_all` mit 5000 Byte | höchstens 3 ms |
| danach nimmt der Port wieder an | neue Daten kommen vollständig an |
| Uhr startet bei `u32::MAX - 10` | Frist unverändert 50 ms |
| nicht verbunden | `write` gibt `len` zurück, `is_drained` ist `true`, nichts wird aufgehoben |
| Verbindung bricht bei vollem `tx` ab | `is_drained` wird `true`; nach neuer Verbindung kommen keine alten Daten |
| `tx` leer, aber `flush` gibt `false` | `is_drained` ist `false` |

## Nicht im Umfang
- USB-Hardware (T-420)

## Fertig wenn
- Alle Tests bestanden
