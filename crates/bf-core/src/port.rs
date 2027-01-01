// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp_serial.c
// (mspSerialProcess, mspSerialProcessReceivedCommand, mspProcessPacket,
// mspProcessPendingRequest) und src/main/cli/cli.c (cliEnter, cliProcess)

use crate::app::App;
use crate::commands::{command_table, Batch, CliCtx, ErrorWatch};
use crate::dataflash::{with_log_store, FlashStoreAdapter};
use crate::flight::ConfigChange;
use crate::motor_override::{merge, motor_count, MotorOverride};
use bf_cli::dump::Request;
use bf_cli::flash::EraseProgress;
use bf_cli::print::{print, Out};
use bf_cli::shell::{Event, Shell};
use bf_common::sbuf::{Reader, Writer};
use bf_config::pg::Config;
pub use bf_hal_api::serial::Serial;
use bf_io::blackbox::download::{self, MSP_DATAFLASH_ERASE, MSP_DATAFLASH_READ};
use bf_msp::encoder::{encode, MspResult};
use bf_msp::parser::{Kind, Parser};
use bf_msp::{flight, ident, pages, status, status::MSP_DATAFLASH_SUMMARY};

/// Systemanfrage, die der Aufrufer nach `process` ausfuehren muss.
/// C: `mspRebootFn` (`msp.c`) und CLI `save`/`exit`/`bl`
/// (`cli.c`): `None` = nichts, `Reboot` = Firmware neu starten,
/// `BootloaderRom` = ROM-Bootloader, `Save` = speichern und bei
/// `reboot` danach neu starten.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SysRequest {
    None,
    Reboot,
    BootloaderRom,
    Save { reboot: bool },
}

/// C: `mspPortState_e` (`msp_serial.h`): `PORT_IDLE`,
/// `PORT_MSP_PACKET`, `PORT_CLI_ACTIVE`, `PORT_CLI_CMD`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum PortState {
    Idle,
    MspPacket,
    CliActive,
    CliCmd,
}

/// C: `mspPendingRequest_e` (`msp_serial.h:98`):
/// `MSP_PENDING_NONE`, `MSP_PENDING_BOOTLOADER_ROM`,
/// `MSP_PENDING_CLI`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pending {
    None,
    BootloaderRom,
    Cli,
}

/// C: `msp.c:175` (`MSP_REBOOT_*`): nur Firmware (0) und
/// Bootloader-ROM (1) sind in M1 vertraetlich; MSC/Flash
/// (2..=4) und groessere Werte sind Fehler.
const MSP_REBOOT: u16 = 68;
const MSP_EEPROM_WRITE: u16 = 250;
/// C: msp_protocol.h (`MSP_ACC_CALIBRATION`)
const MSP_ACC_CALIBRATION: u16 = 205;
/// C: msp_protocol.h (`MSP_RESET_CONF`)
const MSP_RESET_CONF: u16 = 208;
/// C: `MSP_SET_RAW_RC` (`msp_protocol.h`).
const MSP_SET_RAW_RC: u16 = 200;
/// C: `MSP_SET_MOTOR` (`msp_protocol.h:250`).
const MSP_SET_MOTOR: u16 = 214;
const REBOOT_FIRMWARE: u8 = 0;
const REBOOT_BOOTLOADER_ROM: u8 = 1;

/// C: `msp_serial.h:105-115` (`MSP_PORT_OUTBUF_SIZE` mit `USE_FLASHFS`):
/// `MSP_PORT_DATAFLASH_BUFFER_SIZE` 4096 + `MSP_PORT_DATAFLASH_INFO_SIZE` 16
/// = 4112 Byte. Der Puffer liegt hier in der Struktur, nicht auf dem
/// Stapel (C: `static uint8_t mspSerialOutBuf[MSP_PORT_OUTBUF_SIZE]` in
/// `mspSerialProcessReceivedCommand`, `msp_serial.c:473`).
const OUTBUF_SIZE: usize = 4096 + 16;

/// C: `mspSerialProcess` / `mspProcessPendingRequest`:
/// 100 ms Wartezeit nach der letzten Aktivitaet, bevor eine
/// ausstehende Anfrage (CLI / Bootloader-ROM) umgesetzt wird.
const PENDING_DELAY_MS: u32 = 100;

/// Höchstens so lange wartet ein Neustart darauf, dass die Antwort
/// gesendet ist (C: `waitForSerialPortToFinishTransmitting`).
const DRAIN_WAIT_MS: u32 = 500;

/// C: `cliProcess` (`cli.c:9109`): Zeitgrenze der nicht interaktiven CLI.
const CLI_CMD_TIMEOUT_MS: u32 = 2000;

/// C: src/main/fc/runtime_config.h:56 und :59.
const ARMING_DISABLED_CLI: u32 = 1 << 13;
const ARMING_DISABLED_MSP: u32 = 1 << 16;

