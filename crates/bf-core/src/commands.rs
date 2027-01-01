// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! CLI-Befehlstabelle der Firmware: `CliCtx`, die `run_…`-Funktionen und
//! `command_table` (C: `cmdTable` in src/main/cli/cli.c:8767) sowie die
//! Batch- und Defaults-Logik (C: `cliBatch`, `cliDefaults`, `cliSave` mit
//! `tryPrepareSave`).

use crate::app::App;
#[cfg(feature = "pilot-diag")]
use crate::app::MotorOrder;
use crate::dataflash::with_flash_store;
use crate::flight::ConfigChange;
use crate::live_status::{show_rc_smoothing, show_status, show_tasks};
use crate::motor_override::{from_external, merge, motor_count, MotorOverride};
use bf_cli::beeper::{cmd_aux, cmd_beacon, cmd_beeper};
use bf_cli::dma_cmd::cmd_dma;
use bf_cli::dump::{cmd_bl, cmd_diff, cmd_dump, cmd_save, cmd_version, Request, VersionInfo};
use bf_cli::flash::{
    cmd_flash_erase, cmd_flash_info, cmd_flash_read, cmd_flash_scan, cmd_flash_write, EraseProgress,
};
use bf_cli::led::{cmd_color, cmd_led, cmd_mode_color};
use bf_cli::mixers::{cmd_mmix, cmd_servo, cmd_smix};
#[cfg(feature = "pilot-diag")]
use bf_cli::print::{print, print_linefeed};
use bf_cli::print::{print_error_line, print_line, Out};
use bf_cli::profiles::{cmd_battery_profile, cmd_profile, cmd_rateprofile, cmd_simplified_tuning};
use bf_cli::ranges::{cmd_adjrange, cmd_rxfail, cmd_rxrange};
use bf_cli::resource::cmd_resource;
use bf_cli::section::{
    atoi, count_error, errorf_line, hash_line, parse_error, printf_line, range_error,
};
use bf_cli::sections::{
    cmd_board_name, cmd_feature, cmd_manufacturer, cmd_map, cmd_mcu_id, cmd_mixer, cmd_signature,
    Board,
};
use bf_cli::serial::cmd_serial;
use bf_cli::set::cmd_set;
use bf_cli::shell::Cmd;
use bf_cli::status::cmd_sensor_hardware;
use bf_cli::timer::cmd_timer;
use bf_cli::value::cmd_get;
use bf_cli::vtx::{cmd_vtx, cmd_vtxtable};
use bf_config::gen_pg::{FeatureConfig, GyroConfig, MotorConfig, PidProfiles};
use bf_config::pg::find;
use bf_config::setup::{self, ResetReason};
use bf_config::simplified;
use bf_config::view::PgView;
use bf_flight::motor_range::is_dshot;
use bf_flight::shared::feature;

/// C: `commandBatchActive` / `commandBatchError` (src/main/cli/cli.c:210).
/// Der Aufrufer (`Port`) besitzt den Zustand, damit er über mehrere
/// Aufrufe von `Port::process` erhalten bleibt.
#[derive(Default)]
pub struct Batch {
    pub active: bool,
    pub error: bool,
}

impl Batch {
    /// C: `resetCommandBatch` (src/main/cli/cli.c:5133).
    fn reset(&mut self) {
        self.active = false;
        self.error = false;
    }
}

/// Hülle um `Out`, die den Text `###ERROR` in der Ausgabe erkennt.
/// C setzt `commandBatchError` in `cliPrintErrorVa`
/// (src/main/cli/cli.c:514), sobald bei aktivem Batch eine Fehlermeldung
/// ausgegeben wird; hier beobachtet die Hülle den Bytestrom.
pub struct ErrorWatch<'a> {
    inner: &'a mut dyn Out,
    window: [u8; 8],
    filled: usize,
    saw_error: bool,
}

impl<'a> ErrorWatch<'a> {
    pub fn new(inner: &'a mut dyn Out) -> Self {
        Self {
            inner,
            window: [0; 8],
            filled: 0,
            saw_error: false,
        }
    }

    /// C: `if (commandBatchActive) { commandBatchError = true; }`
    /// (src/main/cli/cli.c:528): nur bei aktivem Batch wird der
    /// Fehler vermerkt.
    pub fn apply(&self, batch: &mut Batch) {
        if self.saw_error && batch.active {
            batch.error = true;
        }
    }
}

impl Out for ErrorWatch<'_> {
    fn put(&mut self, byte: u8) {
        self.inner.put(byte);
        const MARK: &[u8; 8] = b"###ERROR";
        if self.filled < MARK.len() {
            if let Some(slot) = self.window.get_mut(self.filled) {
                *slot = byte;
            }
            self.filled += 1;
        } else {
            self.window.copy_within(1.., 0);
            if let Some(slot) = self.window.get_mut(MARK.len() - 1) {
                *slot = byte;
            }
        }
        if self.filled == MARK.len() && &self.window == MARK {
            self.saw_error = true;
        }
    }

    fn flush(&mut self) {
        self.inner.flush();
    }
}

/// CLI-Kontext fuer die Befehls-Tabelle: die App, die ausstehende
/// Anfrage (`Request` aus `bf_cli::dump`) und der Batch-Zustand.
pub struct CliCtx<'a> {
    pub app: &'a mut App,
    pub request: Request,
    pub batch: &'a mut Batch,
    /// Laufendes Löschen aus `flash_erase`; der Port besitzt den Zustand
    /// und führt ihn über weitere Aufrufe von `Port::process` fort
    /// (C: Warteschleife in `cliFlashErase`, src/main/cli/cli.c:3368).
    pub erase: &'a mut Option<EraseProgress>,
    /// `now_ms` des Aufrufs von `Port::process`.
    pub now_ms: u32,
}

fn utf8(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes).unwrap_or_default()
}

