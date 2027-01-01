+++
id = "T-1572"
title = "OSD-Menü: öffnen, blättern, zeichnen, verlassen"
status = "done"
layer = "core"
depends = ["T-1570"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/engine.rs", "crates/bf-cms/tests/engine.rs"]
context = [
  "ref/betaflight/src/main/cms/cms.c:226-244",
  "ref/betaflight/src/main/cms/cms.c:246-250",
  "ref/betaflight/src/main/cms/cms.c:264-276",
  "ref/betaflight/src/main/cms/cms.c:629-635",
  "ref/betaflight/src/main/cms/cms.c:637-663",
  "ref/betaflight/src/main/cms/cms.c:711-830",
  "ref/betaflight/src/main/cms/cms.c:852-884",
  "ref/betaflight/src/main/cms/cms.c:894-945",
  "ref/betaflight/src/main/cms/cms.c:991-1046",
  "ref/betaflight/src/main/cms/cms.c:1058-1152",
  "crates/bf-cms/src/menu.rs:29-38",
  "crates/bf-cms/src/menu.rs:42-49",
  "crates/bf-cms/src/menu.rs:51-59",
  "crates/bf-cms/src/menu.rs:68-79",
  "crates/bf-cms/src/menu.rs:98-126",
  "crates/bf-cms/src/menu.rs:211-226",
  "crates/bf-cms/src/menu.rs:331-348",
  "crates/bf-cms/src/engine.rs:1-55",
  "crates/bf-cms/src/row.rs:1-160~",
  "crates/bf-cms/src/menus/save_exit.rs:23-25",
  "crates/bf-cms/tests/common/mod.rs:149-165",
  "crates/bf-cms/tests/common/mod.rs:169-169",
  "crates/bf-cms/tests/common/mod.rs:261-269",
  "crates/bf-cms/tests/common/mod.rs:309-316",
]

[[test]]
id = "T-1572-1"
level = "host"
command = 'cargo test -p bf-cms --test engine'
measure = 'Bildschirm nach jedem Schritt, Pause je Taste, Benutzer des Bildschirms, Sperre gegen C'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: öffnen, blättern, zeichnen, verlassen

## Ziel
Der Kern des Menüs: welche Seite und Zeile, was gezeichnet wird, was eine Taste tut.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
Wie in `crates/bf-cms/src/engine.rs` vorgegeben; Namen und Signaturen bleiben, `Nav` bekommt private Felder. `T-1574` benutzt `Cms` aus `keys.rs`.

## Vorgaben
- `Nav` hält: offen, Nummer des Bildschirms (C `cmsCurrentDevice`, −1 am Anfang), Ort {Menü, Seite `u8`, Zeile `i8`}, Stapel aus 10 Orten, Seitenzahl, letzte Zeile der Seite, `[Row; 31]`, `Layout`, `Edit`, `saveMenuInhibited`, Zeit der letzten Abfrage, `cleared`, zuletzt gezeichnete Zeigerzeile (−1 nach dem Löschen, C `pDisplay->cursorRow`), Pfeile noch zu zeichnen. `Default` und `Debug` bleiben.
- Je Aufruf ein `Ctx` aus `env.config`, `self.state`, `env.info`, `env.ask`. Zeilen sind nur die mit `shown` erfüllt oder leer; die Zeile Nummer n eines Menüs ist die n-te davon. C zählt genauso, weil dort `#ifdef` die anderen entfernt.
- Meldet eine Funktion des Menüs `ctx.cleared`, gilt der Bildschirm als gelöscht: `cleared = true`, Zeigerzeile −1, wie nach `cmsPageSelect`.
- `ctx.no_save` vor `on_enter` löschen, danach in `Nav` merken; `cmsMenuBack` und `cmsMenuChange` löschen es wie C. Ist es gesetzt, geht `Key::SaveMenu` wie in C an die Zeile unter dem Zeiger und wirkt dort wie jede Taste ausser Rechts.
- Rückgaben: `Flow::Back` aus `on_enter`, `on_update`, `Kind::Call` → zurück wie `cmsMenuBack`; aus `on_exit` → Menü bleibt offen. `Flow::Open(m)` → wie `cmsMenuChange`, `Flow::Exit(e)` → wie `cmsMenuExit`. `on_enter` mit `Open`: das neue Menü öffnen, das erste liegt auf dem Stapel; danach nichts weiter.
- `on_exit(ctx, back)`: `back` ist wahr, wenn die Zeile unter dem Zeiger `Kind::Back` ist, beim Verlassen mit Speichern falsch.
- Menüs vergleicht man mit `core::ptr::eq`. Hauptmenü `menus::main::MENU`, Schnellmenü `menus::quick::MENU` bei `OsdConfig::osd_use_quick_menu != 0`, Speichern `menus::save_exit::choose(ctx)`.
- `open_at`: wie `open`, aber mit dem übergebenen Menü und leerem Stapel, ohne `on_enter` von Haupt- oder Schnellmenü.
- `cmsMenuExit` mit Neustart: Bildschirm löschen, `REBOOTING...` in Spalte 5, Zeile 3, `redraw`, `ask.reboot = true`. `cmsTraverseGlobalExit` tut nichts und entfällt. Speichern: `on_exit` des offenen Menüs, bei `PopupSave…` dann des Stapels von oben nach unten, Rückgaben ohne Wirkung, dann `ask.save = true`.
- Sperre: `ask.block_arming = Some(true)` beim Öffnen, `Some(false)` beim Verlassen. `ask.osd_resume = true`, wo C `resumeRefreshAt = 0` setzt. Hintergrund aus `OsdConfig::cms_background_type`.
- Pfeile bleiben vorgemerkt, bis alle Zeilen gezeichnet sind: `C-FIX(F-101)`. Zeichen für `symbols()`: 0x75 oben, 0x76 unten (`SYM_ARROW_SMALL_UP`, `SYM_ARROW_SMALL_DOWN`, in drivers/osd_symbols.h nachsehen), sonst `^` und `v`. `put` zählt nicht zum Platz.
- `room` als `u32` mit `saturating_sub`; unter 30 abbrechen, der Rest folgt im nächsten Durchlauf. C prüft zweimal vor den Zeilen und nach jeder Ausgabe.
- `now_us.wrapping_sub(letzte) > 100_000` für laufende Werte: `C-FIX(F-099)`.
- Der Zeiger darf wie in C hinter die Seite rutschen, wenn eine Seite nur Überschriften und Texte hat; die Zeile kommt dann aus dem Menü hinter der Seite. Hinter dem Menüende bleibt er auf der letzten Zeile. Kein Zugriff ohne Prüfung.
- Weiss `Kind::Submenu` oder `Kind::Exit` eine andere Taste als `Key::Right`, geschieht nichts und die Pause ist 250. `Kind::Back` geht bei jeder Taste zurück.
- Mit `Edit::on` gehen Auf und Ab an die Zeile statt an den Zeiger.

## Tests
Echte Menüs in Rust entstehen erst später. Darum hier eigene Tabellen im Test, die C-Menüs nachbilden, und `Bench::open(&TABELLE, "symbol")`:
- `cms_menu_imu.c:cmsx_menuPid` mit den Werten direkt aus der Konfiguration (`PidProfiles::pid_0_P` …): `simplified_pids_mode` 0, 1 und 2; je 3000 Tasten Auf, Ab, Links, Rechts auf 30 x 16, 53 x 20, 21 x 8, 13 x 9. C ändert Kopien und schreibt beim Verlassen, darum hier nur Bildschirm und Pause vergleichen (`press` vergleicht auch die Einstellungen: für diesen Test `handle` und `cmsHandleKey` selbst aufrufen)
- `cmsx_menuFirmware` (viele Zeilen ohne Zeiger, auf 21 x 8 rutscht er hinter die Seite) mit `Kind::Str`
- Untermenü bis 10 Ebenen, Zurück an jeder Stelle, Verlassen auf allen vier Wegen: eigene Tabellen ohne C, feste Erwartung; `on_exit`-Aufrufe zählen
- kleiner Puffer: `screen.room` und `fc.write("bf_screen_room", …)` 40, 60, 100: am Ende steht dasselbe Bild samt Pfeilen
- zwei Bildschirme: `Key::Menu` im offenen Menü wechselt, gibt den ersten frei und behält die Zeile, feste Erwartung

## Nicht im Umfang
- Knüppel, Wiederholung, `update` (T-1574); die Menüs selbst

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
