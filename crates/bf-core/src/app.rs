// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/tasks.c (SERIAL 100 Hz,
// SYSTEM 10 Hz) und src/main/msp/msp.c

use crate::dataflash::DataFlash;
use crate::flight::{ArmingLocks, ConfigChange};
use crate::live_status::LiveStatus;
use crate::motor_override::MotorOverride;
use crate::pilot::PilotChange;
use crate::port::{Port, Serial, SysRequest};
use crate::vtx::{Report, VtxRequest};
use bf_cli::value::Profiles;
use bf_config::gen_pg::VtxSettingsConfig;
use bf_config::pg::Config;
use bf_flight::shared::disable;
use bf_hal_api::clock::Clock;
use bf_hal_api::storage::Storage;
// `pub use`, damit die Firmware-Schicht (`bf-fw-stm32`) den Typ in
// ihrer `FcHw`-Implementierung benennen kann, ohne selbst von
// `bf-msp` abzuhängen.
use bf_msp::flight::pack_modes;
pub use bf_msp::flight::FlightView;
use bf_msp::ident::BoardInfo;
pub use bf_msp::pages::Live;
use bf_msp::status::Status;

/// Laufzeitwerte fuer `MSP_STATUS` (`msp.c:1195`), wie
/// `bf_msp::status::Status`, aber mit statischen Texten.
/// C: `statusData` / `MSP_STATUS` in `msp.c`.
#[derive(Clone, Debug, Default)]
pub struct StatusData {
    pub cycle_time_us: u16,
    pub i2c_errors: u16,
    pub spi_errors: u16,
    pub sensors: u16,
    pub load_percent: u16,
    /// Nur die Sperren von App und Befehlszeile; die übrigen stehen in `FlightView::arming_disable`.
    pub arming_disable_flags: u32,
    /// C: `runawayTakeoffTemporarilyDisabled`
    pub runaway_off: bool,
    pub reboot_required: bool,
    pub cpu_temp_c: i16,
    /// Rohwerte des Analogwandlers für die Akkuüberwachung
    pub analog: crate::power::Analog,
}

/// Text bis zum ersten Nullbyte. C: `strlen`
fn until_zero(text: &[u8]) -> &[u8] {
    text.split(|&b| b == 0).next().unwrap_or_default()
}

impl StatusData {
    /// Kopie fuer die MSP-Antworten (`bf_msp::status::reply`).
    pub fn to_status<'a>(&self, cfg: &'a Config, flight: &FlightView) -> Status<'a> {
        let names = cfg.get::<bf_config::gen_pg::PilotConfig>();
        Status {
            cycle_time_us: self.cycle_time_us,
            i2c_errors: self.i2c_errors,
            sensors: self.sensors,
            load_percent: self.load_percent,
            arming_disable_flags: self.arming_disable_flags
                | flight.arming_disable & !(disable::CLI | disable::MSP),
            reboot_required: self.reboot_required,
            cpu_temp_c: self.cpu_temp_c,
            box_states: pack_modes(flight, &core::array::from_fn::<u8, 64, _>(|i| i as u8)),
            craft_name: until_zero(&names.craftName),
            pilot_name: until_zero(&names.pilotName),
        }
    }
}

/// Kennungsdaten fuer `MSP_BOARD_INFO` / `MSP_BUILD_INFO`
/// (`msp.c:706`), wie `bf_msp::ident::BoardInfo`, aber mit
/// statischen Texten und eigenen Byte-Arrays.
#[derive(Clone, Debug, Default)]
pub struct BoardData {
    pub board_identifier: [u8; 4],
    pub hardware_revision: u16,
    pub has_max7456: bool,
    pub capabilities: u8,
    pub target_name: &'static str,
    pub board_name: &'static str,
    pub manufacturer_id: &'static str,
    pub signature: [u8; 32],
    pub mcu_type_name: &'static str,
    pub configuration_state: u8,
    pub gyro_rate_hz: u16,
    pub problems: u32,
    pub spi_devices: u8,
    pub i2c_devices: u8,
    pub build_date: [u8; 11],
    pub build_time: [u8; 8],
    pub git_revision: [u8; 7],
    pub build_options: &'static [u16],
    pub uid: [u32; 3],
}

