// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_mpu.c
//! Gyro-Hardware auf SPI1 (STM32F4): Erkennung und Einrichtung ueber
//! blockierende Ubertragungen, danach DMA-Reads im EXTI-Interrupt.
//!
//! C: `gyroInitSensor` in `src/main/sensors/gyro_init.c` und
//! `mpuGyroStartDmaRead`/`mpuGyroReadSPI` in
//! `src/main/drivers/accgyro/accgyro_mpu.c`. Die DMA-Puffer liegen
//! im SRAM (`0x20000000`), nicht im CCM (`0x10000000`): DMA kann
//! das CCM nicht erreichen. Der Flugregler in `fc_hw.rs` liest
//! über `poll`.

use core::cell::UnsafeCell;
use core::sync::atomic::{fence, Ordering};

use bf_config::pg::{find, Config};
use bf_drivers::detect::{detect, init, GyroDrivers};
use bf_drivers::gyro_read::{DmaRead, GyroReader, ReadMode, ReadStats};
use bf_drivers::imu::{Frame, ImuKind};
use bf_hal_api::bus::SensorBus;
use bf_hal_api::clock::Clock;
use bf_hal_stm32::exti::{irq_for_line, ExtiIrq};
use bf_hal_stm32::gpio::{Mode, Pin};
use bf_hal_stm32::spi::{divisor, Spi, SpiRegs};
use bf_hal_stm32::spi_dma::{DmaEvent, SpiDma, SpiDmaRegs};
use bf_hal_stm32::time::Stm32Clock;
use bf_sensors::gyro_config::GyroConfig;
use cortex_m::peripheral::NVIC;
use cortex_m::Peripherals;
use stm32_metapac::Interrupt;

use crate::gyro_wiring::{gyro_wiring, tag_to_pin, GyroWiring, WiringError};
use crate::hal::{self, Gpio, GYRO_DMA_IRQ};

/// PGN der Gruppe `gyroConfig`.
///
/// C: `PG_GYRO_CONFIG` in `src/main/sensors/gyro.h:157` (PG 10).
const PGN_GYRO_CONFIG: u16 = 10;

/// Wartezeit nach dem Einschalten, bevor `detect` laeuft.
///
/// C: 100 ms in `src/main/sensors/gyro_init.c` (`gyroInitSensor`).
const STARTUP_WAIT_MS: u32 = 100;

/// Fruehste Entscheidung ueber den Lesemodus nach `init`.
///
/// C: `gyroInitSensor` wartet 500 ms, bevor `detectGyroEXTI`/`GYRO_EXTI_DETECT_THRESHOLD`
/// (1000 Flanken) ueber die Periode entscheidet; BMI270 bei 3200 Hz braucht
/// 313 ms fuer >1000 Flanken.
const MODE_DECIDE_MS: u32 = 500;

/// Maximale Bytezahl eines Stack-Puffers fuer eine SPI-Phase.
const SPI_CHUNK: usize = 32;

/// Fehler beim Einrichten des Gyros.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GyroError {
    /// Kein Gyro (Anschluss aus T-625).
    NoGyro,
    /// Bustyp oder SPI-Nummer nicht unterstuetzt (Anschluss aus T-625).
    UnsupportedBus,
    /// Ein Pin fehlt (Anschluss aus T-625).
    MissingPin,
    /// Ein Pin besteht `Gpio::check` nicht (Anschluss aus T-625).
    PinNotAllowed,
    /// Kein Sensor gefunden.
    NotFound,
    /// Einrichtung oder Hardware-Einstellung gescheitert.
    InitFailed,
}

impl From<WiringError> for GyroError {
    fn from(err: WiringError) -> Self {
        match err {
            WiringError::NoGyro => GyroError::NoGyro,
            WiringError::UnsupportedBus => GyroError::UnsupportedBus,
            WiringError::MissingPin => GyroError::MissingPin,
            WiringError::PinNotAllowed => GyroError::PinNotAllowed,
        }
    }
}

/// DMA-Puffer fuer einen Burst: Senden und Empfangen, je 16 Byte,
/// 4-Byte-Ausrichtung (SRAM, nicht CCM).
///
/// C: `gyro->gyroDMAData`/`gyroDMABuffer` in `src/main/drivers/accgyro/accgyro_mpu.c`.
///
/// SAFETY: Die Puffer werden nur von `init` (vor Freigabe der
/// Interrupts) und von DMA/Interrupt gelesen bzw. geschrieben;
/// `poll` kopiert byteweise mit `read_volatile`.
#[repr(align(4))]
struct DmaBuffers {
    tx: UnsafeCell<[u8; 16]>,
    rx: UnsafeCell<[u8; 16]>,
}

// SAFETY: Die einzige Instanz ist `static`; die Puffer werden nur
// von `init` und den Interrupts benutzt, `poll` kopiert sie
// byteweise mit `read_volatile`.
unsafe impl Sync for DmaBuffers {}

static DMA_BUFFERS: DmaBuffers = DmaBuffers {
    tx: UnsafeCell::new([0u8; 16]),
    rx: UnsafeCell::new([0u8; 16]),
};

/// Zustand fuer die Interrupt-Handler: CS-Tag, EXTI-Leitung,
/// Burst-Laenge und kurze Periode. Einmalig von `init` gesetzt,
/// bevor die Interrupts freigegeben werden.
///
/// SAFETY: Die Felder werden nur von `init` geschrieben und von
/// den Interrupts gelesen; die Interrupts feuern erst nach `init`.
struct IrqState {
    gpio_ptr: UnsafeCell<*const Gpio>,
    cs_tag: UnsafeCell<u8>,
    line: UnsafeCell<u8>,
    len: UnsafeCell<u16>,
    tx_stream: UnsafeCell<u8>,
    short_period_cycles: UnsafeCell<u32>,
}

// SAFETY: Die einzige Instanz ist `static`; `init` schreibt einmalig
// vor der Freigabe der Interrupts, die Handler lesen danach nur.
unsafe impl Sync for IrqState {}

static IRQ_STATE: IrqState = IrqState {
    gpio_ptr: UnsafeCell::new(core::ptr::null()),
    cs_tag: UnsafeCell::new(0),
    line: UnsafeCell::new(0),
    len: UnsafeCell::new(0),
    tx_stream: UnsafeCell::new(3),
    short_period_cycles: UnsafeCell::new(0),
};

/// C: `gyroDev_t` in `src/main/drivers/accgyro/accgyro.h:110`.
/// Nur Atomics; die Struktur liegt in einem `static`.
static READER: GyroReader = GyroReader::new();

/// DMA-Read ueber SPI1: CS und DMA-Start im Interrupt.
///
/// C: `mpuGyroStartDmaRead`/`spiAbortTransfer` in
/// `src/main/drivers/accgyro/accgyro_mpu.c`.
struct DmaBus<D, G>
where
    D: GyroDma,
    G: PinOut,
{
    dma: D,
    gpio: G,
    cs: Pin,
    len: u16,
}

/// DMA-Übertragung an SPI1; F4 und G4 haben je eine eigene.
trait GyroDma {
    fn is_running(&self) -> bool;
    /// `false`: nicht gestartet
    fn start(&self, tx: u32, rx: u32, len: u16) -> bool;
    fn abort(&self);
}

impl<R: SpiDmaRegs> GyroDma for SpiDma<R> {
    fn is_running(&self) -> bool {
        SpiDma::is_running(self)
    }
    fn start(&self, tx: u32, rx: u32, len: u16) -> bool {
        SpiDma::start(self, tx, rx, len);
        true
    }
    fn abort(&self) {
        SpiDma::abort(self);
    }
}

#[cfg(feature = "stm32g474")]
impl<M: bf_hal_stm32::mmio::Mmio> GyroDma for bf_hal_g4::spi_dma::SpiDma<M> {
    fn is_running(&self) -> bool {
        self.is_running()
    }
    fn start(&self, tx: u32, rx: u32, len: u16) -> bool {
        self.start(tx, rx, len)
    }
    fn abort(&self) {
        self.abort();
    }
}

