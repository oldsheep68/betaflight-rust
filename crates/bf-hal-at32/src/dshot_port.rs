// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/dshot_bitbang.c und
// src/platform/AT32/dshot_bitbang_stdperiph.c
//! DShot über GPIO-Ports (Bitbang) am AT32F435/F437: Ein DMA-Kanal je Port
//! schreibt die Pegel aller Motoren des Ports nach SCR, getaktet von TMR1 oder
//! TMR8 über den DMAMUX des DMA-Controllers. Mit Telemetrie tastet derselbe
//! Kanal nach dem Paket den Port über IDT ab. Fehler am Kanal (DTERR) und
//! hängende Rahmen führen beim nächsten `write` zum Neuladen.
//!
//! Gegenüber dem F405 (`bf_hal_stm32::dshot_port`) ist am Chip anders: jeder
//! DMA hat seinen eigenen DMAMUX mit eigenem Einschaltbit und 7 Kanälen, es
//! gibt kein FIFO, und DTCNT, PADDR und MADDR sind nur bei CHEN = 0
//! schreibbar. Der F405 verlässt sich beim Senden ohne Telemetrie darauf, dass
//! der Strom DTCNT beim Einschalten selbst nachlädt; das garantieren die
//! AT32-Unterlagen nicht, darum lädt dieser Treiber den Kanal wie das
//! C-Original in jedem Durchgang neu (`bbUpdateComplete`, Zweig ohne
//! Telemetrie).

use core::sync::atomic::{compiler_fence, Ordering};

use crate::gpio::{Pin, LAST_PORT, USB_PINS};
use crate::mmio::Mmio;
use crate::regs::{
    CRM_AHBEN1, CRM_AHBEN1_DMA1, CRM_AHBEN1_DMA2, CRM_APB2EN, CRM_APB2EN_TMR1, CRM_APB2EN_TMR8,
    DMA1_BASE, DMA2_BASE, DMAMUX_TMR1_CH1, DMAMUX_TMR8_CH1, TMR1_BASE, TMR8_BASE,
};

pub use bf_hal_stm32::motor::{Protocol, MAX_MOTORS, MAX_PORTS};

/// Wörter je Ausgabepaket: 16 Bits zu 3 Zuständen plus 3 Haltezustände.
/// C: `MOTOR_DSHOT_BUF_LENGTH` (dshot_bitbang_impl.h:74)
const OUTPUT_WORDS: u16 = 51;
/// Abtastwerte je Empfang. C: `DSHOT_BB_PORT_IP_BUF_LENGTH` (dshot_bitbang_impl.h:324)
const INPUT_WORDS: u16 = 140;
/// Bits je Paket. C: `MOTOR_DSHOT_FRAME_BITS` (dshot_bitbang_impl.h:64)
const FRAME_BITS: usize = 16;
/// Zustände je Bit. C: `MOTOR_DSHOT_STATE_PER_SYMBOL` (dshot_bitbang_impl.h:61)
const STATES: usize = 3;

/// `cfgr` des GPIO-Ports: Betriebsart je Pin zu 2 Bit (0 Eingang, 1 Ausgang).
/// C: `at32f435_437_gpio.h:178-203`, Werte in `at32f435_437_gpio.h:80-83`
const GPIO_CFGR: u32 = 0x00;
/// `omode`: Ausgangsart je Pin zu 1 Bit (0 Gegentakt).
/// C: `at32f435_437_gpio.h:205-231`, Werte in `at32f435_437_gpio.h:100-101`
const GPIO_OMODE: u32 = 0x04;
/// `odrvr`: Treiberstärke je Pin zu 2 Bit (1 = stärker).
/// C: `at32f435_437_gpio.h:233-258`, Werte in `at32f435_437_gpio.h:91-92`
const GPIO_ODRVR: u32 = 0x08;
/// `pull`: Widerstand je Pin zu 2 Bit (1 = hoch, 2 = niedrig).
/// C: `at32f435_437_gpio.h:260-285`, Werte in `at32f435_437_gpio.h:109-111`
const GPIO_PULL: u32 = 0x0C;
/// `idt`: Eingangswerte des Ports, Quelle des Empfangskanals.
/// C: `at32f435_437_gpio.h:287-313`
const GPIO_IDT: u32 = 0x10;
/// `scr`: untere Hälfte setzt, obere Hälfte löscht die Pins; Ziel des
/// Ausgabekanals. C: `at32f435_437_gpio.h:343-384`
const GPIO_SCR: u32 = 0x18;

/// `ctrl1` des Timers. C: `at32f435_437_tmr.h:450`
const TMR_CTRL1: u32 = 0x00;
/// `ctrl2` des Timers. C: `at32f435_437_tmr.h:470`
const TMR_CTRL2: u32 = 0x04;
/// `iden` des Timers: DMA-Anforderungen ab Bit 8.
/// C: `at32f435_437_tmr.h:516-541`
const TMR_IDEN: u32 = 0x0C;
/// `swevt` des Timers: Software-Ereignisse. C: `at32f435_437_tmr.h:568`
const TMR_SWEVT: u32 = 0x14;
/// `cm1` des Timers, `cm2` folgt 4 Byte weiter. C: `at32f435_437_tmr.h:588,628`
const TMR_CM1: u32 = 0x18;
/// `cce` des Timers: Kanalfreen ab Bit 0, je Kanal 4 Bit.
/// C: `at32f435_437_tmr.h:668-692`
const TMR_CCE: u32 = 0x20;
/// `cval` des Timers: Zählerstand. C: `at32f435_437_tmr.h:694`
const TMR_CVAL: u32 = 0x24;
/// `div` des Timers: Vorteiler. C: `at32f435_437_tmr.h:707`
const TMR_DIV: u32 = 0x28;
/// `pr` des Timers: Periode. C: `at32f435_437_tmr.h:719`
const TMR_PR: u32 = 0x2C;
/// `c1dt` des Timers, die weiteren Kanäle folgen je 4 Byte.
/// C: `at32f435_437_tmr.h:744-790`
const TMR_C1DT: u32 = 0x34;

/// `tmren` in `ctrl1`: Zähler läuft. C: `at32f435_437_tmr.h:457`
const TMREN: u32 = 1;
/// `prben` in `ctrl1`: Periodenpuffer. C: `at32f435_437_tmr.h:462`
const PRBEN: u32 = 1 << 7;
/// `clkdiv` in `ctrl1`. C: `at32f435_437_tmr.h:463`
const CLKDIV: u32 = 3 << 8;
/// `cnt_dir` in `ctrl1`. C: `at32f435_437_tmr.h:461`
const CNT_DIR: u32 = 7 << 4;
/// `ovfswtr` in `swevt`: Überlauf per Software auslösen.
/// C: `at32f435_437_tmr.h:575`
const OVFSWTR: u32 = 1;

