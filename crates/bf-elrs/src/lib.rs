// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs*.c, src/main/drivers/rx/expresslrs_driver.c,
// src/main/drivers/rx/rx_sx1280.c
//! ExpressLRS-Empfänger mit dem Funkbaustein SX1280 am SPI, Protokollversion 3 und 4.
//!
//! [`Link`] enthält das Funkprotokoll und kennt den Baustein nur über [`Hardware`]. Der Timer läuft zweimal je
//! Paketabstand über: [`Edge::Tock`] liegt kurz nach dem Paket, [`Edge::Tick`] in der Mitte dazwischen.
//! Alle Methoden laufen unter derselben Interruptsperre, es gibt deshalb keine `volatile`-Zustände wie in C.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod base;
pub mod chain;
pub mod chip;
pub mod connection;
pub mod front;
pub mod packet;
pub mod phase;
pub mod receive;
pub mod stubborn;

use bf_common::filter::{MeanAccumulator, SimpleLowpass};
pub use bf_config::gen_pg::RxExpressLrsSpiConfig as Config;

/// Länge eines Pakets. C: `ELRS_RX_TX_BUFF_SIZE`
pub const PACKET: usize = 8;
/// Kanäle. C: `ELRS_MAX_CHANNELS`
pub const CHANNELS: usize = 16;
/// Frequenzen im Band 2,4 GHz. C: `fhssConfigs[].freqCount`
pub const FREQUENCIES: usize = 80;
/// Länge der Sprungfolge: ganze Durchgänge, die in 256 passen. C: `seqCount`
pub const SEQUENCE: usize = 240;
/// Längster Telemetrierahmen. C: `CRSF_FRAME_SIZE_MAX`
pub const FRAME: usize = 64;
/// C: `ELRS_MSP_BUFFER_SIZE`
pub const MSP: usize = 65;
/// Teilrahmen einer MSP-Anfrage ab dem Statusbyte. C: `CRSF_FRAME_RX_MSP_FRAME_SIZE`
pub const REQUEST: usize = 8;

/// Protokollversion des Senders. C: `USE_ELRSV4` beim Bauen
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    V3 = 3,
    V4 = 4,
}

/// Art der Aussendung. C: `radioType`, `bw`, `sf`, `cr`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modulation {
    pub flrc: bool,
    pub bw: u8,
    /// Bei FLRC die Filterbreite
    pub sf: u8,
    pub cr: u8,
}

/// Eine Betriebsart. C: `elrsModSettings_t` und `elrsRfPerfParams_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub modulation: Modulation,
    /// Nummer für die Anzeige bei Version 3. C: `enumRate`
    pub v3: u8,
    /// Nummer im Abgleichpaket und für die Anzeige bei Version 4. C: `v4Rate`
    pub v4: u8,
    /// Pakete je Sekunde. C: `rateEnumToHz(enumRate)`
    pub hz: u16,
    /// Abstand der Pakete in µs. C: `interval`
    pub interval: u16,
    /// Pakete bis zum nächsten Frequenzwechsel. C: `fhssHopInterval`
    pub hop: u8,
    pub preamble: u8,
    /// dBm
    pub sensitivity: i16,
    /// C: `disconnectTimeoutMs`
    pub disconnect_ms: u16,
    /// C: `rxLockTimeoutMs`
    pub lock_ms: u16,
}

/// Verbindung. C: `connectionState_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Connected = 0,
    /// Abgleichpaket empfangen, Uhr noch nicht eingeschwungen
    Tentative = 1,
    Disconnected = 2,
    /// Die Modellnummer hat gewechselt
    Pending = 3,
}

/// Wie genau der Timer dem Sender folgt. C: `timerState_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerLock {
    Disconnected = 0,
    Tentative = 1,
    Locked = 2,
}

/// C: `tickTock_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Mitte zwischen zwei Paketen
    Tick = 0,
    /// Kurz nach dem Paket
    Tock = 1,
}

/// Prüfsummentabelle. C: `crc14tab`
#[derive(Clone)]
pub struct Crc(pub [u16; 256]);

