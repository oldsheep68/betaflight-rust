+++
id = "T-508"
title = "config.h eines Boards lesen"
status = "done"
layer = "infra"
depends = ["T-500"]
requirements = ["REQ-CFG-005"]
targets = []
paths = ["xtask/src/config_h.rs", "xtask/src/main.rs"]
context = [
  "xtask/src/main.rs",
  "ref/betaflight/src/config/configs/JHEF/JHEF405PRO/config.h",
]

[[test]]
id = "T-508-T1"
level = "host"
command = 'cargo test -p xtask config_h'
measure = 'Fälle nach der Liste unter Vorgaben'
expect = 'alle bestanden'

[[test]]
id = "T-508-T2"
level = "host"
command = 'cargo test -p xtask config_h_all_boards'
measure = 'alle config.h unter ref/betaflight/src/config/configs lesen'
expect = 'jede Datei liefert FC_TARGET_MCU und BOARD_NAME, genau 180 mit STM32F405'
+++

# config.h eines Boards lesen

## Ziel
Die Makros einer Board-Datei liegen als Tabelle Name → Text vor. Das ist die Grundlage für die Boardvorgaben.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// xtask/src/config_h.rs
pub struct Defines(BTreeMap<String, String>);
impl Defines {
    pub fn parse(text: &str) -> Self;
    pub fn get(&self, name: &str) -> Option<&str>;   // Some("") für Makros ohne Wert
    pub fn has(&self, name: &str) -> bool;
}
```

## Vorgaben
- Reihenfolge: `/* … */` entfernen (auch mehrzeilig), Zeilen mit `\` am Ende verbinden, `//` bis Zeilenende entfernen, dann `# define NAME [WERT]` lesen (Leerraum vor und nach `#` erlaubt). Kein `#if` auswerten: die Board-Dateien benutzen es nicht für Werte.
- `/*` innerhalb eines `//`-Kommentars kommt nicht vor; Anführungszeichen mit `//` darin auch nicht.
- Späteres `#define` desselben Namens überschreibt das frühere.
- Danach je Makro höchstens 8 Runden: äussere Klammern entfernen, wenn der ganze Text in **einem** zusammengehörigen Paar steht (`(I2CDEV_3)` → `I2CDEV_3`, aber `(A) | (B)` bleibt); ist der Text der Name eines anderen Makros mit nicht leerem Wert, dessen Wert übernehmen.
- Makros mit Parametern (`#define F(x) …`) ignorieren.
- `mod config_h;` in `main.rs`. Bis T-510 benutzt niemand das Modul: `#[allow(dead_code)]` am `mod` mit Kommentar „bis T-510“.
- Tests: Wert, kein Wert, Tab als Trenner, alle Kommentararten, `TIMER_PIN_MAPPING` über mehrere Zeilen (am JHEF405PRO: Text enthält 8 oder mehr `TIMER_PIN_MAP(`), Verweis auf anderes Makro, Kette A→B→C, Schleife A→B→A ohne Endlosschleife, Klammern, Doppeldefinition.
- `config_h_all_boards` sucht `configs/*/*/config.h` ab dem Projektordner (Muster `find_root` in `gen_pg.rs`). Dateien, die kein gültiges UTF-8 sind, mit `from_utf8_lossy` lesen.

## Nicht im Umfang
- Bedeutung der Makros (T-510)

## Fertig wenn
- Alle Tests bestanden