/// Eine serielle Schnittstelle, die MSP und CLI auf einer
/// Schnittstelle verarbeitet. Periphere MSP-Ports
/// (`mspPortIsPeripheral`) werden hier nicht als CLI-Eintritt,
/// Reboot-Anfrage oder Konfigurator-Eingabe ausgewertet
/// (C-Kommentar in `mspSerialProcess`): ein Device, das auf
/// einem Display-/VTX-/Sensor-Port streamt, darf nicht als
/// CLI-Eintritt gelesen werden. Diese Port-Klasse ist nicht
/// peripher; die Pruefung geschieht am Aufrufer.
///
/// C: `mspPort_t` (`msp_serial.h:133`) plus `cliEnter` /
/// `cliProcess` (`cli.c`).
pub struct Port {
    parser: Parser,
    shell: Shell,
    /// Batch-Zustand der CLI (C: `commandBatchActive`/`commandBatchError`).
    batch: Batch,
    state: PortState,
    pending: Pending,
    last_activity_ms: u32,
    /// Antwortpuffer (C: `mspSerialOutBuf`, `msp_serial.c:473`).
    out_buf: [u8; OUTBUF_SIZE],
    /// Gültige Bytes im Antwortpuffer.
    out_len: usize,
    /// Kopf und Prüfsumme des Rahmens, der gerade hinausgeht; die
    /// Nutzdaten liegen in `out_buf` (C: `hdrBuf`/`crcBuf` in
    /// `mspSerialEncode`, `msp_serial.c:388`).
    hdr: [u8; 12],
    hdr_len: usize,
    crc: [u8; 2],
    crc_len: usize,
    /// Schon gesendete Bytes von Kopf + Nutzdaten + Prüfsumme.
    send_pos: usize,
    /// Ein Rahmen ist begonnen, aber noch nicht vollständig draußen.
    sending: bool,
    /// Löschen über MSP läuft (C: `flashfsEraseAsync` in Schritten).
    msp_erase: bool,
    /// Löschen aus der Befehlszeile läuft (C: Warteschleife in
    /// `cliFlashErase`, `cli.c:3368`).
    cli_erase: Option<EraseProgress>,
    /// Zurückgehaltenes Prompt während des Löschens (C: `cliPrompt`
    /// erst nach der Rückkehr aus dem Befehl, `cli.c:1145`).
    prompt_hold: PromptHoldState,
    cli_entry_ms: u32,
    /// Wird gemeldet, sobald die Ausgabe gesendet ist, mit Zeitpunkt.
    scheduled: Option<(SysRequest, u32)>,
}

impl Port {
    /// Die App hat in den letzten 5 s etwas geschickt.
    ///
    /// C: src/main/msp/msp_serial.c:691 (`mspSerialIsConfiguratorActive`)
    pub fn configurator_active(&self, now_ms: u32) -> bool {
        /// C: `MSP_ACTIVITY_DEFAULT_TIMEOUT_MS` (msp_serial.h:152)
        const TIMEOUT_MS: i32 = 5_000;
        self.last_activity_ms != 0
            && (now_ms.wrapping_sub(self.last_activity_ms) as i32) < TIMEOUT_MS
    }

    pub fn new() -> Self {
        Self {
            parser: Parser::new(),
            shell: Shell::new(),
            batch: Batch::default(),
            state: PortState::Idle,
            pending: Pending::None,
            last_activity_ms: 0,
            out_buf: [0; OUTBUF_SIZE],
            out_len: 0,
            hdr: [0; 12],
            hdr_len: 0,
            crc: [0; 2],
            crc_len: 0,
            send_pos: 0,
            sending: false,
            msp_erase: false,
            cli_erase: None,
            prompt_hold: PromptHoldState::default(),
            cli_entry_ms: 0,
            scheduled: None,
        }
    }

    /// C: `mspSerialProcess` (`msp_serial.c:610`): im Ruhezustand
    /// wartende Bytes auswerten. `$` startet ein MSP-Paket und
    /// verwirft eine ausstehende Nicht-MSP-Anfrage; `R`
    /// (`reboot_character`, `serial.h:173`) meldet
    /// `MSP_PENDING_BOOTLOADER_ROM`, `#` meldet `MSP_PENDING_CLI`,
    /// `0x2` (STX) oeffnet die CLI nicht interaktiv. Ein
    /// unbekanntes Byte verwirft eine ausstehende
    /// Bootloader-ROM-Anfrage, aber nicht eine CLI-Anfrage.
    /// Nur im Parser-Ruhezustand (`is_idle`) werden `#` und `R`
    /// ausgewertet.
    fn scan_idle(&mut self, io: &mut dyn Serial, app: &mut App, now_ms: u32) {
        while self.state == PortState::Idle && io.available() > 0 {
            let Some(byte) = io.read() else {
                break;
            };
            self.last_activity_ms = now_ms;
            if byte == b'$' {
                self.pending = Pending::None;
                self.state = PortState::MspPacket;
                self.parser.reset();
                self.parser.push(b'$');
                break;
            }
            // C: `MSP_SKIP_NON_MSP_DATA` (tasks.c:183): scharf öffnet kein Zeichen die Befehlszeile
            if !self.parser.is_idle() || app.flight.armed {
                continue;
            }
            match byte {
                b'R' => {
                    self.pending = Pending::BootloaderRom;
                }
                b'#' => {
                    self.pending = Pending::Cli;
                }
                0x2 => {
                    self.state = PortState::CliCmd;
                    self.enter_cli(io, app, now_ms, false);
                }
                _ => {
                    if self.pending == Pending::BootloaderRom {
                        self.pending = Pending::None;
                    }
                }
            }
        }
    }