/// `chen` in `CTRL` des DMA-Kanals. C: `at32f435_437_dma.h:583`
const DMA_CHEN: u32 = 1;
/// `fdtien` in `CTRL`: Interrupt bei vollem Transfer. C: `at32f435_437_dma.h:584`
const DMA_FDTIEN: u32 = 1 << 1;
/// `dterrien` in `CTRL`: Interrupt bei Übertragungsfehler.
/// C: `at32f435_437_dma.h:586`
const DMA_DTERRIEN: u32 = 1 << 3;
/// `CTRL` für die Ausgabe ohne CHEN: Richtung Speicher zu Peripherie (`dtd`),
/// Speicher zählt (`mincm`), beide Breiten Wort, Vorrang sehr hoch (`chpl` = 3),
/// Interrupt bei Ende und bei Übertragungsfehler. C: `bbDMAPreconfigure` mit
/// `outputDmaInit` (dshot_bitbang_stdperiph.c:213-229), Bits in
/// `at32f435_437_dma.h:583-596`. C schaltet nur den Interrupt für das Ende ein
/// (`xDMA_ITConfig(DMA_IT_TC)`); das Fehlerbit ergänzt der Rust-Treiber nach
/// Vorgabe der Aufgabe, damit die Fehlerbehandlung des F405 greift.
const OUT_CTRL: u32 = 1 << 4 | 1 << 7 | 2 << 8 | 2 << 10 | 3 << 12 | DMA_FDTIEN | DMA_DTERRIEN;
/// `CTRL` für den Empfang ohne CHEN: Richtung Peripherie zu Speicher, beide
/// Breiten Halbwort, sonst wie `OUT_CTRL`. C: `bbDMAPreconfigure` mit
/// `inputDmaInit` (dshot_bitbang_stdperiph.c:230-248).
const IN_CTRL: u32 = 1 << 7 | 1 << 8 | 1 << 10 | 3 << 12 | DMA_FDTIEN | DMA_DTERRIEN;
/// Fertig-Merker (`fdtf`) eines Kanals in `STS`/`CLR`.
/// C: `DMA_IT_TCIF` (platform/dma.h:85), `at32f435_437_dma.h:421-452`
const DMA_FDT: u32 = 1 << 1;
/// Fehler-Merker (`dterrf`) eines Kanals in `STS`/`CLR`.
/// C: `DMA_IT_TEIF` (platform/dma.h:87)
const DMA_DTERR: u32 = 1 << 3;
/// Merker, die den Interrupt auslösen. C: `bbDMAEventPending` (TCIF | TEIF)
const DMA_EVENTS: u32 = DMA_FDT | DMA_DTERR;
/// Merker zum Löschen. C: `BB_DMA_FLAGS` = TCIF | HTIF | TEIF = 0x0E
/// (dshot_bitbang_impl.h:382, kanalbasierte Controller)
const DMA_FLAGS: u32 = 0xE;
/// Wie oft auf das Anhalten des Kanals gewartet wird.
/// C: `BB_DMA_STOP_SPIN_LIMIT` = 100 (dshot_bitbang_impl.h:393)
const STOP_POLLS: u32 = 100;
/// `reqsel` in `MUXC(x)CTRL` des DMAMUX. C: `at32f435_437_dma.h:641`
const DMA_REQSEL: u32 = 0x7F;
/// `tblsel` in `MUXSEL` schaltet den DMAMUX des Controllers ein.
/// C: `at32f435_437_dma.h:501-508`
const DMA_TBLSEL: u32 = 1;

/// DMA-Kanal: `controller` 1 oder 2, `channel` 1 bis 7
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaChannel {
    pub controller: u8,
    pub channel: u8,
}

impl DmaChannel {
    /// Controller und Kanal vorhanden.
    fn valid(self) -> bool {
        (1..=2).contains(&self.controller) && (1..=7).contains(&self.channel)
    }

    /// Basis des Controllers. C: `DMA1_BASE`, `DMA2_BASE` (at32f435_437.h:494,517)
    fn base(self) -> u32 {
        if self.controller == 1 {
            DMA1_BASE
        } else {
            DMA2_BASE
        }
    }

    /// `CTRL` des Kanals: Basis + 0x08 + 0x14 · (Kanal − 1).
    /// C: `at32f435_437_dma.h:576`, `DMA1_CHANNEL1_BASE` (at32f435_437.h:495)
    fn ctrl(self) -> u32 {
        self.base() + 0x08 + 0x14 * u32::from(self.channel.saturating_sub(1))
    }

    /// `DTCNT` des Kanals. C: `at32f435_437_dma.h:600`
    fn dtcnt(self) -> u32 {
        self.ctrl() + 4
    }

    /// `PADDR` des Kanals. C: `at32f435_437_dma.h:613`
    fn paddr(self) -> u32 {
        self.ctrl() + 8
    }

    /// `MADDR` des Kanals. C: `at32f435_437_dma.h:625`
    fn maddr(self) -> u32 {
        self.ctrl() + 12
    }

    /// `STS` des Controllers. C: `at32f435_437_dma.h:416`
    fn sts(self) -> u32 {
        self.base()
    }

    /// `CLR` des Controllers. C: `at32f435_437_dma.h:456`
    fn clr(self) -> u32 {
        self.base() + 4
    }

    /// Stelle des 4-Bit-Merkelfelds des Kanals in `STS`/`CLR`.
    /// C: `flagsShift` (platform/dma.h:82), `at32f435_437_dma.h:421-452`
    fn shift(self) -> u32 {
        4 * u32::from(self.channel.saturating_sub(1))
    }

    /// `MUXSEL` des Controllers: Einschaltbit des eigenen DMAMUX.
    /// C: `at32f435_437_dma.h:501`, Offset 0x100
    fn muxsel(self) -> u32 {
        self.base() + 0x100
    }

    /// `MUXC(x)CTRL` des Kanals: Basis + 0x104 + 4 · (Kanal − 1).
    /// C: `DMA1MUX_CHANNEL1_BASE` (at32f435_437.h:503-509),
    /// `at32f435_437_dma.h:638-655`
    fn mux(self) -> u32 {
        self.base() + 0x104 + 4 * u32::from(self.channel.saturating_sub(1))
    }