impl BoardData {
    /// Kopie fuer die MSP-Antworten (`bf_msp::ident::reply`).
    pub fn to_board_info(&self) -> BoardInfo<'_> {
        BoardInfo {
            board_identifier: self.board_identifier,
            hardware_revision: self.hardware_revision,
            has_max7456: self.has_max7456,
            capabilities: self.capabilities,
            target_name: self.target_name,
            board_name: self.board_name,
            manufacturer_id: self.manufacturer_id,
            signature: self.signature,
            mcu_type_name: self.mcu_type_name,
            configuration_state: self.configuration_state,
            gyro_rate_hz: self.gyro_rate_hz,
            problems: self.problems,
            spi_devices: self.spi_devices,
            i2c_devices: self.i2c_devices,
            build_date: &self.build_date,
            build_time: &self.build_time,
            git_revision: &self.git_revision,
            build_options: self.build_options,
            uid: self.uid,
        }
    }
}

/// Diagnosewerte des Gyro-Sensors fuer `gyro_stats`, nur mit
/// `pilot-diag`. Die Werte fuellt T-640; hier bleibt die Struktur
/// leer, solange kein Sensor eingebaut ist.
#[cfg(feature = "pilot-diag")]
#[derive(Clone, Copy, Debug, Default)]
pub struct GyroDiag {
    pub sensor: &'static str,
    pub mode: &'static str,
    pub exti: u32,
    pub done: u32,
    pub aborted: u32,
    pub frames: u32,
    pub min_us: u32,
    pub max_us: u32,
    pub dma_us: u32,
    pub gyro: [i16; 3],
    pub acc: [i16; 3],
    pub temp: i16,
}

/// Ein Task des Flugreglers fuer `fc_stats`, nur mit `pilot-diag`.
/// Die Hauptschleife legt die Werte nach jedem Scheduler-Schritt ab.
#[cfg(feature = "pilot-diag")]
#[derive(Clone, Copy, Debug, Default)]
pub struct FcTaskDiag {
    /// C: `taskName` (`tasks.c`)
    pub name: &'static str,
    /// C: `runCount`
    pub runs: u32,
    /// Mittlere Ausfuehrungsdauer in µs (`averageExecutionTimeUs`).
    pub avg_us: u32,
    /// Laengste Ausfuehrungsdauer in µs (`maxExecutionTimeUs`).
    pub max_us: u32,
}

/// Diagnosewerte des Flugreglers fuer `fc_stats`, nur mit
/// `pilot-diag`. Die Hauptschleife legt die Daten nach jedem
/// Scheduler-Schritt in `App` ab; der Befehl druckt sie.
#[cfg(feature = "pilot-diag")]
#[derive(Clone, Copy, Debug, Default)]
pub struct FcDiag {
    /// `false`: kein Gyro, der Regler laeuft nicht; `fc_stats`
    /// druckt dann nur die Zeile `fc = off`.
    pub on: bool,
    /// Systemlast in Prozent (`getAverageSystemLoadPercent`).
    pub load_percent: u16,
    /// Je Task Name, Laeufe, mittlere und laengste Dauer in µs.
    pub tasks: [FcTaskDiag; crate::fc::TASKS],
    /// C: `ARMING_FLAG(ARMED)`
    pub armed: bool,
    /// C: `getArmingDisableFlags()` als Bits.
    pub arming_disable: u32,
    /// Die ersten vier Motorwerte des Reglers
    pub motors: [f32; 4],
    /// Bytes des Stapels, die seit dem Start nie benutzt wurden.
    pub stack_free: u32,
    /// Schaltvorgänge am Summer seit dem Start und wie oft der Pin danach nicht den gewollten Pegel hatte
    pub beeper: [u32; 2],
    /// DMA-Übertragungen der Motorausgabe seit dem Start
    pub motor_sent: u32,
}

/// Diagnosewerte des Barometers fuer `baro_stats`, nur mit `pilot-diag`.
#[cfg(feature = "pilot-diag")]
#[derive(Clone, Copy, Debug, Default)]
pub struct BaroDiag {
    pub sensor: &'static str,
    /// Pa
    pub pressure: i32,
    /// 0,01 °C
    pub temperature: i32,
    pub samples: u32,
    pub bus_errors: u32,
}

/// Analogeingänge für `adc_stats`, nur mit `pilot-diag`.
#[cfg(feature = "pilot-diag")]
#[derive(Clone, Copy, Debug, Default)]
pub struct AdcDiag {
    /// Rohwerte 0..4095
    pub battery: u16,
    pub current: u16,
    pub rssi: u16,
    /// Versorgungsspannung in mV, 0 = Wandler läuft nicht
    pub vref_mv: u16,
    /// °C
    pub core_c: i16,
    pub overruns: u32,
}