    /// C: `mspProcessPendingRequest` (`msp_serial.c`): erst nach
    /// 100 ms seit der letzten Aktivitaet. `MSP_PENDING_CLI`
    /// oeffnet die CLI interaktiv; `MSP_PENDING_BOOTLOADER_ROM`
    /// meldet `BootloaderRom`.
    fn process_pending(&mut self, io: &mut dyn Serial, app: &mut App, now_ms: u32) -> SysRequest {
        if self.pending == Pending::None {
            return SysRequest::None;
        }
        if now_ms.wrapping_sub(self.last_activity_ms) < PENDING_DELAY_MS {
            return SysRequest::None;
        }
        match self.pending {
            Pending::Cli => {
                self.pending = Pending::None;
                self.state = PortState::CliActive;
                self.enter_cli(io, app, now_ms, true);
                SysRequest::None
            }
            Pending::BootloaderRom => {
                self.pending = Pending::None;
                SysRequest::BootloaderRom
            }
            Pending::None => SysRequest::None,
        }
    }

    /// C: `cliEnter` (`cli.c:9160`): interaktiv mit Begrussung
    /// und Prompt, sonst STX (0x2). Die Sperre `ARMING_DISABLED_CLI`
    /// bleibt wie im Original bis zum Neustart bestehen.
    fn enter_cli(&mut self, io: &mut dyn Serial, app: &mut App, now_ms: u32, interactive: bool) {
        self.cli_entry_ms = now_ms;
        if interactive {
            app.status.arming_disable_flags |= ARMING_DISABLED_CLI;
        }
        self.shell.enter(&mut SerialOut(io), interactive);
    }

    /// C: `mspProcessPacket` (`msp_serial.c:561`): Bytes lesen, bis ein
    /// Befehl vollstaendig oder der Parser wieder im Ruhezustand ist.
    /// Hoechstens ein Befehl je Aufruf.
    fn process_packet(&mut self, io: &mut dyn Serial, app: &mut App, now_ms: u32) -> SysRequest {
        while let Some(byte) = io.read() {
            self.parser.push(byte);
            if self.parser.packet().is_some() {
                let request = self.process_command(io, app);
                self.parser.reset();
                self.state = PortState::Idle;
                return self.schedule(io, request, now_ms);
            }
            if self.parser.is_idle() {
                self.state = PortState::Idle;
                break;
            }
        }
        SysRequest::None
    }