    /// Taktbit des Controllers in `CRM_AHBEN1`.
    /// C: `dma1en`/`dma2en` (at32f435_437_crm.h:1092-1094)
    fn clock_bit(self) -> u32 {
        if self.controller == 1 {
            CRM_AHBEN1_DMA1
        } else {
            CRM_AHBEN1_DMA2
        }
    }
}

/// Taktgeber eines Ports: `tim` 1 oder 8, `channel` 0 bis 3 für CH1 bis CH4
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pacer {
    /// 0 = GPIOA
    pub port: u8,
    pub tim: u8,
    pub channel: u8,
    pub clock_hz: u32,
    pub dma: DmaChannel,
}

/// Vollständige Aufteilung für ein digitales Protokoll
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    /// Reihenfolge der Motoren, nach `motorOutputReordering`
    pub pins: [Option<Pin>; MAX_MOTORS],
    pub protocol: Protocol,
    /// Der Regler antwortet auf derselben Leitung
    pub bidirectional: bool,
    /// In der Reihenfolge, in der die Ports bei den Motoren vorkommen
    pub pacers: [Option<Pacer>; MAX_PORTS],
}

/// Anforderung eines Timerkanals am DMAMUX. `tim` 1 oder 8, `channel` 0 bis 3
/// für CH1 bis CH4; `None` für alles andere.
///
/// C: `DMAMUX_DMAREQ_ID_TMR1_CH1` bis `…_CH4` = 0x2A bis 0x2D und
/// `DMAMUX_DMAREQ_ID_TMR8_CH1` bis `…_CH4` = 0x31 bis 0x34
/// (at32f435_437_dma.h:240-250).
pub fn dmamux_request(tim: u8, channel: u8) -> Option<u8> {
    let base = match tim {
        1 => DMAMUX_TMR1_CH1,
        8 => DMAMUX_TMR8_CH1,
        _ => return None,
    };
    if channel > 3 {
        return None;
    }
    Some((base + u32::from(channel)) as u8)
}

/// Richtung des Ports. C: `DSHOT_BITBANG_DIRECTION_OUTPUT` und `DSHOT_BITBANG_DIRECTION_INPUT`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Output,
    Input,
}

/// Ein GPIO-Port mit seinen Motoren. C: `bbPort_t`
#[derive(Clone, Copy)]
struct Port {
    /// Taktgeber des Ports. C: `timhw` mit `dmaResource`
    pacer: Pacer,
    /// Zeile in `Buffers`. C: Index in `bbPorts`
    row: usize,
    /// Basisadresse des GPIO-Ports. C: `gpio`
    gpio: u32,
    /// `cfgr`-Maske der Motorpins. C: `gpioModeMask`
    mode_mask: u32,
    /// `cfgr`-Wert für Ausgabe. C: `gpioModeOutput`
    mode_output: u32,
    /// Ruhepegel als ganzes SCR-Wort. C: `gpioIdleBSRR`
    idle_scr: u32,
    /// `pr` für die Ausgabe. C: `outputARR`
    output_arr: u16,
    /// `pr` für den Empfang. C: `inputARR`
    input_arr: u16,
    /// Richtung. C: `direction`
    direction: Direction,
    /// Ein Ausgaberahmen läuft, seine Fertigmeldung steht noch aus. C: `outputPending`
    output_pending: bool,
    /// Der Empfang läuft noch. C: `telemetryPending`
    telemetry_pending: bool,
    /// Der Empfang wurde nach der Wartezeit abgebrochen. C: `telemetryAborted`
    telemetry_aborted: bool,
    /// Der Kanal muss vor dem nächsten Paket neu geladen werden. C: `reinitRequired`
    reinit_required: bool,
    /// Der Fehler dieses Ports ist schon gezählt. C: `failureCounted`
    failure_counted: bool,
}

/// Ein Motor an einem Port. C: `bbMotor_t` ohne die Befehlsverwaltung
#[derive(Clone, Copy)]
struct Motor {
    /// Pin-Nummer im Port. C: `pinIndex`
    pin: u8,
    /// Zeile des Ports in `ports`
    row: usize,
}

/// Puffer für Ausgabe und Empfang je Port. C: `bbOutputBuffer` und `bbInputBuffer`
pub struct Buffers {
    /// Ausgabe: 51 Wörter je Port. C: `bbOutputBuffer`
    pub output: [[u32; OUTPUT_WORDS as usize]; MAX_PORTS],
    /// Empfang: 140 Halbwörter je Port. C: `bbInputBuffer`
    pub input: [[u16; INPUT_WORDS as usize]; MAX_PORTS],
}

impl Default for Buffers {
    /// Alles 0, von Hand (Arrays über 32 Elemente haben kein `Default`).
    fn default() -> Self {
        Self {
            output: [[0; OUTPUT_WORDS as usize]; MAX_PORTS],
            input: [[0; INPUT_WORDS as usize]; MAX_PORTS],
        }
    }
}

/// DShot über GPIO-Ports. C: `bbPorts` mit `bbPacers` und `bbMotors`
pub struct DshotPort<M: Mmio> {
    mmio: M,
    buffers: &'static mut Buffers,
    ports: [Option<Port>; MAX_PORTS],
    port_count: usize,
    motors: [Option<Motor>; MAX_MOTORS],
    /// Der Regler antwortet auf derselben Leitung. C: `useDshotTelemetry`
    bidirectional: bool,
    /// Wartezeit für den Empfang in µs. C: `bbTelemetryTimeoutUs`
    telemetry_timeout_us: u32,
    /// Zeit, nach der ein gesendetes Paket als hängend gilt. C: `bbOutputTimeoutUs`
    output_timeout_us: u32,
    /// Zeitpunkt des letzten Sendens. C: `lastSendUs`
    last_send_us: u32,
    /// Zahl der gescheiterten Pakete. C: `debug[2]` in `bbCheckLastFrame`
    failures: u32,
    /// Taktgeber mit ihren gesammelten DMA-Anforderungen. C: `bbPacers`
    pacers: [(u8, u32); MAX_PORTS],
    pacer_count: usize,
}

/// Erste Adresse des GPIO-Ports. C: `GPIOA_BASE` bis `GPIOH_BASE`
/// (at32f435_437.h:485-492), Schrittweite 0x400
fn gpio_base(port: u8) -> u32 {
    0x4002_0000 + u32::from(port) * 0x400
}