impl<D, G> DmaRead for DmaBus<D, G>
where
    D: GyroDma,
    G: PinOut,
{
    fn is_busy(&self) -> bool {
        self.dma.is_running()
    }

    fn start(&self) {
        let _ = self.gpio.write(self.cs, false);
        let tx = DMA_BUFFERS.tx.get() as *const u8 as u32;
        let rx = DMA_BUFFERS.rx.get() as *const u8 as u32;
        if !self.dma.start(tx, rx, self.len) {
            let _ = self.gpio.write(self.cs, true);
        }
    }

    fn abort(&self) {
        self.dma.abort();
        let _ = self.gpio.write(self.cs, true);
    }
}

/// Pin-Ausgang fuer CS: Hardware (`&'static Gpio`) oder Mock im Test.
trait PinOut {
    fn write(&self, pin: Pin, high: bool) -> Result<(), ()>;
}

impl PinOut for &'static Gpio {
    fn write(&self, pin: Pin, high: bool) -> Result<(), ()> {
        (*self).write(pin, high).map_err(|_| ())
    }
}

/// Pin-Konfiguration fuer die SPI-Pins: Hardware oder Mock im Test.
trait GpioConfig {
    fn configure(&self, pin: Pin, mode: Mode) -> Result<(), ()>;
}

impl GpioConfig for &'static Gpio {
    fn configure(&self, pin: Pin, mode: Mode) -> Result<(), ()> {
        (*self).configure(pin, mode).map_err(|_| ())
    }
}

/// Warte, bis der Zykluszaehler `target` Zyklen ab `start` erreicht
/// hat (Grenze: `< target`, also genau `target`).
fn wait_cycles(clock: &impl Clock, start: u32, target: u32) {
    while clock.cycles().wrapping_sub(start) < target {
        core::hint::spin_loop();
    }
}

/// Warte, bis `STARTUP_WAIT_MS` Millisekunden ab `start_ms` vergangen
/// sind (Grenze: `< STARTUP_WAIT_MS`, also genau 100 ms).
fn wait_startup(clock: &impl Clock, start_ms: u32) {
    while clock.millis().wrapping_sub(start_ms) < STARTUP_WAIT_MS {
        core::hint::spin_loop();
    }
}

/// Alle drei SPI-Pins als Alternate Function einrichten; ein
/// fehlschlagender Pin genuegt (Kurzschluss-`&&`).
fn spi_pins_ok<G: GpioConfig>(gpio: &G, wiring: &GyroWiring) -> bool {
    gpio.configure(wiring.sck, Mode::Alternate { af: wiring.af })
        .is_ok()
        && gpio
            .configure(wiring.sdi, Mode::Alternate { af: wiring.af })
            .is_ok()
        && gpio
            .configure(wiring.sdo, Mode::Alternate { af: wiring.af })
            .is_ok()
}

/// Einrichtung erfolgreich: `init` hat Erfolg gemeldet und der Bus
/// hat keinen Fehler vermerkt. Der Wert ist die Abtastrate in Hz.
fn init_succeeded(rate_hz: Option<u16>, bus_error: bool) -> Option<u16> {
    rate_hz.filter(|_| !bus_error)
}

/// `hardware_lpf` aus den Bytes der Gruppe `gyroConfig`; fehlt die
/// Gruppe oder sind die Bytes zu kurz, gilt 0.
fn hardware_lpf_from(bytes: Option<&[u8]>) -> u8 {
    bytes
        .and_then(GyroConfig::from_bytes)
        .map_or(0, |config| config.hardware_lpf)
}

/// Fuellbyte fuer den DMA-Sendepuffer: BMI270 und BMI423 `0x00`, sonst `0xFF`.
///
/// Der ICM56686 laeuft hier auch mit DMA; C liest ihn einzeln, weil der DMA-Weg dort noch fehlt
/// (`accgyro_spi_icm56686.c:472`). Register und Laenge sind dieselben.
fn dma_fill(kind: ImuKind) -> u8 {
    if matches!(kind, ImuKind::Bmi270 | ImuKind::Bmi423) {
        0x00
    } else {
        0xFF
    }
}

/// Blockierender Sensorbus auf SPI1 fuer Erkennung, Einrichtung und
/// NoInt-Reads. Eine CS-Phase je Register-/Daten-Transfer; laengere
/// Bloecke (BMI270) werden mit `Spi::write` in 32-Byte-Blocken
/// chunked, waehrend CS low bleibt. SPI-Fehler werden vermerkt
/// und `init` meldet dann `InitFailed`.
///
/// C: `spiWriteReg`/`spiReadRegMskBufRB` in `src/main/drivers/bus_spi.c`.
struct SensorBusHw<R, G>
where
    R: SpiRegs,
    G: PinOut,
{
    spi: Spi<R>,
    gpio: G,
    cs: Pin,
    /// Takt des SPI-Blocks (APB2), nicht der Prozessortakt.
    bus_hz: u32,
    max_hz: u32,
    error: bool,
}

impl<R, G> SensorBusHw<R, G>
where
    R: SpiRegs,
    G: PinOut,
{
    fn new(spi: Spi<R>, gpio: G, cs: Pin, bus_hz: u32) -> Self {
        Self {
            spi,
            gpio,
            cs,
            bus_hz,
            max_hz: 1_000_000,
            error: false,
        }
    }

    fn set_cs(&mut self, high: bool) {
        if self.gpio.write(self.cs, high).is_err() {
            self.error = true;
        }
    }
}

impl<R, G> SensorBus for SensorBusHw<R, G>
where
    R: SpiRegs,
    G: PinOut,
{
    fn set_max_clock(&mut self, hz: u32) {
        self.max_hz = hz;
        self.spi.set_divisor(divisor(self.bus_hz, hz));
    }

    fn write_reg(&mut self, reg: u8, value: u8) {
        self.write_regs(reg, &[value]);
    }

    fn write_regs(&mut self, reg: u8, data: &[u8]) {
        self.set_cs(false);
        // Erster Block: Register plus Daten bis 32 Byte gesamt.
        let first_len = data.len().min(SPI_CHUNK - 1);
        let mut tx = [0u8; SPI_CHUNK];
        tx[0] = reg;
        for (i, byte) in data[..first_len].iter().enumerate() {
            tx[1 + i] = *byte;
        }
        if self.spi.write(&tx[..first_len + 1]).is_err() {
            self.error = true;
        }
        let mut offset = first_len;
        while offset < data.len() {
            let end = (offset + SPI_CHUNK).min(data.len());
            if self.spi.write(&data[offset..end]).is_err() {
                self.error = true;
            }
            offset = end;
        }
        self.set_cs(true);
    }

    fn read_regs(&mut self, reg: u8, buf: &mut [u8]) {
        self.set_cs(false);
        let mut rx = [0u8; SPI_CHUNK];
        // Erster Block: `reg | 0x80` plus Dummy-Bytes bis 32 Byte gesamt.
        let first_len = buf.len().min(SPI_CHUNK - 1);
        rx[0] = reg | 0x80;
        for slot in rx.iter_mut().skip(1).take(first_len) {
            *slot = 0xFF;
        }
        if self.spi.transfer(&mut rx[..first_len + 1]).is_err() {
            self.error = true;
        }
        for (i, slot) in buf[..first_len].iter_mut().enumerate() {
            *slot = rx[1 + i];
        }
        let mut offset = first_len;
        while offset < buf.len() {
            let end = (offset + SPI_CHUNK).min(buf.len());
            let len = end - offset;
            for slot in rx[..len].iter_mut() {
                *slot = 0xFF;
            }
            if self.spi.transfer(&mut rx[..len]).is_err() {
                self.error = true;
            }
            for (i, slot) in buf[offset..end].iter_mut().enumerate() {
                *slot = rx[i];
            }
            offset = end;
        }
        self.set_cs(true);
    }

    fn set_cs(&mut self, high: bool) {
        self.set_cs(high);
    }

    fn delay_us(&mut self, us: u32) {
        let start = Stm32Clock.cycles();
        let target = us.saturating_mul(Stm32Clock.cycles_per_us());
        wait_cycles(&Stm32Clock, start, target);
    }
}