/// C: `printVersion` (src/main/cli/cli.c:6811) mit den Kennungsdaten.
fn version_info(app: &App) -> VersionInfo<'_> {
    VersionInfo {
        target: app.board.target_name,
        board_id: utf8(&app.board.board_identifier),
        date: utf8(&app.board.build_date),
        time: utf8(&app.board.build_time),
        revision: utf8(&app.board.git_revision),
    }
}

/// C: `getBoardName` / `getManufacturerId` / `getSignature` / `getUid`;
/// die Daten kommen aus dem Boardpaket (`app.board`), nicht aus der
/// Konfiguration.
fn cli_board(app: &App) -> Board<'_> {
    let board = &app.board;
    Board {
        name: board.board_name,
        manufacturer: board.manufacturer_id,
        // C: `signatureIsSet()`
        signature: board
            .signature
            .iter()
            .any(|b| *b != 0)
            .then_some(board.signature),
        uid: board.uid,
    }
}

/// C: `strcasestr` (GNU): Teilstring-Suche ohne Gross-/Kleinschreibung.
fn contains_case_insensitive(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let hay = haystack.as_bytes();
    let ndl = needle.as_bytes();
    for start in 0..=(hay.len() - needle.len()) {
        if let Some(window) = hay.get(start..start + needle.len()) {
            if window
                .iter()
                .zip(ndl.iter())
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
            {
                return true;
            }
        }
    }
    false
}

/// C: `cliPrintCommandBatchWarning` (src/main/cli/cli.c:5125).
fn batch_warning(out: &mut dyn Out, name: &str, warning: Option<&str>) {
    print_error_line(
        out,
        name,
        "ERRORS WERE DETECTED - PLEASE REVIEW BEFORE CONTINUING",
    );
    if let Some(text) = warning {
        print_error_line(out, name, text);
    }
}

/// C: `tryPrepareSave` (src/main/cli/cli.c:5183) mit `prepareSave`
/// (src/main/cli/cli.c:5160): bei aktivem Batch mit Fehler wird nicht
/// gespeichert; die Warnung wird gedruckt und der Batch zurueckgesetzt.
fn try_prepare_save(batch: &mut Batch, out: &mut dyn Out, name: &str) -> bool {
    if batch.active && batch.error {
        batch_warning(out, name, Some("PLEASE FIX ERRORS THEN 'SAVE'"));
        batch.reset();
        return false;
    }
    true
}