    /// C: `mspSerialProcessReceivedCommand` (`msp_serial.c:472`) und
    /// `mspSerialSendFrame` (`msp_serial.c:363`): Die Antwort wird nur
    /// begonnen, wenn der Sendepuffer leer ist oder sie hineinpasst;
    /// passt sie nicht auf einmal, geht sie in Stücken vollständig und
    /// in Reihenfolge hinaus (C blockiert dabei in `serialWriteBuf`).
    fn process_command(&mut self, io: &mut dyn Serial, app: &mut App) -> SysRequest {
        let Some(packet) = self.parser.packet() else {
            return SysRequest::None;
        };
        if packet.kind == Kind::Reply {
            // C: `mspSerialProcessReceivedReply`: keine Antwort.
            return SysRequest::None;
        }
        let (version, cmd, flags) = (packet.version, packet.cmd, packet.flags);
        let mut start_erase = false;
        let mut hdr = [0u8; 12];
        let mut crc = [0u8; 2];
        let (request, payload_len, hdr_len, crc_len) = {
            let mut w = Writer::new(&mut self.out_buf);
            let mut r = Reader::new(packet.payload);
            // C: msp.c:3908, drittes und viertes Feld von `MSP_SET_VTX_CONFIG`
            if cmd == pages::vtx::MSP_SET_VTX_CONFIG && app.live.vtx_type != VTXDEV_UNKNOWN {
                if let Some(&[_, _, _, pit]) = packet.payload.first_chunk::<4>() {
                    app.vtx_request.pit_mode = Some(pit);
                }
            }
            let (result, request) = match cmd {
                // C: `serializeDataflashSummaryReply` (`msp.c:550`) zu
                // MSP_DATAFLASH_SUMMARY, `mspFcDataFlashReadCommand`
                // (`msp.c:3034`, Aufruf in `msp.c:5084`) zu
                // MSP_DATAFLASH_READ und `blackboxEraseAll` (`msp.c:4188`)
                // zu MSP_DATAFLASH_ERASE. Der Port fängt die Nummern vor
                // `dispatch` ab; `bf_msp` bleibt unverändert.
                MSP_DATAFLASH_SUMMARY => {
                    with_log_store(app, |store| download::summary(store, &mut w));
                    (MspResult::Ack, SysRequest::None)
                }
                MSP_DATAFLASH_READ => {
                    with_log_store(app, |store| download::read(store, &mut r, &mut w));
                    (MspResult::Ack, SysRequest::None)
                }
                MSP_DATAFLASH_ERASE => {
                    // C: `blackboxEraseAll` (`blackbox_io.c:405`); die
                    // Antwort geht sofort hinaus, das Löschen läuft in
                    // `process` in Schritten weiter und wartet nicht.
                    if let Some(df) = app.data_flash.as_deref_mut() {
                        df.erase_all();
                        start_erase = true;
                    }
                    (MspResult::Ack, SysRequest::None)
                }
                _ => dispatch(cmd, &mut r, &mut w, app),
            };
            if result == MspResult::NoReply || w.overflow() {
                return request;
            }
            let frame = encode(version, cmd, flags, result, false, w.as_slice());
            let head = frame.header();
            let tail = frame.trailer();
            if let Some(dst) = hdr.get_mut(..head.len()) {
                dst.copy_from_slice(head);
            }
            if let Some(dst) = crc.get_mut(..tail.len()) {
                dst.copy_from_slice(tail);
            }
            (request, w.len(), head.len(), tail.len())
        };
        self.out_len = payload_len;
        self.hdr = hdr;
        self.hdr_len = hdr_len;
        self.crc = crc;
        self.crc_len = crc_len;
        if start_erase {
            self.msp_erase = true;
        }
        self.start_send(io);
        request
    }

    /// C: `mspSerialSendFrame` (`msp_serial.c:363`): begonnen wird nur,
    /// wenn der Sendepuffer leer ist (`is_drained`) oder der ganze Rahmen
    /// hineinpasst; sonst wird er wie bisher verworfen. Ein begonnener
    /// Rahmen geht vollständig und in Reihenfolge hinaus — passt er nicht
    /// auf einmal, bleibt der Rest stehen und wird in späteren Aufrufen
    /// von `process` fortgesetzt, ohne zu warten (C blockiert in
    /// `serialWriteBuf`). Aufgerufen nur, wenn kein anderer Rahmen mehr
    /// unterwegs ist; das sichert `process` vor der Eingangverarbeitung.
    fn start_send(&mut self, io: &mut dyn Serial) {
        if self.sending {
            // Durch die Reihenfolge in `process` unerreichbar: ein neuer
            // Rahmen wird erst begonnen, wenn der vorige ganz draußen ist.
            return;
        }
        let total = self.hdr_len + self.out_len + self.crc_len;
        if !io.is_drained() && total > io.tx_free() {
            // Wie bisher: liest die Gegenstelle nicht und passt der
            // Rahmen nicht, wird er verworfen.
            self.out_len = 0;
            return;
        }
        self.send_pos = 0;
        self.sending = true;
        self.flush_send(io);
    }

    /// Sendet einen begonnenen Rahmen so weit, wie die Gegenstelle liest;
    /// der Rest bleibt stehen, nichts wird verworfen.
    fn flush_send(&mut self, io: &mut dyn Serial) {
        if !self.sending {
            return;
        }
        let total = self.hdr_len + self.out_len + self.crc_len;
        let remaining = total - self.send_pos;
        if !io.is_drained() && remaining > io.tx_free() {
            // Die Gegenstelle liest gerade nicht: warten.
            return;
        }
        while self.send_pos < total {
            let pos = self.send_pos;
            let offered = if pos < self.hdr_len {
                self.hdr.get(pos..self.hdr_len).unwrap_or_default()
            } else if pos < self.hdr_len + self.out_len {
                self.out_buf
                    .get(pos - self.hdr_len..self.out_len)
                    .unwrap_or_default()
            } else {
                self.crc
                    .get(pos - self.hdr_len - self.out_len..self.crc_len)
                    .unwrap_or_default()
            };
            let accepted = io.write(offered).min(offered.len());
            if accepted == 0 {
                break;
            }
            self.send_pos = pos + accepted;
        }
        if self.send_pos >= total {
            self.sending = false;
        }
    }

