// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der Spektrum-Videosender-Steuerung (`SpektrumVtx`) mit dem C-Original
//! (`spektrumVtxControl`, src/main/io/spektrum_vtx_control.c).
//!
//! C-Seite: Empfänger SRXL nach `tests/common/srxl.rs`; das Steuerwort geht über
//! `spektrumHandleVtxControl` ein, dann läuft `spektrumVtxControl`. Verglichen werden
//! die Einstellungen (Parametergruppe `vtxSettingsConfig`, 12 Byte), ob sich etwas
//! geändert hat, und bei Tramp der Pit-Modus (`vtx_tramp.c:trampConfPitMode`).
//! SmartAudio liefert in C ohne Geräteversion keinen Status; der Pit-Modus bleibt
//! dort ungesetzt, das Rust-Testgerät meldet dann ebenfalls keinen.
mod common;

use bf_config::gen_pg::{VtxSettingsConfig, VtxTableConfig};
use bf_config::view::PgView;
use bf_hal_api::serial::Serial;
use bf_io::vtx::spektrum::SpektrumVtx;
use bf_io::vtx::table::VtxTable;
use bf_io::vtx::{VtxDevice, VtxInput};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;

use common::srxl::{CSrxl, SRXL};
use common::vtx_table;

/// Testgerät, das den Pit-Modus merkt. `status` liefert ihn in Bit 0 wie C;
/// `has_status = false` bildet ein Gerät ohne Status ab (SmartAudio ohne Version).
struct TestDevice {
    kind: u8,
    pit: u8,
    pit_calls: u32,
    has_status: bool,
}

impl VtxDevice for TestDevice {
    fn kind(&self) -> u8 {
        self.kind
    }
    fn is_ready(&self) -> bool {
        true
    }
    fn process(&mut self, _input: &VtxInput, _port: &mut dyn Serial) {}
    fn set_band_and_channel(&mut self, _table: &VtxTable, _band: u8, _channel: u8) {}
    fn set_power_by_index(&mut self, _table: &VtxTable, _index: u8) {}
    fn set_pit_mode(&mut self, on: u8) {
        self.pit = on;
        self.pit_calls += 1;
    }
    fn set_frequency(&mut self, _freq: u16) {}
    fn band_and_channel(&self, _table: &VtxTable) -> Option<(u8, u8)> {
        None
    }
    fn power_index(&self, _table: &VtxTable) -> Option<u8> {
        None
    }
    fn frequency(&self, _table: &VtxTable) -> Option<u16> {
        None
    }
    fn status(&self) -> Option<u32> {
        self.has_status.then_some(u32::from(self.pit))
    }
    fn power_levels(&self, _levels: &mut [u16; 8], _powers: &mut [u16; 8]) -> u8 {
        0
    }
}

/// Einstellungen als die 12 Bytes des C-`vtxSettingsConfig_t` (src/main/io/vtx.h:35).
fn settings_bytes(c: &VtxSettingsConfig) -> [u8; 12] {
    let mut b = [0u8; 12];
    b[0] = c.band;
    b[1] = c.channel;
    b[2] = c.power;
    b[3] = c._pad3[0];
    b[4..6].copy_from_slice(&c.freq.to_le_bytes());
    b[6..8].copy_from_slice(&c.pitModeFreq.to_le_bytes());
    b[8] = c.lowPowerDisarm;
    b[9] = c.softserialAlt;
    b[10] = c.vtx_type;
    b[11] = c.vtx_uart as u8;
    b
}

/// Einstellungen aus ihren 12 Bytes.
fn settings_from_bytes(b: &[u8; 12]) -> VtxSettingsConfig {
    VtxSettingsConfig {
        band: b[0],
        channel: b[1],
        power: b[2],
        _pad3: [b[3]],
        freq: u16::from_le_bytes([b[4], b[5]]),
        pitModeFreq: u16::from_le_bytes([b[6], b[7]]),
        lowPowerDisarm: b[8],
        softserialAlt: b[9],
        vtx_type: b[10],
        vtx_uart: b[11] as i8,
    }
}