/// Gyro-Hardware auf SPI1.
///
/// C: `gyroDev_t` in `src/main/drivers/accgyro/accgyro.h:110`.
pub struct GyroHw {
    kind: ImuKind,
    rate_hz: u16,
    gpio: &'static Gpio,
    cs: Pin,
    bus_hz: u32,
    /// Ende von `init`: Erst ab hier zaehlt der EXTI Flanken.
    ready_ms: u32,
    decided: bool,
    last_poll_ms: u32,
}

// C: `gyroInitSensor` in `src/main/sensors/gyro_init.c`.
impl GyroHw {
    /// Anschluss pruefen, Sensor erkennen und einrichten, dann
    /// DMA-Puffer fuellen und EXTI/NVIC freigeben.
    /// `tx_stream`: siehe [`crate::adc::gyro_tx_stream`]
    pub fn init(
        cfg: &Config,
        gpio: &'static Gpio,
        sysclk_hz: u32,
        drivers: GyroDrivers,
        tx_stream: u8,
    ) -> Result<Self, GyroError> {
        let start_ms = Stm32Clock.millis();
        let wiring = gyro_wiring(cfg, gpio)?;
        let cs = wiring.cs;
        // CS-Ausgang high zuerst.
        if gpio.configure(cs, Mode::Output { high: true }).is_err() {
            return Err(GyroError::InitFailed);
        }
        hal::enable_spi1();
        if !spi_pins_ok(&gpio, &wiring) {
            return Err(GyroError::InitFailed);
        }
        let bus_hz = hal::spi_clock_hz(1, sysclk_hz);
        let mut bus = SensorBusHw::new(Spi::new(hal::spi1_regs()), gpio, cs, bus_hz);
        bus.spi.init();
        // 100 ms nach dem Start warten, bevor erkannt wird.
        wait_startup(&Stm32Clock, start_ms);
        let Some(kind) = detect(&mut bus, drivers) else {
            return Err(GyroError::NotFound);
        };
        if bus.error {
            return Err(GyroError::InitFailed);
        }
        let hardware_lpf = hardware_lpf_from(find(PGN_GYRO_CONFIG).map(|idx| cfg.bytes(idx)));
        let rate = init(&mut bus, kind, hardware_lpf);
        let Some(rate_hz) = init_succeeded(rate, bus.error) else {
            return Err(GyroError::InitFailed);
        };
        let layout = kind.layout();
        // Sendepuffer fuellen: Startregister `| 0x80`, Rest
        // `0xFF`, BMI270 `0x00`.
        let fill = dma_fill(kind);
        // SAFETY: `init` ist der einzige Schreiber; die Interrupts
        // sind noch nicht freigegeben.
        unsafe {
            let ptr = DMA_BUFFERS.tx.get();
            (*ptr)[0] = layout.start_reg | 0x80;
            for slot in (*ptr).iter_mut().skip(1).take(layout.len.saturating_sub(1)) {
                *slot = fill;
            }
        }
        // Puffer sichtbar machen, bevor die EXTI freigegeben wird.
        fence(Ordering::SeqCst);
        hal::enable_gyro_dma();
        // Interrupt-Zustand setzen, bevor freigegeben wird.
        // SAFETY: `init` ist der einzige Schreiber; die Interrupts
        // sind noch nicht freigegeben.
        unsafe {
            *IRQ_STATE.gpio_ptr.get() = gpio as *const Gpio;
            *IRQ_STATE.cs_tag.get() = (cs.port + 1) << 4 | cs.num;
            *IRQ_STATE.line.get() = wiring.exti.map_or(0, |pin| pin.num);
            *IRQ_STATE.len.get() = layout.len as u16;
            *IRQ_STATE.tx_stream.get() = tx_stream;
            *IRQ_STATE.short_period_cycles.get() = kind
                .info()
                .short_period_us
                .saturating_mul(Stm32Clock.cycles_per_us());
        }
        if let Some(pin) = wiring.exti {
            if gpio.configure(pin, Mode::Input).is_err() {
                return Err(GyroError::InitFailed);
            }
            if !hal::configure_gyro_exti(pin) {
                return Err(GyroError::InitFailed);
            }
            // NVIC: EXTI und DMA, Prioritaet 0.
            // SAFETY: `set_priority`/`unmask` aendern nur
            // NVIC-Register; der Zustand ist gesetzt.
            unsafe {
                let mut nvic = Peripherals::steal().NVIC;
                if let Some(irq) = irq_for_line(pin.num) {
                    if let Some(interrupt) = exti_interrupt(irq) {
                        nvic.set_priority(interrupt, 0);
                        NVIC::unmask(interrupt);
                    }
                }
                nvic.set_priority(GYRO_DMA_IRQ, 0);
                NVIC::unmask(GYRO_DMA_IRQ);
            }
            hal::exti().enable(pin.num);
        }
        Ok(Self {
            kind,
            rate_hz,
            gpio,
            cs,
            bus_hz,
            ready_ms: Stm32Clock.millis(),
            decided: false,
            last_poll_ms: 0,
        })
    }

    /// Art des erkannten Sensors.
    pub fn kind(&self) -> ImuKind {
        self.kind
    }

    /// Abtastrate des Gyros in Hz.
    ///
    /// C: `gyro.sampleRateHz` in `src/main/sensors/gyro_init.c:799`.
    pub fn rate_hz(&self) -> u16 {
        self.rate_hz
    }

    /// Statistik aus dem `GyroReader`.
    pub fn stats(&self) -> ReadStats {
        READER.stats()
    }

    /// Lesemodus des `GyroReader`.
    pub fn mode(&self) -> ReadMode {
        READER.mode()
    }

    /// Zyklen des letzten Gyro-Sync.
    ///
    /// C: `gyroSyncEXTI` in `src/main/drivers/accgyro/accgyro_mpu.c:166`.
    pub fn sync_cycles(&self) -> u32 {
        READER.sync_cycles()
    }

    /// Periodenstatistik des `GyroReader` zuruecksetzen.
    pub fn reset_period_stats(&self) {
        READER.reset_period_stats()
    }

    /// Ein Frame, wenn Daten bereit sind. Vor der Entscheidung
    /// nach 500 ms `None`. `IntDma`: Daten-Meldung aus
    /// dem Empfangspuffer dekodieren. `NoInt`: blockierend lesen,
    /// hoechstens einmal je Millisekunde.
    pub fn poll(&mut self, now_ms: u32) -> Option<Frame> {
        if poll_before_decide(now_ms, self.ready_ms) {
            return None;
        }
        if !self.decided {
            self.decided = true;
            READER.decide_mode(true);
        }
        match READER.mode() {
            ReadMode::IntDma => {
                if !READER.take_data_ready() {
                    return None;
                }
                let layout = self.kind.layout();
                let mut frame_buf = [0u8; 16];
                // SAFETY: Puffer nur hier byteweise mit
                // `read_volatile` kopiert; `begin_copy`/`end_copy`
                // schuetzen gegen laufende DMA.
                let dma = make_dma_bus();
                let token = dma.as_ref().and_then(|bus| READER.begin_copy(bus))?;
                // SAFETY: DMA-Puffer lesen, solange `begin_copy`/`end_copy`
                // die Ubertragung gesperrt halten.
                unsafe {
                    let rx = DMA_BUFFERS.rx.get();
                    for (i, slot) in frame_buf[..layout.len].iter_mut().enumerate() {
                        *slot = (*rx).as_ptr().add(i).read_volatile();
                    }
                }
                // Kopie abschliessen, bevor der Zaehler geprueft wird.
                fence(Ordering::SeqCst);
                if !READER.end_copy(token) {
                    return None;
                }
                self.kind.decode(&frame_buf[..layout.len])
            }
            // `Int` kommt nicht vor (DMA ist immer da) und waere ohne
            // Datenmeldung; blockierendes Lesen ist dort richtig.
            ReadMode::Int | ReadMode::NoInt => {
                if now_ms == self.last_poll_ms {
                    return None;
                }
                self.last_poll_ms = now_ms;
                let mut bus =
                    SensorBusHw::new(Spi::new(hal::spi1_regs()), self.gpio, self.cs, self.bus_hz);
                bus.set_max_clock(self.kind.info().max_clock_hz);
                read_frame(&mut bus, self.kind)
            }
            ReadMode::Init => None,
        }
    }
}

