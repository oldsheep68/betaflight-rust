// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/init.c und
// src/main/fc/tasks.c (Hauptschleife)

use bf_config::gen_pg::{OsdConfig, StatusLedConfig, SystemConfig};
use bf_config::pg::Config;
#[cfg(feature = "pilot-diag")]
use bf_core::app::FcTaskDiag;
#[cfg(feature = "pilot-diag")]
use bf_core::app::MotorOrder;
use bf_core::app::{run_once, App};
#[cfg(feature = "pilot-diag")]
use bf_core::fc::TASKS;
use bf_core::fc::{id as task_id, Fc};
use bf_core::live_status::{collect, Hardware};
use bf_core::log_flash::LogFlash;
use bf_core::motor_override::motor_count;
use bf_core::osd::fit_canvas;
use bf_core::osd_screen;
use bf_core::port::{Port, SysRequest};
use bf_core::power::Analog;
#[cfg(feature = "pilot-diag")]
use bf_core::sched::Scheduler;
use bf_drivers::gyro_read::ReadMode;
use bf_hal_api::clock::Clock;
use bf_hal_api::storage::Storage;
use bf_hal_stm32::clock::ClockSource;
use bf_hal_stm32::gpio::{Mode, Pin};
use bf_hal_stm32::time::{init_time, Stm32Clock};
use bf_io::osd::Display as _;
use cortex_m::asm::wfi;

#[cfg(feature = "hw")]
use crate::adc::source;
#[cfg(feature = "stm32f4")]
use crate::adc::{adc_wiring, gyro_tx_stream};
#[cfg(feature = "stm32g474")]
use crate::adc_g4::adc_wiring;
use crate::adc_hw::AdcHw;
#[cfg(feature = "stm32f4")]
use crate::baro::baro_wiring;
use crate::baro::{spi_baro, Baro, BaroTask};
use crate::board::{board_data, BoardDef};
use crate::config::load_config;
use crate::crash::{self, CLEARED};
use crate::fc_hw::{Board, OsdHw, VtxUart};
#[cfg(feature = "pilot-diag")]
use crate::flash::FlashTest;
use crate::flash::{flash_wiring, osd_bus, spi_wiring};
use crate::gyro_hw::GyroHw;
use crate::hal::{self, boot, Clocks, ConfigStorage, Gpio, UsbSerial};
#[cfg(feature = "stm32f4")]
use crate::i2c_hw::I2cDevice;
use crate::led::led_on;
use crate::motor_hw;
#[cfg(feature = "pilot-diag")]
use crate::motor_test::MotorTest;
use crate::place::Place;
use crate::sensors::{build_kit, status_flags, SensorKit};
#[cfg(feature = "pilot-diag")]
use crate::sensors::{diag_times, mode_name};
#[cfg(feature = "hw")]
use crate::signal_pins::{boot_beep, init_pulls, SignalPins};
use crate::spi_hw::{init_spi, BoardSpiDevice, SpiRegisters};
#[cfg(feature = "pilot-diag")]
use crate::uart::uart_wiring;
#[cfg(feature = "pilot-diag")]
use crate::uart_hw::self_test;
use bf_drivers::flash::detect::{detect, Flash};
#[cfg(feature = "pilot-diag")]
use bf_drivers::flash::{m25p16::M25p16, FlashChip};
#[cfg(feature = "pilot-diag")]
use bf_hal_api::spi::SpiDevice;

/// UID des Chips: drei Worte, nur lesen.
///
/// C: `getBoardSignature` / `U_ID_0` in
/// `src/platform/STM32/startup/system_stm32f4xx.c` und `target.h`.
#[cfg(feature = "hw")]
fn read_uid() -> [u32; 3] {
    // SAFETY: Dort liegt die UID des Chips; die
    // drei Worte werden nur gelesen (`read_volatile`).
    unsafe {
        let base = hal::UID_BASE as *const u32;
        [
            base.read_volatile(),
            base.add(1).read_volatile(),
            base.add(2).read_volatile(),
        ]
    }
}

/// Takt der Motorausgabe in µs, wenn nur der Motortest sie treibt
#[cfg(feature = "pilot-diag")]
const MOTOR_PERIOD_US: u32 = 1000;