    /// Meldet `request`, sobald die Ausgabe gesendet ist. C wartet dafuer
    /// in einer Schleife (`waitForSerialPortToFinishTransmitting`); hier
    /// laeuft die Hauptschleife weiter und `process` fragt erneut.
    fn schedule(&mut self, io: &dyn Serial, request: SysRequest, now_ms: u32) -> SysRequest {
        if request == SysRequest::None {
            return SysRequest::None;
        }
        self.scheduled = Some((request, now_ms));
        self.process_scheduled(io, now_ms)
    }

    fn process_scheduled(&mut self, io: &dyn Serial, now_ms: u32) -> SysRequest {
        match self.scheduled {
            Some((request, since))
                if io.is_drained() || now_ms.wrapping_sub(since) >= DRAIN_WAIT_MS =>
            {
                self.scheduled = None;
                request
            }
            _ => SysRequest::None,
        }
    }

    /// C: `cliProcess` (`cli.c:9100`): Bytes einzeln an die
    /// Shell geben. `Event::Exit` beendet die CLI; ein
    /// `Request` aus einem Befehl (z. B. `save`, `bl`) wird
    /// als `SysRequest` gemeldet. Läuft ein Löschen aus `flash_erase`,
    /// nimmt die CLI keine weitere Eingabe an, verwirft aber auch keine:
    /// die Bytes bleiben im Eingangspuffer stehen.
    fn process_cli(&mut self, io: &mut dyn Serial, app: &mut App, now_ms: u32) -> SysRequest {
        let mut ctx = CliCtx {
            app,
            request: Request::None,
            batch: &mut self.batch,
            erase: &mut self.cli_erase,
            now_ms,
        };
        let table = command_table();
        // C prueft die Zeitgrenze nur, wenn ein Byte eintrifft; es beendet
        // dann die CLI wie CTRL-C (ETX).
        let expired = self.state == PortState::CliCmd
            && now_ms.wrapping_sub(self.cli_entry_ms) > CLI_CMD_TIMEOUT_MS;
        let mut request = SysRequest::None;
        let mut leave = false;
        while let Some(byte) = io.read() {
            let byte = if expired { 0x3 } else { byte };
            let mut serial_out = SerialOut(io);
            // Hält ein vollständiges Prompt zurück, solange ein Löschen
            // läuft (C: `cliPrompt` erst nach der Rückkehr aus dem Befehl).
            let mut hold = PromptHold::new(&mut serial_out, &mut self.prompt_hold);
            // C: `cliPrintErrorVa` vermerkt Fehler bei aktivem Batch; die
            // Huelle beobachtet die Ausgabe auf `###ERROR`.
            let mut watch = ErrorWatch::new(&mut hold);
            let event = self.shell.push(byte, &table, &mut ctx, &mut watch);
            watch.apply(ctx.batch);
            if let Event::Exit { reboot } = event {
                self.state = PortState::Idle;
                // C: `cliExit` (cli.c:9133) stellt mit
                // `mixerResetDisarmedMotors` (cli.c:9141) die Motoren auf
                // Aus, die während des Motortests liefen.
                merge(&mut ctx.app.motor_override, MotorOverride::Reset);
                ctx.request = Request::Exit { reboot };
            }
            if ctx.erase.is_some() {
                // Das Löschen läuft über weitere Aufrufe von `process`.
                break;
            }
            match ctx.request {
                Request::None => continue,
                Request::Exit { reboot: false } => {
                    ctx.app.vtx_request.sync_settings = true;
                    leave = true;
                    break;
                }
                Request::Exit { reboot: true } => {
                    request = SysRequest::Reboot;
                    break;
                }
                Request::Save { reboot } => {
                    request = SysRequest::Save { reboot };
                    break;
                }
                Request::BootloaderRom => {
                    request = SysRequest::BootloaderRom;
                    break;
                }
            }
        }
        // Prompt freigeben, solange kein Löschen läuft; ein laufendes
        // Löschen hält es bis «Done.» zurück (C: `cli.c:1145`).
        let keep_prompt = ctx.erase.is_some();
        let mut out = SerialOut(io);
        self.prompt_hold.end_call(&mut out, keep_prompt);
        if leave {
            return SysRequest::None;
        }
        if request != SysRequest::None {
            if request != (SysRequest::Save { reboot: false }) {
                // C: src/main/cli/cli.c:4435 (`cliRebootEx`)
                print(&mut SerialOut(io), "\r\nRebooting");
            }
            return self.schedule(io, request, now_ms);
        }
        SysRequest::None
    }