/// Steuerwort zusammensetzen: Kennung 0xe in den Bits 28..31 und 12..15,
/// Band ab Bit 21, Kanal ab Bit 16, Pit in Bit 4, Region in Bit 3, Leistung in Bit 0..2.
/// C: src/main/io/spektrum_vtx_control.h:22-41
fn control_word(band: u8, channel: u8, power: u8, pit: u8, region: u8) -> u32 {
    0xe000_e000
        | (u32::from(band) << 21)
        | (u32::from(channel) << 16)
        | (u32::from(pit) << 4)
        | (u32::from(region) << 3)
        | u32::from(power)
}

/// Einstellungen der C-Seite lesen.
fn c_settings(c: &CSrxl) -> [u8; 12] {
    c.fc.pg(VtxSettingsConfig::PGN)
        .expect("vtxSettingsConfig PG")
        .try_into()
        .expect("12 Byte")
}

/// C-Seite und Rust-Seite für einen Gerätetyp. Tramp bekommt fünf Leistungsstufen:
/// mit den vier der Testvorlage würde die C-Validierung nach jedem Speichern die
/// Stufe 5 auf 0 setzen (`validateAndFixConfig`, src/main/config/config.c:563),
/// die Rust-Seite aber nicht.
struct Rig {
    c: CSrxl,
    table_cfg: VtxTableConfig,
    spek: SpektrumVtx,
    dev: TestDevice,
    settings: VtxSettingsConfig,
}

fn setup(vtx_type: u8) -> Rig {
    let c = CSrxl::new(SRXL, vtx_type, |cfg| {
        if vtx_type == 4 {
            let t = cfg.get_mut::<VtxTableConfig>();
            t.powerLevels = 5;
            t.powerValues[4] = 600;
        }
    });
    let settings = settings_from_bytes(&c_settings(&c));
    Rig {
        table_cfg: *c.cfg.get::<VtxTableConfig>(),
        c,
        spek: SpektrumVtx::default(),
        dev: TestDevice {
            kind: vtx_type,
            pit: 0,
            pit_calls: 0,
            has_status: vtx_type == 4,
        },
        settings,
    }
}

/// Ein Schritt gegen C: Wort anmelden (oder `None` für keinen Empfang), dann
/// `spektrumVtxControl` laufen lassen und mit Rust vergleichen.
fn step(
    c: &CSrxl,
    spek: &mut SpektrumVtx,
    dev: &mut TestDevice,
    settings: &mut VtxSettingsConfig,
    table: &VtxTable,
    handle: Option<u32>,
    ctx: &str,
) -> bool {
    let before = c_settings(c);
    if let Some(w) = handle {
        // SAFETY: Signatur aus io/spektrum_vtx_control.h.
        unsafe { c.fc.func::<extern "C" fn(u32)>("spektrumHandleVtxControl")(w) };
    }
    c.fc.call("spektrumVtxControl");
    let after = c_settings(c);

    let r_changed = spek.process(handle, Some(dev), table, settings);

    assert_eq!(settings_bytes(settings), after, "{ctx}: Einstellungen");
    assert_eq!(r_changed, before != after, "{ctx}: geändert");
    if dev.kind == 4 {
        let c_pit: u8 = c.fc.read("vtx_tramp.c:trampConfPitMode");
        assert_eq!(dev.pit, c_pit, "{ctx}: Pit-Modus");
    }
    r_changed
}

/// Tramp und SmartAudio: alle 5 Bänder, 8 Kanäle, 8 Leistungen, Pit und Region
/// 0 und 1 in zufälliger Reihenfolge gegen C.
#[test]
fn matches_c() {
    for vtx_type in [4u8, 3] {
        let name = if vtx_type == 4 { "Tramp" } else { "SmartAudio" };
        let mut rng = Rng::new(0x5EED + u32::from(vtx_type));
        let mut rig = setup(vtx_type);
        let table = VtxTable::new(&rig.table_cfg);

        let mut words = Vec::new();
        for band in 0..5u8 {
            for channel in 0..8u8 {
                for power in 0..8u8 {
                    for pit in 0..2u8 {
                        for region in 0..2u8 {
                            words.push(control_word(band, channel, power, pit, region));
                        }
                    }
                }
            }
        }
        for i in (1..words.len()).rev() {
            let j = rng.next_u32() as usize % (i + 1);
            words.swap(i, j);
        }

        let mut expected_pit_calls = 0u32;
        let mut changes = 0u32;
        let total = words.len() as u32;
        for w in words {
            let pit_now = (rng.next_u32() & 1) as u8;
            // C: Gerätestand setzen; SmartAudio bleibt ohne Version, also ohne Status
            if vtx_type == 4 {
                rig.c.vtx(1, 1, 1, pit_now != 0);
            }
            rig.dev.pit = pit_now;
            let word_pit = ((w >> 4) & 1) as u8;

            let ctx = format!("{name} Wort {w:#010x}");
            if step(
                &rig.c,
                &mut rig.spek,
                &mut rig.dev,
                &mut rig.settings,
                &table,
                Some(w),
                &ctx,
            ) {
                changes += 1;
            }
            if vtx_type == 4 {
                // Pit wird genau dann gesetzt, wenn der Status abweicht
                if pit_now != word_pit {
                    expected_pit_calls += 1;
                }
                assert_eq!(rig.dev.pit_calls, expected_pit_calls, "{ctx}: Pit-Aufrufe");
            } else {
                assert_eq!(rig.dev.pit_calls, 0, "{ctx}: kein Status");
            }
        }
        // Nachweise, dass beide Fälle vorkamen: geändert und unverändert
        assert!(changes > 0, "{name}: nie geändert");
        assert!(changes < total, "{name}: immer geändert");
        if vtx_type == 4 {
            assert!(expected_pit_calls > 0, "{name}: nie Pit gesetzt");
        }
    }
}