/// Erste Adresse der Register eines Timers, 0 für eine unbekannte Nummer.
/// Nur TMR1 und TMR8 takten Ports. C: `TMR1_BASE`, `TMR8_BASE`
/// (at32f435_437.h:480-481)
fn timer_base(tim: u8) -> u32 {
    match tim {
        1 => TMR1_BASE,
        8 => TMR8_BASE,
        _ => 0,
    }
}

/// Bit in `iden` für die DMA-Anforderung eines Kanals.
/// C: `timerDmaSource` mit `TMR_C1_DMA_REQUEST` bis `TMR_C4_DMA_REQUEST`
/// = 1 << 9 bis 1 << 12 (at32f435_437_tmr.h:270-273)
fn dma_source(channel: u8) -> u32 {
    1 << (9 + (channel & 3))
}

/// Pin vorhanden und als Motorpin erlaubt. PA11/PA12 (USB) und PA13/PA14
/// (SWD) sind nie erlaubt; die Sperre steht in `bf-hal-at32::gpio` und in der
/// Vorgabe der Aufgabe.
fn usable(pin: Pin) -> bool {
    pin.port <= LAST_PORT
        && pin.num <= 15
        && !USB_PINS.contains(&pin)
        && !(pin.port == 0 && (pin.num == 13 || pin.num == 14))
}

/// Taktgeber brauchbar: TMR1 oder TMR8, Kanal 0 bis 3, DMA-Kanal 1 bis 7 an
/// Controller 1 oder 2 und eine Anforderung am DMAMUX.
/// C: `bbTimerHardware` (nur TMR1/TMR8, dshot_bitbang.c:73-82) und
/// `dmaGetChannelSpecByTimerValue`
fn pacer_valid(pacer: &Pacer) -> bool {
    matches!(pacer.tim, 1 | 8)
        && pacer.channel <= 3
        && pacer.dma.valid()
        && dmamux_request(pacer.tim, pacer.channel).is_some()
}

/// Kanalregister laden in der Reihenfolge von `bbLoadDMARegs`: CTRL, DTCNT,
/// PADDR, MADDR (dshot_bitbang_stdperiph.c:117-124). `control` ist ohne CHEN;
/// DTCNT, PADDR und MADDR lassen sich nur bei CHEN = 0 schreiben, der Aufrufer
/// hält den Kanal vorher an. C: `bbLoadDMARegs` beziehungsweise `xDMA_Init`
/// in `bbDMAPreconfigure`
fn load_channel(
    m: &impl Mmio,
    dma: DmaChannel,
    control: u32,
    count: u16,
    peripheral: u32,
    memory: u32,
) {
    m.write(dma.ctrl(), control);
    m.write(dma.dtcnt(), u32::from(count));
    m.write(dma.paddr(), peripheral);
    m.write(dma.maddr(), memory);
}

/// Kanal anhalten und warten, bis er steht. `false`: Er steht nach
/// [`STOP_POLLS`] Abfragen noch nicht; dann bleibt alles unverändert.
/// C: `bbDMA_Cmd(FALSE)` mit `bbDMAWaitStopped` (dshot_bitbang_impl.h:410-422)
fn stop(m: &impl Mmio, dma: DmaChannel) -> bool {
    m.modify(dma.ctrl(), DMA_CHEN, 0);
    m.wait(dma.ctrl(), DMA_CHEN, 0, STOP_POLLS)
}

/// Merker des Kanals löschen. C: `bbDMAClearFlags` mit `BB_DMA_FLAGS`
fn clear_flags(m: &impl Mmio, dma: DmaChannel) {
    m.write(dma.clr(), DMA_FLAGS << dma.shift());
}

/// Zeitbasis aufwärts zählend mit Vorteiler 0 und sofortiger Übernahme.
/// C: `bbTIM_TimeBaseInit` (dshot_bitbang_stdperiph.c:256-264) mit
/// `tmr_base_init`, `tmr_clock_source_div_set`, `tmr_cnt_dir_set` und
/// `tmr_period_buffer_enable` (at32f435_437_tmr.c:203-265, 632-636)
fn time_base(m: &impl Mmio, tim: u8, period: u16) {
    let base = timer_base(tim);
    // `tmr_base_init`: pr und div schreiben, dann den Überlauf auslösen,
    // damit beides sofort gilt
    m.write(base + TMR_PR, u32::from(period));
    m.write(base + TMR_DIV, 0);
    m.write(base + TMR_SWEVT, OVFSWTR);
    // Taktteiler 1, aufwärts zählend, Periodenpuffer an
    m.modify(base + TMR_CTRL1, CLKDIV, 0);
    m.modify(base + TMR_CTRL1, CNT_DIR, 0);
    m.modify(base + TMR_CTRL1, 0, PRBEN);
}

/// Kanal des Taktgebers: PWM-Modus A, Polarität low, Vergleichswert 10,
/// Ruhepegel an, Preload an, Zähler läuft danach.
/// C: `bbTimerChannelInit` (dshot_bitbang_stdperiph.c:80-114) mit
/// `tmr_output_channel_config` (at32f435_437_tmr.c:344-427)
fn pacer_channel(m: &impl Mmio, tim: u8, channel: u8) {
    let base = timer_base(tim);
    let ch = u32::from(channel & 3);
    let half = 8 * (ch % 2);
    let cm = base + TMR_CM1 + 4 * (ch / 2);
    let cce = base + TMR_CCE;
    // Vergleichswert 10. C: `tmr_channel_value_set` (Zeile 93)
    m.write(base + TMR_C1DT + 4 * ch, 10);
    // Zähler anhalten. C: `tmr_counter_enable(FALSE)` (Zeile 95)
    m.modify(base + TMR_CTRL1, TMREN, 0);
    // Ruhepegel an, Gegenausgang aus. C: `tmr_output_channel_config`,
    // `c?ios` ab Bit 8 und `c?cios` ab Bit 9, je Kanal 2 Bit
    // (at32f435_437_tmr.h:483-489)
    m.modify(base + TMR_CTRL2, 1 << (9 + 2 * ch), 0);
    m.modify(base + TMR_CTRL2, 1 << (8 + 2 * ch), 1 << (8 + 2 * ch));
    // PWM-Modus A (6) in `c?octrl`. C: `oc_mode = TMR_OUTPUT_CONTROL_PWM_MODE_A`
    // (at32f435_437_tmr.h:178), Feld ab Bit 4 des Kanalbytes (tmr.h:604)
    m.modify(cm, 7 << (4 + half), 6 << (4 + half));
    // Polarität low, Gegenausgang aus. C: `oc_polarity = TMR_OUTPUT_ACTIVE_LOW`,
    // `c?p` ab Bit 1 und `c?cp` ab Bit 3, je Kanal 4 Bit (tmr.h:668-692)
    m.modify(cce, 1 << (4 * ch + 3), 0);
    m.modify(cce, 1 << (4 * ch + 1), 1 << (4 * ch + 1));
    // Ausgang an, Gegenausgang aus. C: `oc_output_state = TRUE`,
    // `c?en` ab Bit 0 und `c?cen` ab Bit 2, je Kanal 4 Bit (tmr.h:668-692)
    m.modify(cce, 1 << (4 * ch + 2), 0);
    m.modify(cce, 1 << (4 * ch), 1 << (4 * ch));
    // Kanal einschalten. C: `tmr_channel_enable(TRUE)` (Zeile 99)
    m.modify(cce, 1 << (4 * ch), 1 << (4 * ch));
    // Preload an. C: `timerOCPreloadConfig(TRUE)` (Zeile 101), `c?oben` ist
    // Bit 3 des Kanalbytes (at32f435_437_tmr.h:601)
    m.modify(cm, 1 << (3 + half), 1 << (3 + half));
    // Zähler laufen lassen. C: `tmr_counter_enable(TRUE)` (Zeile 113)
    m.modify(base + TMR_CTRL1, 0, TMREN);
}

