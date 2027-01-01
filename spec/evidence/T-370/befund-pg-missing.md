# Befund T-370: C-Original setzt nach Rust alles zurück (2026-12-29, JHEF405PRO)
- Beobachtet: nach Rust → `c_JHEF405PRO.hex` steht `failsafe_delay` auf 15, das C-Original meldet `config reset: PG_MISSING 540`.
- Ursache: 49 Gruppen haben eine Reset-Funktion, die noch nicht portiert ist (`PgState::Unported`). `eeprom::save` lässt sie weg. Startet Rust mit leerem Konfigurationsbereich, fehlen im Abbild 46 der 91 Gruppen, die C auf diesem Board erwartet. C verwirft dann die ganze Konfiguration.
- Am PC nachgestellt mit `bf-config`: leerer Sektor → 49 Gruppen geschrieben, erste von C vermisste Gruppe ist 540. Abbild des C-Originals als Ausgangslage → 91 Gruppen, keine fehlt.
- Nicht auf dem Board nachgestellt: `dfu_flash.py` verweigert `--mass-erase` auf dem F405.
- Behebung: die 49 Reset-Funktionen portieren. Bis dahin gilt: C → Rust → C ohne vollständiges Löschen erhält die Werte, nach vollständigem Löschen unter Rust nicht.