/// Dasselbe Wort zweimal, Wort ohne Kennung, kein Wort und das Wort 0 gegen C.
#[test]
fn matches_c_edge_cases() {
    for vtx_type in [4u8, 3] {
        let name = if vtx_type == 4 { "Tramp" } else { "SmartAudio" };
        let mut rig = setup(vtx_type);
        let table = VtxTable::new(&rig.table_cfg);
        if vtx_type == 4 {
            rig.c.vtx(1, 1, 1, false);
        }

        let w1 = control_word(2, 3, 5, 1, 0);
        let mut run = |handle: Option<u32>, ctx: &str| {
            step(
                &rig.c,
                &mut rig.spek,
                &mut rig.dev,
                &mut rig.settings,
                &table,
                handle,
                ctx,
            );
        };
        run(Some(w1), &format!("{name} erstes Wort"));
        // Dasselbe Wort noch einmal: beide Seiten ignorieren es
        run(Some(w1), &format!("{name} gleiches Wort"));
        // Wort ohne Kennung: die Frame-Bits sind gelöscht
        let bad = control_word(1, 2, 3, 1, 0) & !0xf000_f000;
        run(Some(bad), &format!("{name} ohne Kennung"));
        // Kein Wort empfangen
        run(None, &format!("{name} kein Wort"));
        // Das Wort 0 hat keine Kennung
        run(Some(0), &format!("{name} Wort 0"));
        // Ein neues Wort wird wieder verarbeitet
        let w2 = control_word(0, 0, 0, 0, 1);
        run(Some(w2), &format!("{name} neues Wort"));
    }
}

/// Einstellungen für die Tests ohne C: Band 2, Kanal 3, Stufe 2, 5771 MHz
/// (Boscam B, Kanal 3 der Testtabelle).
fn base_settings() -> VtxSettingsConfig {
    VtxSettingsConfig {
        band: 2,
        channel: 3,
        power: 2,
        _pad3: [0],
        freq: 5771,
        pitModeFreq: 0,
        lowPowerDisarm: 0,
        softserialAlt: 0,
        vtx_type: 4,
        vtx_uart: 54,
    }
}

/// Testtabelle ohne C-Gegenstück.
fn rust_table_cfg() -> VtxTableConfig {
    let mut cfg = test_config();
    vtx_table(cfg.get_mut::<VtxTableConfig>(), [0; 5], [25, 100, 200, 400]);
    *cfg.get::<VtxTableConfig>()
}

