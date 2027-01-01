+++
id = "T-1570"
title = "OSD-Menü: Werte einer Zeile zeichnen und ändern"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/row.rs", "crates/bf-cms/tests/row.rs"]
context = [
  "ref/betaflight/src/main/cms/cms.c:254-260",
  "ref/betaflight/src/main/cms/cms.c:288-316",
  "ref/betaflight/src/main/cms/cms.c:342-368",
  "ref/betaflight/src/main/cms/cms.c:371-382",
  "ref/betaflight/src/main/cms/cms.c:384-397",
  "ref/betaflight/src/main/cms/cms.c:399-536",
  "ref/betaflight/src/main/cms/cms.c:593-597",
  "ref/betaflight/src/main/cms/cms.c:599-608",
  "ref/betaflight/src/main/cms/cms.c:665-711",
  "ref/betaflight/src/main/cms/cms.c:945-978",
  "ref/betaflight/src/main/cms/cms.c:1146-1240",
  "crates/bf-cms/src/menu.rs:12-22",
  "crates/bf-cms/src/menu.rs:24-38",
  "crates/bf-cms/src/menu.rs:68-79",
  "crates/bf-cms/src/menu.rs:81-126",
  "crates/bf-cms/src/menu.rs:211-226",
  "crates/bf-cms/src/menu.rs:331-348",
  "crates/bf-cms/src/row.rs:1-96",
  "crates/bf-cms/src/menus/mod.rs:52-55",
  "crates/bf-cms/tests/common/mod.rs:27-39",
  "crates/bf-cms/tests/common/mod.rs:42-59",
]

[[test]]
id = "T-1570-1"
level = "host"
command = 'cargo test -p bf-cms --test row'
measure = 'Zeichen und Rückgabe gegen cmsDrawMenuEntry, Wert nach jeder Taste gegen cmsHandleKey'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: Werte einer Zeile zeichnen und ändern

## Ziel
Eine Menüzeile: ihren Wert auf den Bildschirm schreiben und mit einer Taste ändern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
Wie in `crates/bf-cms/src/row.rs` vorgegeben; Namen, Felder und Signaturen bleiben. Nur die Rümpfe entstehen, dazu private Hilfsfunktionen.

## Vorgaben
- `layout`: C ab `if (pCurrentDisplay->cols < NORMAL_SCREEN_MIN_COLS)` bis vor `cmsMenuChange`; `full_screen` ist `useFullscreen`.
- `draw_value` schreibt nur, wenn `row.value` oder bei einer Auswahl `row.scroll` gesetzt ist, und löscht `row.value` danach wie `CLR_PRINTVALUE`. `y` ist der Parameter `row` in C; bei `layout.small` kommt 1 dazu, bei Untermenü und Aufruf nicht.
- Text und Rückgabe: `write` macht Grossbuchstaben, ersetzt alles ausserhalb 0x20..=0x5F durch ein Leerzeichen und liefert die Länge des Textes, auch wenn er über den Rand geht. Werte schreibt `draw_value` rechtsbündig in ihr Feld; ein längerer Text wird auf die Feldbreite gekürzt.
- `Kind::Call` und `Kind::Submenu`: Text, höchstens 12 Zeichen, dahinter `>`.
- `Kind::Tab`: Name leer, wenn der Wert ausserhalb liegt. Zu lange Namen laufen (`row.scroll`, `row.loops`, `row.shift`).
- `Kind::Visible`: drei Zeichen `X` oder `-`, Bit 11 + Profilnummer − 1 (`OSD_PROFILE_FLAG`); beim Bearbeiten blinkt das gewählte mit `millis % 1000 < 500`.
- `Kind::Float`: Wert mal Faktor als Tausendstel mit zwei Stellen vor dem Punkt, die Zehner als Leerzeichen, wenn 0; siehe `cmsFormatFloat`.
- Zahlen in `change`: `Key::Right` erhöht, wenn der Wert unter `max` liegt, jede andere Taste senkt, wenn er über `min` liegt. Der Wert bleibt an der Grenze stehen: `C-FIX(F-098)`. Bool: `Key::Right` 1, sonst 0. Danach `row.value = true`, bei `REBOOT_REQUIRED` und geändertem Wert `ctx.ask.reboot_required = true`, dann `entry.changed`.
- Andere Arten (Überschrift, Zurück, Untermenü, Aufruf, Verlassen, Text) ändert `change` nicht.
- `skippable`: Überschrift und Text immer; U8, I8, U16, I16, wenn `locked`. Nur diese vier Zahlen, wie in C. Kommentar `C-COMPAT(F-097)`: Zeilen mit `DYNAMIC` überspringt auch C nicht.
- `locked`: Regler aus `active_pid(config)` und `GyroConfig`.
- Feldbreiten: Zahl 5, Bool und Visible 3, Text 12, Auswahl nach Formel in C.

## Tests
Eigene kleine Tabelle mit je einer Zeile jeder Art, die Werte in `config` (z. B. `PidProfiles`, `OsdElementConfig`), dieselbe Zeile in C aus einem echten Menü. C direkt: `fc.func::<extern "C" fn(*mut c_void, *const Entry, u8, bool, *mut u16, *mut [u8; 2]) -> i32>("cms.c:cmsDrawMenuEntry")`; `OSD_Entry` in C ist `{ text: *const c_char, flags: u16, func: *const c_void, data: *mut c_void }` mit `#[repr(C)]`, die Zahlentypen `{ val: *mut T, min: T, max: T, step: T }`, Float dazu `multipler: u16`, Auswahl `{ val: *mut u8, max: u8, names: *const *const c_char }`. Art in C: `OSD_MenuElement` in cms_types.h. Aufteilung in C mit `fc.write("cms.c:smallScreen", …)`, `leftMenuColumn`, `rightMenuColumn`. Marken in C: siehe `IS_PRINTVALUE` in cms_types.h. `Bench` erst ab T-1572 benutzen, hier `Fc::full()` mit `boot(&test_config())`, `call("cmsInit")`, `screen_init`; Zellen mit `fc.screen_cell`.
- je Zahlentyp 5000 zufällige Werte, Grenzen und Schritte, je zehn Tasten; C-Werte aus derselben Rechnung wie die Berichtigung F-098: `min(wert + schritt, max)` in i64
- Zeichnen: alle Arten auf 30 x 16, 53 x 20 und 13 x 9; Auswahl mit 0 bis 30 Zeichen über 200 Durchläufe
- `layout` für 13, 17, 18, 21, 30, 31, 53 Spalten, je mit und ohne `full_screen`, feste Erwartung
- `locked` und `skippable` für alle Marken und Reglerstellungen

## Nicht im Umfang
- Zeiger, Seiten, Überschriften (T-1572)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