/// Interrupt-Kanal als `stm32_metapac::Interrupt`.
fn exti_interrupt(irq: ExtiIrq) -> Option<Interrupt> {
    match irq {
        ExtiIrq::Exti0 => Some(Interrupt::EXTI0),
        ExtiIrq::Exti1 => Some(Interrupt::EXTI1),
        ExtiIrq::Exti2 => Some(Interrupt::EXTI2),
        ExtiIrq::Exti3 => Some(Interrupt::EXTI3),
        ExtiIrq::Exti4 => Some(Interrupt::EXTI4),
        ExtiIrq::Exti9_5 => Some(Interrupt::EXTI9_5),
        ExtiIrq::Exti15_10 => Some(Interrupt::EXTI15_10),
    }
}

/// Einen Messwert blockierend lesen. Die Offsets in `layout` zaehlen
/// ab dem Adressbyte, das `read_regs` nicht mitliefert.
fn read_frame(bus: &mut impl SensorBus, kind: ImuKind) -> Option<Frame> {
    let layout = kind.layout();
    let mut buf = [0u8; 16];
    bus.read_regs(layout.start_reg, &mut buf[1..layout.len]);
    kind.decode(&buf[..layout.len])
}

/// Noch vor der Entscheidung nach `MODE_DECIDE_MS`? `poll` gibt
/// dann `None` zurueck (Wrap-safe ueber `wrapping_sub`).
fn poll_before_decide(now_ms: u32, ready_ms: u32) -> bool {
    now_ms.wrapping_sub(ready_ms) < MODE_DECIDE_MS
}

/// Ist die eigene EXTI-Leitung im gemeldeten Pending-Merkfeld?
fn pending_for_line(pending: u32, line: u8) -> bool {
    pending & (1u32 << line) != 0
}

/// SPI1-DMA mit dem Sendestrom aus `init`.
#[cfg(feature = "stm32f4")]
fn gyro_dma() -> SpiDma<bf_hal_stm32::spi_dma::HwSpi1Dma> {
    // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
    let tx_stream = unsafe { *IRQ_STATE.tx_stream.get() };
    SpiDma {
        regs: bf_hal_stm32::spi_dma::HwSpi1Dma::new(tx_stream),
        channel: 3,
    }
}

/// SPI1-DMA; die Kanäle stehen auf dem G4 fest.
#[cfg(feature = "stm32g474")]
fn gyro_dma() -> bf_hal_g4::spi_dma::SpiDma<bf_hal_stm32::mmio::HwMmio> {
    bf_hal_g4::spi_dma::SpiDma {
        m: bf_hal_stm32::mmio::HwMmio,
    }
}

/// `DmaBus` aus dem Interrupt-Zustand, oder `None`, wenn `init`
/// nicht gelaufen ist.
fn make_dma_bus() -> Option<DmaBus<impl GyroDma, &'static Gpio>> {
    // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
    let ptr = unsafe { *IRQ_STATE.gpio_ptr.get() };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
    let gpio: &'static Gpio = unsafe { &*ptr };
    // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
    let cs_tag = unsafe { *IRQ_STATE.cs_tag.get() };
    let cs = tag_to_pin(cs_tag)?;
    // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
    let len = unsafe { *IRQ_STATE.len.get() };
    Some(DmaBus {
        dma: gyro_dma(),
        gpio,
        cs,
        len,
    })
}

/// EXTI-Interrupt: nur die eigene Leitung an den `GyroReader`.
/// Im Modus `Init` startet `on_exti` keine Ubertragung.
///
/// C: `EXTI_IRQHandler` in `src/platform/STM32/exti.c` und
/// `gyroEXTIHandler` in `src/main/drivers/accgyro/accgyro_mpu.c`.
pub fn on_exti_irq(mask: u32) {
    let pending = hal::exti().take_pending(mask);
    // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
    let line = unsafe { *IRQ_STATE.line.get() };
    if !pending_for_line(pending, line) {
        return;
    }
    // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
    let short_period = unsafe { *IRQ_STATE.short_period_cycles.get() };
    let Some(dma) = make_dma_bus() else {
        return;
    };
    READER.on_exti(Stm32Clock.cycles(), short_period, &dma);
}