/// Band 5 bis 7 und Kanal 8 bis 15 lassen Band, Kanal und Frequenz unverändert
/// (C-FIX(F-106)); Leistung und Pit-Modus gelten weiter. Ohne C-Gegenstück,
/// weil C dort hinter der Tabelle liest.
#[test]
fn invalid_band_and_channel() {
    let table_cfg = rust_table_cfg();
    let table = VtxTable::new(&table_cfg);

    for band in 5..8u8 {
        let mut spek = SpektrumVtx::default();
        let mut settings = base_settings();
        let mut dev = TestDevice {
            kind: 4,
            pit: 0,
            pit_calls: 0,
            has_status: true,
        };
        // Leistung 6 wird bei Tramp zu Stufe 5, Pit 1 wird gesetzt
        let changed = spek.process(
            Some(control_word(band, 2, 6, 1, 0)),
            Some(&mut dev),
            &table,
            &mut settings,
        );
        assert!(changed, "Band {band}: Leistung und Pit gelten weiter");
        assert_eq!(
            (settings.band, settings.channel, settings.freq),
            (2, 3, 5771),
            "Band {band}: Band, Kanal, Frequenz unverändert"
        );
        assert_eq!(settings.power, 5, "Band {band}: Leistung");
        assert_eq!(dev.pit, 1, "Band {band}: Pit-Modus");

        // Nichts ändert sich: Stufe 4 wird zu 3 wie vorhanden, Pit 0 bleibt 0
        let mut spek = SpektrumVtx::default();
        let mut settings = base_settings();
        settings.power = 3;
        let before = settings_bytes(&settings);
        let mut dev = TestDevice {
            kind: 4,
            pit: 0,
            pit_calls: 0,
            has_status: true,
        };
        let changed = spek.process(
            Some(control_word(band, 2, 4, 0, 0)),
            Some(&mut dev),
            &table,
            &mut settings,
        );
        assert!(!changed, "Band {band}: nichts zu ändern");
        assert_eq!(
            settings_bytes(&settings),
            before,
            "Band {band}: unverändert"
        );
        assert_eq!(dev.pit_calls, 0, "Band {band}: Pit unverändert");
    }

    for channel in 8..16u8 {
        let mut spek = SpektrumVtx::default();
        let mut settings = base_settings();
        let mut dev = TestDevice {
            kind: 4,
            pit: 0,
            pit_calls: 0,
            has_status: true,
        };
        let changed = spek.process(
            Some(control_word(0, channel, 6, 1, 0)),
            Some(&mut dev),
            &table,
            &mut settings,
        );
        assert!(changed, "Kanal {channel}: Leistung und Pit gelten weiter");
        assert_eq!(
            (settings.band, settings.channel, settings.freq),
            (2, 3, 5771),
            "Kanal {channel}: Band, Kanal, Frequenz unverändert"
        );
        assert_eq!(settings.power, 5, "Kanal {channel}: Leistung");
        assert_eq!(dev.pit, 1, "Kanal {channel}: Pit-Modus");
    }
}

/// C-FIX(F-107): bei einem Gerät ohne eigene Tabelle (hier MSP) bleibt die
/// Leistung unverändert; RTC6705 nutzt seine Tabelle. Ohne C-Gegenstück,
/// weil der Shim in `convertSpektrumVtxPowerIndex` nur SmartAudio und Tramp hat.
#[test]
fn power_per_device() {
    let table_cfg = rust_table_cfg();
    let table = VtxTable::new(&table_cfg);

    // MSP mit Leistung 3 bleibt bei 3, Band und Kanal werden trotzdem umgesetzt
    let mut spek = SpektrumVtx::default();
    let mut settings = base_settings();
    settings.power = 3;
    let mut dev = TestDevice {
        kind: 5,
        pit: 0,
        pit_calls: 0,
        has_status: true,
    };
    let changed = spek.process(
        Some(control_word(1, 2, 5, 0, 0)),
        Some(&mut dev),
        &table,
        &mut settings,
    );
    assert!(changed, "MSP: Band und Kanal ändern sich");
    assert_eq!(
        (settings.band, settings.channel),
        (5, 3),
        "MSP: Raceband, Kanal 3"
    );
    assert_eq!(settings.freq, 5732, "MSP: Frequenz aus der Tabelle");
    assert_eq!(settings.power, 3, "MSP: Leistung bleibt");

    // RTC6705: Spektrum-Leistung 6 wird zu Stufe 2
    let mut spek = SpektrumVtx::default();
    let mut settings = base_settings();
    let mut dev = TestDevice {
        kind: 1,
        pit: 0,
        pit_calls: 0,
        has_status: true,
    };
    spek.process(
        Some(control_word(1, 2, 6, 0, 0)),
        Some(&mut dev),
        &table,
        &mut settings,
    );
    assert_eq!(settings.power, 2, "RTC6705: Leistung aus seiner Tabelle");

    // Gerät ohne Tabelle (0, 2, 0xFF): Leistung bleibt
    for kind in [0u8, 2, 0xFF] {
        let mut spek = SpektrumVtx::default();
        let mut settings = base_settings();
        settings.power = 3;
        let mut dev = TestDevice {
            kind,
            pit: 0,
            pit_calls: 0,
            has_status: true,
        };
        spek.process(
            Some(control_word(1, 2, 5, 0, 0)),
            Some(&mut dev),
            &table,
            &mut settings,
        );
        assert_eq!(settings.power, 3, "Gerät {kind}: Leistung bleibt");
    }
}

