// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/SIMULATOR/sitl.c
// (TCP-SITL, EEPROM in Datei, Port 5761).

mod tcp;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use bf_config::eeprom;
use bf_config::pg::{find, Config};
use bf_core::app::{run_once, App, BoardData};
use bf_core::port::{Port, Serial, SysRequest};
use bf_hal_api::clock::Clock;
use bf_hal_api::storage::Storage;
use tcp::TcpServer;

/// C: `EEPROM_SIZE` in `src/platform/SIMULATOR/target/SITL/target.h`
/// ist 32768; die Rust-SITL-Datei ist laut Vorgabe 16384 Bytes.
const EEPROM_FILE_SIZE: usize = 16384;
const DEFAULT_PORT: u16 = 5761;
const DEFAULT_EEPROM_FILE: &str = "eeprom_rs.bin";

/// C: `U_ID_0`/`U_ID_1`/`U_ID_2` in `target.h`.
const SITL_UID: [u32; 3] = [0, 1, 2];

/// `BoardData` wie im C-SITL: Board `SITL`, `gyro.sampleRateHz`
/// 1000 (`gyro_init.c:708`), `configurationState` 1
/// (`config.c:812`, nach `writeEEPROM`), keine Hardware-Revision,
/// keine `board_name`/`manufacturer_id`, Null-Signatur, MCU
/// `Unknown` (`build_config.c`, Fallback).
fn sitl_board() -> BoardData {
    BoardData {
        board_identifier: *b"SITL",
        hardware_revision: 0,
        has_max7456: false,
        capabilities: 0,
        target_name: "SITL",
        board_name: "",
        manufacturer_id: "",
        signature: [0; 32],
        mcu_type_name: "Unknown",
        configuration_state: 1,
        gyro_rate_hz: 1000,
        problems: 0,
        spi_devices: 0,
        i2c_devices: 0,
        build_date: *b"Dec 27 2026",
        build_time: *b"16:45:00",
        git_revision: *b"f2dcc02",
        build_options: &[0x4026, 0x402b, 0x401c, 0x401f, 0x0294, 0x202b],
        uid: SITL_UID,
    }
}

/// EEPROM-Datei im Speicher. `begin` loescht das Abbild,
/// `finish` schreibt die Datei (C: `configLock` in `sitl.c`).
struct FileStorage {
    path: PathBuf,
    image: Vec<u8>,
}

impl FileStorage {
    /// Datei lesen, falls vorhanden und der vollen Groesse; sonst
    /// Null-Abbild (C: `loadEEPROMFromFile` erzeugt die Datei).
    fn load(path: &PathBuf) -> Self {
        let mut image = vec![0u8; EEPROM_FILE_SIZE];
        if let Ok(data) = std::fs::read(path) {
            if data.len() == EEPROM_FILE_SIZE {
                image = data;
            }
        }
        Self {
            path: path.clone(),
            image,
        }
    }
}

impl Storage for FileStorage {
    type Error = std::io::Error;

    fn image(&self) -> &[u8] {
        &self.image
    }

    fn begin(&mut self) -> Result<(), Self::Error> {
        self.image.fill(0);
        Ok(())
    }

    fn write_word(&mut self, offset: usize, word: u32) -> Result<(), Self::Error> {
        if let Some(end) = offset.checked_add(4) {
            if let Some(slot) = self.image.get_mut(offset..end) {
                if slot.len() == 4 {
                    slot.copy_from_slice(&word.to_le_bytes());
                }
            }
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), Self::Error> {
        std::fs::write(&self.path, &self.image)
    }
}

/// SITL-spezifische Reset-Werte, die im C von `target.h` kommen und
/// im F405-ELF-Template abweichen: `cpu_overclock` =
/// `DEFAULT_CPU_OVERCLOCK` (1, `target.h:44`), `boardIdentifier`
/// = `TARGET_BOARD_IDENTIFIER` (`target.h`), `hseMhz` =
/// `SYSTEM_HSE_MHZ` (0, `target.h`), `gps_provider` =
/// `GPS_VIRTUAL` (3, `gps.h:182`; `pg/gps.c` Reset-Template
/// unter `USE_VIRTUAL_GPS`, `target.h:119`).
fn apply_sitl_resets(cfg: &mut Config) {
    if let Some(idx) = find(18) {
        cfg.set_u8(idx, 5, 1); // cpu_overclock
        for (i, byte) in b"SITL".iter().enumerate() {
            cfg.set_u8(idx, 7 + i, *byte); // boardIdentifier
        }
        cfg.set_u8(idx, 13, 0); // hseMhz
    }
    if let Some(idx) = find(30) {
        cfg.set_u8(idx, 0, 3); // gpsConfig.provider = GPS_VIRTUAL
    }
}

/// Anwendung aufbauen: EEPROM laden, sonst zuruecksetzen,
/// SITL-Werte setzen und speichern (C: `configUnlock` in `sitl.c`).
fn build_app(storage: &mut FileStorage) -> App {
    let mut cfg = Config::new();
    match eeprom::load(storage.image(), &mut cfg) {
        Ok(_) => {}
        Err(_) => {
            cfg = Config::new();
            apply_sitl_resets(&mut cfg);
            let _ = eeprom::save(storage, &mut cfg);
        }
    }
    let mut app = App::new();
    app.cfg = cfg;
    app.board = sitl_board();
    app
}

fn parse_args() -> Option<(u16, PathBuf)> {
    let mut port = DEFAULT_PORT;
    let mut eeprom_path = PathBuf::from(DEFAULT_EEPROM_FILE);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => {
                let value = args.next()?;
                port = value.parse().ok()?;
            }
            "--eeprom" => {
                eeprom_path = PathBuf::from(args.next()?);
            }
            "-h" | "--help" => {
                println!("Usage: bf-sitl [--port N] [--eeprom <file>]");
                return None;
            }
            _ => {
                eprintln!("unknown argument: {arg}");
                return None;
            }
        }
    }
    Some((port, eeprom_path))
}

fn main() -> ExitCode {
    let Some((port, eeprom_path)) = parse_args() else {
        return ExitCode::from(2);
    };
    let mut storage = FileStorage::load(&eeprom_path);
    let mut app = build_app(&mut storage);
    let server = match TcpServer::bind(port) {
        Ok(server) => server,
        Err(e) => {
            eprintln!("bind failed: {e}");
            return ExitCode::from(1);
        }
    };
    let mut server = server;
    let mut port_obj = Port::new();
    let clock = HostClock(Instant::now());
    loop {
        server.accept_new();
        server.poll();
        let request = run_once(&mut port_obj, &mut app, &mut server, &mut storage, &clock);
        server.flush_tx();
        match request {
            SysRequest::Reboot => {
                app = build_app(&mut storage);
                port_obj = Port::new();
            }
            SysRequest::BootloaderRom => return ExitCode::SUCCESS,
            SysRequest::None | SysRequest::Save { .. } => {
                if server.available() == 0 {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }
}

struct HostClock(Instant);

impl Clock for HostClock {
    fn micros(&self) -> u32 {
        self.0.elapsed().as_micros() as u32
    }

    fn millis(&self) -> u32 {
        self.0.elapsed().as_millis() as u32
    }

    fn cycles(&self) -> u32 {
        self.micros()
    }

    fn cycles_per_us(&self) -> u32 {
        1
    }
}