impl<M: Mmio> DshotPort<M> {
    /// Pins als Ausgang auf low, sofort nach dem Start.
    ///
    /// Der Widerstand ist der Pull-up des nicht invertierten Falls: C wählt
    /// ihn nach `output & TIMER_OUTPUT_INVERTED` (`bbPuPdMode`,
    /// dshot_bitbang.c:833), doch `Setup` trägt keine Invertierung. Verbotene
    /// Pins (USB, SWD) und ungültige bleiben unangetastet.
    /// C: `dshotBitbangDevInit` mit `IOConfigGPIO`, `C-FIX(F-119)`
    pub fn hold_low(mmio: &M, setup: &Setup) {
        for pin in setup.pins.iter().flatten() {
            if !usable(*pin) {
                continue;
            }
            let base = gpio_base(pin.port);
            let num = u32::from(pin.num & 15);
            let pair = 2 * num;
            // Takt des Ports. C: `RCC_ClockCmd` in `IOConfigGPIO`
            mmio.modify(CRM_AHBEN1, 0, 1 << u32::from(pin.port));
            // Pegel zuerst auf low, dann Ausgangsart, Treiberstärke,
            // Widerstand und Betriebsart: so entsteht kein Störimpuls.
            // C: `IOWrite` und `gpio_init` (at32f435_437_gpio.c:101-126)
            mmio.write(base + GPIO_SCR, 1 << (num + 16));
            mmio.modify(base + GPIO_OMODE, 1 << num, 0);
            mmio.modify(base + GPIO_ODRVR, 3 << pair, 1 << pair);
            mmio.modify(base + GPIO_PULL, 3 << pair, 1 << pair);
            mmio.modify(base + GPIO_CFGR, 3 << pair, 1 << pair);
        }
    }