/// Sprungfolge. C: `fhssSequence`, `fhssIndex`
#[derive(Clone)]
pub struct Hopper {
    pub sequence: [u8; SEQUENCE],
    pub index: u8,
}

/// Empfangsgüte über 100 Pakete. C: `linkQuality_t`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Quality {
    pub array: [u32; 4],
    pub value: u8,
    pub index: u8,
    pub mask: u32,
}

/// Timer, der dem Takt des Senders folgt. C: `elrsTimerState_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer {
    pub running: bool,
    /// Was der nächste Überlauf bedeutet
    pub next: Edge,
    pub interval_us: i32,
    /// Bleibende Korrektur. C: `frequencyOffsetTicks`
    pub offset_ticks: i32,
    /// Einmalige Korrektur. C: `phaseShiftUs`
    pub shift_us: i32,
}

/// Abstand zwischen Timer und Paketen. C: `phaseLockState_t`, `eprState_t`
#[derive(Clone, Copy)]
pub struct Phase {
    /// Zeit des letzten `Tock`. C: `EPR_INTERNAL`
    pub internal: Option<u32>,
    /// Erwartete Zeit nach dem Paket. C: `EPR_EXTERNAL`
    pub external: Option<u32>,
    /// C: `offsetFilter`
    pub filter: SimpleLowpass,
    /// C: `offsetDxFilter`
    pub delta_filter: SimpleLowpass,
    pub raw_us: i32,
    pub previous_raw_us: i32,
    pub offset_us: i32,
    pub delta_us: i32,
}

/// C: `stubbornSenderState_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SenderState {
    Idle = 0,
    Pending = 1,
    Sending = 2,
    WaitConfirm = 3,
    Resync = 4,
    ResyncThenSend = 5,
}

/// Sendet einen Rahmen in Stücken, jedes bis zur Bestätigung. C: `currentOffset` und folgende in
/// `expresslrs_telemetry.c`
#[derive(Clone)]
pub struct Sender {
    pub data: [u8; FRAME],
    pub len: u8,
    pub offset: u8,
    /// Bytes im zuletzt gesendeten Stück. C: `bytesLastPayload`
    pub last: u8,
    pub package: u8,
    /// Erwarteter Wert der Bestätigung. C: `waitUntilTelemetryConfirm`
    pub confirm: bool,
    pub waits: u16,
    pub max_waits: u16,
    pub state: SenderState,
}

/// Setzt eine MSP-Nachricht des Senders zusammen. C: `mspData` und folgende
#[derive(Clone)]
pub struct Receiver {
    pub data: [u8; MSP],
    pub offset: u8,
    pub package: u8,
    pub confirm: bool,
    pub finished: bool,
}

/// Was der Funkbaustein und der Timer können. Der Timer zählt in µs und meldet jeden Überlauf mit
/// `Link::on_timer`.
pub trait Hardware {
    fn micros(&self) -> u32;
    fn millis(&self) -> u32;
    /// Zeitbasis 1 MHz einrichten, mit Nachladewert. C: `timerReconfigureTimeBase`, `timerSetPeriod`
    fn timer_setup(&mut self, reload: u16);
    /// C: `timerSetPeriod`
    fn timer_reload(&mut self, reload: u16);
    /// Nachladewert setzen, Zähler auf 0, starten
    fn timer_start(&mut self, reload: u16);
    /// Anhalten, Zähler auf 0
    fn timer_stop(&mut self);
    /// Funk einrichten, danach in Bereitschaft. C: `sx1280Config`
    fn configure(&mut self, setup: &Setup);
    /// Sendeleistung in dBm. C: `sx1280SetOutputPower`
    fn power(&mut self, dbm: i8);
    /// Empfang einschalten. C: `sx1280StartReceiving`
    fn receive(&mut self);
    /// Feldstärke in dBm und Rauschabstand in dB/4 des letzten Pakets. C: `sx1280GetLastPacketStats`
    fn stats(&self) -> (i8, i8);
}

/// C: Argumente von `sx1280Config`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub modulation: Modulation,
    /// Registerwert
    pub freq: u32,
    pub preamble: u8,
    pub iq_inverted: bool,
    pub sync_word: u32,
    pub crc_seed: u16,
}