/// Ohne Videosender ändert sich nichts, das Wort gilt aber als gesehen;
/// ein Gerät ohne Status setzt den Pit-Modus nicht.
#[test]
fn no_device_and_no_status() {
    let table_cfg = rust_table_cfg();
    let table = VtxTable::new(&table_cfg);
    let mut spek = SpektrumVtx::default();
    let mut settings = base_settings();
    let w = control_word(1, 2, 5, 1, 0);

    // Kein Gerät: nichts ändert sich
    let changed = spek.process(Some(w), None, &table, &mut settings);
    assert!(!changed, "ohne Gerät ändert sich nichts");
    assert_eq!(settings_bytes(&settings), settings_bytes(&base_settings()));

    // Dasselbe Wort mit Gerät: es gilt als gesehen und wird ignoriert
    let mut dev = TestDevice {
        kind: 4,
        pit: 0,
        pit_calls: 0,
        has_status: true,
    };
    let changed = spek.process(Some(w), Some(&mut dev), &table, &mut settings);
    assert!(!changed, "das Wort wurde schon ohne Gerät gesehen");
    assert_eq!(settings_bytes(&settings), settings_bytes(&base_settings()));
    assert_eq!(dev.pit_calls, 0);

    // Ein neues Wort wird mit Gerät verarbeitet
    let changed = spek.process(
        Some(control_word(1, 2, 5, 1, 1)),
        Some(&mut dev),
        &table,
        &mut settings,
    );
    assert!(changed, "neues Wort wird verarbeitet");
    assert_eq!((settings.band, settings.channel), (5, 3));

    // Gerät ohne Status (SmartAudio ohne Version): Pit-Modus bleibt ungesetzt
    let mut settings = base_settings();
    let mut dev = TestDevice {
        kind: 3,
        pit: 0,
        pit_calls: 0,
        has_status: false,
    };
    spek.process(
        Some(control_word(0, 0, 0, 1, 0)),
        Some(&mut dev),
        &table,
        &mut settings,
    );
    assert_eq!(dev.pit_calls, 0, "ohne Status kein Pit-Aufruf");
    assert_eq!(dev.pit, 0);
}

/// Gerät, dessen Status ausser Bit 0 auch Bit 1 (gesperrt) meldet.
/// C: `vtxTrampGetStatus` setzt bei Race-Lock `VTX_STATUS_LOCKED`
/// (src/main/io/vtx_tramp.c:616-620).
struct LockedDevice {
    pit: u8,
    calls: u32,
}

impl VtxDevice for LockedDevice {
    fn kind(&self) -> u8 {
        4
    }
    fn is_ready(&self) -> bool {
        true
    }
    fn process(&mut self, _input: &VtxInput, _port: &mut dyn Serial) {}
    fn set_band_and_channel(&mut self, _table: &VtxTable, _band: u8, _channel: u8) {}
    fn set_power_by_index(&mut self, _table: &VtxTable, _index: u8) {}
    fn set_pit_mode(&mut self, on: u8) {
        self.pit = on;
        self.calls += 1;
    }
    fn set_frequency(&mut self, _freq: u16) {}
    fn band_and_channel(&self, _table: &VtxTable) -> Option<(u8, u8)> {
        None
    }
    fn power_index(&self, _table: &VtxTable) -> Option<u8> {
        None
    }
    fn frequency(&self, _table: &VtxTable) -> Option<u16> {
        None
    }
    fn status(&self) -> Option<u32> {
        Some(u32::from(self.pit) | 2)
    }
    fn power_levels(&self, _levels: &mut [u16; 8], _powers: &mut [u16; 8]) -> u8 {
        0
    }
}

