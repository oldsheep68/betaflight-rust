// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/tasks.c
// (taskHandleSerial), src/main/fc/core.c (taskGyroSample, writeMotors)
// und src/main/drivers/motor.c (motorWriteAll)

//! Die Hardware unter dem Flugregler auf dem Chip: `Board` verbindet
//! Gyro, Empfänger, USB, Speicher und App mit dem `Fc` aus `bf-core`,
//! den der Scheduler in `run.rs` antreibt.
//!
//! `FcHw::motors` gibt die Reglerwerte aus; die Ausgabe richtet `run.rs`
//! ein, wenn der Regler steht. Ohne sie bleiben die Motorpins unberührt
//! (REQ-SAFE-001).
//! `Fc` selbst ist zu gross für den Stapel und liegt statisch im SRAM
//! (`run.rs`, `place::Place`).

use bf_config::gen_pg::VtxSettingsConfig;
use bf_config::pg::Config;
use bf_core::app::{run_once, App, FlightView};
use bf_core::fc::{FcHw, MotorSpeeds, Sample, Screen};
use bf_core::flight::{ArmingLocks, ConfigChange, Order};
use bf_core::motor_override::MotorOverride;
use bf_core::osd::OsdTask;
use bf_core::osd_screen::OsdScreen;
use bf_core::pilot::PilotChange;
use bf_core::port::{Port, Serial, SysRequest};
use bf_core::power::Analog;
use bf_core::sched::run::GyroSync;
use bf_core::vtx::{port_settings, Report, VtxRequest};
use bf_hal_api::clock::Clock;
use bf_hal_stm32::time::Stm32Clock;
use bf_msp::flight::EscView;

use crate::fc_wiring;
use crate::gyro_hw::GyroHw;
use crate::hal::{ConfigStorage, Gpio, UsbSerial};
use crate::place::Place;
use crate::signal_pins::SignalPins;
use crate::spi_hw::BoardSpiDevice;
use crate::uart::{uart_wiring, Options};
use crate::uart_hw::UartHw;
use crate::{motor_hw, motor_link};

/// Zustand des OSD; liegt nur mit dem Feature `osd` im Speicher.
static OSD_TASK: Place<OsdTask> = Place::new();

/// OSD-Baustein am SPI
pub type OsdHw = OsdScreen<BoardSpiDevice<'static>>;

/// Die Hardware unter dem Flugregler.
///
/// C: die Treiber unter `tasks.c`/`core.c`: `gyroUpdate` liest den
/// Gyro, der Empfangsinterrupt füllt den Empfänger, `writeMotors`
/// gibt die Motorwerte aus.
pub struct Board {
    /// Gyro-Hardware, die `sample` abfragt.
    gyro: GyroHw,
    /// Serieller Empfänger; `None`, wenn keiner konfiguriert ist.
    rx: Option<UartHw<'static>>,
    /// Videosender; `None`, wenn keiner konfiguriert ist.
    vtx: Option<VtxUart>,
    /// Anwendung mit Konfiguration, Status und Diagnosewerten.
    pub app: &'static mut App,
    /// MSP- und CLI-Zustand der USB-Verbindung.
    port: &'static mut Port,
    /// USB-Verbindung zum PC; nur der Task SERIAL redet mit ihr.
    usb: UsbSerial,
    /// Konfigurationsspeicher im Flash.
    storage: ConfigStorage,
    /// OSD-Baustein; `None`: keiner gefunden oder abgeschaltet
    osd: Option<&'static mut OsdHw>,
    /// Letzte Motorwerte des Reglers für die Diagnose
    last_motors: [f32; 8],
    /// Anfrage aus `run_once`, die die Hauptschleife nach dem
    /// Scheduler-Schritt ausführt (Neustart, Bootloader).
    request: SysRequest,
    /// Zahl der neuen Gyro-Messwerte seit dem Start.
    frames: u32,
    /// Jeder wievielte Messwert die Beschleunigung mitkommt.
    acc_divisor: u32,
    /// Summer und Schaltausgänge
    signals: SignalPins,
    gpio: &'static Gpio,
    /// Letzter Rahmen für die Gyro-Diagnose.
    #[cfg(feature = "pilot-diag")]
    last_frame: Option<bf_drivers::imu::Frame>,
}