/// Messwerte für RSSI, Empfangsgüte und Anzeige. C: `setRssi` bis `rxSetUplinkTxPwrMw`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// 0 bis 1023
    pub rssi: u16,
    pub dbm: i16,
    /// Rauschabstand in dB
    pub rsnr: i16,
    pub lq: u16,
    /// Leistung des Senders in mW. `None`: keine Verbindung, die Werte gelten sofort und ohne Filter
    pub power: Option<u16>,
}

/// Ergebnis von `Link::poll`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Poll {
    /// Seit dem letzten Aufruf kam ein gültiges Paket. C: `RX_SPI_RECEIVED_DATA`
    pub packet: bool,
    /// `Link::cfg` übernehmen und speichern. C: `saveConfigAndNotify`
    pub save: bool,
    pub report: Option<Report>,
}

/// Der Empfänger. C: `elrsReceiver_t` und die statischen Variablen in `expresslrs.c`
pub struct Link<H: Hardware> {
    pub hw: H,
    pub version: Version,
    /// Kopie der Einstellungen; `Poll::save` meldet Änderungen
    pub cfg: Config,
    /// Kennung, beim Koppeln 0 bis 5. C: `receiver.UID`
    pub uid: [u8; 6],
    pub crc: Crc,
    /// C: `crcInitializer`
    pub crc_init: u16,
    pub hopper: Hopper,
    pub quality: Quality,
    pub timer: Timer,
    pub phase: Phase,
    pub sender: Sender,
    pub msp: Receiver,

    /// Betriebsart, Nummer in `base::RATES`. C: `modParams`, `rfPerfParams`
    pub rate: usize,
    /// Registerwert. C: `currentFreq`
    pub freq: u32,
    /// Paketzähler. C: `nonceRX`
    pub nonce: u8,
    pub rssi: i8,
    pub snr: i8,
    pub rssi_filtered: i8,
    pub rsnr_filtered: i8,
    pub rssi_filter: SimpleLowpass,
    pub rsnr_filter: SimpleLowpass,
    pub snr_mean: MeanAccumulator,
    pub uplink_lq: u8,

    /// C: `alreadyFhss`
    pub hopped: bool,
    /// C: `alreadyTelemResp`
    pub replied: bool,
    /// C: `lockRFmode`
    pub lock_rate: bool,
    pub started: bool,
    pub lock: TimerLock,
    pub connection: Connection,
    /// C: `connectionHasModelMatch`
    pub model_match: bool,

    pub cycle_multiplier: u8,
    /// C: `cycleIntervalMs`
    pub cycle_ms: u16,
    /// C: `rfModeCycledAtMs`
    pub cycled_ms: u32,
    /// Bei der Suche eingestellte Betriebsart. C: `rateIndex`
    pub rate_index: u8,
    /// Vom Sender verlangte Betriebsart. C: `nextRateIndex`
    pub next_rate: u8,
    /// Schaltermodus `Hybrid` statt `Wide`. C: `switchMode == SM_HYBRID`
    pub hybrid: bool,

    pub got_connection_ms: u32,
    pub last_sync_ms: u32,
    pub last_valid_ms: u32,
    pub config_checked_ms: u32,
    pub stats_ms: u32,
    pub config_changed: bool,
    pub binding: bool,
    /// C: `bindRequested`
    pub bind_requested: bool,
    /// C: `initializeReceiverPending`
    pub reinit: bool,

    /// Letztes gültiges Kanalpaket. C: `rxSpiPayload`
    pub payload: [u8; PACKET],
    /// Seit dem letzten `poll` kam ein gültiges Paket. C: `rfPacketStatus`
    pub received: bool,
    /// C: `wideSwitchIndex`
    pub wide_index: u8,
    /// C: `txPower`
    pub tx_power: u8,

    /// Jedes wievielte Paket ist Telemetrie, 1: keines. C: `currTlmDenom`
    pub tlm_denom: u8,
    /// Als nächstes Verbindungswerte senden. C: `nextTelemetryType == ELRS_TELEMETRY_TYPE_LINK`
    pub next_is_link: bool,
    pub burst_count: u8,
    pub burst_max: u8,
    pub burst_valid: bool,