/// Der Pit-Vergleich maskiert den Status auf Bit 0; weitere Bits (hier
/// Race-Lock) dürfen keinen Aufruf auslösen. C: `spektrumVtxControl`
/// vergleicht `(status & VTX_STATUS_PIT_MODE) != pitMode`
/// (src/main/io/spektrum_vtx_control.c:214-218). Beweis auf beiden Seiten:
/// Ein Aufruf wäre in C an `trampLastConfPitMode` sichtbar
/// (src/main/io/vtx_tramp.c:522-531), in Rust am Zähler.
#[test]
fn pit_comparison_masks_status_bits() {
    let mut rig = setup(4);
    let table = VtxTable::new(&rig.table_cfg);

    // Wort-Pit so wählen, dass es vom zuletzt an das Gerät gemeldeten Pit
    // abweicht: Dann wäre ein falscher Aufruf in C sichtbar.
    let last: u8 = rig.c.fc.read("vtx_tramp.c:trampLastConfPitMode");
    let word_pit = u8::from(last == 0);

    // C: Gerät meldet Pit gleich word_pit und zusätzlich Race-Lock (Bit 1)
    rig.c.vtx(1, 1, 1, word_pit != 0);
    rig.c.fc.write("vtx_tramp.c:trampCurControlMode", 1u8);
    let mut dev = LockedDevice {
        pit: word_pit,
        calls: 0,
    };

    // Passendes Pit im Wort: maskierter Vergleich ist gleich, kein Aufruf
    let w1 = control_word(0, 0, 0, word_pit, 0);
    let before = c_settings(&rig.c);
    // SAFETY: Signatur aus io/spektrum_vtx_control.h.
    unsafe {
        rig.c
            .fc
            .func::<extern "C" fn(u32)>("spektrumHandleVtxControl")(w1)
    };
    rig.c.fc.call("spektrumVtxControl");
    let after = c_settings(&rig.c);
    let r_changed = rig
        .spek
        .process(Some(w1), Some(&mut dev), &table, &mut rig.settings);

    assert_eq!(settings_bytes(&rig.settings), after, "Einstellungen");
    assert_eq!(r_changed, before != after, "geändert");
    assert_eq!(dev.calls, 0, "Rust: Lock-Bit löst keinen Pit-Aufruf aus");
    assert_eq!(dev.pit, word_pit, "Rust: Pit unverändert");
    let c_last: u8 = rig.c.fc.read("vtx_tramp.c:trampLastConfPitMode");
    assert_eq!(c_last, last, "C: kein Pit-Aufruf bei gesetztem Lock-Bit");
    let c_pit: u8 = rig.c.fc.read("vtx_tramp.c:trampConfPitMode");
    assert_eq!(c_pit, word_pit, "C: Pit unverändert");

    // Gegenprobe mit abweichendem Pit: beide Seiten setzen es
    let w2 = control_word(0, 0, 1, 1 - word_pit, 0);
    // SAFETY: Signatur aus io/spektrum_vtx_control.h.
    unsafe {
        rig.c
            .fc
            .func::<extern "C" fn(u32)>("spektrumHandleVtxControl")(w2)
    };
    rig.c.fc.call("spektrumVtxControl");
    let after2 = c_settings(&rig.c);
    rig.spek
        .process(Some(w2), Some(&mut dev), &table, &mut rig.settings);

    assert_eq!(settings_bytes(&rig.settings), after2, "Einstellungen");
    assert_eq!(dev.calls, 1, "Rust: abweichendes Pit wird gesetzt");
    assert_eq!(dev.pit, 1 - word_pit, "Rust: Pit gesetzt");
    let c_pit2: u8 = rig.c.fc.read("vtx_tramp.c:trampConfPitMode");
    assert_eq!(c_pit2, 1 - word_pit, "C: Pit gesetzt");
}