/// Peripherie, die in beiden Wegen nach jedem Schritt der
/// Hauptschleife läuft: Barometer, Analogwandler, Flash-Test,
/// UART-Selbsttest, Motortest und LED. Keiner der Sensoren wartet
/// blockierend; der UART-Selbsttest und der Motortest laufen nur auf
/// ausdrücklichen Befehl der Befehlszeile.
///
/// C: die zyklischen Aufrufe der Hauptschleife ausserhalb der Tasks
/// (`src/main/fc/tasks.c`).
struct AfterStep {
    baro: Option<(BaroTask, BaroBus)>,
    adc: Option<AdcHw>,
    #[cfg(feature = "pilot-diag")]
    flash: Option<(M25p16, BoardSpiDevice<'static>, FlashTest)>,
    #[cfg(feature = "pilot-diag")]
    motor_test: MotorTest,
    /// Der Motortest treibt die Ausgabe selbst
    #[cfg(feature = "pilot-diag")]
    motors_ready: bool,
    /// Der Flugregler treibt die Ausgabe
    #[cfg(feature = "pilot-diag")]
    fc_drives: bool,
    #[cfg(feature = "pilot-diag")]
    next_motor_us: u32,
    motor_busy: u16,
    #[cfg(feature = "pilot-diag")]
    stack: crate::stack::Watermark,
    #[cfg(feature = "pilot-diag")]
    sysclk_hz: u32,
    led: Option<Pin>,
    source: ClockSource,
    cleared: bool,
}

/// Anschluss des Barometers.
#[cfg(feature = "hw")]
enum BaroBus {
    /// Der G4 hat eine andere I2C-Einheit, für die noch ein Treiber fehlt.
    #[cfg(feature = "stm32f4")]
    I2c(I2cDevice<'static>),
    Spi(SpiRegisters<'static>),
}

impl AfterStep {
    /// Ein Messauftrag aus `pilot-diag` läuft und braucht jeden Durchlauf.
    fn test_running(&self) -> bool {
        #[cfg(feature = "pilot-diag")]
        {
            self.motors_ready
                || self
                    .flash
                    .as_ref()
                    .is_some_and(|(_, _, test)| test.state() == "RUNNING")
        }
        #[cfg(not(feature = "pilot-diag"))]
        false
    }

    /// Ein Durchlauf der zyklischen Peripherie, wie die bisherige
    /// Schleife in `run` ihn nach jedem Schritt macht.
    fn step(&mut self, app: &mut App, gpio: &Gpio, now_ms: u32) {
        #[cfg(feature = "pilot-diag")]
        {
            self.stack.step(16, crate::stack::word);
            app.fc_diag.stack_free = self.stack.free_bytes();
        }
        if let Some((task, bus)) = &mut self.baro {
            let now_us = Stm32Clock.micros();
            let (_new, _errors) = match bus {
                #[cfg(feature = "stm32f4")]
                BaroBus::I2c(bus) => {
                    let new = task.step(bus, now_us);
                    app.status.i2c_errors = bus.errors as u16;
                    (new, bus.errors)
                }
                BaroBus::Spi(bus) => {
                    let new = task.step(bus, now_us);
                    app.status.spi_errors = bus.device.errors as u16;
                    (new, bus.device.errors)
                }
            };
            #[cfg(feature = "pilot-diag")]
            if _new {
                app.baro_diag = bf_core::app::BaroDiag {
                    sensor: task.name(),
                    pressure: task.pressure,
                    temperature: task.temperature,
                    samples: task.samples,
                    bus_errors: _errors,
                };
            }
        }
        if let Some(adc) = &mut self.adc {
            adc.step(Stm32Clock.micros());
            app.status.cpu_temp_c = adc.internal.core_c;
            app.status.analog = Analog {
                battery: adc.raw(source::BATTERY),
                current: adc.raw(source::CURRENT),
                vref_mv: adc.internal.vref_mv,
            };
            #[cfg(feature = "pilot-diag")]
            {
                app.adc_diag = bf_core::app::AdcDiag {
                    battery: adc.raw(source::BATTERY),
                    current: adc.raw(source::CURRENT),
                    rssi: adc.raw(source::RSSI),
                    vref_mv: adc.internal.vref_mv,
                    core_c: adc.internal.core_c,
                    overruns: adc.overruns(),
                };
            }
        }
        #[cfg(feature = "pilot-diag")]
        if let Some((chip, bus, test)) = &mut self.flash {
            if core::mem::take(&mut app.flash_test_start) {
                test.start(now_ms);
            }
            test.step(chip, bus);
            app.flash_diag.state = test.state();
            app.flash_diag.pages = test.pages;
            app.flash_diag.errors = test.errors;
            app.flash_diag.bus_errors = bus.errors;
            app.flash_diag.program_ms = test.program_ms;
            app.flash_diag.erase_ms = test.erase_ms;
        }
        #[cfg(feature = "pilot-diag")]
        if core::mem::take(&mut app.uart_test_start) {
            for (id, diag) in (1..).zip(app.uart_diag.iter_mut()) {
                *diag = uart_wiring(&app.cfg, gpio, id)
                    .and_then(|wiring| self_test(gpio, wiring, self.sysclk_hz, app.uart_test_wire));
            }
            app.uart_test_runs += 1;
        }
        #[cfg(feature = "pilot-diag")]
        {
            // Auftrag der Befehlszeile. Ohne Flugregler richtet erst der
            // erste gültige die Ausgabe ein.
            if let Some(order) = core::mem::take(&mut app.motor_order) {
                match order {
                    MotorOrder::Start { motor, value } => {
                        if self.motor_test.start(motor, value, now_ms)
                            && !self.motors_ready
                            && !self.fc_drives
                        {
                            self.motors_ready = motor_hw::init(
                                &app.cfg,
                                self.sysclk_hz,
                                motor_count(&app.cfg),
                                self.motor_busy,
                                MOTOR_PERIOD_US,
                            );
                            self.next_motor_us = Stm32Clock.micros();
                        }
                    }
                    MotorOrder::Stop => self.motor_test.stop(),
                }
            }
            if self.fc_drives {
                let values = self.motor_test.values(now_ms);
                app.motor_test_values = self.motor_test.active().then_some(values);
            }
            // Alle 1000 µs ein Takt; nach Ablauf des Auftrags geht es mit
            // Wert 0 weiter. Zeitvergleich mit `wrapping_sub`.
            if self.motors_ready {
                let now_us = Stm32Clock.micros();
                let due = now_us.wrapping_sub(self.next_motor_us) as i32;
                if due >= 0 {
                    // Nach einer langen Pause neu einrasten, statt
                    // Aufhole-Takte zu senden.
                    self.next_motor_us = if due >= MOTOR_PERIOD_US as i32 {
                        now_us.wrapping_add(MOTOR_PERIOD_US)
                    } else {
                        self.next_motor_us.wrapping_add(MOTOR_PERIOD_US)
                    };
                    motor_hw::write(&self.motor_test.values(now_ms));
                }
            }
        }
        if let Some(led) = self.led {
            // C: ledSet (src/main/drivers/light_led.c)
            let inverted = app.cfg.get::<StatusLedConfig>().inversion & 1 != 0;
            let _ = gpio.write(led, led_on(now_ms, self.source) == inverted);
        }
        if !self.cleared && now_ms >= 10_000 {
            crash::store(CLEARED);
            self.cleared = true;
        }
    }
}

/// Startablauf der Pilotfirmware, einzige Funktion, die `main` aufruft.
///
/// C: `init` (`src/main/fc/init.c`), `checkForBootLoaderRequest` und
/// `systemClockSetHSEValue` (`system_stm32f4xx.c`), `config_eeprom_load`
/// und die Hauptschleife `taskHandleSerial` (`fc/tasks.c`).
#[cfg(feature = "hw")]
pub fn run(def: &'static BoardDef) -> ! {
    #[cfg(feature = "pilot-diag")]
    let stack = crate::stack::paint();
    hal::init_persistent();
    boot::check_bootloader_request();

    if crash::needs_bootloader(crash::load()) {
        crash::store(CLEARED);
        boot::reset_to_bootloader();
    }

    if !hal::chip_ok() {
        loop {
            wfi();
        }
    }

    let clocks = hal::init_clock(u32::from(def.hse_mhz));
    init_time(clocks.sysclk_hz);

    let Some(parts) = setup(def, &clocks) else {
        on_crash();
    };
    let Parts {
        gpio,
        app,
        port,
        serial,
        storage,
        gyro,
        osd,
        #[cfg_attr(not(feature = "pilot-diag"), allow(unused_mut))]
        mut after,
    } = parts;
    #[cfg(feature = "pilot-diag")]
    {
        after.stack = stack;
    }
    match gyro {
        Some(gyro) => match build_fc(
            def,
            gpio,
            app,
            port,
            serial,
            storage,
            gyro,
            clocks.sysclk_hz,
            after.motor_busy,
            osd,
        ) {
            Built::Fc(start) => {
                #[cfg(feature = "pilot-diag")]
                {
                    after.fc_drives = true;
                }
                run_fc(start, gpio, after)
            }
            // Ohne aufbaubare Sensoren läuft die bisherige
            // Schleife weiter, der Gyro bleibt für die Diagnose lesbar.
            Built::Plain(plain) => run_plain(gpio, plain, after),
            Built::Failed => on_crash(),
        },
        // Fehlt der Gyro, läuft die bisherige Schleife mit USB,
        // damit App und Befehlszeile erreichbar bleiben.
        None => run_plain(
            gpio,
            Plain {
                storage,
                app,
                serial,
                port,
                gyro: None,
            },
            after,
        ),
    }
}

// Grosse Teile liegen statisch; Aufbau in eigenen Funktionen, die ihren Stapel vor der Hauptschleife freigeben.
#[cfg(feature = "hw")]
static GPIO: Place<Gpio> = Place::new();
#[cfg(feature = "hw")]
static APP: Place<App> = Place::new();
#[cfg(feature = "hw")]
static PORTS: Place<([i8; 7], usize)> = Place::new();
#[cfg(feature = "hw")]
static PORT: Place<Port> = Place::new();
#[cfg(feature = "hw")]
static FC: Place<Fc<Board>> = Place::new();

/// Was `setup` der Hauptschleife übergibt.
#[cfg(feature = "hw")]
struct Parts {
    gpio: &'static Gpio,
    app: &'static mut App,
    port: &'static mut Port,
    serial: UsbSerial,
    storage: ConfigStorage,
    gyro: Option<GyroHw>,
    osd: Option<&'static mut OsdHw>,
    after: AfterStep,
}

/// Teile der Schleife ohne Regler.
#[cfg(feature = "hw")]
struct Plain {
    storage: ConfigStorage,
    app: &'static mut App,
    serial: UsbSerial,
    port: &'static mut Port,
    gyro: Option<GyroHw>,
}

/// Der fertige Regler mit den Perioden seiner Tasks.
#[cfg(feature = "hw")]
struct FcStart {
    fc: &'static mut Fc<Board>,
    sample_looptime_us: u32,
    serial_period_us: i32,
}

#[cfg(feature = "hw")]
enum Built {
    Fc(FcStart),
    Plain(Plain),
    Failed,
}

/// Eigene Funktion, damit die Kopie der Konfiguration den Stapel nur kurz belegt.
#[cfg(feature = "hw")]
#[inline(never)]
fn load_app_config(app: &mut App, storage: &ConfigStorage, def: &'static BoardDef) {
    app.cfg = load_config(storage.image(), def);
}

/// Eine halbe Sekunde Blinken und Ton beim Start. Läuft vor `usb::init`, damit der PC nicht auf Antworten wartet.
///
/// C: src/main/fc/init.c:779
#[cfg(feature = "hw")]
fn boot_signal(def: &BoardDef, gpio: &Gpio, signals: &SignalPins, beep: bool) {
    let wait = |ms: u32| {
        let start = Stm32Clock.millis();
        while Stm32Clock.millis().wrapping_sub(start) < ms {}
    };
    for step in 0..10 {
        if let Some(led) = def.led {
            let _ = gpio.write(led, step % 2 == 0);
        }
        wait(25);
        signals.beep(gpio, beep);
        wait(25);
        signals.beep(gpio, false);
    }
}

/// Hardware und App aufbauen. `None`: USB oder ein statischer Platz fehlt.
#[cfg(feature = "hw")]
#[inline(never)]
fn setup(def: &'static BoardDef, clocks: &Clocks) -> Option<Parts> {
    let gpio: &'static Gpio = GPIO.put(|| hal::new_gpio(def.allowed_pins))?;
    if let Some(led) = def.led {
        let _ = gpio.configure(led, Mode::Output { high: false });
    }

    let storage = hal::config_storage();
    let app = APP.put(App::new)?;
    load_app_config(app, &storage, def);
    // C: src/main/fc/init.c:540
    hal::reboot_for_clock(app.cfg.get::<SystemConfig>().cpu_overclock);
    app.board = board_data(def, read_uid());

    init_pulls(&app.cfg, gpio);
    let signals = SignalPins::from_config(&app.cfg, gpio);
    signals.init(gpio);
    boot_signal(def, gpio, &signals, boot_beep(&app.cfg));

    let serial = hal::init_usb(gpio, clocks, def.usb_product)?;

    // Gyro erst nach `usb::init`, damit ein fehlender Sensor die
    // Verbindung zum PC nicht verhindert. Bei Fehler weiterlaufen.
    // Die DMA-Ströme stehen vorher fest: Der Analogwandler hat Vorrang.
    #[cfg(feature = "stm32f4")]
    let (adc_wiring, gyro_tx) = {
        let wiring = adc_wiring(&app.cfg, gpio);
        let gyro_tx = gyro_tx_stream(wiring.as_ref());
        (wiring, gyro_tx)
    };
    // Der Gyro hat auf dem G4 feste Kanäle.
    #[cfg(feature = "stm32g474")]
    let (adc_wiring, gyro_tx) = (adc_wiring(&app.cfg, |pin| gpio.check(pin)), 0);
    let gyro_hw = GyroHw::init(&app.cfg, gpio, clocks.sysclk_hz, def.gyros, gyro_tx).ok();
    // C: `gyro.sampleRateHz`, für die Anzeige in der App und die Prüfung beim Speichern.
    app.board.gyro_rate_hz = gyro_hw.as_ref().map_or(0, GyroHw::rate_hz);

    let (ports, port_count) = PORTS.put(|| crate::uart::port_list(&app.cfg, gpio))?;
    app.live = bf_core::app::Live {
        motor_count: motor_count(&app.cfg) as u8,
        gyro_detected: u8::from(gyro_hw.is_some()),
        gyro_rate_hz: u32::from(app.board.gyro_rate_hz),
        features: bf_core::flight::runtime_features(&app.cfg),
        osd_flags: 1,   // OSD_FLAGS_OSD_FEATURE, das Gerät trägt `init_osd` ein
        vtx_type: 0xFF, // VTXDEV_UNKNOWN
        ports: ports.get(..*port_count).unwrap_or_default(),
        ..Default::default()
    };

    let baro = init_baro(&app.cfg, gpio, clocks.sysclk_hz);

    app.status.sensors = status_flags(&app.cfg, gyro_hw.is_some(), baro.is_some());
    // C: `spiBusDeviceRegister` und `i2cBusDeviceRegister` zählen nur Sensoren.
    let spi_baro = matches!(baro, Some((_, BaroBus::Spi(_))));
    app.board.spi_devices = u8::from(gyro_hw.is_some()) + u8::from(spi_baro);
    app.board.i2c_devices = u8::from(baro.is_some() && !spi_baro);
    app.live_status.hardware =
        hardware(app.status.sensors, clocks, gyro_hw.as_ref(), baro.as_ref());
    app.note_config_size(storage.image());

    let adc = adc_wiring.and_then(|wiring| AdcHw::new(gpio, wiring));

    let motor_busy = motor_hw::busy(adc_wiring.as_ref().filter(|_| adc.is_some()), gyro_tx);

    init_log_flash(app, gpio, clocks.sysclk_hz);
    #[cfg(feature = "pilot-diag")]
    let flash = init_flash(app, gpio, clocks.sysclk_hz);
    let osd = init_osd(app, gpio, clocks.sysclk_hz);

    let after = AfterStep {
        baro,
        adc,
        #[cfg(feature = "pilot-diag")]
        flash,
        #[cfg(feature = "pilot-diag")]
        motor_test: MotorTest::new(),
        #[cfg(feature = "pilot-diag")]
        motors_ready: false,
        #[cfg(feature = "pilot-diag")]
        fc_drives: false,
        #[cfg(feature = "pilot-diag")]
        next_motor_us: Stm32Clock.micros(),
        motor_busy,
        #[cfg(feature = "pilot-diag")]
        stack: crate::stack::Watermark::new(0),
        #[cfg(feature = "pilot-diag")]
        sysclk_hz: clocks.sysclk_hz,
        led: def.led,
        source: clocks.source,
        cleared: false,
    };

    Some(Parts {
        gpio,
        app,
        port: PORT.put(Port::new)?,
        serial,
        storage,
        gyro: gyro_hw,
        osd,
        after,
    })
}

/// Eigene Funktion wie [`load_app_config`]: die Konfiguration bleibt nicht auf dem Stapel.
#[cfg(feature = "hw")]
#[inline(never)]
fn load_kit(storage: &ConfigStorage, def: &'static BoardDef, gyro: &GyroHw) -> Option<SensorKit> {
    let cfg = load_config(storage.image(), def);
    build_kit(&cfg, gyro.kind(), gyro.rate_hz())
}

/// Empfänger und Videosender öffnen und die Periode des SERIAL-Tasks bestimmen, siehe [`load_kit`].
#[cfg(feature = "hw")]
#[inline(never)]
fn open_uarts(
    storage: &ConfigStorage,
    def: &'static BoardDef,
    gpio: &'static Gpio,
    sysclk_hz: u32,
) -> (
    Option<crate::uart_hw::UartHw<'static>>,
    Option<VtxUart>,
    i32,
) {
    let cfg = load_config(storage.image(), def);
    let rx = Board::open_receiver(&cfg, gpio, sysclk_hz);
    // C: `rxInit` kommt vor den Videosendern (init.c:807), die MSP-Schnittstellen danach.
    let taken = rx
        .as_ref()
        .and_then(|_| crate::fc_wiring::receiver_port(&cfg))
        .map(|(id, _)| id);
    let vtx = Board::open_vtx(&cfg, gpio, sysclk_hz, taken);
    (rx, vtx, crate::fc_wiring::serial_period_us(&cfg))
}

/// Sensoren und Regler aufbauen.
#[cfg(feature = "hw")]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn build_fc(
    def: &'static BoardDef,
    gpio: &'static Gpio,
    app: &'static mut App,
    port: &'static mut Port,
    serial: UsbSerial,
    storage: ConfigStorage,
    gyro: GyroHw,
    sysclk_hz: u32,
    motor_busy: u16,
    osd: Option<&'static mut OsdHw>,
) -> Built {
    // Der Regler hält eine eigene Kopie der Konfiguration vom
    // Start (aus demselben Speicherabbild geladen, also
    // zunächst gleich `app.cfg`): Änderungen aus der
    // Befehlszeile wirken wie bisher erst nach dem Speichern
    // mit Neustart, weil dann beide Kopien neu geladen werden.
    // Sie entsteht für jeden Schritt neu, statt über alle Aufrufe auf dem Stapel zu liegen.
    let kit = match load_kit(&storage, def, &gyro) {
        // Takt 0 würde den Scheduler durch 0 teilen lassen.
        Some(kit) if kit.sample_looptime_us != 0 => kit,
        _ => {
            return Built::Plain(Plain {
                storage,
                app,
                serial,
                port,
                gyro: Some(gyro),
            })
        }
    };
    let sample_looptime_us = kit.sample_looptime_us;
    let (rx, vtx, serial_period_us) = open_uarts(&storage, def, gpio, sysclk_hz);
    let fc = FC.put(|| {
        let cfg = load_config(storage.image(), def);
        let board = Board::new(
            gpio,
            gyro,
            rx,
            vtx,
            app,
            port,
            serial,
            storage,
            kit.acc_divisor,
            osd,
        );
        Fc::new(
            cfg,
            kit.gyro,
            kit.acc,
            kit.acc_cfg,
            kit.pid_denom,
            kit.target_looptime_us,
            board,
        )
    });
    match fc {
        Some(fc) => {
            // Scheitert das, etwa weil das Protokoll nicht DShot ist, bleiben die Motorpins unberührt.
            // C: `motorDevInit` und `motorEnable` (src/main/fc/init.c:1060)
            let cfg = &fc.hw.app.cfg;
            let count = motor_count(cfg);
            motor_hw::init(cfg, sysclk_hz, count, motor_busy, kit.target_looptime_us);
            Built::Fc(FcStart {
                fc,
                sample_looptime_us,
                serial_period_us,
            })
        }
        None => Built::Failed,
    }
}

/// Der Weg mit Flugregler: `Scheduler::step` treibt den `Fc`, der
/// Task SERIAL ruft über `FcHw::serial` USB, MSP und Befehlszeile.
///
/// C: `scheduler()` (`src/main/scheduler/scheduler.c`) mit den Tasks
/// aus `tasks.c`; `Fc::new` entspricht `fc.boot` (`init.c`).
#[cfg(feature = "hw")]
fn run_fc(start: FcStart, gpio: &'static Gpio, mut after: AfterStep) -> ! {
    let FcStart {
        fc,
        sample_looptime_us,
        serial_period_us,
    } = start;
    let mut sched = fc.configured_scheduler(sample_looptime_us as i32);
    sched.init(&Stm32Clock);
    // Freigabe wie `tasksInit` (tasks.c:568): SERIAL, GYRO, FILTER,
    // PID, ACC, ATTITUDE, RX und BEEPER; SYSTEM trägt `init` selbst ein.
    for task in [
        task_id::SERIAL,
        task_id::GYRO,
        task_id::FILTER,
        task_id::PID,
        task_id::ACC,
        task_id::ATTITUDE,
        task_id::RX,
        task_id::BEEPER,
    ] {
        sched.set_enabled(task, true);
    }
    sched.set_enabled(task_id::PINIOBOX, fc.pinio_used());
    let power = fc.power_tasks();
    sched.set_enabled(task_id::BATTERY_VOLTAGE, power.voltage);
    let voltage_period_us = (1_000_000 / power.voltage_hz) as i32;
    sched.reschedule(task_id::BATTERY_VOLTAGE, voltage_period_us, &Stm32Clock);
    sched.set_enabled(task_id::BATTERY_CURRENT, power.current);
    sched.set_enabled(task_id::BATTERY_ALERTS, power.alerts);
    sched.set_enabled(task_id::TELEMETRY, fc.telemetry_used());
    sched.set_enabled(task_id::VTXCTRL, fc.vtx_used());
    // C: src/main/fc/tasks.c:717
    let framerate_hz = u32::from(fc.cfg.get::<OsdConfig>().framerate_hz).max(1);
    sched.reschedule(task_id::OSD, (1_000_000 / framerate_hz) as i32, &Stm32Clock);
    sched.set_enabled(task_id::OSD, fc.osd_used());
    sched.reschedule(task_id::SERIAL, serial_period_us, &Stm32Clock);
    sched.enable_gyro();

    let mut last_ms = Stm32Clock.millis();
    loop {
        let now_ms = Stm32Clock.millis();
        sched.step(fc, &Stm32Clock);
        fc.apply(&mut sched, &Stm32Clock);

        // C: MSP_STATUS (msp.c:1200/1209): Zykluszeit des PID-Tasks
        // und Systemlast, begrenzt auf 100 Prozent.
        fc.hw.app.status.cycle_time_us = sched.task_delta_time_us(task_id::PID) as u16;
        fc.hw.app.status.load_percent = sched.average_system_load_percent().min(100);

        // Alle 16 ms
        if now_ms / 16 != last_ms / 16 {
            let mode = fc.hw.gyro().mode();
            let live = &mut fc.hw.app.live_status;
            live.hardware.gyro_locked = matches!(mode, ReadMode::IntDma | ReadMode::Int);
            live.hardware.gyro_dma = mode == ReadMode::IntDma;
            collect(live, &fc.flight.rc, &mut sched);
            #[cfg(feature = "pilot-diag")]
            {
                fill_fc_diag(fc, &sched);
                fill_gyro_diag_fc(fc);
            }
        }

        // Akku, Barometer, Analogwandler und LED höchstens einmal je Millisekunde. Zwischen zwei Gyro-Takten braucht
        // der Scheduler die Zeit: Nach jedem Schritt ausgeführt, kamen auf dem F411 ACC, ATTITUDE und RX nur noch
        // wenige Male je Sekunde dran.
        if now_ms != last_ms || after.test_running() {
            after.step(fc.hw.app, gpio, now_ms);
        }
        last_ms = now_ms;

        // Neustart und Bootloader-Anforderung aus `run_once` führt
        // die Hauptschleife nach dem Schritt aus, nicht der Task.
        match fc.hw.take_request() {
            SysRequest::Reboot => {
                motor_hw::disable();
                crash::store(CLEARED);
                boot::reset();
            }
            SysRequest::BootloaderRom => {
                motor_hw::disable();
                crash::store(CLEARED);
                boot::reset_to_bootloader();
            }
            SysRequest::None | SysRequest::Save { .. } => {}
        }
    }
}

/// Der bisherige Weg ohne Regler: die einfache Schleife mit USB,
/// damit App und Befehlszeile erreichbar bleiben. Mit `gyro` bleibt
/// der Sensor für die Diagnose lesbar, gefiltert wird nicht.
#[cfg(feature = "hw")]
fn run_plain(gpio: &'static Gpio, plain: Plain, mut after: AfterStep) -> ! {
    let Plain {
        mut storage,
        app,
        mut serial,
        port,
        gyro: mut gyro_hw,
    } = plain;
    #[cfg(feature = "pilot-diag")]
    let mut last_frame = None::<bf_drivers::imu::Frame>;
    loop {
        let now_ms = Stm32Clock.millis();
        if let Some(gyro) = &mut gyro_hw {
            #[cfg(feature = "pilot-diag")]
            {
                if app.gyro_diag_reset {
                    gyro.reset_period_stats();
                    app.gyro_diag_reset = false;
                }
            }
            #[cfg(feature = "pilot-diag")]
            if let Some(frame) = gyro.poll(now_ms) {
                last_frame = Some(frame);
            }
            #[cfg(not(feature = "pilot-diag"))]
            let _ = gyro.poll(now_ms);
            #[cfg(feature = "pilot-diag")]
            {
                fill_gyro_diag_plain(app, gyro, last_frame.as_ref());
            }
        } else {
            #[cfg(feature = "pilot-diag")]
            {
                app.gyro_diag.sensor = "NONE";
                app.gyro_diag.mode = "NONE";
            }
        }
        after.step(app, gpio, now_ms);
        let request = run_once(port, app, &mut serial, &mut storage, &Stm32Clock);
        match request {
            SysRequest::Reboot => {
                motor_hw::disable();
                crash::store(CLEARED);
                boot::reset();
            }
            SysRequest::BootloaderRom => {
                motor_hw::disable();
                crash::store(CLEARED);
                boot::reset_to_bootloader();
            }
            SysRequest::None | SysRequest::Save { .. } => {}
        }
    }
}

type BoardLogFlash = LogFlash<Flash, BoardSpiDevice<'static>>;

/// Datenspeicher; `App` hält die Referenz darauf.
static LOG_FLASH: Place<BoardLogFlash> = Place::new();

/// Bus einrichten, Flash-Chip suchen und der App als Datenspeicher geben. Nur einmal aufrufen.
///
/// C: `flashInit` und `flashfsInit` (src/main/fc/init.c)
fn init_log_flash(app: &mut App, gpio: &'static Gpio, sysclk_hz: u32) {
    let Some(wiring) = flash_wiring(&app.cfg, gpio) else {
        return;
    };
    init_spi(gpio, &wiring);
    let Some(cs) = wiring.flash_cs else {
        return;
    };
    let mut bus = BoardSpiDevice::new(gpio, wiring.bus, cs, sysclk_hz);
    let Some(chip) = detect(&mut bus) else {
        return;
    };
    if let Some(log) = LOG_FLASH.put(|| LogFlash::new(chip, bus)) {
        app.data_flash = Some(log);
    }
}

static OSD: Place<OsdHw> = Place::new();

/// OSD-Baustein suchen, wenn die Einstellungen ihn verlangen. Nur einmal aufrufen, nach [`init_log_flash`].
///
/// C: src/main/fc/init.c:951
#[cfg(feature = "hw")]
#[inline(never)]
fn init_osd(app: &mut App, gpio: &'static Gpio, sysclk_hz: u32) -> Option<&'static mut OsdHw> {
    if !cfg!(feature = "osd") || !osd_screen::wanted(&app.cfg) {
        return None;
    }
    let wiring = spi_wiring(&app.cfg, gpio, osd_bus(&app.cfg)?)?;
    let cs = wiring.osd_cs?;
    // Den Bus des Datenspeichers hat `init_log_flash` schon eingerichtet.
    if flash_wiring(&app.cfg, gpio).map(|flash| flash.bus) != Some(wiring.bus) {
        init_spi(gpio, &wiring);
    }
    let device = BoardSpiDevice::new(gpio, wiring.bus, cs, sysclk_hz);
    let screen = OsdHw::detect(device, &app.cfg)?;
    let (cols, rows) = screen.size();
    fit_canvas(&mut app.cfg, (cols, rows));
    app.live_status.hardware.osd = Some(("MAX7456", cols, rows));
    // C: OSD_FLAGS_OSD_HARDWARE_MAX_7456 und OSD_FLAGS_OSD_DEVICE_DETECTED (msp.c:1034)
    app.live.osd_flags |= 1 << 4 | 1 << 5;
    OSD.put(|| screen)
}

/// Angaben für `status`. `sensors` wie aus [`status_flags`].
#[cfg(feature = "hw")]
fn hardware(
    sensors: u16,
    clocks: &Clocks,
    gyro: Option<&GyroHw>,
    baro: Option<&(BaroTask, BaroBus)>,
) -> Hardware {
    let gyro_name = gyro.map_or("", |g| g.kind().info().name);
    let acc_name = if sensors & 1 != 0 { gyro_name } else { "" };
    let (stack_size, stack_top) = crate::stack::bounds();
    Hardware {
        clock_mhz: (clocks.sysclk_hz / 1_000_000) as u16,
        // C: SystemSYSCLKSource, SystemPLLSource; ohne Quarz läuft der Chip direkt am HSI
        clock_source: match clocks.source {
            ClockSource::Hse => "PLLP-HSE",
            ClockSource::Hsi if clocks.sysclk_hz > 16_000_000 => "PLLP-HSI",
            ClockSource::Hsi => "HSI",
        },
        stack_size,
        stack_top,
        gyro: gyro_name,
        sensors: [
            acc_name,
            baro.map_or("", |(task, _)| task.name()),
            "",
            "",
            "",
            "",
        ],
        ..Hardware::default()
    }
}

/// Barometer an I2C oder SPI suchen.
#[cfg(feature = "hw")]
fn init_baro(cfg: &Config, gpio: &'static Gpio, sysclk_hz: u32) -> Option<(BaroTask, BaroBus)> {
    // Beim Suchen antworten fehlende Bausteine nicht, das zählt nicht als Fehler.
    let (baro, bus) = if let Some(wiring) = spi_baro(cfg, gpio) {
        init_spi(gpio, &wiring.spi);
        let device = BoardSpiDevice::new(gpio, wiring.spi.bus, wiring.cs, sysclk_hz);
        let mut bus = SpiRegisters::new(device);
        let baro = Baro::detect(&mut bus, wiring.hardware)?;
        bus.device.errors = 0;
        (baro, BaroBus::Spi(bus))
    } else {
        #[cfg(feature = "stm32g474")]
        return None;
        #[cfg(feature = "stm32f4")]
        {
            let wiring = baro_wiring(cfg, gpio)?;
            let mut bus = I2cDevice::new(gpio, wiring, sysclk_hz);
            let baro = Baro::detect(&mut bus, wiring.hardware)?;
            bus.errors = 0;
            (baro, BaroBus::I2c(bus))
        }
    };
    Some((BaroTask::new(baro, Stm32Clock.micros()), bus))
}

/// OSD-Baustein lesen und NOR-Flash für `flash_test` öffnen, nur mit `pilot-diag`; der Bus ist schon eingerichtet.
/// Der Test hat eigene Treiber neben dem Datenspeicher. Jeder Zugriff endet, bevor der nächste beginnt; während
/// des Tests darf nur niemand den Datenspeicher löschen oder beschreiben.
#[cfg(feature = "pilot-diag")]
fn init_flash(
    app: &mut App,
    gpio: &'static Gpio,
    sysclk_hz: u32,
) -> Option<(M25p16, BoardSpiDevice<'static>, FlashTest)> {
    let wiring = flash_wiring(&app.cfg, gpio)?;
    if let Some(cs) = wiring.osd_cs {
        // wie max7456Init bis zur Prüfung von OSDM
        let mut bus = BoardSpiDevice::new(gpio, wiring.bus, cs, sysclk_hz);
        bus.set_max_clock(5_000_000);
        bus.transfer(&[&[0xFF]], &mut []);
        let mut osdm = [0];
        bus.transfer(&[&[0x8C]], &mut osdm);
        app.flash_diag.osd = osdm[0];
    }
    let mut bus = BoardSpiDevice::new(gpio, wiring.bus, wiring.flash_cs?, sysclk_hz);
    bus.set_max_clock(5_000_000);
    bus.delay_ms(50);
    let mut id = [0u8; 4];
    bus.transfer(&[&[0x9F]], &mut id);
    app.flash_diag.jedec = u32::from_be_bytes([0, id[0], id[1], id[2]]);
    let mut chip = M25p16::identify(app.flash_diag.jedec)?;
    chip.configure(&mut bus);
    app.flash_diag.size_kib = chip.geometry().total_size / 1024;
    Some((chip, bus, FlashTest::new()))
}

/// Legt die Werte für `fc_stats` in `App` ab, nur mit `pilot-diag`.
#[cfg(feature = "pilot-diag")]
fn fill_fc_diag(fc: &mut Fc<Board>, sched: &Scheduler<Fc<Board>, TASKS>) {
    let view = fc.view();
    let motors = *fc.hw.last_motors();
    let load = sched.average_system_load_percent().min(100);
    let mut tasks = [FcTaskDiag::default(); TASKS];
    for (slot, index) in tasks.iter_mut().zip(0..TASKS) {
        let info = sched.info(index);
        *slot = FcTaskDiag {
            name: info.task_name,
            runs: info.run_count,
            // C: `averageExecutionTimeUs` ist in Zehnteln µs.
            avg_us: info.average_execution_time_10th_us / 10,
            max_us: info.max_execution_time_us,
        };
    }
    let diag = &mut fc.hw.app.fc_diag;
    diag.on = true;
    diag.motor_sent = motor_hw::SENT.load(core::sync::atomic::Ordering::Relaxed);
    diag.load_percent = load;
    diag.tasks = tasks;
    diag.armed = view.armed;
    diag.arming_disable = view.arming_disable;
    for (slot, value) in diag.motors.iter_mut().zip(motors.iter()) {
        *slot = *value;
    }
}

/// Gyro-Diagnose im Regler-Weg, nur mit `pilot-diag`.
#[cfg(feature = "pilot-diag")]
fn fill_gyro_diag_fc(fc: &mut Fc<Board>) {
    if fc.hw.app.gyro_diag_reset {
        fc.hw.gyro().reset_period_stats();
        fc.hw.app.gyro_diag_reset = false;
    }
    let (sensor, mode, stats, frames, last_frame) = {
        let gyro = fc.hw.gyro();
        (
            gyro.kind().info().name,
            mode_name(gyro.mode()),
            gyro.stats(),
            fc.hw.frames(),
            fc.hw.last_frame(),
        )
    };
    let times = diag_times(&stats, Stm32Clock.cycles_per_us());
    let app = &mut fc.hw.app;
    app.gyro_diag.sensor = sensor;
    app.gyro_diag.mode = mode;
    app.gyro_diag.exti = stats.exti;
    app.gyro_diag.done = stats.done;
    app.gyro_diag.aborted = stats.aborted;
    app.gyro_diag.frames = frames;
    app.gyro_diag.min_us = times.min_us;
    app.gyro_diag.max_us = times.max_us;
    app.gyro_diag.dma_us = times.dma_us;
    if let Some(frame) = last_frame {
        app.gyro_diag.gyro = frame.gyro;
        app.gyro_diag.acc = frame.acc;
        app.gyro_diag.temp = frame.temp_c.unwrap_or(0);
    }
}

/// Gyro-Diagnose im Weg ohne Regler, nur mit `pilot-diag`. Ohne
/// `Sensors` zählt C hier keine Rahmen, darum bleibt `frames` 0.
#[cfg(feature = "pilot-diag")]
fn fill_gyro_diag_plain(app: &mut App, gyro: &GyroHw, last_frame: Option<&bf_drivers::imu::Frame>) {
    let stats = gyro.stats();
    let times = diag_times(&stats, Stm32Clock.cycles_per_us());
    app.gyro_diag.sensor = gyro.kind().info().name;
    app.gyro_diag.mode = mode_name(gyro.mode());
    app.gyro_diag.exti = stats.exti;
    app.gyro_diag.done = stats.done;
    app.gyro_diag.aborted = stats.aborted;
    app.gyro_diag.frames = 0;
    app.gyro_diag.min_us = times.min_us;
    app.gyro_diag.max_us = times.max_us;
    app.gyro_diag.dma_us = times.dma_us;
    if let Some(frame) = last_frame {
        app.gyro_diag.gyro = frame.gyro;
        app.gyro_diag.acc = frame.acc;
        app.gyro_diag.temp = frame.temp_c.unwrap_or(0);
    }
}

/// Absturz: Zähler erhöhen, dann neu starten.
///
/// C: `checkForBootLoaderRequest` (`system_stm32f4xx.c`) und
/// `systemReset`.
#[cfg(feature = "hw")]
pub fn on_crash() -> ! {
    motor_hw::disable();
    crash::store(crash::after_crash(crash::load()));
    boot::reset();
}