    /// Verarbeitet einen Aufruf der SERIAL-Aufgabe (100 Hz,
    /// `fc/tasks.c`): MSP- und CLI-Bytes auf einer Schnittstelle.
    /// Rueckgabe: ausstehende Systemanfrage.
    pub fn process(&mut self, io: &mut dyn Serial, app: &mut App, now_ms: u32) -> SysRequest {
        // Abbruch: ist die Verbindung weg, verfällt der ungesendete Rest.
        if !io.is_connected() {
            self.sending = false;
        }
        // C: `flashfsEraseAsync` (`flashfs.c:461`): das Löschen über MSP
        // schreitet bei jedem Aufruf um einen Schritt voran, auch wenn
        // keine Daten kommen.
        self.step_msp_erase(app);
        // C: Warteschleife von `cliFlashErase` (`cli.c:3368`): solange sie
        // läuft, nimmt die CLI keine Eingabe an, verwirft aber auch keine.
        if self.cli_erase.is_some() {
            self.step_cli_erase(io, app, now_ms);
            return SysRequest::None;
        }
        // Ein begonnener Rahmen geht vollständig hinaus, bevor neue
        // Eingangsdaten verarbeitet werden (C blockiert in
        // `serialWriteBuf`); passt der Rest gerade nicht, bleiben die
        // Bytes stehen.
        if self.sending {
            self.flush_send(io);
            if self.sending {
                return SysRequest::None;
            }
        }
        if self.scheduled.is_some() {
            return self.process_scheduled(io, now_ms);
        }
        self.scan_idle(io, app, now_ms);
        match self.state {
            PortState::Idle => self.process_pending(io, app, now_ms),
            PortState::MspPacket => self.process_packet(io, app, now_ms),
            PortState::CliActive | PortState::CliCmd => self.process_cli(io, app, now_ms),
        }
    }

    /// C: `flashfsEraseAsync` (`flashfs.c:461`): je Aufruf ein Schritt,
    /// `flashfsIsReady` (`flashfs.c:221`) beendet das Löschen.
    fn step_msp_erase(&mut self, app: &mut App) {
        if !self.msp_erase {
            return;
        }
        let done = match app.data_flash.as_deref_mut() {
            Some(df) => {
                if df.ready() {
                    true
                } else {
                    df.erase_step();
                    false
                }
            }
            None => true,
        };
        if done {
            self.msp_erase = false;
        }
    }

    /// Ein Durchlauf der Warteschleife von `cliFlashErase`
    /// (`cli.c:3368`); `EraseProgress::step` taktet wie das `delay(100)`
    /// in C höchstens alle 100 ms einen Schritt.
    fn step_cli_erase(&mut self, io: &mut dyn Serial, app: &mut App, now_ms: u32) {
        let Some(progress) = self.cli_erase.as_mut() else {
            return;
        };
        let done = match app.data_flash.as_deref_mut() {
            Some(df) => {
                let mut store = FlashStoreAdapter(df);
                let mut out = SerialOut(io);
                progress.step(&mut store, now_ms, &mut out)
            }
            // Speicher nicht mehr da: nicht endlos Punkte drucken.
            None => true,
        };
        if done {
            self.cli_erase = None;
            // C: `cliPrompt` (`cli.c:1145`) erscheint erst nach der
            // Rückkehr aus `cliFlashErase`, also nach «Done.»,
            // nicht schon nach «Erasing, please wait ...».
            let mut out = SerialOut(io);
            self.prompt_hold.end_call(&mut out, false);
        }
    }
}

impl Default for Port {
    fn default() -> Self {
        Self::new()
    }
}