    /// Ports, Timer und Kanäle einrichten, nichts senden.
    /// `None`: Proshot, verbotener oder ungültiger Pin, Port ohne Taktgeber,
    /// unbrauchbarer Taktgeber, zwei Ports mit demselben DMA-Kanal oder
    /// Timerkanal, zu viele Ports, Kanal hält bei der Einrichtung nicht an.
    /// C: `bbPostInit` mit `bbMotorConfig`
    pub fn new(mmio: M, setup: &Setup, buffers: &'static mut Buffers) -> Option<Self> {
        // Proshot kennt die Bitbang-Ausgabe nicht.
        if setup.protocol == Protocol::Proshot1000 {
            return None;
        }
        let bidirectional = setup.bidirectional;
        // C: `getDshotBaseFrequency` und `bbTimebaseSetup`; die Raten sind nie 0
        let output_freq = setup.protocol.bit_rate() * 3;
        let input_freq = setup.protocol.bit_rate() * 3 * 5 * 2 * 3 / 24;
        let telemetry_timeout_us = (u32::from(INPUT_WORDS) * 1_000_000 / input_freq) * 5 / 4;
        let output_timeout_us = u32::from(OUTPUT_WORDS) * 1_000_000 / output_freq * 2;

        // Ports und Motoren zusammenstellen. Alles wird geprüft, bevor ein
        // Register beschrieben wird. C: `bbFindMotorPort`, `bbAllocateMotorPort`
        let mut ports: [Option<Port>; MAX_PORTS] = [None; MAX_PORTS];
        let mut motors: [Option<Motor>; MAX_MOTORS] = [None; MAX_MOTORS];
        let mut port_count = 0usize;
        for (i, pin) in setup.pins.iter().enumerate() {
            let Some(pin) = pin else { continue };
            if !usable(*pin) {
                return None;
            }
            // Zeile des Ports finden oder neu anlegen.
            let mut row = None;
            for (r, p) in ports.iter().take(port_count).enumerate() {
                if matches!(p, Some(p) if p.pacer.port == pin.port) {
                    row = Some(r);
                    break;
                }
            }
            let row = match row {
                Some(r) => r,
                None => {
                    if port_count >= MAX_PORTS {
                        return None;
                    }
                    // Port ohne Taktgeber bleibt unbenutzbar.
                    // C: `DSHOT_BITBANG_STATUS_NO_PACER`
                    let pacer = setup.pacers.iter().flatten().find(|p| p.port == pin.port)?;
                    if !pacer_valid(pacer) {
                        return None;
                    }
                    // Kein anderer Port mit demselben DMA-Kanal oder
                    // Timerkanal. C: `dmaAllocate` und die Pacer-Vergabe in
                    // `bbFindPacerTimer`
                    for p in ports.iter().take(port_count).flatten() {
                        if p.pacer.dma == pacer.dma
                            || (p.pacer.tim, p.pacer.channel) == (pacer.tim, pacer.channel)
                        {
                            return None;
                        }
                    }
                    let slot = ports.get_mut(port_count)?;
                    *slot = Some(Port {
                        pacer: *pacer,
                        row: port_count,
                        gpio: gpio_base(pin.port),
                        mode_mask: 0,
                        mode_output: 0,
                        idle_scr: 0,
                        output_arr: 0,
                        input_arr: 0,
                        direction: Direction::Output,
                        output_pending: false,
                        telemetry_pending: false,
                        telemetry_aborted: false,
                        reinit_required: false,
                        failure_counted: false,
                    });
                    port_count += 1;
                    port_count - 1
                }
            };
            let num = pin.num & 15;
            if let Some(slot) = motors.get_mut(i) {
                *slot = Some(Motor { pin: num, row });
            }
            if let Some(Some(p)) = ports.get_mut(row) {
                p.mode_mask |= 3 << (2 * num);
                p.mode_output |= 1 << (2 * num);
                // Ruhepegel: mit Telemetrie high, sonst low. C: `bbGpioSetup`
                p.idle_scr |= if bidirectional {
                    1 << num
                } else {
                    1 << (num + 16)
                };
            }
        }

        // Takt, Zeitbasis, Taktgeberkanal, DMA und DMAMUX je Port.
        // C: `bbMotorConfig` für einen neuen Port mit `bbTIM_TimeBaseInit`,
        // `bbTimerChannelInit`, `bbSetupDma` und `bbDMAPreconfigure`
        let mut tim1_done = false;
        let mut tim8_done = false;
        for row in 0..port_count {
            let Some(p) = ports.get(row).copied().flatten() else {
                continue;
            };
            let pacer = p.pacer;
            // C: `bbTimebaseSetup`: Vorteiler 0, `pr` aus Takt und Rate
            let output_arr = (pacer.clock_hz / output_freq).wrapping_sub(1) as u16;
            let input_arr = (pacer.clock_hz / input_freq).wrapping_sub(1) as u16;
            if let Some(Some(p)) = ports.get_mut(row) {
                p.output_arr = output_arr;
                p.input_arr = input_arr;
            }
            // Takt von GPIO-Port, Timer, DMA und DMAMUX einschalten.
            // C: `RCC_ClockCmd` in `IOConfigGPIO`, `dmaEnable` mit
            // `dmamux_enable` (dma_at32f43x.c:75-79), Bits in
            // at32f435_437_crm.h:1082-1094 und 1216-1217
            mmio.modify(CRM_AHBEN1, 0, 1 << u32::from(pacer.port));
            mmio.modify(
                CRM_APB2EN,
                0,
                if pacer.tim == 1 {
                    CRM_APB2EN_TMR1
                } else {
                    CRM_APB2EN_TMR8
                },
            );
            mmio.modify(CRM_AHBEN1, 0, pacer.dma.clock_bit());
            mmio.modify(pacer.dma.muxsel(), 0, DMA_TBLSEL);
            // Anforderung des Timerkanals auf den DMA-Kanal legen.
            // C: `dmaMuxEnable` mit `dmamux_init` (dma_at32f43x.c:90-94)
            if let Some(req) = dmamux_request(pacer.tim, pacer.channel) {
                mmio.modify(pacer.dma.mux(), DMA_REQSEL, u32::from(req));
            }
            // Zeitbasis nur einmal je Timer: Zwei Ports dürfen am selben
            // Timer hängen. C richtet sie je Port mit gleichem Wert ein;
            // Vorgabe der Aufgabe ist einmal. Achtung: Jeder Richtungswechsel
            // schreibt `pr` je Port (`switch_to_output`, `switch_to_input`),
            // so beeinflussen sich zwei Ports am selben Timer in ihrer
            // Periode gegenseitig — wie in C und auf dem F405.
            let done = if pacer.tim == 1 {
                &mut tim1_done
            } else {
                &mut tim8_done
            };
            if !*done {
                *done = true;
                time_base(&mmio, pacer.tim, output_arr);
            }
            pacer_channel(&mmio, pacer.tim, pacer.channel);
            // Kanal für Ausgabe und Empfang vorbereiten.
            // C: `bbDMAPreconfigure` für beide Richtungen (mit Register-Cache)
            let out_mar = match buffers.output.get(p.row) {
                Some(r) => core::ptr::from_ref(r).addr() as u32,
                None => 0,
            };
            let in_mar = match buffers.input.get(p.row) {
                Some(r) => core::ptr::from_ref(r).addr() as u32,
                None => 0,
            };
            load_channel(
                &mmio,
                pacer.dma,
                OUT_CTRL,
                OUTPUT_WORDS,
                p.gpio + GPIO_SCR,
                out_mar,
            );
            load_channel(
                &mmio,
                pacer.dma,
                IN_CTRL,
                INPUT_WORDS,
                p.gpio + GPIO_IDT,
                in_mar,
            );
        }

        // Ausgabepuffer einmal vorbereiten. C: `bbOutputDataInit` je Motor
        for motor in motors.iter().flatten() {
            let Some(p) = ports.get(motor.row).copied().flatten() else {
                continue;
            };
            // Umkehrung nur nach `bidirectional`.
            // C: `DSHOT_BITBANG_INVERTED` bei Telemetrie
            let (set_mask, reset_mask) = if bidirectional {
                (1u32 << (motor.pin + 16), 1u32 << motor.pin)
            } else {
                (1u32 << motor.pin, 1u32 << (motor.pin + 16))
            };
            if let Some(row) = buffers.output.get_mut(p.row) {
                for symbol in 0..FRAME_BITS {
                    let base = symbol * STATES;
                    if let Some(w) = row.get_mut(base) {
                        *w |= set_mask;
                    }
                    if let Some(w) = row.get_mut(base + 1) {
                        *w = 0;
                    }
                    if let Some(w) = row.get_mut(base + 2) {
                        *w |= reset_mask;
                    }
                }
                // Ein Haltebit, das den Ruhepegel hält, damit der Regler das
                // letzte Bit abtasten kann. C: `hold_bit_index` in
                // `bbOutputDataInit`
                let hold = FRAME_BITS * STATES;
                if let Some(w) = row.get_mut(hold) {
                    *w |= reset_mask;
                }
                if let Some(w) = row.get_mut(hold + 1) {
                    *w = 0;
                }
                if let Some(w) = row.get_mut(hold + 2) {
                    *w = 0;
                }
            }
        }

        // Taktgeber mit ihren gesammelten DMA-Anforderungen. C: `bbFindMotorPacer`
        let mut pacers: [(u8, u32); MAX_PORTS] = [(0, 0); MAX_PORTS];
        let mut pacer_count = 0usize;
        for p in ports.iter().take(port_count).flatten() {
            let source = dma_source(p.pacer.channel);
            let mut found = false;
            for entry in pacers.iter_mut().take(pacer_count) {
                if entry.0 == p.pacer.tim {
                    entry.1 |= source;
                    found = true;
                    break;
                }
            }
            if !found {
                if let Some(entry) = pacers.get_mut(pacer_count) {
                    *entry = (p.pacer.tim, source);
                    pacer_count += 1;
                }
            }
        }

        let mut d = Self {
            mmio,
            buffers,
            ports,
            port_count,
            motors,
            bidirectional,
            telemetry_timeout_us,
            output_timeout_us,
            last_send_us: 0,
            failures: 0,
            pacers,
            pacer_count,
        };
        // C: `bbSwitchToOutput` je Port am Ende von `bbMotorConfig`
        for row in 0..d.port_count {
            if !d.switch_to_output(row) {
                return None;
            }
        }
        Some(d)
    }