impl Board {
    /// Baut die Hardware unter dem Regler auf. `acc_divisor` kommt
    /// aus dem Sensor-Aufbau (`sensors::build_kit`).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gpio: &'static Gpio,
        gyro: GyroHw,
        rx: Option<UartHw<'static>>,
        vtx: Option<VtxUart>,
        app: &'static mut App,
        port: &'static mut Port,
        usb: UsbSerial,
        storage: ConfigStorage,
        acc_divisor: u32,
        osd: Option<&'static mut OsdHw>,
    ) -> Self {
        // Die Pins hat `setup` aus derselben Konfiguration schon eingerichtet.
        let signals = SignalPins::from_config(&app.cfg, gpio);
        Self {
            signals,
            gpio,
            gyro,
            rx,
            vtx,
            app,
            port,
            usb,
            storage,
            osd,
            last_motors: [0.0; 8],
            request: SysRequest::None,
            frames: 0,
            acc_divisor: acc_divisor.max(1),
            #[cfg(feature = "pilot-diag")]
            last_frame: None,
        }
    }

    /// Öffnet die Empfänger-Schnittstelle nach der Konfiguration.
    ///
    /// C: die `openSerialPort`-Aufrufe der `…RxInit`-Funktionen;
    /// `None`, wenn `receiver_port` keine Schnittstelle nennt, die
    /// Verdrahtung am Board fehlt oder die Baudrate nicht möglich
    /// ist (`UartHw::open`).
    pub fn open_receiver(
        cfg: &Config,
        gpio: &'static Gpio,
        sysclk_hz: u32,
    ) -> Option<UartHw<'static>> {
        let (id, options) = fc_wiring::receiver_port(cfg)?;
        let wiring = uart_wiring(cfg, gpio, id)?;
        UartHw::open(gpio, wiring, options, sysclk_hz)
    }

    /// Öffnet die Schnittstelle des Videosenders, wenn der Empfänger sie nicht schon hat (`taken`).
    ///
    /// C: die `openSerialPort`-Aufrufe in `vtxSmartAudioInit` und `vtxTrampInit`
    pub fn open_vtx(
        cfg: &Config,
        gpio: &'static Gpio,
        sysclk_hz: u32,
        taken: Option<u8>,
    ) -> Option<VtxUart> {
        let settings = port_settings(cfg, taken)?;
        let wiring = uart_wiring(cfg, gpio, settings.id)?;
        let mut options = Options::new(settings.baud);
        options.line.two_stop_bits = settings.two_stop_bits;
        options.line.half_duplex = settings.half_duplex;
        options.push_pull = settings.push_pull;
        options.smart_audio = settings.smart_audio;
        UartHw::open(gpio, wiring, options, sysclk_hz).map(VtxUart)
    }

    /// Gyro-Hardware für die Diagnose in der Hauptschleife.
    pub fn gyro(&self) -> &GyroHw {
        &self.gyro
    }

    /// Zahl der neuen Gyro-Messwerte seit dem Start.
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Letzte Motorwerte des Reglers.
    pub fn last_motors(&self) -> &[f32; 8] {
        &self.last_motors
    }

    /// Letzter Gyro-Rahmen für die Diagnose.
    #[cfg(feature = "pilot-diag")]
    pub fn last_frame(&self) -> Option<bf_drivers::imu::Frame> {
        self.last_frame
    }

    /// Nimmt die Anfrage aus `run_once` entgegen; die Hauptschleife
    /// führt Neustart und Bootloader nach dem Schritt aus, nicht der
    /// Task.
    pub fn take_request(&mut self) -> SysRequest {
        core::mem::replace(&mut self.request, SysRequest::None)
    }
}