/// C: `mspCommonProcessOutCommand` (`msp.c:706`) gefolgt von
/// `mspFcProcessOutCommand`: Kennungsbefehle, Fluglage-Befehle,
/// Statusbefehle, dann `MSP_REBOOT` und `MSP_EEPROM_WRITE`.
fn dispatch(cmd: u16, req: &mut Reader, w: &mut Writer, app: &mut App) -> (MspResult, SysRequest) {
    if ident::reply(cmd, &app.board.to_board_info(), w) {
        return (MspResult::Ack, SysRequest::None);
    }
    if flight::reply(cmd, &app.flight, &app.cfg, w) {
        return (MspResult::Ack, SysRequest::None);
    }
    let reply = status::reply(
        cmd,
        req,
        &app.status.to_status(&app.cfg, &app.flight),
        &app.cfg,
        w,
    );
    if let Some((result, action)) = reply {
        // C: src/main/msp/msp.c:4157 (`MSP_SET_ARMING_DISABLED`)
        match action {
            status::Action::SetArmingDisabled { disable: true, .. } => {
                app.status.arming_disable_flags |= ARMING_DISABLED_MSP;
                app.status.runaway_off = false;
            }
            status::Action::SetArmingDisabled { runaway_off, .. } => {
                app.status.arming_disable_flags &= !ARMING_DISABLED_MSP;
                app.status.runaway_off = runaway_off;
            }
            status::Action::None => {}
        }
        return (result, SysRequest::None);
    }
    // Einstellungsseiten der App. C liest `rxRuntimeState` und die Scharfschaltung im Augenblick der Anfrage.
    app.live.channels = app.flight.channels;
    app.live.armed = app.flight.armed;
    if let Some(result) = pages::reply(cmd, req, &app.live, &app.cfg, w) {
        return (result, SysRequest::None);
    }
    let hd_before = is_hd(&app.cfg);
    // C-FIX(F-138): C startet hier auch im Flug neu. Unscharf genügt: Das VTX meldet sich nach dem Einschalten.
    if cmd == pages::osd::MSP_SET_OSD_CANVAS && !hd_before && app.flight.armed {
        return (MspResult::Ack, SysRequest::None);
    }
    if let Some(result) = pages::set(cmd, req, &app.live, &mut app.cfg) {
        // Auch nach einem Fehler kann C schon einen Teil geschrieben haben
        app.note_change(config_change(cmd));
        // C: Ein HD-VTX hat sich gemeldet, `writeEEPROM` und `systemReset` (msp.c:5050)
        let request = if hd_before != is_hd(&app.cfg) && cmd == pages::osd::MSP_SET_OSD_CANVAS {
            SysRequest::Save { reboot: true }
        } else {
            SysRequest::None
        };
        return (result, request);
    }
    match cmd {
        // C: `msp.c:2536`: ohne Nutzlast `MSP_REBOOT_FIRMWARE`.
        MSP_REBOOT => {
            let mode = if req.remaining() > 0 {
                req.u8()
            } else {
                REBOOT_FIRMWARE
            };
            let request = match mode {
                REBOOT_FIRMWARE => SysRequest::Reboot,
                REBOOT_BOOTLOADER_ROM => SysRequest::BootloaderRom,
                _ => return (MspResult::Error, SysRequest::None),
            };
            w.u8(mode);
            (MspResult::Ack, request)
        }
        // C: im scharfen Zustand abgelehnt (msp.c:3837)
        MSP_EEPROM_WRITE if app.flight.armed => (MspResult::Error, SysRequest::None),
        MSP_EEPROM_WRITE => (MspResult::Ack, SysRequest::Save { reboot: false }),
        // C: `MSP_RESET_CONF` (msp.c:2747): Antwort 1, dann Neustart; im scharfen Zustand Antwort 0
        MSP_RESET_CONF => {
            let success = !app.flight.armed;
            w.u8(u8::from(success));
            if success {
                bf_config::setup::reset(&mut app.cfg, bf_config::setup::ResetReason::Msp, 0);
                app.save_unmodified = true;
                (MspResult::Ack, SysRequest::Save { reboot: true })
            } else {
                (MspResult::Ack, SysRequest::None)
            }
        }
        // C: msp.c:3822; im scharfen Zustand ohne Wirkung, aber bestätigt
        MSP_ACC_CALIBRATION => {
            app.acc_calibration |= !app.flight.armed;
            (MspResult::Ack, SysRequest::None)
        }
        // C: `MSP_SET_RAW_RC` (`msp.c:3100`): Fernsteuerkanäle in µs; der Regler holt den letzten Rahmen ab.
        MSP_SET_RAW_RC => {
            let count = req.remaining() / 2;
            let mut channels = [0; 18];
            let Some(slots) = channels.get_mut(..count) else {
                return (MspResult::Error, SysRequest::None);
            };
            for slot in slots {
                *slot = req.u16();
            }
            app.msp_channels = Some(channels);
            (MspResult::Ack, SysRequest::None)
        }
        // C: `MSP_SET_MOTOR` (`msp.c:3367`): je Motor ein u16 von aussen;
        // zu kurze Daten sind ein Fehler, ueberzaehlige wie in C
        // ignoriert. Die Werte prueft C nicht auf den Bereich. Der
        // Auftrag wartet in `App`, die Hauptschleife rechnet um.
        MSP_SET_MOTOR => {
            let count = motor_count(&app.cfg);
            if req.remaining() < count * 2 {
                (MspResult::Error, SysRequest::None)
            } else {
                let mut slots = [None; 8];
                for slot in slots.iter_mut().take(count) {
                    *slot = Some(req.u16());
                }
                merge(&mut app.motor_override, MotorOverride::Set(slots));
                (MspResult::Ack, SysRequest::None)
            }
        }
        // C: Default in `mspFcProcessOutCommand`: Fehler.
        _ => (MspResult::Error, SysRequest::None),
    }
}

/// HD-Anzeige über MSP eingestellt. C: Bedingung in `MSP_SET_OSD_CANVAS` (msp.c:5041)
fn is_hd(cfg: &Config) -> bool {
    // VIDEO_SYSTEM_HD und OSD_DISPLAYPORT_DEVICE_MSP
    cfg.get::<bf_config::gen_pg::VcdProfile>().video_system == 3
        && cfg.get::<bf_config::gen_pg::OsdConfig>().displayPortDevice == 3
}