/// Ergebnis des Selbsttests einer seriellen Schnittstelle für `uart_test`, nur mit `pilot-diag`.
#[cfg(feature = "pilot-diag")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UartDiag {
    /// Zurückgehörte Bytes
    pub bytes: u32,
    pub missing: u32,
    pub wrong: u32,
    /// Vom Chip überschrieben oder ohne Platz im Puffer
    pub lost: u32,
    /// Grösste Abweichung der Dauer von der Baudrate
    pub off_permille: u32,
}

/// Flash-Speicher und OSD für `flash_test`, nur mit `pilot-diag`.
#[cfg(feature = "pilot-diag")]
#[derive(Clone, Copy, Debug, Default)]
pub struct FlashDiag {
    /// Kennung, auch wenn der Baustein unbekannt ist
    pub jedec: u32,
    pub size_kib: u32,
    /// OSDM-Register des OSD-Bausteins, 27 = gefunden
    pub osd: u8,
    pub state: &'static str,
    pub pages: u32,
    pub errors: u32,
    pub bus_errors: u32,
    pub program_ms: u32,
    pub erase_ms: u32,
}

/// Auftrag an den Motortest aus der Befehlszeile, nur mit `pilot-diag`.
/// Die Hauptschleife nimmt ihn mit `take` zurück und führt ihn aus; die
/// Grenzen prüft der Befehl schon beim Ablegen. C: kein Vorbild, wie die
/// anderen Diagnosebefehle in `commands.rs`.
#[cfg(feature = "pilot-diag")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotorOrder {
    /// `motor_test <motor> <wert>`: Motor 1 bis 4, Wert 48 bis 200
    Start { motor: u8, value: u16 },
    /// `motor_test stop`
    Stop,
}

/// Anwendungsdaten: Konfiguration, Profile und Kennungs-/Statusdaten.
/// C: die globalen `*Config()`-Zugriffe und `statusData` in `msp.c` /
/// `cli.c`.
pub struct App {
    pub cfg: Config,
    pub status: StatusData,
    pub board: BoardData,
    /// Momentaufnahme der Flugdaten für die MSP-Flugnachrichten
    /// (`bf_msp::flight`). Der Aufrufer füllt sie; Standard ist alles 0.
    pub flight: FlightView,
    /// Werte für die Einstellungsseiten, die nicht in der Konfiguration stehen. Kanäle und Scharfschaltung
    /// kommen aus `flight`, den Rest füllt die Firmware beim Start.
    pub live: Live,
    /// Werte für `status` und `tasks`; `live_status::collect` füllt sie.
    pub live_status: LiveStatus,
    /// Geänderte Einstellungen, die die laufende Flugsteuerung noch nicht kennt; `Fc` holt sie ab.
    pub config_change: Option<ConfigChange>,
    /// Aufträge an den Videosender, die `Fc` abholt.
    pub vtx_request: VtxRequest,
    /// Wartender Auftrag an die Motoren aus MSP (`MSP_SET_MOTOR`) und
    /// Befehlszeile (Befehl `motor`, Verlassen der CLI); `None`, wenn
    /// keiner ansteht. Die Hauptschleife holt ihn über
    /// `FcHw::motor_override` ab und leert ihn dabei.
    /// C: die Zugriffe auf `motor_disarmed` (msp.c:3373, cli.c:4967).
    pub motor_override: Option<MotorOverride>,
    /// Rahmen aus `MSP_SET_RAW_RC`, fehlende Kanäle 0. C: `mspFrame` (src/main/rx/msp.c:36)
    pub msp_channels: Option<[u16; 18]>,
    /// `defaults` speichert wie C `writeUnmodifiedConfigToEEPROM`
    /// (src/main/cli/cli.c:5280): `run_once` prueft dann mit
    /// `prepare_save_unmodified` statt `prepare_save` und setzt den
    /// Zustand nicht auf "eingerichtet". Der Befehl setzt das Flag
    /// zusammen mit der Speicheranfrage, `run_once` nimmt es zurueck.
    pub save_unmodified: bool,
    /// Die App will den Beschleunigungssensor kalibrieren; `Fc` holt den Auftrag ab.
    /// C: `MSP_ACC_CALIBRATION` (msp.c:3822)
    pub acc_calibration: bool,
    /// Die Flugsteuerung hat Einstellungen geändert, die `run_once` ohne Neustart speichert.
    /// C: `saveConfigAndNotify` (config.c:848)
    pub save_pending: bool,
    /// Datenspeicher der Aufzeichnung, wie ihn die Firmware bereitstellt;
    /// `None` (zu Beginn): Board ohne Chip, die Zugriffe verhalten sich
    /// wie im Original ohne erkannten Baustein (`NoFlash`).
    /// C: `flashfs*`/`flash*` (src/main/io/flashfs.c,
    /// src/main/drivers/flash/flash.h).
    pub data_flash: Option<&'static mut dyn DataFlash>,
    #[cfg(feature = "pilot-diag")]
    pub gyro_diag: GyroDiag,
    #[cfg(feature = "pilot-diag")]
    pub gyro_diag_reset: bool,
    #[cfg(feature = "pilot-diag")]
    pub fc_diag: FcDiag,
    #[cfg(feature = "pilot-diag")]
    pub baro_diag: BaroDiag,
    #[cfg(feature = "pilot-diag")]
    pub adc_diag: AdcDiag,
    #[cfg(feature = "pilot-diag")]
    pub flash_diag: FlashDiag,
    #[cfg(feature = "pilot-diag")]
    pub flash_test_start: bool,
    /// Schnittstelle 1..=6; `None`: nicht vorhanden oder nicht geprüft
    #[cfg(feature = "pilot-diag")]
    pub uart_diag: [Option<UartDiag>; 6],
    /// Abgeschlossene Selbsttests
    #[cfg(feature = "pilot-diag")]
    pub uart_test_runs: u32,
    #[cfg(feature = "pilot-diag")]
    pub uart_test_start: bool,
    /// Der Selbsttest hört am RX-Pin statt am TX-Pin mit, dafür braucht es eine Brücke
    #[cfg(feature = "pilot-diag")]
    pub uart_test_wire: bool,
    /// Auftrag des Befehls `motor_test`; `None`, wenn keiner ansteht
    #[cfg(feature = "pilot-diag")]
    pub motor_order: Option<MotorOrder>,
    /// Werte des laufenden Motortests für den Regler-Weg, sonst `None`
    #[cfg(feature = "pilot-diag")]
    pub motor_test_values: Option<[f32; 8]>,
}