/// Ein Wort ohne Kennung überschreibt den Vergleichswert nicht: Das vorige
/// gültige Wort gilt weiterhin als gesehen. C: Die Rahmenprüfung steht vor
/// `prevVtxControl` (src/main/io/spektrum_vtx_control.c:159-166), Rust ebenso
/// (crates/bf-io/src/vtx/spektrum.rs:82-89).
#[test]
fn invalid_word_keeps_previous_word() {
    let mut rig = setup(4);
    let table = VtxTable::new(&rig.table_cfg);
    rig.c.vtx(1, 1, 1, false);

    let w1 = control_word(2, 3, 5, 1, 0);
    step(
        &rig.c,
        &mut rig.spek,
        &mut rig.dev,
        &mut rig.settings,
        &table,
        Some(w1),
        "erstes Wort",
    );
    let pit_calls = rig.dev.pit_calls;

    // Wort ohne Kennung: beide Seiten brechen an der Rahmenprüfung ab
    let bad = control_word(1, 2, 3, 0, 0) & !0xf000_f000;
    step(
        &rig.c,
        &mut rig.spek,
        &mut rig.dev,
        &mut rig.settings,
        &table,
        Some(bad),
        "ohne Kennung",
    );

    // Dasselbe gültige Wort danach: beide Seiten ignorieren es weiterhin
    let before = settings_bytes(&rig.settings);
    let changed = step(
        &rig.c,
        &mut rig.spek,
        &mut rig.dev,
        &mut rig.settings,
        &table,
        Some(w1),
        "gleiches Wort nach ungültigem",
    );
    assert!(!changed, "das Wort gilt weiter als gesehen");
    assert_eq!(
        settings_bytes(&rig.settings),
        before,
        "Einstellungen unverändert"
    );
    assert_eq!(rig.dev.pit_calls, pit_calls, "kein Pit-Aufruf");

    // Ein neues Wort wird wieder verarbeitet
    step(
        &rig.c,
        &mut rig.spek,
        &mut rig.dev,
        &mut rig.settings,
        &table,
        Some(control_word(0, 0, 0, 0, 1)),
        "neues Wort",
    );
}

/// C klemmt beim Speichern auf die Tabellengrenzen: `saveConfigAndNotify()`
/// lässt `validateAndFixConfig()` laufen, das eine Leistung über `powerLevels`
/// auf 0 setzt (src/main/config/config.c:563-564). `SpektrumVtx::process`
/// schreibt wie `spektrumVtxControl` den ungeklemmten Wert und meldet die
/// Änderung; das Klemmen gehört nach der Schnittstelle von T-1621 zum
/// Speicherpfad des Aufrufers. Dort fehlt die VTX-Prüfung in `bf-config`
/// (`validate_all`) bisher — ausserhalb der Paths dieser Prüfung, hier nur
/// gegen C nachgewiesen.
#[test]
fn c_save_validation_clamps_power() {
    // Tramp mit der Standardtabelle: vier Leistungsstufen
    let c = CSrxl::new(SRXL, 4, |_| {});
    let table_cfg = *c.cfg.get::<VtxTableConfig>();
    let table = VtxTable::new(&table_cfg);
    let mut spek = SpektrumVtx::default();
    let mut settings = settings_from_bytes(&c_settings(&c));
    let mut dev = TestDevice {
        kind: 4,
        pit: 0,
        pit_calls: 0,
        has_status: true,
    };

    // Spektrum-Leistung 6 wird bei Tramp zu Stufe 5, über den vier Stufen
    // der Tabelle. Band und Kanal so wählen, dass sie sich sicher ändern
    // und C damit speichert.
    let initial = c_settings(&c);
    let (w, band, channel) = if (initial[0], initial[1]) == (5, 3) {
        (control_word(0, 0, 6, 0, 0), 4u8, 1u8) // FatShark, Kanal 1
    } else {
        (control_word(1, 2, 6, 0, 0), 5u8, 3u8) // Raceband, Kanal 3
    };

    let before = c_settings(&c);
    // SAFETY: Signatur aus io/spektrum_vtx_control.h.
    unsafe { c.fc.func::<extern "C" fn(u32)>("spektrumHandleVtxControl")(w) };
    c.fc.call("spektrumVtxControl");
    let after = c_settings(&c);

    let r_changed = spek.process(Some(w), Some(&mut dev), &table, &mut settings);

    assert!(
        before != after,
        "C: Band oder Kanal ändern sich, es wird gespeichert"
    );
    assert_eq!((after[0], after[1]), (band, channel), "C: Band und Kanal");
    assert_eq!(
        (settings.band, settings.channel),
        (band, channel),
        "Rust: Band und Kanal"
    );
    assert_eq!(
        u16::from_le_bytes([after[4], after[5]]),
        settings.freq,
        "Frequenz gleich"
    );
    assert_eq!(after[2], 0, "C: Leistung nach dem Speichern auf 0 geklemmt");
    assert_eq!(
        settings.power, 5,
        "Rust: process schreibt den ungeklemmten Wert"
    );
    assert!(r_changed, "Rust: Änderung gemeldet");
}