/// Schnittstelle des Videosenders, die nie wartet: Reicht der Platz nicht, fällt der ganze Rahmen weg.
pub struct VtxUart(UartHw<'static>);

impl Serial for VtxUart {
    fn read(&mut self) -> Option<u8> {
        self.0.read()
    }

    fn available(&self) -> usize {
        self.0.available()
    }

    fn write(&mut self, data: &[u8]) -> usize {
        self.0.write(data)
    }

    fn write_all(&mut self, data: &[u8]) {
        if self.0.tx_free() >= data.len() {
            let _ = self.0.write(data);
        }
    }

    fn tx_free(&self) -> usize {
        self.0.tx_free()
    }

    fn is_drained(&self) -> bool {
        self.0.is_drained()
    }

    fn is_connected(&self) -> bool {
        true
    }

    fn set_baud(&mut self, baud: u32) {
        self.0.set_baud(baud);
    }
}

impl FcHw for Board {
    /// C: `gyroUpdate`: nur neue Messwerte von `GyroHw::poll`; die
    /// Beschleunigung kommt so oft mit, wie `acc_divisor` vorgibt.
    fn sample(&mut self) -> Option<Sample> {
        let frame = self.gyro.poll(Stm32Clock.millis())?;
        self.frames = self.frames.wrapping_add(1);
        #[cfg(feature = "pilot-diag")]
        {
            self.last_frame = Some(frame);
        }
        let acc = self
            .frames
            .is_multiple_of(self.acc_divisor)
            .then_some(frame.acc);
        Some(Sample {
            gyro: frame.gyro,
            acc,
        })
    }

    /// C: `gyroActiveDev()`.
    fn gyro_sync(&self) -> GyroSync {
        fc_wiring::gyro_sync(
            self.gyro.mode(),
            self.gyro.stats().exti,
            self.gyro.sync_cycles(),
            self.gyro.kind().info().short_period_us,
        )
    }

    /// C: Empfangsinterrupt (z. B. `crsf.c:162`): Byte mit seiner
    /// Eintreffzeit aus `UartHw::read_timed`.
    fn rx_byte(&mut self) -> Option<(u8, u32)> {
        self.rx.as_mut()?.read_timed()
    }

    /// C: `writeMotors` (mixer.c:98)
    fn motors(&mut self, values: &[f32; 8]) {
        self.last_motors = *values;
        #[cfg(feature = "pilot-diag")]
        let test = self.app.motor_test_values.as_ref();
        #[cfg(not(feature = "pilot-diag"))]
        let test = None;
        motor_hw::write(&motor_link::select(values, test));
    }

    fn motor_speeds(&mut self) -> Option<MotorSpeeds> {
        motor_hw::speeds()
    }

    fn esc_views(&mut self, out: &mut [EscView; 8]) {
        motor_hw::esc_views(out);
    }

    /// Aufträge, die `Fc` nicht selbst erledigt, hier die DShot-Befehle.
    fn order(&mut self, order: &Order) {
        if let Some(action) = motor_link::action(order) {
            motor_hw::perform(action);
        }
    }

    /// C: `taskHandleSerial`: nur dieser Task redet mit USB.
    /// `app.flight` bekommt die übergebene Momentaufnahme; Neustart
    /// und Bootloader führt die Hauptschleife nach dem Schritt aus
    /// ([`Board::take_request`]).
    fn serial(&mut self, view: &FlightView) {
        self.app.flight = view.clone();
        let request = run_once(
            self.port,
            self.app,
            &mut self.usb,
            &mut self.storage,
            &Stm32Clock,
        );
        if request != SysRequest::None {
            self.request = request;
        }
    }

    /// Holt den Auftrag von App oder Befehlszeile ab und leert ihn.
    fn motor_override(&mut self) -> Option<MotorOverride> {
        self.app.motor_override.take()
    }

    fn msp_channels(&mut self) -> Option<[u16; 18]> {
        self.app.msp_channels.take()
    }

    fn config_change(&mut self) -> Option<(ConfigChange, &Config)> {
        let change = self.app.config_change.take()?;
        Some((change, &self.app.cfg))
    }

    fn acc_calibration(&mut self) -> bool {
        core::mem::take(&mut self.app.acc_calibration)
    }

    fn acc_calibrated(&mut self, zero: [i16; 3], trims: [i16; 2]) {
        self.app.acc_calibrated(zero, trims);
    }

    fn pilot_changed(&mut self, change: &PilotChange, cfg: &Config) {
        self.app.pilot_changed(change, cfg);
    }

    fn arming_locks(&self) -> ArmingLocks {
        self.app.arming_locks()
    }

    /// C: `usbVcpIsActive` (serial_usb_vcp.c:307).
    fn usb_connected(&self) -> bool {
        self.usb.is_connected()
    }

    fn analog(&self) -> Analog {
        self.app.status.analog
    }

    fn configurator_active(&self) -> bool {
        self.port.configurator_active(Stm32Clock.millis())
    }

    fn screen(&mut self) -> Option<Screen<'_>> {
        // Ohne das Feature fällt so auch die ganze Zeichenarbeit aus dem Programm.
        if !cfg!(feature = "osd") {
            return None;
        }
        let osd = self.osd.as_deref_mut()?;
        Some((osd, &|| Stm32Clock.micros()))
    }

    fn osd_task(&mut self, cfg: &Config) -> Option<&'static mut OsdTask> {
        OSD_TASK.put(|| OsdTask::new(cfg))
    }

    fn core_temperature(&self) -> i16 {
        self.app.status.cpu_temp_c
    }

    fn vtx_port(&mut self) -> Option<&mut dyn Serial> {
        self.vtx.as_mut().map(|port| port as &mut dyn Serial)
    }

    fn vtx_changed(&mut self, settings: &VtxSettingsConfig, save: bool) {
        self.app.vtx_changed(settings, save);
    }

    fn vtx_report(&mut self, report: &Report) {
        self.app.vtx_report(report);
    }

    fn vtx_request(&mut self) -> Option<(VtxRequest, &Config)> {
        self.app.take_vtx_request()
    }

    /// Wartet nie: Reicht der Platz im Sendepuffer nicht, fällt der ganze Rahmen weg; C wartet in `serialWriteBuf`.
    fn send_telemetry(&mut self, data: &[u8]) {
        if let Some(port) = &mut self.rx {
            if port.tx_free() >= data.len() {
                let _ = port.write(data);
            }
        }
    }

    fn beep(&mut self, on: bool) {
        self.signals.beep(self.gpio, on);
        #[cfg(feature = "pilot-diag")]
        {
            let [count, errors] = &mut self.app.fc_diag.beeper;
            *count += u32::from(self.signals.beeper.is_some());
            // Der Eingang folgt dem Ausgang nach wenigen Takten.
            cortex_m::asm::delay(100);
            *errors += u32::from(!self.signals.beeper_settled(self.gpio, on));
        }
    }

    fn pinio(&mut self, index: usize, on: bool) {
        self.signals.set_pinio(self.gpio, index, on);
    }

    /// C: `micros()`.
    fn micros(&self) -> u32 {
        Stm32Clock.micros()
    }

    /// C: `millis()`.
    fn millis(&self) -> u32 {
        Stm32Clock.millis()
    }

    /// C: `dshotStreamingCommandsAreEnabled`. Ohne Motorausgabe `false`, dann lässt sich mit DShot nicht scharfschalten.
    fn dshot_ready(&mut self) -> bool {
        motor_hw::commands_ready()
    }
}