/// Was C nach einem Setzbefehl neu berechnet.
///
/// C: `rcControlsInit` (msp.c:3176), `changePidProfile` (msp.c:3063), `pidInitConfig` (msp.c:3152, 3777),
/// `initRcProcessing` (msp.c:3279), `gyroInitFilters` und `pidInitFilters` (msp.c:3640)
fn config_change(cmd: u16) -> ConfigChange {
    match cmd {
        MSP_SET_PID | MSP_SET_PID_ADVANCED | MSP_SET_RC_TUNING => ConfigChange::Tuning,
        MSP_SET_MODE_RANGE | MSP_SELECT_SETTING => ConfigChange::Full,
        MSP_SET_FILTER_CONFIG => ConfigChange::Filters,
        MSP_SET_ADJUSTMENT_RANGE => ConfigChange::Ranges,
        _ => ConfigChange::Values,
    }
}

/// C: `VTXDEV_UNKNOWN` (drivers/vtx_common.h:57)
const VTXDEV_UNKNOWN: u8 = crate::vtx::VTXDEV_UNKNOWN;
/// C: src/main/msp/msp_protocol.h
const MSP_SET_MODE_RANGE: u16 = 35;
/// C: src/main/msp/msp_protocol.h
const MSP_SET_ADJUSTMENT_RANGE: u16 = 53;
/// C: src/main/msp/msp_protocol.h
const MSP_SET_FILTER_CONFIG: u16 = 93;
/// C: src/main/msp/msp_protocol.h
const MSP_SET_PID_ADVANCED: u16 = 95;
/// C: src/main/msp/msp_protocol.h
const MSP_SET_PID: u16 = 202;
/// C: src/main/msp/msp_protocol.h
const MSP_SET_RC_TUNING: u16 = 204;
/// C: src/main/msp/msp_protocol.h
const MSP_SELECT_SETTING: u16 = 210;

/// Zustand der Prompt-Hülle: der laufende Abgleich auf das Prompt.
#[derive(Default)]
struct PromptHoldState {
    candidate: [u8; 4],
    filled: usize,
    /// Ein vollständiges Prompt wird zurückgehalten.
    holding: bool,
}

/// Das Prompt, das die Hülle zurückhält (C: `cliPrompt`, `cli.c:1145`).
const PROMPT: &[u8; 4] = b"\r\n# ";

impl PromptHoldState {
    /// Schreibt den zurückgehaltenen Rest hinaus. `keep_prompt` hält ein
    /// vollständiges Prompt zurück (ein Löschen läuft noch); alle
    /// anderen Bytes sind normale Ausgabe und gehen sofort hinaus.
    fn end_call(&mut self, out: &mut dyn Out, keep_prompt: bool) {
        if self.holding && keep_prompt {
            return;
        }
        for index in 0..self.filled {
            if let Some(&byte) = self.candidate.get(index) {
                out.put(byte);
            }
        }
        self.filled = 0;
        self.holding = false;
    }
}

/// Hülle um `Out`, die ein vollständiges Prompt (`\r\n# `) zurückhält,
/// bis der Aufrufer es mit `end_call` freigibt oder das nächste Byte
/// kommt. C: `cliPrompt` (`cli.c:1145`) druckt das Prompt erst, nachdem
/// der Befehl zurückgekehrt ist; bei `flash_erase` kehrt C erst nach
/// «Done.» zurück. Alle anderen Bytes gehen unverändert und in
/// Reihenfolge durch.
struct PromptHold<'a> {
    inner: &'a mut dyn Out,
    state: &'a mut PromptHoldState,
}

impl<'a> PromptHold<'a> {
    fn new(inner: &'a mut dyn Out, state: &'a mut PromptHoldState) -> Self {
        Self { inner, state }
    }
}

impl Out for PromptHold<'_> {
    fn put(&mut self, byte: u8) {
        if self.state.holding {
            // Das nächste Byte löst das zurückgehaltene Prompt aus.
            self.state.end_call(self.inner, false);
        }
        let state = &mut *self.state;
        if let Some(slot) = state.candidate.get_mut(state.filled) {
            *slot = byte;
            state.filled += 1;
        }
        loop {
            let filled = state.filled;
            if filled == 0 {
                break;
            }
            let is_prompt = state
                .candidate
                .get(..filled)
                .is_some_and(|cand| PROMPT.starts_with(cand));
            if is_prompt {
                if filled == PROMPT.len() {
                    state.holding = true;
                }
                break;
            }
            // Kein Prompt-Anfang: das erste Byte ist normale Ausgabe.
            if let Some(&first) = state.candidate.first() {
                self.inner.put(first);
            }
            state.candidate.copy_within(1..filled, 0);
            state.filled = filled - 1;
        }
    }

    fn flush(&mut self) {}
}

/// Adapter: `Serial` als `bf_cli::print::Out` (C: `cliPrint` /
/// `serialWriteBuf`).
struct SerialOut<'a>(&'a mut dyn Serial);

impl Out for SerialOut<'_> {
    fn put(&mut self, byte: u8) {
        self.0.write_all(&[byte]);
    }

    fn flush(&mut self) {}
}