    /// Nächster Telemetrierahmen und seine Länge, von der Hauptschleife vorbereitet. C holt ihn erst im Interrupt.
    pub frame: Option<([u8; FRAME], u8)>,
    /// MSP-Teilrahmen für die Hauptschleife. C: `bufferCrsfMspFrame`
    pub request: Option<[u8; REQUEST]>,
    /// Der Sender fragt nach dem Gerät. C: `deviceInfoReplyPending`
    pub ping: bool,
}

impl Hopper {
    pub const EMPTY: Self = Self {
        sequence: [0; SEQUENCE],
        index: 0,
    };
}

impl Quality {
    /// C: `lqReset`
    pub const EMPTY: Self = Self {
        array: [0; 4],
        value: 0,
        index: 0,
        mask: 1,
    };
}

impl Timer {
    /// Wie nach dem Einschalten; die erste Flanke ist `Tock`.
    pub const STOPPED: Self = Self {
        running: false,
        next: Edge::Tock,
        interval_us: 20_000,
        offset_ticks: 0,
        shift_us: 0,
    };
}

impl Phase {
    pub fn new() -> Self {
        Self {
            internal: None,
            external: None,
            filter: SimpleLowpass::new(2, 5),
            delta_filter: SimpleLowpass::new(4, 5),
            raw_us: 0,
            previous_raw_us: 0,
            offset_us: 0,
            delta_us: 0,
        }
    }
}

impl Default for Phase {
    fn default() -> Self {
        Self::new()
    }
}

impl Sender {
    /// C: `telemetrySenderResetState`
    pub const EMPTY: Self = Self {
        data: [0; FRAME],
        len: 0,
        offset: 0,
        last: 0,
        package: 1,
        confirm: true,
        waits: 0,
        max_waits: 80,
        state: SenderState::Idle,
    };
}

impl Receiver {
    /// C: `mspReceiverResetState`, `setMspDataToReceive`
    pub const EMPTY: Self = Self {
        data: [0; MSP],
        offset: 0,
        package: 1,
        confirm: false,
        finished: false,
    };
}

impl<H: Hardware> Link<H> {
    /// Zustand vor `Link::init`. C: Anfangswerte der statischen Variablen
    pub fn new(hw: H, version: Version, cfg: Config) -> Self {
        Self {
            hw,
            version,
            cfg,
            uid: [0; 6],
            crc: Crc([0; 256]),
            crc_init: 0,
            hopper: Hopper::EMPTY,
            quality: Quality::EMPTY,
            timer: Timer::STOPPED,
            phase: Phase::new(),
            sender: Sender::EMPTY,
            msp: Receiver::EMPTY,
            rate: 0,
            freq: 0,
            nonce: 0,
            rssi: 0,
            snr: 0,
            rssi_filtered: 0,
            rsnr_filtered: 0,
            rssi_filter: SimpleLowpass::new(2, 5),
            rsnr_filter: SimpleLowpass::new(2, 5),
            snr_mean: MeanAccumulator::new(),
            uplink_lq: 0,
            hopped: false,
            replied: false,
            lock_rate: false,
            started: false,
            lock: TimerLock::Disconnected,
            connection: Connection::Disconnected,
            model_match: false,
            cycle_multiplier: 0,
            cycle_ms: 0,
            cycled_ms: 0,
            rate_index: 0,
            next_rate: 0,
            hybrid: false,
            got_connection_ms: 0,
            last_sync_ms: 0,
            last_valid_ms: 0,
            config_checked_ms: 0,
            stats_ms: 0,
            config_changed: false,
            binding: false,
            bind_requested: false,
            reinit: false,
            payload: [0; PACKET],
            received: false,
            wide_index: 0,
            tx_power: 0,
            tlm_denom: 1,
            next_is_link: true,
            burst_count: 1,
            burst_max: 1,
            burst_valid: false,
            frame: None,
            request: None,
            ping: false,
        }
    }
}