/// C: `cliAdjustmentRange` (src/main/cli/cli.c:1935).
fn run_adjrange(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_adjrange(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliAux` (src/main/cli/cli.c:1370).
fn run_aux(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_aux(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliBatch` (src/main/cli/cli.c:5139). Wie `strncasecmp` mit
/// fester Laenge: die ersten 5 bzw. 3 Zeichen muessen passen, ein
/// Rest darf folgen.
fn run_batch(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    if args
        .get(..5)
        .is_some_and(|start| start.eq_ignore_ascii_case("start"))
    {
        if !ctx.batch.active {
            ctx.batch.active = true;
            ctx.batch.error = false;
        }
        print_line(out, "Command batch started");
    } else if args
        .get(..3)
        .is_some_and(|end| end.eq_ignore_ascii_case("end"))
    {
        if ctx.batch.active && ctx.batch.error {
            batch_warning(out, name, None);
        } else {
            print_line(out, "Command batch ended");
        }
        ctx.batch.reset();
    } else {
        print_error_line(out, name, "Invalid option");
    }
}

/// C: `cliBeacon` (src/main/cli/cli.c:4335).
fn run_beacon(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_beacon(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliBeeper` (src/main/cli/cli.c:4341).
fn run_beeper(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_beeper(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliBootloader` (src/main/cli/cli.c:4466).
fn run_bl(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, args: &str) {
    ctx.request = cmd_bl(out, args);
}

/// C: `cliBoardName` (src/main/cli/cli.c:4015).
fn run_board_name(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    let board = cli_board(ctx.app);
    cmd_board_name(&board, out, name, args);
}

/// C: `cliColor` (src/main/cli/cli.c:2284).
fn run_color(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_color(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliDefaults` (src/main/cli/cli.c:5216). `nosave` unterlässt das
/// Speichern, `group_id <n>` setzt nur diese eine Gruppe zurueck; der
/// Grund (`configResetReason`) bleibt dann stehen. Ein laufender Batch
/// bleibt aktiv, nur sein Fehlerzustand wird geloescht.
fn run_defaults(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    let mut save_configs = true;
    let mut group_id: u16 = 0;
    let mut expect_group_id = false;
    // C: `strtok_r(cmdline, " ", …)` — Leerzeichen trennen, aufeinander-
    // folgende fallen zusammen.
    for token in args.split(' ').filter(|token| !token.is_empty()) {
        if expect_group_id {
            // C: `parameterGroupId = atoi(tok)` (int -> uint16_t).
            group_id = atoi(token) as u16;
            expect_group_id = false;
            if group_id == 0 {
                parse_error(out, name);
                return;
            }
        } else if contains_case_insensitive(token, "group_id") {
            expect_group_id = true;
        } else if contains_case_insensitive(token, "nosave") {
            save_configs = false;
        } else {
            parse_error(out, name);
            return;
        }
    }
    if expect_group_id {
        parse_error(out, name);
        return;
    }

    if group_id != 0 {
        printf_line(
            out,
            format_args!("\r\n# resetting group {} to defaults", group_id),
        );
        // C sichert mit `backupConfigs` alle Gruppen und stellt nach
        // `resetConfig` mit `restoreConfigs(parameterGroupId)` alle
        // ausser dieser wieder her; hier wird nur die Gruppe selbst
        // zurueckgesetzt. Unbekannte Gruppen-Id: wie in C ohne Wirkung.
        if let Some(index) = find(group_id) {
            ctx.app.cfg.reset(index);
        }
        // C rechnet `applySimplifiedTuningAllProfiles` auf den Vorgabewerten und stellt danach alle anderen Gruppen
        // wieder her. Übrig bleibt die Wirkung auf die zurückgesetzte Gruppe; eigene Werte in anderen bleiben.
        if group_id == PidProfiles::PGN {
            for index in 0..ctx.app.cfg.count::<PidProfiles>() {
                simplified::apply_pids(ctx.app.cfg.get_at_mut(index));
                simplified::apply_dterm(ctx.app.cfg.get_at_mut(index));
            }
        } else if group_id == GyroConfig::PGN {
            simplified::apply_gyro(ctx.app.cfg.get_mut());
        }
    } else {
        hash_line(out, "resetting to defaults");
        setup::reset(&mut ctx.app.cfg, ResetReason::Cli, 0);
        // C: `applySimplifiedTuningAllProfiles`
        simplified::apply_all(&mut ctx.app.cfg);
    }

    // C: nur den Fehlerzustand loeschen, der Batch bleibt aktiv
    // (src/main/cli/cli.c:5262).
    ctx.batch.error = false;

    if save_configs && try_prepare_save(ctx.batch, out, name) {
        // C: `writeUnmodifiedConfigToEEPROM` + `cliReboot`
        // (src/main/cli/cli.c:5280); `run_once` speichert deshalb
        // mit `prepare_save_unmodified`.
        ctx.app.save_unmodified = true;
        ctx.request = Request::Save { reboot: true };
    }
}

/// C: `cliDiff` (src/main/cli/cli.c:8699).
fn run_diff(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, args: &str) {
    let version = version_info(ctx.app);
    let board = cli_board(ctx.app);
    cmd_diff(
        &ctx.app.cfg,
        &ctx.app.profiles(),
        &version,
        &board,
        out,
        args,
    );
}

/// C: `cliDma` (src/main/cli/cli.c:7967).
fn run_dma(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_dma(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliDump` (src/main/cli/cli.c:8694).
fn run_dump(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, args: &str) {
    let version = version_info(ctx.app);
    let board = cli_board(ctx.app);
    cmd_dump(
        &ctx.app.cfg,
        &ctx.app.profiles(),
        &version,
        &board,
        out,
        args,
    );
}

/// C: `cliFeature` (src/main/cli/cli.c:4206).
fn run_feature(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_feature(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliFlashErase` (src/main/cli/cli.c:3368). Ohne FlashFS kehrt C
/// ohne jede Ausgabe zurück; das Löschen selbst läuft mit `EraseProgress`
/// über weitere Aufrufe von `Port::process`, der Zustand liegt beim Port.
fn run_flash_erase(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    let app = &mut *ctx.app;
    let erase = &mut *ctx.erase;
    with_flash_store(app, |store| {
        if let Some(progress) = cmd_flash_erase(store, out, name, args) {
            *erase = Some(progress);
        }
    });
}

/// C: `cliFlashInfo` (src/main/cli/cli.c:3329).
fn run_flash_info(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    with_flash_store(ctx.app, |store| cmd_flash_info(store, out, name, args));
}

/// C: `cliFlashRead` (src/main/cli/cli.c:3435).
fn run_flash_read(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    with_flash_store(ctx.app, |store| cmd_flash_read(store, out, name, args));
}

/// C: `cliFlashVerify` (src/main/cli/cli.c:3406), Befehl `flash_scan`.
fn run_flash_scan(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    with_flash_store(ctx.app, |store| cmd_flash_scan(store, out, name, args));
}

/// C: `cliFlashWrite` (src/main/cli/cli.c:3418).
fn run_flash_write(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    with_flash_store(ctx.app, |store| cmd_flash_write(store, out, name, args));
}

/// C: `cliGet` (src/main/cli/cli.c:5301).
fn run_get(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_get(&ctx.app.cfg, &ctx.app.profiles(), out, name, args);
}

/// C: `cliLed` (src/main/cli/cli.c:2239).
fn run_led(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_led(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliManufacturerId` (src/main/cli/cli.c:4038).
fn run_manufacturer_id(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    let board = cli_board(ctx.app);
    cmd_manufacturer(&board, out, name, args);
}

/// C: `cliMap` (src/main/cli/cli.c:4385).
fn run_map(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_map(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliMcuId` (src/main/cli/cli.c:4116).
fn run_mcu_id(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, _args: &str) {
    let board = cli_board(ctx.app);
    cmd_mcu_id(&board, out);
}

/// C: `cliMixer` (src/main/cli/cli.c:4893).
fn run_mixer(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_mixer(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliMotorMix` (src/main/cli/cli.c:2070).
fn run_mmix(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_mmix(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliModeColor` (src/main/cli/cli.c:2349).
fn run_mode_color(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_mode_color(&mut ctx.app.cfg, out, name, args);
}

/// C: `ALL_MOTORS` (`src/main/drivers/motor_types.h:27`).
const ALL_MOTORS: i32 = 255;
/// C: `PWM_RANGE_MIN` (`src/main/rx/rx.h:33`).
const PWM_RANGE_MIN: i32 = 1000;
/// C: `PWM_RANGE_MAX` (`src/main/rx/rx.h:34`).
const PWM_RANGE_MAX: i32 = 2000;

/// C: `parseOutputIndex` (src/main/cli/cli.c:4561) mit `allowAllEscs=true`.
/// Druckt die Meldung wie C und liefert -1 bei ungültiger Nummer.
fn parse_output_index(out: &mut dyn Out, name: &str, token: &str, count: usize) -> i32 {
    let index = atoi(token);
    if index >= 0 && (index as usize) < count {
        printf_line(out, format_args!("Using output {index}."));
    } else if index == ALL_MOTORS {
        print_line(out, "Using all outputs.");
    } else {
        errorf_line(
            out,
            name,
            format_args!("INVALID OUTPUT NUMBER. RANGE: 0 - {}.", count as i32 - 1),
        );
        return -1;
    }
    index
}

/// C: `cliMotor` (src/main/cli/cli.c:4927). Die externen Werte (1000..2000)
/// legt der Befehl als wartenden Auftrag in `App` ab; die Hauptschleife
/// rechnet sie um und schreibt `motor_disarmed`. Die ausgegebene Zahl
/// rechnet der Befehl wie C über `uint32_t` (cli.c:4964), das die
/// Nachkommastellen abschneidet.
fn run_motor(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    // C: `isEmpty(cmdline)` (cli.c:1204)
    if args.is_empty() {
        count_error(out, name);
        return;
    }
    let count = motor_count(&ctx.app.cfg);
    let mut motor_index: i32 = 0;
    let mut motor_value: i32 = 0;
    // C: `strtok_r(cmdline, " ", …)` — Leerzeichen trennen, aufeinander-
    // folgende fallen zusammen; `index` zählt jeden Token.
    let mut index = 0;
    for token in args.split(' ').filter(|token| !token.is_empty()) {
        match index {
            0 => {
                motor_index = parse_output_index(out, name, token, count);
                if motor_index == -1 {
                    return;
                }
            }
            1 => motor_value = atoi(token),
            _ => {}
        }
        index += 1;
    }
    if index != 2 {
        count_error(out, name);
        return;
    }
    // C: `if (motorValue < PWM_RANGE_MIN || motorValue > PWM_RANGE_MAX)`
    if !(PWM_RANGE_MIN..=PWM_RANGE_MAX).contains(&motor_value) {
        range_error(out, name, "VALUE", PWM_RANGE_MIN, PWM_RANGE_MAX);
        return;
    }
    let dshot = is_dshot(ctx.app.cfg.get::<MotorConfig>().dev_motorProtocol);
    let f3d = ctx.app.cfg.get::<FeatureConfig>().enabledFeatures & feature::F3D != 0;
    // C: `uint32_t motorOutputValue = motorConvertFromExternal(motorValue);`
    // (cli.c:4964) — der Umweg über `uint32_t` schneidet ab.
    let output_value = from_external(motor_value as u16, dshot, f3d) as u32;
    let mut slots = [None; 8];
    if motor_index != ALL_MOTORS {
        if let Some(slot) = slots.get_mut(motor_index as usize) {
            *slot = Some(motor_value as u16);
        }
        merge(&mut ctx.app.motor_override, MotorOverride::Set(slots));
        printf_line(out, format_args!("motor {motor_index}: {output_value}"));
    } else {
        // C: `for (int i = 0; i < getMotorCount(); i++)` (cli.c:4974)
        for slot in slots.iter_mut().take(count) {
            *slot = Some(motor_value as u16);
        }
        merge(&mut ctx.app.motor_override, MotorOverride::Set(slots));
        printf_line(out, format_args!("all motors: {output_value}"));
    }
}

/// C: `cliResource` (src/main/cli/cli.c:8278). Die Laufzeit-Belegung
/// der Pins (C: `ioRecs`) ist hier noch nicht portato, `show` listet
/// deshalb keine Beleger.
fn run_resource(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_resource(&mut ctx.app.cfg, &[], out, name, args);
}

/// C: `cliProfile` (src/main/cli/cli.c:5018), dort mit `changePidProfile`.
fn run_profile(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    if cmd_profile(&mut ctx.app.cfg, out, name, args) {
        ctx.app.note_change(ConfigChange::Full);
    }
}

/// C: `cliRateProfile` (src/main/cli/cli.c:5034), dort mit `changeControlRateProfile`.
fn run_rateprofile(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    if cmd_rateprofile(&mut ctx.app.cfg, out, name, args) {
        ctx.app.note_change(ConfigChange::Tuning);
    }
}

/// C: `cliBatteryProfile` (src/main/cli/cli.c:5089), dort mit `changeBatteryProfile`.
fn run_battery_profile(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    if cmd_battery_profile(&mut ctx.app.cfg, out, name, args) {
        ctx.app.note_change(ConfigChange::Values);
    }
}

/// C: `cliSimplifiedTuning` (src/main/cli/cli.c:3982).
fn run_simplified_tuning(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_simplified_tuning(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliRxFailsafe` (src/main/cli/cli.c:1245).
fn run_rxfail(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_rxfail(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliRxRange` (src/main/cli/cli.c:2168).
fn run_rxrange(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_rxrange(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliSave` (src/main/cli/cli.c:5201) mit `tryPrepareSave`.
fn run_save(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    if try_prepare_save(ctx.batch, out, name) {
        ctx.request = cmd_save(out, args);
    }
}

/// C: `cliStatus` (src/main/cli/cli.c:6226).
fn run_status(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, _args: &str) {
    show_status(ctx.app, ctx.now_ms, out);
}

/// C: `cliTasks` (src/main/cli/cli.c:6742).
fn run_tasks(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, _args: &str) {
    show_tasks(ctx.app, ctx.now_ms, out);
}

/// C: `cliRcSmoothing` (src/main/cli/cli.c:7131).
fn run_rc_smoothing(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, _args: &str) {
    show_rc_smoothing(ctx.app, out);
}

/// C: `cliSensorHardware` (src/main/cli/cli.c:5662).
fn run_sensor_hardware(_ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_sensor_hardware(out, name, args);
}

/// C: `cliSerial` (src/main/cli/cli.c:1500).
fn run_serial(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_serial(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliServo` (src/main/cli/cli.c:2439).
fn run_servo(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_servo(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliSet` (src/main/cli/cli.c:5517).
fn run_set(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, args: &str) {
    let profiles = ctx.app.profiles();
    cmd_set(&mut ctx.app.cfg, &profiles, out, args);
}

/// C: `cliSignature` (src/main/cli/cli.c:4062). Wie `dump` arbeitet der
/// Befehl auf einer fluechtigen Sicht des Boards; ein gesetzter
/// Signature-Wert wird nicht in `app.board` zurueckgeschrieben.
fn run_signature(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    let mut board = cli_board(ctx.app);
    cmd_signature(&mut board, out, name, args);
}

/// C: `cliServoMix` (src/main/cli/cli.c:2564).
fn run_smix(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_smix(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliTimer` (src/main/cli/cli.c:8150).
fn run_timer(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_timer(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliVersion` (src/main/cli/cli.c:6857).
fn run_version(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, _args: &str) {
    let version = version_info(ctx.app);
    cmd_version(&version, out);
}

/// C: `cliVtx` (src/main/cli/cli.c:3505).
fn run_vtx(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_vtx(&mut ctx.app.cfg, out, name, args);
}

/// C: `cliVtxTable` (src/main/cli/cli.c:3750).
fn run_vtxtable(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    cmd_vtxtable(&mut ctx.app.cfg, out, name, args);
}

#[cfg(feature = "pilot-diag")]
fn run_uptime_ms(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, _args: &str) {
    print(out, "uptime_ms = ");
    put_u32_decimal(out, ctx.now_ms);
    print_linefeed(out);
}

#[cfg(feature = "pilot-diag")]
fn run_baro_stats(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, _args: &str) {
    let diag = ctx.app.baro_diag;
    print(out, "sensor = ");
    print(
        out,
        if diag.sensor.is_empty() {
            "NONE"
        } else {
            diag.sensor
        },
    );
    print_linefeed(out);
    for (name, value) in [
        ("pressure_pa", diag.pressure),
        ("temp_centi", diag.temperature),
    ] {
        print(out, name);
        print(out, if value < 0 { " = -" } else { " = " });
        put_u32_decimal(out, value.unsigned_abs());
        print_linefeed(out);
    }
    print_u32_line(out, "samples", diag.samples);
    print_u32_line(out, "bus_errors", diag.bus_errors);
}

#[cfg(feature = "pilot-diag")]
fn run_flash_test(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, args: &str) {
    if args.eq_ignore_ascii_case("start") {
        ctx.app.flash_test_start = true;
        print(out, "start = OK");
        print_linefeed(out);
        return;
    }
    let diag = ctx.app.flash_diag;
    print(out, "state = ");
    print(
        out,
        if diag.state.is_empty() {
            "NONE"
        } else {
            diag.state
        },
    );
    print_linefeed(out);
    for (name, value) in [
        ("jedec", diag.jedec),
        ("size_kib", diag.size_kib),
        ("osd", u32::from(diag.osd)),
        ("pages", diag.pages),
        ("errors", diag.errors),
        ("bus_errors", diag.bus_errors),
        ("program_ms", diag.program_ms),
        ("erase_ms", diag.erase_ms),
    ] {
        print_u32_line(out, name, value);
    }
}

/// `fc_stats`: Systemlast, je Task Name/Läufe/mittlere/längste Dauer,
/// Scharf-Flag, Arming-Sperren als Hexzahl und die vier Motorwerte des
/// Reglers. Nur mit `pilot-diag`, wie `gyro_stats` gebaut; ein
/// C-Vorbild gibt es nicht. Ohne laufenden Regler (kein Gyro) druckt
/// der Befehl nur die Zeile `fc = off`. Die Daten legt die
/// Hauptschleife nach jedem Scheduler-Schritt in `App` ab.
#[cfg(feature = "pilot-diag")]
fn run_fc_stats(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, _args: &str) {
    let diag = ctx.app.fc_diag;
    if !diag.on {
        print(out, "fc = off");
        print_linefeed(out);
        return;
    }
    print_u32_line(out, "load", u32::from(diag.load_percent));
    for task in &diag.tasks {
        print(out, task.name);
        print(out, " = ");
        put_u32_decimal(out, task.runs);
        print(out, ",");
        put_u32_decimal(out, task.avg_us);
        print(out, ",");
        put_u32_decimal(out, task.max_us);
        print_linefeed(out);
    }
    print(out, if diag.armed { "armed = 1" } else { "armed = 0" });
    print_linefeed(out);
    print(out, "arming_disable = 0x");
    put_hex32(out, diag.arming_disable);
    print_linefeed(out);
    print_u32_line(out, "stack_free", diag.stack_free);
    print_u32_line(out, "beeper", diag.beeper[0]);
    print_u32_line(out, "beeper_errors", diag.beeper[1]);
    print_u32_line(out, "motor_sent", diag.motor_sent);
    print(out, "motor = ");
    for (index, value) in diag.motors.iter().enumerate() {
        if index > 0 {
            print(out, ",");
        }
        put_f32_milli(out, *value);
    }
    print_linefeed(out);
}

/// Acht Hexziffern in Grossbuchstaben, wie `0x%08X` in C.
#[cfg(feature = "pilot-diag")]
fn put_hex32(out: &mut dyn Out, value: u32) {
    for shift in (0..8).rev() {
        let digit = ((value >> (shift * 4)) & 0xF) as u8;
        out.put(if digit < 10 {
            b'0' + digit
        } else {
            b'A' + digit - 10
        });
    }
    out.flush();
}

/// `f32` mit drei Nachkommastellen, gerundet; ohne `format!`.
/// Das Vorzeichen entfällt, wenn der gerundete Wert 0 ist
/// (`-0.0004` wird `0.000`, `-0.0` ebenso); NaN und Unendlich
/// sättigen bei der Umwandlung zu `0` bzw. den Randwerten.
#[cfg(feature = "pilot-diag")]
fn put_f32_milli(out: &mut dyn Out, value: f32) {
    let negative = value < 0.0;
    let abs = if negative { -value } else { value };
    let milli = (abs * 1000.0 + 0.5) as u32;
    if negative && milli != 0 {
        out.put(b'-');
    }
    put_u32_decimal(out, milli / 1000);
    out.put(b'.');
    let frac = milli % 1000;
    out.put(b'0' + (frac / 100) as u8);
    out.put(b'0' + ((frac / 10) % 10) as u8);
    out.put(b'0' + (frac % 10) as u8);
    out.flush();
}

#[cfg(feature = "pilot-diag")]
fn run_gyro_stats(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, args: &str) {
    if args.eq_ignore_ascii_case("reset") {
        ctx.app.gyro_diag_reset = true;
        print(out, "reset = OK");
        print_linefeed(out);
        return;
    }
    if !args.is_empty() {
        print_error_line(out, "gyro_stats", "Invalid option");
        return;
    }
    let diag = ctx.app.gyro_diag;
    print(out, "sensor = ");
    if diag.sensor.is_empty() {
        print(out, "NONE");
    } else {
        print(out, diag.sensor);
    }
    print_linefeed(out);
    print(out, "mode = ");
    print(out, diag.mode);
    print_linefeed(out);
    print_u32_line(out, "exti", diag.exti);
    print_u32_line(out, "done", diag.done);
    print_u32_line(out, "aborted", diag.aborted);
    print_u32_line(out, "frames", diag.frames);
    print_u32_line(out, "min_us", diag.min_us);
    print_u32_line(out, "max_us", diag.max_us);
    print_u32_line(out, "dma_us", diag.dma_us);
    print_i16_vector_line(out, "gyro", diag.gyro);
    print_i16_vector_line(out, "acc", diag.acc);
    print(out, "temp = ");
    put_i16_decimal(out, diag.temp);
    print_linefeed(out);
}

#[cfg(feature = "pilot-diag")]
fn print_u32_line(out: &mut dyn Out, name: &str, value: u32) {
    print(out, name);
    print(out, " = ");
    put_u32_decimal(out, value);
    print_linefeed(out);
}

#[cfg(feature = "pilot-diag")]
fn print_i16_vector_line(out: &mut dyn Out, name: &str, values: [i16; 3]) {
    print(out, name);
    print(out, " = ");
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            print(out, ",");
        }
        put_i16_decimal(out, *value);
    }
    print_linefeed(out);
}

#[cfg(feature = "pilot-diag")]
fn put_i16_decimal(out: &mut dyn Out, value: i16) {
    if value < 0 {
        out.put(b'-');
        put_u32_decimal(out, (-(value as i32)) as u32);
    } else {
        put_u32_decimal(out, value as u32);
    }
}

#[cfg(feature = "pilot-diag")]
fn put_u32_decimal(out: &mut dyn Out, value: u32) {
    let mut buf = [0u8; 10];
    let mut len = 0usize;
    if value == 0 {
        buf[0] = b'0';
        len = 1;
    } else {
        let mut n = value;
        while n > 0 {
            buf[len] = b'0' + (n % 10) as u8;
            len += 1;
            n /= 10;
        }
    }
    for i in (0..len).rev() {
        if let Some(&b) = buf.get(i) {
            out.put(b);
        }
    }
    out.flush();
}

#[cfg(feature = "pilot-diag")]
fn run_adc_stats(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, _args: &str) {
    let diag = ctx.app.adc_diag;
    for (name, value) in [
        ("battery_raw", diag.battery.into()),
        ("current_raw", diag.current.into()),
        ("rssi_raw", diag.rssi.into()),
        ("vref_mv", diag.vref_mv.into()),
        ("overruns", diag.overruns),
    ] {
        print_u32_line(out, name, value);
    }
    print(
        out,
        if diag.core_c < 0 {
            "core_c = -"
        } else {
            "core_c = "
        },
    );
    put_u32_decimal(out, diag.core_c.unsigned_abs().into());
    print_linefeed(out);
}

/// Je Schnittstelle Bytes, fehlende, falsche und verlorene Bytes sowie Abweichung der Dauer in Promille.
/// `start` prüft ohne Kabel, `wire` mit einer Brücke zwischen TX und RX.
#[cfg(feature = "pilot-diag")]
fn run_uart_test(ctx: &mut CliCtx<'_>, out: &mut dyn Out, _name: &str, args: &str) {
    let wire = args.eq_ignore_ascii_case("wire");
    if wire || args.eq_ignore_ascii_case("start") {
        ctx.app.uart_test_wire = wire;
        ctx.app.uart_test_start = true;
        print(out, "start = OK");
        print_linefeed(out);
        return;
    }
    print_u32_line(out, "runs", ctx.app.uart_test_runs);
    for (id, diag) in (1..).zip(ctx.app.uart_diag) {
        print(out, "uart");
        put_u32_decimal(out, id);
        print(out, " = ");
        match diag {
            None => print(out, "NONE"),
            Some(d) => {
                put_u32_decimal(out, d.bytes);
                for value in [d.missing, d.wrong, d.lost, d.off_permille] {
                    print(out, ",");
                    put_u32_decimal(out, value);
                }
            }
        }
        print_linefeed(out);
    }
}

/// Grenzen des Befehls `motor_test`: Motor 1 bis 4, Wert 48 bis 200. Wie
/// in `bf_fw_stm32::motor_test` (`MAX_VALUE` 200, kleinster Lauf 48);
/// `bf-core` kann das Crate nicht benutzen, deshalb stehen die Werte hier
/// noch einmal.
#[cfg(feature = "pilot-diag")]
const MOTOR_TEST_MAX_MOTOR: i32 = 4;
#[cfg(feature = "pilot-diag")]
const MOTOR_TEST_MIN_VALUE: i32 = 48;
#[cfg(feature = "pilot-diag")]
const MOTOR_TEST_MAX_VALUE: i32 = 200;

/// Legt den Auftrag für den Motortest in `App` ab, die Hauptschleife führt
/// ihn aus (wie `flash_test`). C: kein Vorbild, nur mit `pilot-diag`.
#[cfg(feature = "pilot-diag")]
fn run_motor_test(ctx: &mut CliCtx<'_>, out: &mut dyn Out, name: &str, args: &str) {
    if args.eq_ignore_ascii_case("stop") {
        ctx.app.motor_order = Some(MotorOrder::Stop);
        print_line(out, "stop = OK");
        return;
    }
    // C: `strtok_r` am Leerzeichen, aufeinanderfolgende fallen zusammen.
    let mut parts = args.split(' ').filter(|part| !part.is_empty());
    let (Some(motor), Some(value), None) = (parts.next(), parts.next(), parts.next()) else {
        print_error_line(out, name, "Invalid option");
        return;
    };
    // C: `atoi`; Unparsebares wird 0 und fällt durch die Grenzen.
    let motor = atoi(motor);
    let value = atoi(value);
    if !(1..=MOTOR_TEST_MAX_MOTOR).contains(&motor)
        || !(MOTOR_TEST_MIN_VALUE..=MOTOR_TEST_MAX_VALUE).contains(&value)
    {
        print_error_line(out, name, "Invalid option");
        return;
    }
    ctx.app.motor_order = Some(MotorOrder::Start {
        motor: motor as u8,
        value: value as u16,
    });
    print_line(out, "start = OK");
}

/// Platzhalter fuer `help` und `exit`: die Shell faengt
/// beide ab, `run` wird nie aufgerufen.
/// C: `cliHelp` (src/main/cli/cli.c:8947) und `cliExitCmd`
/// (src/main/cli/cli.c:4497).
fn run_never(_ctx: &mut CliCtx<'_>, _out: &mut dyn Out, _name: &str, _args: &str) {}

const COMMANDS: usize = if cfg!(feature = "pilot-diag") { 58 } else { 50 };

/// C: src/main/cli/cli.c:8767 (`cmdTable`), portierter Teil. Alphabetisch,
/// das setzen die Vervollstaendigung und `help` voraus. `help` und `exit`
/// behandelt die Shell selbst. `adc_stats`, `baro_stats`, `fc_stats`,
/// `flash_test`, `gyro_stats`, `motor_test`, `uart_test` und `uptime_ms`
/// gibt es nur mit `pilot-diag`, nicht im Original.
/// Beschreibungen und Argumenttexte wie in `cmdTable`.
pub(crate) fn command_table<'a>() -> [Cmd<CliCtx<'a>>; COMMANDS] {
    [
        #[cfg(feature = "pilot-diag")]
        Cmd {
            name: "adc_stats",
            description: "analog inputs, supply voltage, chip temperature",
            args: "",
            run: run_adc_stats,
        },
        Cmd {
            name: "adjrange",
            description: "configure adjustment ranges",
            args: "<index> <unused> <range channel> <start> <end> <function> <select channel> [<center> <scale>]",
            run: run_adjrange,
        },
        Cmd {
            name: "aux",
            description: "configure modes",
            args: "<index> <mode> <aux> <start> <end> <logic>",
            run: run_aux,
        },
        #[cfg(feature = "pilot-diag")]
        Cmd {
            name: "baro_stats",
            description: "barometer readings",
            args: "",
            run: run_baro_stats,
        },
        Cmd {
            name: "batch",
            description: "start or end a batch of commands",
            args: "start | end",
            run: run_batch,
        },
        Cmd {
            name: "battery_profile",
            description: "change battery profile",
            args: "[<index>]",
            run: run_battery_profile,
        },
        Cmd {
            name: "beacon",
            description: "enable/disable Dshot beacon for a condition",
            args: "list\r\n\t<->[name]",
            run: run_beacon,
        },
        Cmd {
            name: "beeper",
            description: "enable/disable beeper for a condition",
            args: "list\r\n\t<->[name]",
            run: run_beeper,
        },
        Cmd {
            name: "bl",
            description: "reboot into bootloader",
            args: "[rom]",
            run: run_bl,
        },
        Cmd {
            name: "board_name",
            description: "get / set the name of the board model",
            args: "[board name]",
            run: run_board_name,
        },
        Cmd {
            name: "color",
            description: "configure colors",
            args: "",
            run: run_color,
        },
        Cmd {
            name: "defaults",
            description: "reset to defaults and reboot",
            args: "{nosave}",
            run: run_defaults,
        },
        Cmd {
            name: "diff",
            description: "list configuration changes from default",
            args: "[master|profile|rates|hardware|all] {defaults|bare}",
            run: run_diff,
        },
        Cmd {
            name: "dma",
            description: "show/set DMA assignments",
            args: "<> | <device> <index> list | <device> <index> [<option>|none] | list | show",
            run: run_dma,
        },
        Cmd {
            name: "dump",
            description: "dump configuration",
            args: "[master|profile|rates|hardware|all] {defaults|bare}",
            run: run_dump,
        },
        Cmd {
            name: "exit",
            description: "exit command line interface and reboot (default)",
            args: "[noreboot]",
            run: run_never,
        },
        #[cfg(feature = "pilot-diag")]
        Cmd {
            name: "fc_stats",
            description: "flight controller statistics",
            args: "",
            run: run_fc_stats,
        },
        Cmd {
            name: "feature",
            description: "configure features",
            args: "list\r\n\t<->[name]",
            run: run_feature,
        },
        Cmd {
            name: "flash_erase",
            description: "erase flash chip",
            args: "",
            run: run_flash_erase,
        },
        Cmd {
            name: "flash_info",
            description: "show flash chip info",
            args: "",
            run: run_flash_info,
        },
        Cmd {
            name: "flash_read",
            description: "",
            args: "<address> <length>",
            run: run_flash_read,
        },
        Cmd {
            name: "flash_scan",
            description: "scan flash device for errors",
            args: "",
            run: run_flash_scan,
        },
        #[cfg(feature = "pilot-diag")]
        Cmd {
            name: "flash_test",
            description: "write, verify and erase the last sector",
            args: "[start]",
            run: run_flash_test,
        },
        Cmd {
            name: "flash_write",
            description: "",
            args: "<address> <message>",
            run: run_flash_write,
        },
        Cmd {
            name: "get",
            description: "get variable value",
            args: "[name]",
            run: run_get,
        },
        #[cfg(feature = "pilot-diag")]
        Cmd {
            name: "gyro_stats",
            description: "gyro read statistics",
            args: "[reset]",
            run: run_gyro_stats,
        },
        Cmd {
            name: "help",
            description: "display command help",
            args: "[search string]",
            run: run_never,
        },
        Cmd {
            name: "led",
            description: "configure leds",
            args: "",
            run: run_led,
        },
        Cmd {
            name: "manufacturer_id",
            description: "get / set the id of the board manufacturer",
            args: "[manufacturer id]",
            run: run_manufacturer_id,
        },
        Cmd {
            name: "map",
            description: "configure rc channel order",
            args: "[<map>]",
            run: run_map,
        },
        Cmd {
            name: "mcu_id",
            description: "id of the microcontroller",
            args: "",
            run: run_mcu_id,
        },
        Cmd {
            name: "mixer",
            description: "configure mixer",
            args: "list\r\n\t<name>",
            run: run_mixer,
        },
        Cmd {
            name: "mmix",
            description: "custom motor mixer",
            args: "",
            run: run_mmix,
        },
        Cmd {
            name: "mode_color",
            description: "configure mode and special colors",
            args: "",
            run: run_mode_color,
        },
        Cmd {
            name: "motor",
            description: "get/set motor",
            args: "<index> [<value>]",
            run: run_motor,
        },
        #[cfg(feature = "pilot-diag")]
        Cmd {
            name: "motor_test",
            description: "run one motor for up to 2 seconds",
            args: "<motor 1-4> <value 48-200> | stop",
            run: run_motor_test,
        },
        Cmd {
            name: "profile",
            description: "change profile",
            args: "[<index>]",
            run: run_profile,
        },
        Cmd {
            name: "rateprofile",
            description: "change rate profile",
            args: "[<index>]",
            run: run_rateprofile,
        },
        Cmd {
            name: "rc_smoothing_info",
            description: "show rc_smoothing operational settings",
            args: "",
            run: run_rc_smoothing,
        },
        Cmd {
            name: "resource",
            description: "show/set resources",
            args: "<> | <resource name> <index> [<pin>|none] | show [all]",
            run: run_resource,
        },
        Cmd {
            name: "rxfail",
            description: "show/set rx failsafe settings",
            args: "",
            run: run_rxfail,
        },
        Cmd {
            name: "rxrange",
            description: "configure rx channel ranges",
            args: "",
            run: run_rxrange,
        },
        Cmd {
            name: "save",
            description: "save and reboot (default)",
            args: "[noreboot]",
            run: run_save,
        },
        Cmd {
            name: "sensor_hardware",
            description: "list supported sensor hardware",
            args: "[gyro|acc|baro|mag|rangefinder|opticalflow|pitot]",
            run: run_sensor_hardware,
        },
        Cmd {
            name: "serial",
            description: "show port assignments as set commands",
            args: "[<identifier> <function mask> <msp baud> <gps baud> <telemetry baud> <blackbox baud> (deprecated)]",
            run: run_serial,
        },
        Cmd {
            name: "servo",
            description: "configure servos",
            args: "",
            run: run_servo,
        },
        Cmd {
            name: "set",
            description: "change setting",
            args: "[<name>=<value>]",
            run: run_set,
        },
        Cmd {
            name: "signature",
            description: "get / set the board type signature",
            args: "[signature]",
            run: run_signature,
        },
        Cmd {
            name: "simplified_tuning",
            description: "applies or disables simplified tuning",
            args: "apply | disable",
            run: run_simplified_tuning,
        },
        Cmd {
            name: "smix",
            description: "servo mixer",
            args: "<rule> <servo> <source> <rate> <speed> <min> <max> <box>\r\n\treset\r\n\tload <mixer>\r\n\treverse <servo> <source> r|n",
            run: run_smix,
        },
        Cmd {
            name: "status",
            description: "show status",
            args: "",
            run: run_status,
        },
        Cmd {
            name: "tasks",
            description: "show task stats",
            args: "",
            run: run_tasks,
        },
        Cmd {
            name: "timer",
            description: "show/set timers",
            args: "<> | <pin> list | <pin> [af<alternate function>|none|<option(deprecated)>] | list | show",
            run: run_timer,
        },
        #[cfg(feature = "pilot-diag")]
        Cmd {
            name: "uart_test",
            description: "check the serial ports without or with a wire",
            args: "[start | wire]",
            run: run_uart_test,
        },
        #[cfg(feature = "pilot-diag")]
        Cmd {
            name: "uptime_ms",
            description: "firmware time in milliseconds",
            args: "",
            run: run_uptime_ms,
        },
        Cmd {
            name: "version",
            description: "show version",
            args: "",
            run: run_version,
        },
        Cmd {
            name: "vtx",
            description: "vtx channels on switch",
            args: "<index> <aux_channel> <vtx_band> <vtx_channel> <vtx_power> <start_range> <end_range>",
            run: run_vtx,
        },
        Cmd {
            name: "vtxtable",
            description: "vtx frequency table",
            args: "<band> <bandname> <bandletter> [FACTORY|CUSTOM] <freq> ... <freq>\r\n",
            run: run_vtxtable,
        },
    ]
}