    /// Ein Durchgang von `bbTelemetryWait`: true, wenn alle Antworten da oder
    /// überfällig sind. `waited_us` zählt ab dem ersten Aufruf; über der
    /// Wartezeit wird der Empfang abgebrochen. Der Aufrufer fragt vor `reply`
    /// und `write` so lange.
    pub fn ready(&mut self, waited_us: u32) -> bool {
        let n = self.port_count;
        let pending = self
            .ports
            .iter()
            .take(n)
            .flatten()
            .any(|p| p.telemetry_pending);
        if !pending {
            return true;
        }
        if waited_us as i32 > self.telemetry_timeout_us as i32 {
            for p in self.ports.iter_mut().take(n).flatten() {
                if p.telemetry_pending {
                    p.telemetry_aborted = true;
                }
            }
            return true;
        }
        false
    }

    /// Abtastwerte und Bitnummer eines Motors, `None`: abgebrochen oder ohne
    /// Telemetrie. Vor `write` aufrufen, das den Abbruchvermerk aufräumt.
    /// C: die Lesezugriffe in `bbDecodeTelemetry`
    pub fn reply(&self, motor: usize) -> Option<(&[u16], u8)> {
        if !self.bidirectional {
            return None;
        }
        let motor = self.motors.get(motor).copied().flatten()?;
        let port = self.ports.get(motor.row).copied().flatten()?;
        if port.telemetry_aborted {
            return None;
        }
        // Puffer vor dem Lesen sichtbar machen
        compiler_fence(Ordering::SeqCst);
        let row = self.buffers.input.get(motor.row)?;
        Some((row.as_slice(), motor.pin))
    }

