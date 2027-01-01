// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/config/config_eeprom.c

use bf_config::eeprom;
use bf_config::pg::Config;

use crate::board::BoardDef;

/// Konfiguration aus einem EEPROM-Abbild laden. Immer zuerst mit den
/// Boardvorgaben beginnen (`Config::with_board`), dann `eeprom::load`:
/// vorhandene Datensätze werden geladen, fehlende Gruppen bekommen
/// die Boardvorgaben. Bei einem Fehler (`eeprom::load` liefert
/// `Err`) wird erneut `Config::with_board` genommen, also wieder
/// die vollständigen Boardvorgaben. Es wird nichts geschrieben.
///
/// Bewusste Abweichung vom C-Original: `fc/init.c:422` setzt bei
/// einer fehlenden Gruppe bzw. ungültiger Kennung alles zurück
/// (`resetEEPROMOnLoadFault`). Hier bleiben vorhandene Gruppen
/// erhalten und nur fehlende Gruppen bekommen Boardvorgaben
/// (D-13 in `spec/architecture.md`).
///
/// C: `src/main/config/config_eeprom.c` (`config_eeprom_load`) und
/// `src/main/fc/init.c` (`init`).
pub fn load_config(image: &[u8], def: &BoardDef) -> Config {
    let mut cfg = Config::with_board(def.defaults);
    if eeprom::load(image, &mut cfg).is_err() {
        cfg = Config::with_board(def.defaults);
    }
    cfg
}
