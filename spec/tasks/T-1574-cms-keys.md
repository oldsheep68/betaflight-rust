+++
id = "T-1574"
title = "OSD-Menü: Tasten aus Knüppeln, Wiederholung, Task"
status = "done"
layer = "core"
depends = ["T-1572"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/keys.rs", "crates/bf-cms/tests/keys.rs"]
context = [
  "ref/betaflight/src/main/cms/cms.c:1048-1056",
  "ref/betaflight/src/main/cms/cms.c:1380-1384",
  "ref/betaflight/src/main/cms/cms.c:1386-1395",
  "ref/betaflight/src/main/cms/cms.c:1397-1481",
  "ref/betaflight/src/main/cms/cms.c:1483-1530",
  "crates/bf-cms/src/keys.rs:1-28",
  "crates/bf-cms/src/engine.rs:1-400~",
  "crates/bf-cms/src/menu.rs:232-242",
  "crates/bf-cms/tests/common/mod.rs:149-165",
  "crates/bf-cms/tests/common/mod.rs:169-169",
  "crates/bf-cms/tests/common/mod.rs:255-259",
  "crates/bf-cms/tests/common/mod.rs:348-358",
  "crates/bf-cms/tests/common/mod.rs:455-460",
]

[[test]]
id = "T-1574-1"
level = "host"
command = 'cargo test -p bf-cms --test keys'
measure = 'Bildschirm, offen, Aufträge nach jedem Durchlauf gegen cmsHandler'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: Tasten aus Knüppeln, Wiederholung, Task

## Ziel
Der Task CMS: Knüppelstellungen zu Tasten machen, Pausen einhalten, bei langem Druck schneller werden.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
Wie in `crates/bf-cms/src/keys.rs` vorgegeben; Namen und Signaturen bleiben, `Keys` bekommt private Felder.

## Vorgaben
- `Keys` hält `externKey`, `holdCount` (1), `repeatCount` (1), `repeatBase` (0), `rcDelayMs` (`i16`, 250), `lastCalledMs`, `lastCmsHeartBeatMs`. Diese Anfangswerte braucht ein eigenes `Default`.
- `update` bei `paralyze` oder `sticks_taken`: nichts tun, auch die Zeiten nicht anfassen. Ohne Bildschirm: nichts tun.
- Zeit: C rechnet nach F-099 mit `millis()`. `millis` am Anfang einmal lesen, am Ende noch einmal für `lastCalledMs`, weil eine Taste lange dauern kann. Zeichnen mit dem Wert vom Anfang. Differenzen mit `wrapping_sub`; Heartbeat, wenn mehr als 500 ms vergangen sind. `C-FIX(F-099)`
- `rcDelayMs` ist in C `int16_t`: Differenz abziehen und auf `i16` abschneiden (`as i16`).
- Taste von aussen: einmal verarbeiten, Pause übernehmen, Wiederholung bleibt unverändert.
- `Info::rc` hat die Reihenfolge Roll, Nick, Gier, Gas. `IS_MID` ist `libm::fabsf(x) < 0.5`.
- Öffnen nur ungeschärft und ohne `stick_commands_off`; danach Pause 500.
- Bei jedem Durchlauf im offenen Menü: `begin`, Tasten, zeichnen, Heartbeat, `commit` auf dem Bildschirm, der am Anfang gilt; schliesst die Taste das Menü, trotzdem `commit`.

## Tests
`Bench::step` mit `Bench::sticks`. Einstellung: `osd_use_quick_menu` 0. Die echten Menüs sind noch Platzhalter, darum `Bench::open` mit eigener Tabelle zu `cmsx_menuPersistentStats` aus Zeilen, die `StatsConfig` direkt ändern, und nur den Bildschirm vergleichen, bevor das Menü verlassen wird.
- Rechts 200 Durchläufe halten: Wert und Bildschirm nach jedem Durchlauf gleich (Beschleunigung bis 5 je Durchlauf); ebenso Links, Auf, Ab
- 3000 Durchläufe mit zufälligen Stellungen, je 1 bis 30 Durchläufe gehalten, auch genau ±0,5
- Öffnen: jede Bedingung einzeln verletzt
- `press` während eine Taste wartet, `cmsSetExternKey` in C
- Zeit über den Überlauf von `micros` (4 294 967 296 µs) hinweg: keine Pause bleibt hängen
- Heartbeat: Abstand in Durchläufen, gezählt aus `screen.calls`

## Nicht im Umfang
- wer `Info` füllt und Aufträge ausführt

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