    /// Ein Paket je Motor: Puffer beschreiben, letzte Runde prüfen, Kanäle
    /// starten. C: `bbUpdateInit`, `bbWriteInt` und `bbUpdateComplete`
    pub fn write(&mut self, packets: &[u16; MAX_MOTORS], now_us: u32) {
        let n = self.port_count;
        // Mittlere Wörter löschen. C: `bbUpdateInit` mit `bbOutputDataClear`
        for p in self.ports.iter().take(n).flatten() {
            if let Some(row) = self.buffers.output.get_mut(p.row) {
                for pos in 0..FRAME_BITS {
                    if let Some(w) = row.get_mut(pos * STATES + 1) {
                        *w = 0;
                    }
                }
            }
        }
        // Bits der Pakete setzen. C: `bbWriteInt` mit `bbOutputDataSet`
        for (i, motor) in self.motors.iter().enumerate() {
            let Some(motor) = motor else { continue };
            let packet = packets.get(i).copied().unwrap_or(0);
            let middle = if self.bidirectional {
                1u32 << motor.pin
            } else {
                1u32 << (motor.pin + 16)
            };
            if let Some(row) = self.buffers.output.get_mut(motor.row) {
                let mut value = packet;
                for pos in 0..FRAME_BITS {
                    if value & 0x8000 == 0 {
                        if let Some(w) = row.get_mut(pos * STATES + 1) {
                            *w |= middle;
                        }
                    }
                    value <<= 1;
                }
            }
        }
        // Puffer vor dem Start der Kanäle sichtbar machen
        compiler_fence(Ordering::SeqCst);
        // Letzte Runde prüfen. C: `bbCheckLastFrame`
        for p in self.ports.iter_mut().take(n).flatten() {
            if self.bidirectional
                && p.direction == Direction::Output
                && p.output_pending
                && now_us.wrapping_sub(self.last_send_us) as i32 > self.output_timeout_us as i32
            {
                // Der Rahmen ist hängend: aufgeben, bevor der Interrupt ihn
                // als fertig meldet, und den Kanal neu laden.
                p.output_pending = false;
                p.reinit_required = true;
            }
            if (p.telemetry_aborted || p.reinit_required) && !p.failure_counted {
                p.failure_counted = true;
                self.failures += 1;
            }
        }
        // Kanäle starten. C: `bbUpdateComplete`
        for row in 0..n {
            let reinit = matches!(self.ports.get(row), Some(Some(p)) if p.reinit_required);
            if reinit {
                if let Some(Some(p)) = self.ports.get_mut(row) {
                    p.output_pending = false;
                }
                if !self.switch_to_output(row) {
                    continue;
                }
                if let Some(Some(p)) = self.ports.get_mut(row) {
                    p.reinit_required = false;
                }
            }
            let input =
                matches!(self.ports.get(row), Some(Some(p)) if p.direction == Direction::Input);
            if self.bidirectional {
                if input && !self.switch_to_output(row) {
                    // Kanal hält nicht an: Pin bleibt Eingang, Paket entfällt
                    continue;
                }
                if let Some(Some(p)) = self.ports.get_mut(row) {
                    p.output_pending = true;
                }
            } else if !self.switch_to_output(row) {
                // Wie C ohne Telemetrie lädt jeder Durchgang den Kanal neu,
                // damit DTCNT wieder voll ist; der F405 verlässt sich stattdessen
                // auf das Nachladen des Stroms beim Einschalten.
                continue;
            }
            let Some(p) = self.ports.get(row).copied().flatten() else {
                continue;
            };
            // Kanal starten. C: `bbDMA_Cmd(TRUE)`
            self.mmio.modify(p.pacer.dma.ctrl(), 0, DMA_CHEN);
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.failure_counted = false;
            }
        }
        // Zeitpunkt des Sendens merken. C: `lastSendUs = micros()`
        self.last_send_us = now_us;
        // Alle Kanäle eines Taktgebers in einem Zugriff. C: `bbTIM_DMACmd` je Pacer
        let pacer_count = self.pacer_count;
        for entry in self.pacers.iter().take(pacer_count) {
            self.mmio.modify(timer_base(entry.0) + TMR_IDEN, 0, entry.1);
        }
        // Abgebrochene Empfänge sind behandelt. C: `bbDecodeTelemetry` räumt auf
        for p in self.ports.iter_mut().take(n).flatten() {
            p.telemetry_aborted = false;
        }
    }

    /// Ein ausgelassener Takt (Befehlspause): nichts senden, nur den Abbruchvermerk aufräumen, damit
    /// eine verspätete Antwort im nächsten Takt zählt. Nach `reply` aufrufen, statt `write`.
    ///
    /// C: `bbDecodeTelemetry` räumt in jedem Takt auf, auch wenn `bbUpdateComplete` nichts sendet
    /// (dshot_bitbang.c:583-645)
    pub fn skip(&mut self) {
        for p in self.ports.iter_mut().flatten() {
            p.telemetry_aborted = false;
        }
    }

    /// Interrupt eines Kanals. C: `bbDMAIrqHandler` (dshot_bitbang.c:266-319)
    pub fn on_interrupt(&mut self, dma: DmaChannel) {
        if !dma.valid() {
            return;
        }
        // Nur Fertig- oder Fehler-Merker interessieren. C: `bbDMAEventPending`
        if self.mmio.read(dma.sts()) & (DMA_EVENTS << dma.shift()) == 0 {
            return;
        }
        let n = self.port_count;
        let mut row = None;
        for (r, p) in self.ports.iter().take(n).enumerate() {
            if matches!(p, Some(p) if p.pacer.dma == dma) {
                row = Some(r);
                break;
            }
        }
        let Some(row) = row else { return };
        let Some(p) = self.ports.get(row).copied().flatten() else {
            return;
        };
        // Kanal und Anforderung aus. C: `bbDMA_Cmd(FALSE)` und
        // `bbTIM_DMACmd(FALSE)`
        self.mmio.modify(dma.ctrl(), DMA_CHEN, 0);
        let source = dma_source(p.pacer.channel);
        self.mmio
            .modify(timer_base(p.pacer.tim) + TMR_IDEN, source, 0);
        // Merker bedienen. C: `bbDMAServiceFlags`: nur DTERR bedeutet Abbruch
        let error = self.mmio.read(dma.sts()) & (DMA_DTERR << dma.shift()) != 0;
        clear_flags(&self.mmio, dma);
        if error {
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.reinit_required = true;
            }
            return;
        }
        if !self.bidirectional {
            return;
        }
        if p.direction == Direction::Input {
            // Empfang ist komplett. C: Zweig `direction == DSHOT_BITBANG_DIRECTION_INPUT`
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.telemetry_pending = false;
            }
            self.mmio.modify(dma.ctrl(), DMA_CHEN, 0);
        } else {
            if !p.output_pending {
                // Von `write` aufgegebenes Paket: keine Antwort aufzufangen
                return;
            }
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.output_pending = false;
            }
            self.switch_to_input(row);
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.telemetry_pending = true;
            }
            self.mmio
                .modify(timer_base(p.pacer.tim) + TMR_IDEN, 0, source);
        }
    }

    /// Zahl der gescheiterten Pakete. C: `debug[2]` in `bbCheckLastFrame`
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Wechsel zur Ausgabe. `false`: Der Kanal hält nicht an, dann bleibt
    /// alles unverändert und das Paket entfällt.
    /// C: `bbSwitchToOutput` (dshot_bitbang_stdperiph.c:135-183)
    fn switch_to_output(&mut self, row: usize) -> bool {
        let Some(p) = self.ports.get(row).copied().flatten() else {
            return false;
        };
        let dma = p.pacer.dma;
        // Kanal anhalten und warten, bevor irgendetwas umgebaut wird.
        // C: `bbDMA_Cmd(FALSE)` und `bbDMAWaitStopped`
        if !stop(&self.mmio, dma) {
            return false;
        }
        clear_flags(&self.mmio, dma);
        if let Some(Some(p)) = self.ports.get_mut(row) {
            p.telemetry_pending = false;
        }
        // Ruhepegel vor dem Umschalten, als ganzes Wort nach SCR.
        // C: `WRITE_REG(gpio->scr, gpioIdleBSRR)` (Zeile 152)
        self.mmio.write(p.gpio + GPIO_SCR, p.idle_scr);
        // `cfgr` in einem Zugriff für alle Pins des Ports.
        // C: `MODIFY_REG(gpio->cfgr, gpioModeMask, gpioModeOutput)` (Zeilen 154-157)
        self.mmio
            .modify(p.gpio + GPIO_CFGR, p.mode_mask, p.mode_output);
        // Kanal mit den Ausgabe-Werten laden. C: `bbLoadDMARegs(dmaRegOutput)`
        let mar = match self.buffers.output.get(p.row) {
            Some(r) => core::ptr::from_ref(r).addr() as u32,
            None => 0,
        };
        load_channel(
            &self.mmio,
            dma,
            OUT_CTRL,
            OUTPUT_WORDS,
            p.gpio + GPIO_SCR,
            mar,
        );
        // Periode für die Ausgabe. C: `pr = outputARR` (Zeile 177)
        self.mmio
            .write(timer_base(p.pacer.tim) + TMR_PR, u32::from(p.output_arr));
        if let Some(Some(p)) = self.ports.get_mut(row) {
            p.direction = Direction::Output;
        }
        true
    }

    /// Wechsel zum Empfang. C: `bbSwitchToInput` (dshot_bitbang_stdperiph.c:186-216)
    fn switch_to_input(&mut self, row: usize) {
        let Some(p) = self.ports.get(row).copied().flatten() else {
            return;
        };
        let dma = p.pacer.dma;
        // `cfgr` auf Eingang. C: `MODIFY_REG(gpio->cfgr, gpioModeMask, gpioModeInput)`
        self.mmio.modify(p.gpio + GPIO_CFGR, p.mode_mask, 0);
        // Kanal mit den Empfangs-Werten laden. C: `bbLoadDMARegs(dmaRegInput)`
        let mar = match self.buffers.input.get(p.row) {
            Some(r) => core::ptr::from_ref(r).addr() as u32,
            None => 0,
        };
        load_channel(
            &self.mmio,
            dma,
            IN_CTRL,
            INPUT_WORDS,
            p.gpio + GPIO_IDT,
            mar,
        );
        // Zähler und Periode für den Empfang. C: `cval = 0`, `pr = inputARR`
        let base = timer_base(p.pacer.tim);
        self.mmio.write(base + TMR_CVAL, 0);
        self.mmio.write(base + TMR_PR, u32::from(p.input_arr));
        // Kanal starten. C: `bbDMA_Cmd(TRUE)`
        self.mmio.modify(dma.ctrl(), 0, DMA_CHEN);
        if let Some(Some(p)) = self.ports.get_mut(row) {
            p.direction = Direction::Input;
        }
    }
}