impl App {
    pub fn new() -> Self {
        Self {
            cfg: Config::new(),
            status: StatusData::default(),
            board: BoardData::default(),
            flight: FlightView::default(),
            live: Live::default(),
            live_status: LiveStatus::default(),
            config_change: None,
            vtx_request: VtxRequest::default(),
            motor_override: None,
            msp_channels: None,
            save_unmodified: false,
            acc_calibration: false,
            save_pending: false,
            data_flash: None,
            #[cfg(feature = "pilot-diag")]
            gyro_diag: GyroDiag::default(),
            #[cfg(feature = "pilot-diag")]
            gyro_diag_reset: false,
            #[cfg(feature = "pilot-diag")]
            fc_diag: FcDiag::default(),
            #[cfg(feature = "pilot-diag")]
            baro_diag: BaroDiag::default(),
            #[cfg(feature = "pilot-diag")]
            adc_diag: AdcDiag::default(),
            #[cfg(feature = "pilot-diag")]
            flash_diag: FlashDiag::default(),
            #[cfg(feature = "pilot-diag")]
            flash_test_start: false,
            #[cfg(feature = "pilot-diag")]
            uart_diag: [None; 6],
            #[cfg(feature = "pilot-diag")]
            uart_test_runs: 0,
            #[cfg(feature = "pilot-diag")]
            uart_test_start: false,
            #[cfg(feature = "pilot-diag")]
            uart_test_wire: false,
            #[cfg(feature = "pilot-diag")]
            motor_order: None,
            #[cfg(feature = "pilot-diag")]
            motor_test_values: None,
        }
    }
}

impl App {
    /// Aktive Profile für die Befehlszeile.
    /// C: `getPidProfileIndexToUse` und verwandte (cli.c)
    pub fn profiles(&self) -> Profiles {
        let system = self.cfg.get::<bf_config::gen_pg::SystemConfig>();
        Profiles {
            pid: system.pidProfileIndex,
            rate: system.activeRateProfile,
            battery: system.activeBatteryProfile,
        }
    }

    /// Übernimmt das Ergebnis der Kalibrierung und merkt das Speichern vor.
    ///
    /// C: `performAccelerometerCalibration` (acceleration_init.c:451)
    pub fn acc_calibrated(&mut self, zero: [i16; 3], trims: [i16; 2]) {
        let acc = self.cfg.get_mut::<bf_config::gen_pg::AccelerometerConfig>();
        [
            acc.accZero_values_roll,
            acc.accZero_values_pitch,
            acc.accZero_values_yaw,
        ] = zero;
        [
            acc.accelerometerTrims_values_roll,
            acc.accelerometerTrims_values_pitch,
        ] = trims;
        acc.accZero_values_calibrationCompleted = 1;
        self.save_pending = true;
    }

