+++
id = "T-130"
title = "Formatierte Ausgabe"
status = "done"
layer = "core"
depends = ["T-120"]
requirements = ["REQ-CLI-001"]
targets = []
paths = ["crates/bf-common/src/printf.rs", "crates/bf-common/tests/printf.rs"]
context = [
  "ref/betaflight/src/main/common/printf.c:30-178",
  "ref/betaflight/src/main/common/printf.h:20-116",
]

[[test]]
id = "T-130-T1"
level = "host"
command = 'cargo test -p bf-common --test printf'
measure = 'Tabelle mit mindestens 40 Fällen aus Format, Wert und erwartetem Text'
expect = 'alle Fälle zeichengleich'
verifies = ["REQ-CLI-001"]
+++

# Formatierte Ausgabe

## Ziel
Texte der CLI entstehen wie in C, einschliesslich der Eigenheiten von `tfp_printf`.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub enum Arg<'a> { I(i32), U(u32), C(u8), S(&'a str) }
/// Unterstützt %d %u %x %X %c %s %%, Breite und Nullauffüllung wie tfp_format.
pub fn format(put: &mut dyn FnMut(u8), fmt: &str, args: &[Arg]);
#[macro_export] macro_rules! bf_printf { /* bf_printf!(put, "fmt", I(1), S("x")) */ }
```

## Vorgaben
- Verhalten aus `tfp_format` ablesen, nicht aus der C-Norm annehmen. Insbesondere Breite bei negativen Zahlen und `%s`.
- Zu wenig Argumente oder falscher Typ: nichts ausgeben, kein Panic.
- Erwartungswerte der Tabelle durch ein kleines C-Programm mit `printf.c` erzeugen und als Kommentar den Aufruf festhalten.

## Nicht im Umfang
- Fliesskomma; das C-Original gibt es über ftoa aus

## Fertig wenn
- Test bestanden