/// Pins, SPI, Timer und Uhr rund um den SX1280. Interrupts rufen `Link::on_dio`, `on_busy`, `on_transfer` und
/// `on_overflow` auf.
pub trait Bus {
    fn micros(&self) -> u32;
    fn millis(&self) -> u32;
    /// Wartet, nur beim Start
    fn delay_ms(&mut self, ms: u32);
    /// Wie die gleichnamigen Methoden von [`Hardware`]
    fn timer_setup(&mut self, reload: u16);
    fn timer_reload(&mut self, reload: u16);
    fn timer_start(&mut self, reload: u16);
    fn timer_stop(&mut self);
    /// Reset-Pin: `Some(false)` zieht auf 0, `None` schwebt
    fn reset(&mut self, level: Option<bool>);
    /// Pegel von BUSY
    fn busy(&self) -> bool;
    /// Interrupt bei fallender Flanke von BUSY ein- oder ausschalten
    fn watch_busy(&mut self, on: bool);
    /// Interrupt bei steigender Flanke von DIO1 einschalten; `true`: Der Pin ist schon 1
    fn listen(&mut self) -> bool;
    /// Übertragung mit Auswahl, wartet auf das Ende; `data` bekommt die Antwort
    fn transfer(&mut self, data: &mut [u8]);
    /// Startet dieselbe Übertragung mit DMA, höchstens 11 Bytes; danach kommt `on_transfer` mit der Antwort
    fn start(&mut self, data: &[u8]);
}

/// Was als nächstes an den Baustein geht, sobald BUSY 0 ist. C: die Funktionen `sx1280IrqGetStatus` bis
/// `sx1280StartTransmittingDMA`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// C: `sx1280IrqGetStatus`
    GetIrq,
    /// C: `sx1280IrqClearStatus`
    ClearIrq,
    /// C: `sx1280ProcessIrq`, Zweig `ELRS_DIO_RX_DONE`
    GetAddress,
    /// C: `sx1280DoReadBuffer`
    ReadPacket,
    /// C: `sx1280GetPacketStats`
    GetStats,
    /// C: `sx1280SetFrequency`
    SetFrequency,
    /// C: `sx1280StartReceivingDMA`, `sx1280ProcessIrq` sonst
    Receive,
    /// C: `sx1280SendTelemetryBuffer`
    WriteTelemetry,
    /// C: `sx1280StartTransmittingDMA`
    Transmit,
}

/// C: `irqReason`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Gesendet oder unbekannt: gleich wieder empfangen
    Other,
    Received,
    /// Nur bei FLRC: Prüfsumme oder Synchronwort falsch
    Broken,
}

/// Funkbaustein SX1280. C: statische Variablen in `rx_sx1280.c`
pub struct Sx1280<B: Bus> {
    pub bus: B,
    /// C: `sx1280PacketMode`
    pub flrc: bool,
    /// C: `packetStats`
    pub status: [u8; 2],
    /// C: `irqReason`
    pub reason: Reason,
    /// C: `FIFOaddr`
    pub address: u8,
    /// Empfangenes Paket. C: `dmaBuffer`
    pub packet: [u8; PACKET],
    /// Zu sendendes Paket. C: `telemetryPacket`
    pub telemetry: [u8; PACKET],
    /// Zeit des letzten Interrupts an DIO1. C: `lastExtiTimeUs`
    pub dio_us: u32,
    /// Beginn der laufenden Kette von Zugriffen. C: `sx1280Processing`
    pub since: Option<u32>,
    /// Wartet auf BUSY. C: Funktion in `busyIntContext`
    pub waiting: Option<Op>,
    /// Läuft gerade auf dem SPI
    pub running: Option<Op>,
    /// Frequenzwechsel noch nicht gesendet. C: `pendingDoFHSS`
    pub hop_pending: bool,
}

impl<B: Bus> Sx1280<B> {
    pub const fn new(bus: B) -> Self {
        Self {
            bus,
            flrc: false,
            status: [0; 2],
            reason: Reason::Other,
            address: 0,
            packet: [0; PACKET],
            telemetry: [0; PACKET],
            dio_us: 0,
            since: None,
            waiting: None,
            running: None,
            hop_pending: false,
        }
    }
}