    /// Übernimmt, was Schalter, Knüppel oder `vtxInit` am Videosender geändert haben; die übrigen
    /// Felder können noch ungespeicherte Eingaben der Befehlszeile tragen.
    pub fn vtx_changed(&mut self, settings: &VtxSettingsConfig, save: bool) {
        let to = self.cfg.get_mut::<VtxSettingsConfig>();
        (to.band, to.channel, to.power) = (settings.band, settings.channel, settings.power);
        if save {
            (to.freq, to.pitModeFreq) = (settings.freq, settings.pitModeFreq);
            self.save_pending = true;
        }
    }

    /// Zustand des Videosenders für `MSP_VTX_CONFIG` und `MSP2_GET_VTX_DEVICE_STATUS`.
    pub fn vtx_report(&mut self, report: &Report) {
        let live = &mut self.live;
        (live.vtx_type, live.vtx_pit, live.vtx_ready) = (report.kind, report.pit, report.ready);
        live.vtx_status.0 = report.status;
        live.vtx_status_len = report.status_len;
    }

    /// Holt die Aufträge an den Videosender ab.
    pub fn take_vtx_request(&mut self) -> Option<(VtxRequest, &Config)> {
        let request = core::mem::take(&mut self.vtx_request);
        (request != VtxRequest::default()).then_some((request, &self.cfg))
    }

    /// Was die Flugsteuerung wissen muss, bevor sie scharfschaltet.
    pub fn arming_locks(&self) -> ArmingLocks {
        let flags = self.status.arming_disable_flags;
        ArmingLocks {
            msp: flags & disable::MSP != 0,
            cli: flags & disable::CLI != 0,
            runaway_off: self.status.runaway_off,
        }
    }

    /// Übernimmt, was der Pilot an den Knüppeln und Schaltern geändert hat.
    pub fn pilot_changed(&mut self, change: &PilotChange, cfg: &Config) {
        change.copy(cfg, &mut self.cfg);
        self.save_pending |= change.save;
    }

    /// Belegter und ganzer Platz der Einstellungen für `status`.
    /// C: `getEEPROMConfigSize`, `getEEPROMStorageSize` (config_eeprom.c:385)
    pub fn note_config_size(&mut self, image: &[u8]) {
        let hardware = &mut self.live_status.hardware;
        hardware.config_space = image.len() as u32;
        hardware.config_size = bf_config::eeprom::check(image).unwrap_or(0) as u32;
    }

    /// Merkt eine Änderung vor; von mehreren gilt die weitestgehende.
    pub fn note_change(&mut self, change: ConfigChange) {
        self.config_change = self.config_change.max(Some(change));
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

/// Ein Durchlauf der Hauptschleife: `Port::process` und Speichern.
/// Rueckgabe `Reboot` oder `BootloaderRom` fuehrt der Aufrufer aus. `port`
/// lebt so lange wie die Verbindung: Er haelt halbe Rahmen, den CLI-Zustand
/// und Wartezeiten zwischen den Durchlaeufen.
///
/// C: `taskHandleSerial` (`fc/tasks.c`) mit `writeEEPROM`. Misslingt das
/// Speichern, haelt C an (`failureMode`); hier unterbleibt der Neustart,
/// damit die Aenderungen im RAM erhalten bleiben.
pub fn run_once<S: Storage>(
    port: &mut Port,
    app: &mut App,
    io: &mut dyn Serial,
    st: &mut S,
    clk: &impl Clock,
) -> SysRequest {
    let mut request = port.process(io, app, clk.millis());
    if core::mem::take(&mut app.save_pending) && request == SysRequest::None {
        request = SysRequest::Save { reboot: false };
    }
    match request {
        SysRequest::Save { reboot } => {
            // C: `writeEEPROM`, bei `defaults` dagegen
            // `writeUnmodifiedConfigToEEPROM` (config.c:795).
            if core::mem::take(&mut app.save_unmodified) {
                bf_config::setup::prepare_save_unmodified(
                    &mut app.cfg,
                    app.board.gyro_rate_hz as u32,
                );
            } else {
                bf_config::setup::prepare_save(&mut app.cfg, app.board.gyro_rate_hz as u32);
            }
            app.board.configuration_state = app
                .cfg
                .get::<bf_config::gen_pg::SystemConfig>()
                .configurationState;
            let saved = bf_config::eeprom::save(st, &mut app.cfg).is_ok();
            app.note_config_size(st.image());
            // C liest nach dem Schreiben alles neu ein (`writeReadEeprom`, msp.c)
            app.note_change(ConfigChange::Full);
            app.vtx_request.reload_table = true;
            if saved && reboot {
                SysRequest::Reboot
            } else {
                SysRequest::None
            }
        }
        request => request,
    }
}