/// DMA-Interrupt: `Done` quittiert CS und meldet Daten; `Failed`
/// quittiert nur CS.
///
/// C: `SPI_DMA_IRQHandler` in `src/platform/STM32/bus_spi_stdperiph.c`
/// und `gyroDMAHandler` in `src/main/drivers/accgyro/accgyro_mpu.c`.
pub fn on_dma_irq() {
    match gyro_dma().on_rx_interrupt() {
        DmaEvent::Done => {
            // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
            let ptr = unsafe { *IRQ_STATE.gpio_ptr.get() };
            if !ptr.is_null() {
                // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
                let gpio: &'static Gpio = unsafe { &*ptr };
                // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
                let cs_tag = unsafe { *IRQ_STATE.cs_tag.get() };
                if let Some(cs) = tag_to_pin(cs_tag) {
                    let _ = gpio.write(cs, true);
                }
            }
            READER.on_dma_done(Stm32Clock.cycles());
        }
        DmaEvent::Failed => {
            // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
            let ptr = unsafe { *IRQ_STATE.gpio_ptr.get() };
            if !ptr.is_null() {
                // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
                let gpio: &'static Gpio = unsafe { &*ptr };
                // SAFETY: `init` hat den Zustand vor der Freigabe gesetzt.
                let cs_tag = unsafe { *IRQ_STATE.cs_tag.get() };
                if let Some(cs) = tag_to_pin(cs_tag) {
                    let _ = gpio.write(cs, true);
                }
            }
        }
        DmaEvent::Spurious => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bf_hal_stm32::spi_dma::StreamRegs;
    use core::cell::{Cell, RefCell};
    use std::rc::Rc;

    /// Mock fuer `SpiRegs`: zeichnet DR-Schreibzugriffe auf,
    /// liefert `reads` als DR-Bytes, `sr` als SR-Flags und einen
    /// hochzaehlenden Zykluszaehler. `fail_after_reads` schaltet
    /// die Flags nach dieser Anzahl gelesener Bytes ab.
    struct MockRegs {
        writes: Vec<u8>,
        reads: Vec<u8>,
        read_idx: usize,
        sr: u32,
        cycles: u32,
        fail_after_reads: Option<usize>,
        cr1: u32,
        cr2: u32,
    }

    impl MockRegs {
        fn new(reads: Vec<u8>, sr: u32) -> Self {
            Self {
                writes: Vec::new(),
                reads,
                read_idx: 0,
                sr,
                cycles: 0,
                fail_after_reads: None,
                cr1: 0,
                cr2: 0,
            }
        }
    }

    impl SpiRegs for MockRegs {
        fn read_cr1(&mut self) -> u32 {
            self.cr1
        }
        fn write_cr1(&mut self, v: u32) {
            self.cr1 = v;
        }
        fn read_cr2(&mut self) -> u32 {
            self.cr2
        }
        fn write_cr2(&mut self, v: u32) {
            self.cr2 = v;
        }
        fn read_sr(&mut self) -> u32 {
            if self.fail_after_reads.is_some_and(|n| self.read_idx >= n) {
                0
            } else {
                self.sr
            }
        }
        fn read_dr(&mut self) -> u8 {
            let v = self.reads.get(self.read_idx).copied().unwrap_or(0xEE);
            self.read_idx += 1;
            v
        }
        fn write_dr(&mut self, v: u8) {
            self.writes.push(v);
        }
        fn cycles(&mut self) -> u32 {
            let v = self.cycles;
            self.cycles = self.cycles.wrapping_add(1);
            v
        }
        fn cycles_per_us(&self) -> u32 {
            1
        }
    }

    /// Mock fuer `PinOut`: zeichnet CS-Schreibzugriffe auf.
    struct MockGpio {
        calls: RefCell<Vec<(Pin, bool)>>,
        fail: bool,
    }

    impl PinOut for MockGpio {
        fn write(&self, pin: Pin, high: bool) -> Result<(), ()> {
            self.calls.borrow_mut().push((pin, high));
            if self.fail {
                Err(())
            } else {
                Ok(())
            }
        }
    }

    /// Mock fuer `Clock`: `cycles`/`millis` zaehlen je Aufruf um 1.
    struct MockClock {
        cycles: Cell<u32>,
        millis: Cell<u32>,
    }

    impl Clock for MockClock {
        fn micros(&self) -> u32 {
            0
        }
        fn millis(&self) -> u32 {
            let v = self.millis.get();
            self.millis.set(v.wrapping_add(1));
            v
        }
        fn cycles(&self) -> u32 {
            let v = self.cycles.get();
            self.cycles.set(v.wrapping_add(1));
            v
        }
        fn cycles_per_us(&self) -> u32 {
            1
        }
    }

    /// Mock fuer `GpioConfig`: schlaegt fuer `fail_pin` fehl.
    struct MockConfigGpio {
        calls: RefCell<Vec<(Pin, Mode)>>,
        fail_pin: Option<Pin>,
    }

    impl GpioConfig for MockConfigGpio {
        fn configure(&self, pin: Pin, mode: Mode) -> Result<(), ()> {
            self.calls.borrow_mut().push((pin, mode));
            if self.fail_pin == Some(pin) {
                Err(())
            } else {
                Ok(())
            }
        }
    }

    /// Mock fuer `StreamRegs` mit gemeinsamer Reihenfolge-Log.
    struct MockStream {
        log: Rc<RefCell<Vec<&'static str>>>,
        cr: Cell<u32>,
        ndtr: Cell<u16>,
        par: Cell<u32>,
        m0ar: Cell<u32>,
        fcr: Cell<u32>,
        flags: Cell<u32>,
    }

    impl StreamRegs for MockStream {
        fn read_cr(&self) -> u32 {
            self.cr.get()
        }
        fn write_cr(&self, v: u32) {
            if v & 1 != 0 {
                self.log.borrow_mut().push("dma_en");
            }
            self.cr.set(v);
        }
        fn write_ndtr(&self, n: u16) {
            self.ndtr.set(n);
        }
        fn write_par(&self, a: u32) {
            self.par.set(a);
        }
        fn write_m0ar(&self, a: u32) {
            self.m0ar.set(a);
        }
        fn write_fcr(&self, v: u32) {
            self.fcr.set(v);
        }
        fn flags(&self) -> u32 {
            self.flags.get()
        }
        fn clear_flags(&self) {
            self.flags.set(0);
        }
    }

    /// Mock fuer `SpiDmaRegs` mit gemeinsamer Reihenfolge-Log.
    struct MockDmaRegs {
        log: Rc<RefCell<Vec<&'static str>>>,
        rx: MockStream,
        tx: MockStream,
        requests: Cell<bool>,
    }

    impl SpiDmaRegs for MockDmaRegs {
        type Rx = MockStream;
        type Tx = MockStream;
        fn rx(&self) -> &Self::Rx {
            &self.rx
        }
        fn tx(&self) -> &Self::Tx {
            &self.tx
        }
        fn dr_address(&self) -> u32 {
            0x4001_300C
        }
        fn set_requests(&self, on: bool) {
            if !on {
                self.log.borrow_mut().push("dma_abort");
            }
            self.requests.set(on);
        }
        fn spi_busy(&self) -> bool {
            false
        }
        fn drain(&self) {}
    }

    /// Mock fuer `PinOut` mit gemeinsamer Reihenfolge-Log.
    struct MockGpioLog {
        log: Rc<RefCell<Vec<&'static str>>>,
    }

    impl PinOut for MockGpioLog {
        fn write(&self, _pin: Pin, high: bool) -> Result<(), ()> {
            self.log
                .borrow_mut()
                .push(if high { "cs_high" } else { "cs_low" });
            Ok(())
        }
    }

    fn make_dma_bus_mock(
        len: u16,
    ) -> (
        DmaBus<MockDmaRegs, MockGpioLog>,
        Rc<RefCell<Vec<&'static str>>>,
    ) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let stream = |log: &Rc<RefCell<Vec<&'static str>>>| MockStream {
            log: log.clone(),
            cr: Cell::new(0),
            ndtr: Cell::new(0),
            par: Cell::new(0),
            m0ar: Cell::new(0),
            fcr: Cell::new(0),
            flags: Cell::new(0),
        };
        let bus = DmaBus {
            dma: SpiDma {
                regs: MockDmaRegs {
                    log: log.clone(),
                    rx: stream(&log),
                    tx: stream(&log),
                    requests: Cell::new(false),
                },
                channel: 3,
            },
            gpio: MockGpioLog { log: log.clone() },
            cs: CS,
            len,
        };
        (bus, log)
    }

    const CS: Pin = Pin { port: 1, num: 12 };
    const FLAGS: u32 = 0x03;

    fn make_bus(regs: MockRegs) -> SensorBusHw<MockRegs, MockGpio> {
        SensorBusHw::new(
            Spi::new(regs),
            MockGpio {
                calls: RefCell::new(Vec::new()),
                fail: false,
            },
            CS,
            1_000_000,
        )
    }

    fn reads_for(buf_len: usize) -> Vec<u8> {
        let mut v = vec![0xAA];
        for i in 0..buf_len {
            v.push(i as u8);
        }
        v
    }

    fn writes_of(bus: &mut SensorBusHw<MockRegs, MockGpio>) -> Vec<u8> {
        bus.spi.regs().writes.clone()
    }

    fn cs_calls(bus: &SensorBusHw<MockRegs, MockGpio>) -> Vec<bool> {
        bus.gpio
            .calls
            .borrow()
            .iter()
            .map(|&(_, high)| high)
            .collect()
    }

    #[test]
    fn new_error_is_false_and_stays_false_after_success() {
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        assert!(!bus.error);
        bus.write_regs(0x20, &[0x01]);
        assert!(!bus.error);
    }

    #[test]
    fn write_regs_len0_writes_only_reg() {
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_regs(0x20, &[]);
        assert_eq!(writes_of(&mut bus), vec![0x20]);
        assert_eq!(cs_calls(&bus), vec![false, true]);
        assert!(!bus.error);
    }

    #[test]
    fn write_regs_len1_has_no_padding_byte() {
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_regs(0x20, &[0xAB]);
        assert_eq!(writes_of(&mut bus), vec![0x20, 0xAB]);
        assert_eq!(cs_calls(&bus), vec![false, true]);
    }

    #[test]
    fn write_regs_len31_is_single_chunk_of_32() {
        let data: Vec<u8> = (0..31u8).collect();
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_regs(0x20, &data);
        let mut expected = vec![0x20];
        expected.extend_from_slice(&data);
        assert_eq!(writes_of(&mut bus), expected);
        assert_eq!(cs_calls(&bus), vec![false, true]);
    }

    #[test]
    fn write_regs_len32_splits_32_plus_1() {
        let data: Vec<u8> = (0..32u8).collect();
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_regs(0x20, &data);
        let mut expected = vec![0x20];
        expected.extend_from_slice(&data[..31]);
        expected.push(data[31]);
        assert_eq!(writes_of(&mut bus), expected);
        assert_eq!(cs_calls(&bus), vec![false, true]);
    }

    #[test]
    fn write_regs_len33_splits_32_plus_2() {
        let data: Vec<u8> = (0..33u8).collect();
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_regs(0x20, &data);
        let mut expected = vec![0x20];
        expected.extend_from_slice(&data[..31]);
        expected.extend_from_slice(&data[31..]);
        assert_eq!(writes_of(&mut bus), expected);
    }

    #[test]
    fn write_regs_len63_splits_32_plus_31() {
        let data: Vec<u8> = (0..63u8).collect();
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_regs(0x20, &data);
        let mut expected = vec![0x20];
        expected.extend_from_slice(&data[..31]);
        expected.extend_from_slice(&data[31..]);
        assert_eq!(writes_of(&mut bus), expected);
    }

    #[test]
    fn write_regs_len64_splits_32_32_1() {
        let data: Vec<u8> = (0..64u8).collect();
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_regs(0x20, &data);
        let mut expected = vec![0x20];
        expected.extend_from_slice(&data[..31]);
        expected.extend_from_slice(&data[31..63]);
        expected.extend_from_slice(&data[63..]);
        assert_eq!(writes_of(&mut bus), expected);
    }

    #[test]
    fn write_regs_len65_splits_32_32_2() {
        let data: Vec<u8> = (0..65u8).collect();
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_regs(0x20, &data);
        let mut expected = vec![0x20];
        expected.extend_from_slice(&data[..31]);
        expected.extend_from_slice(&data[31..63]);
        expected.extend_from_slice(&data[63..]);
        assert_eq!(writes_of(&mut bus), expected);
    }

    #[test]
    fn write_regs_data_order_is_preserved() {
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_regs(0x55, &[0x11, 0x22, 0x33, 0x44]);
        assert_eq!(writes_of(&mut bus), vec![0x55, 0x11, 0x22, 0x33, 0x44]);
    }

    #[test]
    fn write_regs_first_chunk_error_sets_error() {
        let mut bus = make_bus(MockRegs::new(Vec::new(), 0));
        bus.write_regs(0x20, &[0x01, 0x02]);
        assert!(bus.error);
        assert_eq!(cs_calls(&bus), vec![false, true]);
    }

    #[test]
    fn write_regs_second_chunk_error_sets_error() {
        let mut regs = MockRegs::new(Vec::new(), FLAGS);
        regs.fail_after_reads = Some(32);
        let mut bus = make_bus(regs);
        bus.write_regs(0x20, &(0..33u8).collect::<Vec<_>>());
        assert!(bus.error);
        assert_eq!(cs_calls(&bus), vec![false, true]);
    }

    #[test]
    fn set_cs_error_marks_bus_error() {
        let mut bus = SensorBusHw::new(
            Spi::new(MockRegs::new(Vec::new(), FLAGS)),
            MockGpio {
                calls: RefCell::new(Vec::new()),
                fail: true,
            },
            CS,
            1_000_000,
        );
        bus.set_cs(true);
        assert!(bus.error);
        assert_eq!(cs_calls(&bus), vec![true]);
    }

    #[test]
    fn read_regs_len0_transfers_only_address() {
        let mut bus = make_bus(MockRegs::new(vec![0xAA], FLAGS));
        let mut buf: [u8; 0] = [];
        bus.read_regs(0x20, &mut buf);
        assert_eq!(writes_of(&mut bus), vec![0x20 | 0x80]);
        assert_eq!(cs_calls(&bus), vec![false, true]);
        assert!(!bus.error);
    }

    #[test]
    fn read_regs_len1_uses_ff_dummy() {
        let mut bus = make_bus(MockRegs::new(reads_for(1), FLAGS));
        let mut buf = [0u8; 1];
        bus.read_regs(0x20, &mut buf);
        assert_eq!(writes_of(&mut bus), vec![0x20 | 0x80, 0xFF]);
        assert_eq!(buf, [0]);
    }

    #[test]
    fn read_regs_len31_is_single_transfer_of_32() {
        let mut bus = make_bus(MockRegs::new(reads_for(31), FLAGS));
        let mut buf = [0u8; 31];
        bus.read_regs(0x20, &mut buf);
        let mut expected = vec![0x20 | 0x80];
        expected.extend([0xFF; 31]);
        assert_eq!(writes_of(&mut bus), expected);
        assert_eq!(buf.as_slice(), (0..31u8).collect::<Vec<_>>().as_slice());
        assert_eq!(cs_calls(&bus), vec![false, true]);
    }

    #[test]
    fn read_regs_len32_splits_32_plus_1_with_ff_dummy() {
        let mut bus = make_bus(MockRegs::new(reads_for(32), FLAGS));
        let mut buf = [0u8; 32];
        bus.read_regs(0x20, &mut buf);
        let mut expected = vec![0x20 | 0x80];
        expected.extend([0xFF; 31]);
        expected.push(0xFF);
        assert_eq!(writes_of(&mut bus), expected);
        assert_eq!(buf.as_slice(), (0..32u8).collect::<Vec<_>>().as_slice());
    }

    #[test]
    fn read_regs_len33_splits_32_plus_2() {
        let mut bus = make_bus(MockRegs::new(reads_for(33), FLAGS));
        let mut buf = [0u8; 33];
        bus.read_regs(0x20, &mut buf);
        let mut expected = vec![0x20 | 0x80];
        expected.extend([0xFF; 31]);
        expected.extend([0xFF; 2]);
        assert_eq!(writes_of(&mut bus), expected);
        assert_eq!(buf.as_slice(), (0..33u8).collect::<Vec<_>>().as_slice());
    }

    #[test]
    fn read_regs_len64_splits_32_32_1() {
        let mut bus = make_bus(MockRegs::new(reads_for(64), FLAGS));
        let mut buf = [0u8; 64];
        bus.read_regs(0x20, &mut buf);
        let mut expected = vec![0x20 | 0x80];
        expected.extend([0xFF; 31]);
        expected.extend([0xFF; 32]);
        expected.push(0xFF);
        assert_eq!(writes_of(&mut bus), expected);
        assert_eq!(buf.as_slice(), (0..64u8).collect::<Vec<_>>().as_slice());
    }

    #[test]
    fn read_regs_len65_splits_32_32_2() {
        let mut bus = make_bus(MockRegs::new(reads_for(65), FLAGS));
        let mut buf = [0u8; 65];
        bus.read_regs(0x20, &mut buf);
        let mut expected = vec![0x20 | 0x80];
        expected.extend([0xFF; 31]);
        expected.extend([0xFF; 32]);
        expected.extend([0xFF; 2]);
        assert_eq!(writes_of(&mut bus), expected);
        assert_eq!(buf.as_slice(), (0..65u8).collect::<Vec<_>>().as_slice());
    }

    #[test]
    fn read_regs_first_transfer_error_sets_error() {
        let mut bus = make_bus(MockRegs::new(reads_for(2), 0));
        let mut buf = [0u8; 2];
        bus.read_regs(0x20, &mut buf);
        assert!(bus.error);
        assert_eq!(cs_calls(&bus), vec![false, true]);
    }

    #[test]
    fn read_regs_second_transfer_error_sets_error() {
        let mut regs = MockRegs::new(reads_for(32), FLAGS);
        regs.fail_after_reads = Some(32);
        let mut bus = make_bus(regs);
        let mut buf = [0u8; 32];
        bus.read_regs(0x20, &mut buf);
        assert!(bus.error);
        assert_eq!(cs_calls(&bus), vec![false, true]);
    }

    #[test]
    fn wait_cycles_stops_at_target_not_beyond() {
        let clock = MockClock {
            cycles: Cell::new(0),
            millis: Cell::new(0),
        };
        wait_cycles(&clock, 0, 5);
        assert_eq!(clock.cycles.get(), 6);
    }

    #[test]
    fn wait_startup_stops_at_100ms_not_beyond() {
        let clock = MockClock {
            cycles: Cell::new(0),
            millis: Cell::new(0),
        };
        wait_startup(&clock, 0);
        assert_eq!(clock.millis.get(), 101);
    }

    fn wiring_for_test() -> GyroWiring {
        GyroWiring {
            spi: 1,
            sck: Pin { port: 0, num: 5 },
            sdi: Pin { port: 0, num: 6 },
            sdo: Pin { port: 0, num: 7 },
            cs: CS,
            exti: None,
            af: 5,
        }
    }

    #[test]
    fn spi_pins_ok_all_ok() {
        let mock = MockConfigGpio {
            calls: RefCell::new(Vec::new()),
            fail_pin: None,
        };
        assert!(spi_pins_ok(&mock, &wiring_for_test()));
    }

    #[test]
    fn spi_pins_ok_single_failure_fails() {
        for pin in [
            Pin { port: 0, num: 5 },
            Pin { port: 0, num: 6 },
            Pin { port: 0, num: 7 },
        ] {
            let mock = MockConfigGpio {
                calls: RefCell::new(Vec::new()),
                fail_pin: Some(pin),
            };
            assert!(!spi_pins_ok(&mock, &wiring_for_test()));
        }
    }

    #[test]
    fn spi_pins_ok_all_fail_fails() {
        let mock = MockConfigGpio {
            calls: RefCell::new(Vec::new()),
            fail_pin: Some(Pin { port: 0, num: 5 }),
        };
        assert!(!spi_pins_ok(&mock, &wiring_for_test()));
    }

    #[test]
    fn init_succeeded_requires_init_and_no_bus_error() {
        assert_eq!(init_succeeded(Some(8000), false), Some(8000));
        assert_eq!(init_succeeded(None, false), None);
        assert_eq!(init_succeeded(Some(8000), true), None);
        assert_eq!(init_succeeded(None, true), None);
    }

    #[test]
    fn hardware_lpf_from_missing_or_short_is_zero() {
        assert_eq!(hardware_lpf_from(None), 0);
        assert_eq!(hardware_lpf_from(Some(&[1u8; 10])), 0);
    }

    #[test]
    fn hardware_lpf_from_reads_byte_1() {
        let mut bytes = [0u8; 36];
        bytes[1] = 7;
        assert_eq!(hardware_lpf_from(Some(&bytes)), 7);
        bytes[1] = 0;
        assert_eq!(hardware_lpf_from(Some(&bytes)), 0);
    }

    #[test]
    fn dma_fill_is_zero_only_for_bosch() {
        assert_eq!(dma_fill(ImuKind::Bmi270), 0x00);
        assert_eq!(dma_fill(ImuKind::Bmi423), 0x00);
        for kind in [
            ImuKind::Mpu6000,
            ImuKind::Icm42605,
            ImuKind::Icm42622p,
            ImuKind::Icm42686p,
            ImuKind::Icm42688p,
            ImuKind::Iim42652,
            ImuKind::Iim42653,
        ] {
            assert_eq!(dma_fill(kind), 0xFF);
        }
    }

    #[test]
    fn constants_match_c_contracts() {
        // C: PG 10 (`gyro.h:157`), 100 ms Startup (`gyro_init.c`),
        // 500 ms Modus-Entscheidung (`gyroInitSensor`), 32 Byte
        // pro Stack-Puffer (`SPI_CHUNK`).
        assert_eq!(PGN_GYRO_CONFIG, 10);
        assert_eq!(STARTUP_WAIT_MS, 100);
        assert_eq!(MODE_DECIDE_MS, 500);
        assert_eq!(SPI_CHUNK, 32);
        // Erster Block reserviert ein Byte fuer das Register.
        assert_eq!(SPI_CHUNK - 1, 31);
    }

    #[test]
    fn poll_before_decide_boundary_500ms() {
        assert!(poll_before_decide(0, 0));
        assert!(poll_before_decide(499, 0));
        assert!(!poll_before_decide(500, 0));
        assert!(!poll_before_decide(501, 0));
        assert!(poll_before_decide(1499, 1000));
        assert!(!poll_before_decide(1500, 1000));
        // Wrap: 499 ab u32::MAX ist 499 ms, 499 ab u32::MAX ist
        // 500 ms nach Wrap.
        assert!(poll_before_decide(498, u32::MAX));
        assert!(!poll_before_decide(499, u32::MAX));
        assert!(poll_before_decide(0, u32::MAX));
    }

    #[test]
    fn pending_for_line_boundary_bits() {
        assert!(pending_for_line(1, 0));
        assert!(!pending_for_line(2, 0));
        assert!(!pending_for_line(0, 0));
        assert!(pending_for_line(0x10, 4));
        assert!(!pending_for_line(0x20, 4));
        assert!(pending_for_line(0x8000, 15));
        assert!(pending_for_line(0xFC00, 15));
        assert!(!pending_for_line(0x03E0, 15));
        assert!(pending_for_line(0x03E0, 9));
        assert!(!pending_for_line(0x03E0, 10));
    }

    #[test]
    fn exti_interrupt_matches_irq_for_line() {
        let cases = [
            (0, ExtiIrq::Exti0, Interrupt::EXTI0),
            (1, ExtiIrq::Exti1, Interrupt::EXTI1),
            (2, ExtiIrq::Exti2, Interrupt::EXTI2),
            (3, ExtiIrq::Exti3, Interrupt::EXTI3),
            (4, ExtiIrq::Exti4, Interrupt::EXTI4),
            (5, ExtiIrq::Exti9_5, Interrupt::EXTI9_5),
            (9, ExtiIrq::Exti9_5, Interrupt::EXTI9_5),
            (10, ExtiIrq::Exti15_10, Interrupt::EXTI15_10),
            (15, ExtiIrq::Exti15_10, Interrupt::EXTI15_10),
        ];
        for (line, irq, want) in cases {
            assert_eq!(irq_for_line(line), Some(irq));
            assert_eq!(exti_interrupt(irq), Some(want));
        }
        assert_eq!(irq_for_line(16), None);
        assert_eq!(irq_for_line(255), None);
    }

    #[test]
    fn irq_state_initial_values_are_zero() {
        // SAFETY: Nur gelesen; kein Test schreibt IRQ_STATE.
        assert!(unsafe { *IRQ_STATE.gpio_ptr.get() }.is_null());
        assert_eq!(unsafe { *IRQ_STATE.cs_tag.get() }, 0);
        assert_eq!(unsafe { *IRQ_STATE.line.get() }, 0);
        assert_eq!(unsafe { *IRQ_STATE.len.get() }, 0);
        assert_eq!(unsafe { *IRQ_STATE.short_period_cycles.get() }, 0);
    }

    #[test]
    fn dma_buffers_initially_zero() {
        // SAFETY: Nur gelesen.
        let tx = unsafe { &*DMA_BUFFERS.tx.get() };
        let rx = unsafe { &*DMA_BUFFERS.rx.get() };
        assert!(tx.iter().all(|&b| b == 0));
        assert!(rx.iter().all(|&b| b == 0));
    }

    #[test]
    fn gyro_error_from_wiring_error_maps_all_variants() {
        assert_eq!(GyroError::from(WiringError::NoGyro), GyroError::NoGyro);
        assert_eq!(
            GyroError::from(WiringError::UnsupportedBus),
            GyroError::UnsupportedBus
        );
        assert_eq!(
            GyroError::from(WiringError::MissingPin),
            GyroError::MissingPin
        );
        assert_eq!(
            GyroError::from(WiringError::PinNotAllowed),
            GyroError::PinNotAllowed
        );
    }

    #[test]
    fn hardware_lpf_from_len_35_is_zero_len_36_reads_byte_1() {
        assert_eq!(hardware_lpf_from(Some(&[7u8; 35])), 0);
        let mut bytes = [0u8; 36];
        bytes[2] = 99;
        assert_eq!(hardware_lpf_from(Some(&bytes)), 0);
        bytes[1] = 255;
        assert_eq!(hardware_lpf_from(Some(&bytes)), 255);
    }

    #[test]
    fn wait_cycles_target_0_and_1() {
        let clock = MockClock {
            cycles: Cell::new(0),
            millis: Cell::new(0),
        };
        wait_cycles(&clock, 0, 0);
        assert_eq!(clock.cycles.get(), 1);
        let clock = MockClock {
            cycles: Cell::new(0),
            millis: Cell::new(0),
        };
        wait_cycles(&clock, 0, 1);
        assert_eq!(clock.cycles.get(), 2);
    }

    #[test]
    fn wait_startup_from_nonzero_start() {
        let clock = MockClock {
            cycles: Cell::new(0),
            millis: Cell::new(5),
        };
        wait_startup(&clock, 5);
        assert_eq!(clock.millis.get(), 106);
    }

    #[test]
    fn spi_pins_ok_short_circuits_on_first_failure() {
        let mock = MockConfigGpio {
            calls: RefCell::new(Vec::new()),
            fail_pin: Some(Pin { port: 0, num: 5 }),
        };
        assert!(!spi_pins_ok(&mock, &wiring_for_test()));
        assert_eq!(mock.calls.borrow().len(), 1);
        let mock = MockConfigGpio {
            calls: RefCell::new(Vec::new()),
            fail_pin: Some(Pin { port: 0, num: 6 }),
        };
        assert!(!spi_pins_ok(&mock, &wiring_for_test()));
        assert_eq!(mock.calls.borrow().len(), 2);
        let mock = MockConfigGpio {
            calls: RefCell::new(Vec::new()),
            fail_pin: None,
        };
        assert!(spi_pins_ok(&mock, &wiring_for_test()));
        let calls = mock.calls.borrow();
        assert_eq!(calls.len(), 3);
        for (_, mode) in calls.iter() {
            assert_eq!(*mode, Mode::Alternate { af: 5 });
        }
    }

    #[test]
    fn write_reg_writes_reg_and_value() {
        let mut bus = make_bus(MockRegs::new(Vec::new(), FLAGS));
        bus.write_reg(0x20, 0x42);
        assert_eq!(writes_of(&mut bus), vec![0x20, 0x42]);
        assert_eq!(cs_calls(&bus), vec![false, true]);
        assert!(!bus.error);
    }

    #[test]
    fn read_regs_len2_uses_rx_1_and_rx_2() {
        let mut bus = make_bus(MockRegs::new(reads_for(2), FLAGS));
        let mut buf = [0xEE; 2];
        bus.read_regs(0x20, &mut buf);
        assert_eq!(buf, [0, 1]);
        assert_eq!(writes_of(&mut bus), vec![0xA0, 0xFF, 0xFF]);
    }

    #[test]
    fn read_regs_len63_splits_32_plus_31() {
        let mut bus = make_bus(MockRegs::new(reads_for(63), FLAGS));
        let mut buf = [0xEE; 63];
        bus.read_regs(0x20, &mut buf);
        let expected: Vec<u8> = (0..63).map(|i| i as u8).collect();
        assert_eq!(&buf[..], &expected[..]);
        assert!(!bus.error);
    }

    #[test]
    fn read_regs_reg_already_high_bit_stays() {
        let mut bus = make_bus(MockRegs::new(reads_for(1), FLAGS));
        let mut buf = [0xEE; 1];
        bus.read_regs(0xA0, &mut buf);
        assert_eq!(buf, [0]);
        assert_eq!(writes_of(&mut bus), vec![0xA0, 0xFF]);
    }

    #[test]
    fn set_cs_low_failure_marks_bus_error() {
        let mut bus = SensorBusHw::new(
            Spi::new(MockRegs::new(Vec::new(), FLAGS)),
            MockGpio {
                calls: RefCell::new(Vec::new()),
                fail: true,
            },
            CS,
            1_000_000,
        );
        bus.write_regs(0x20, &[0x01]);
        assert!(bus.error);
        assert_eq!(cs_calls(&bus), vec![false, true]);
    }

    #[test]
    fn dma_bus_start_sets_cs_low_first_then_dma() {
        let (bus, log) = make_dma_bus_mock(12);
        let tx_ptr = DMA_BUFFERS.tx.get() as *const u8 as u32;
        let rx_ptr = DMA_BUFFERS.rx.get() as *const u8 as u32;
        bus.start();
        assert_eq!(log.borrow().as_slice(), &["cs_low", "dma_en", "dma_en"]);
        assert_eq!(bus.dma.regs.tx.ndtr.get(), 12);
        assert_eq!(bus.dma.regs.rx.ndtr.get(), 12);
        assert_eq!(bus.dma.regs.tx.par.get(), 0x4001_300C);
        assert_eq!(bus.dma.regs.rx.par.get(), 0x4001_300C);
        assert_eq!(bus.dma.regs.tx.m0ar.get(), tx_ptr);
        assert_eq!(bus.dma.regs.rx.m0ar.get(), rx_ptr);
        assert!(bus.dma.regs.requests.get());
    }

    #[test]
    fn dma_bus_start_len_zero_starts_nothing_but_cs_low() {
        let (bus, log) = make_dma_bus_mock(0);
        bus.start();
        assert_eq!(log.borrow().as_slice(), &["cs_low"]);
        assert_eq!(bus.dma.regs.tx.ndtr.get(), 0);
        assert_eq!(bus.dma.regs.rx.ndtr.get(), 0);
        assert!(!bus.dma.regs.requests.get());
    }

    #[test]
    fn dma_bus_abort_aborts_dma_first_then_cs_high() {
        let (bus, log) = make_dma_bus_mock(12);
        bus.dma.regs.rx.cr.set(1);
        bus.dma.regs.tx.cr.set(1);
        bus.abort();
        assert_eq!(log.borrow().as_slice(), &["dma_abort", "cs_high"]);
        assert_eq!(bus.dma.regs.rx.cr.get(), 0);
        assert_eq!(bus.dma.regs.tx.cr.get(), 0);
        assert!(!bus.dma.regs.requests.get());
    }

    #[test]
    fn dma_bus_is_busy_reflects_rx_en() {
        let (bus, _log) = make_dma_bus_mock(12);
        bus.dma.regs.rx.cr.set(0);
        assert!(!bus.is_busy());
        bus.dma.regs.rx.cr.set(1);
        assert!(bus.is_busy());
        bus.dma.regs.tx.cr.set(1);
        assert!(bus.is_busy());
        bus.dma.regs.rx.cr.set(0);
        assert!(!bus.is_busy());
    }

    #[test]
    fn spi1_uses_bus_clock_like_c() {
        // C (F405): 168 MHz / 2 = 84 MHz, Teiler 4 -> 21 MHz fuer hoechstens 24 MHz.
        #[cfg(feature = "stm32f405")]
        {
            assert_eq!(spi1_hz(168_000_000), 84_000_000);
            assert_eq!(divisor(spi1_hz(168_000_000), 24_000_000), 4);
            assert_eq!(divisor(spi1_hz(168_000_000), 1_000_000), 128);
        }
        #[cfg(feature = "stm32f411")]
        assert_eq!(spi1_hz(96_000_000), 96_000_000);
    }

    #[test]
    fn read_frame_skips_address_byte() {
        for kind in [ImuKind::Mpu6000, ImuKind::Bmi270, ImuKind::Icm42688p] {
            let layout = kind.layout();
            // rx[0] kommt waehrend der Adresse, danach 1, 2, 3 ...
            let rx: Vec<u8> = (0..layout.len as u8).collect();
            let mut bus = make_bus(MockRegs::new(rx.clone(), FLAGS));
            assert_eq!(read_frame(&mut bus, kind), kind.decode(&rx));
            let writes = writes_of(&mut bus);
            assert_eq!(writes.len(), layout.len);
            assert_eq!(writes[0], layout.start_reg | 0x80);
        }
    }
}
