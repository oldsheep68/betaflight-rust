// SPDX-License-Identifier: GPL-3.0-or-later
//! ExpressLRS-Empfänger des C-Originals (shim-elrs/elrs.c), Version 3 oder 4, mit simuliertem Funkbaustein SX1280
//! oder nur das Funkprotokoll. F-116 bis F-118 sind behoben wie in Rust.

use crate::{symbols::Lib, Fc};
use std::ffi::c_void;

/// Was der Empfänger nach aussen tut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Zeitbasis 1 MHz neu einrichten, mit diesem Nachladewert
    TimerSetup(u16),
    /// Nur den Nachladewert ändern
    TimerPeriod(u16),
    /// Nachladewert setzen, Zähler auf 0, starten
    TimerStart(u16),
    /// Anhalten, Zähler auf 0
    TimerStop,
    /// Funk einrichten. C: `sx1280Config`
    Configure {
        bw: u8,
        sf: u8,
        cr: u8,
        freq: u32,
        preamble: u8,
        iq_inverted: bool,
        sync_word: u32,
        crc_seed: u16,
        flrc: bool,
    },
    /// Sendeleistung in dBm
    Power(i8),
    /// C: `sx1280StartReceiving`
    Receive,
    /// C: `rxHandleFromTick`, `rxHandleFromTock`
    Tick,
    Tock,
    /// Messwerte; `power`: Sendeleistung des Senders in mW, `None`: Verbindung verloren
    Quality {
        rssi: u16,
        dbm: i16,
        rsnr: i16,
        lq: u16,
        power: Option<u16>,
    },
    Save,
    /// MSP-Teilrahmen, 8 Bytes ab dem Statusbyte
    Msp(Vec<u8>),
    /// Pin: 1 Reset, 5 LED
    Pin(u8, bool),
    /// Reset-Pin: `true` treibt, `false` schwebt
    ResetDriven(bool),
    Delay(u32),
    /// Sofort ausgeführter SPI-Zugriff
    Transfer(Vec<u8>),
    /// SPI-Zugriff mit DMA
    Start(Vec<u8>),
    /// Wartet wieder auf den Interrupt des Bausteins
    Listen,
}

macro_rules! state {
    ($($name:ident),*) => {
        /// Zustand des Empfängers, für Rust im Test aus `Link` gebildet. Wahrheitswerte sind 0 oder 1.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct State { $(pub $name: i32),* }
        impl State {
            /// Unterschiede als Text
            pub fn diff(&self, c: &State) -> String {
                let mut out = String::new();
                $(if self.$name != c.$name { out += &format!("{}: Rust {} C {}\n", stringify!($name), self.$name, c.$name); })*
                out
            }
        }
    };
}
state!(
    freq,
    nonce,
    rate,
    rssi,
    snr,
    rssi_filtered,
    rsnr_filtered,
    uplink_lq,
    hopped,
    replied,
    lock_rate,
    started,
    timer_state,
    connection,
    cycle_multiplier,
    cycle_ms,
    cycled_ms,
    rate_index,
    next_rate,
    switch_mode,
    got_connection_ms,
    last_sync_ms,
    last_valid_ms,
    config_checked_ms,
    config_changed,
    binding,
    reinit,
    stats_ms,
    crc_init,
    model_match,
    tx_power,
    wide_index,
    tlm_denom,
    burst_count,
    burst_max,
    burst_valid,
    next_is_link,
    lq,
    fhss_index,
    tock_next,
    interval_us,
    offset_ticks,
    phase_shift_us,
    raw_offset_us,
    previous_raw_us,
    offset_us,
    offset_delta_us,
    sender,
    sender_offset,
    sender_package,
    sender_confirm,
    sender_waits,
    sender_max_waits,
    msp_offset,
    msp_package,
    msp_confirm,
    msp_finished
);

/// Simulierter SX1280. Rust und C benutzen je einen eigenen.
#[derive(Clone)]
pub struct Chip {
    pub registers: Vec<u8>,
    pub buffer: [u8; 256],
    /// Antwort auf GET_IRQSTATUS
    pub irq: u16,
    /// Anfang des letzten Pakets im Puffer
    pub rx_start: u8,
    /// Antwort auf GET_PACKETSTATUS
    pub status: [u8; 2],
    /// Letzter Befehl, der die Betriebsart ändert: 0x82 Empfang, 0x83 Senden, 0x80 Bereitschaft
    pub mode: u8,
    pub freq: u32,
}

impl Default for Chip {
    fn default() -> Self {
        let mut registers = vec![0; 0x1000];
        registers[0x153] = 0xB7;
        registers[0x154] = 0xA9;
        registers[0x891] = 0x25;
        registers[0x9CD] = 0x5A;
        Self {
            registers,
            buffer: [0; 256],
            irq: 0,
            rx_start: 0,
            status: [0; 2],
            mode: 0,
            freq: 0,
        }
    }
}

impl Chip {
    /// Legt ein empfangenes Paket ab, `irq` 0x0002 heisst fertig, bei FLRC zusätzlich 0x0004.
    pub fn receive(&mut self, packet: &[u8; 8], start: u8, irq: u16, status: [u8; 2]) {
        for (i, b) in packet.iter().enumerate() {
            self.buffer[usize::from(start.wrapping_add(i as u8))] = *b;
        }
        self.rx_start = start;
        self.irq = irq;
        self.status = status;
    }
    /// Das zuletzt zum Senden abgelegte Paket
    pub fn sent(&self) -> [u8; 8] {
        std::array::from_fn(|i| self.buffer[i])
    }
    /// Ein Zugriff: `data` enthält die gesendeten Bytes und bekommt die Antwort.
    pub fn transfer(&mut self, data: &mut [u8]) {
        let tx = data.to_vec();
        data.fill(0x60);
        let at = |i: usize| usize::from(tx.get(i).copied().unwrap_or(0));
        let register = at(1) << 8 | at(2);
        match tx[0] {
            0x18 => {
                for (i, b) in tx.iter().skip(3).enumerate() {
                    self.registers[(register + i) & 0xFFF] = *b;
                }
            }
            0x19 => {
                for (i, b) in data.iter_mut().skip(4).enumerate() {
                    *b = self.registers[(register + i) & 0xFFF];
                }
            }
            0x1A => {
                for (i, b) in tx.iter().skip(2).enumerate() {
                    self.buffer[(at(1) + i) & 255] = *b;
                }
            }
            0x1B => {
                for (i, b) in data.iter_mut().skip(3).enumerate() {
                    *b = self.buffer[(at(1) + i) & 255];
                }
            }
            0x15 => data[2..4].copy_from_slice(&self.irq.to_be_bytes()),
            0x17 => data[2..4].copy_from_slice(&[8, self.rx_start]),
            0x1D => data[2..4].copy_from_slice(&self.status),
            0x97 => self.irq &= !((at(1) << 8 | at(2)) as u16),
            0x80 | 0x82 | 0x83 => self.mode = tx[0],
            0x86 => self.freq = (at(1) << 16 | at(2) << 8 | at(3)) as u32,
            _ => {}
        }
    }
}

extern "C" fn chip(ctx: *mut c_void, data: *mut u8, len: u32) {
    // SAFETY: `ctx` ist der `Chip` aus der Box in `CElrs`, `data` hat `len` Bytes.
    unsafe {
        (*ctx.cast::<Chip>()).transfer(std::slice::from_raw_parts_mut(data, len as usize));
    }
}

/// Pins für [`CElrs::edge`] und [`CElrs::set_pin`]
pub const BUSY: u8 = 2;
pub const DIO: u8 = 3;
pub const BUTTON: u8 = 4;
pub const LED: u8 = 5;

/// C: `rxExpressLrsSpiConfig_t`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Settings {
    pub reset_pin: u8,
    pub busy_pin: u8,
    pub uid: [u8; 6],
    pub domain: u8,
    pub rate: u8,
    pub model: u8,
}

pub struct CElrs {
    pub c: Fc,
    chip: Option<Box<Chip>>,
    /// Ziel der empfangenen Kanäle, wie `rxSpiPayload`
    payload: Box<[u8; 64]>,
    channels: [u16; 18],
}

impl CElrs {
    /// `v4`: Version 4. `chip`: mit simuliertem Funkbaustein. Danach [`CElrs::start`].
    pub fn new(v4: bool, chip_too: bool) -> Self {
        let c = Self {
            c: Fc::open(Lib::Elrs { v4, chip: chip_too }),
            chip: chip_too.then(Box::default),
            payload: Box::new([0; 64]),
            channels: [0; 18],
        };
        if let Some(sim) = &c.chip {
            let ctx: *const Chip = &**sim;
            c.c.write("bf_chip_ctx", ctx);
            c.c.write("bf_chip", chip as extern "C" fn(*mut c_void, *mut u8, u32));
        }
        c
    }
    /// C: `expressLrsSpiInit`; `telemetry`: Funktion TELEMETRY eingeschaltet
    pub fn start(&self, settings: Settings, telemetry: bool) -> bool {
        self.c.write("rxExpressLrsSpiConfig_System", settings);
        // SAFETY: Signatur wie in shim-elrs/elrs.c.
        unsafe { self.c.func::<extern "C" fn(bool) -> bool>("bf_start")(telemetry) }
    }
    pub fn settings(&self) -> Settings {
        self.c.read("rxExpressLrsSpiConfig_System")
    }
    pub fn chip(&mut self) -> &mut Chip {
        self.chip.as_mut().expect("ohne Baustein geladen")
    }
    /// Uhr in µs; `millis()` ist ein Tausendstel davon
    pub fn set_time(&self, us: u32) {
        self.c.write("bf_us", us);
    }
    /// C: `expressLrsDataReceived`; `true`: neues Paket
    pub fn poll(&mut self) -> bool {
        let to = self.payload.as_mut_ptr();
        // SAFETY: Signatur aus rx/expresslrs.h; RX_SPI_RECEIVED_DATA ist 1.
        unsafe {
            self.c
                .func::<extern "C" fn(*mut u8) -> u8>("expressLrsDataReceived")(to)
                & 1
                != 0
        }
    }
    /// Ein Paket ohne Funkbaustein verarbeiten. C: `processRFPacket`
    pub fn packet(&self, packet: &[u8; 8], time_us: u32, rssi: i8, snr: i8) -> bool {
        self.c.write("bf_rssi", rssi);
        self.c.write("bf_snr", snr);
        self.c.write("dmaBuffer", *packet);
        // SAFETY: Signaturen aus rx/expresslrs_impl.h.
        unsafe {
            let to: *mut u8 = self.c.read("expresslrs.c:payload");
            let r = self
                .c
                .func::<extern "C" fn(*mut u8, u32) -> u8>("processRFPacket")(
                to, time_us
            );
            self.c
                .func::<extern "C" fn(u8)>("expressLrsSetRfPacketStatus")(r);
            r != 0
        }
    }
    /// C: `calcCrc14` über die ersten sieben Bytes, nach [`CElrs::start`]
    pub fn crc(&self, packet: &[u8; 8], init: u16) -> u16 {
        let mut p = *packet;
        // SAFETY: Signatur aus rx/expresslrs_common.h.
        unsafe {
            self.c
                .func::<extern "C" fn(*mut u8, u8, u16) -> u16>("calcCrc14")(
                p.as_mut_ptr(),
                7,
                init,
            )
        }
    }
    /// Letztes Kanalpaket. C: `rxSpiPayload`
    pub fn payload(&self) -> [u8; 8] {
        std::array::from_fn(|i| self.payload[i])
    }
    /// Rahmen, den der Sender gerade überträgt, und seine Länge. C: `data`, `length`
    pub fn sender_data(&self) -> ([u8; 64], u8) {
        let data: *const [u8; 64] = self.c.read("expresslrs_telemetry.c:data");
        let len = self.c.read("expresslrs_telemetry.c:length");
        // SAFETY: C zeigt auf einen seiner 64 Bytes grossen Puffer oder auf nichts.
        (unsafe { data.as_ref() }.copied().unwrap_or([0; 64]), len)
    }
    /// Der Rahmen, den C beim nächsten Aufruf von `getNextTelemetryPayload` liefert
    pub fn next_frame(&self) -> Option<([u8; 64], u8)> {
        let mut frame: [u8; 64] = self.c.read("bf_frame");
        let len: u8 = self.c.read("bf_frame_len");
        let index: u8 = self.c.read("currentPayloadIndex");
        let sensors: u8 = self.c.read("tlmSensors");
        if self.c.read::<u8>("deviceInfoReplyPending") != 0 {
            frame[2] = 0x29;
        } else if self.c.read::<u8>("mspReplyPending") != 0 {
            return Some((self.c.read("bf_msp_frame"), self.c.read("mspFrameSize")));
        } else if sensors >> index & 1 != 0 {
            frame[2] = [0x02, 0x08, 0x1E, 0x21][usize::from(index)];
        } else {
            return None;
        }
        Some((frame, len))
    }
    /// Überlauf des Timers
    pub fn timer(&self) {
        self.c.call("bf_timer");
    }
    fn flag(&self, name: &str) -> bool {
        // SAFETY: nur für `bool f(void)`.
        unsafe { self.c.func::<extern "C" fn() -> bool>(name)() }
    }
    /// C: `expressLrsIsFhssReq`
    pub fn hop_due(&self) -> bool {
        self.flag("expressLrsIsFhssReq")
    }
    /// C: `expressLrsTelemRespReq`
    pub fn telemetry_due(&self) -> bool {
        self.flag("expressLrsTelemRespReq")
    }
    /// C: `expressLrsDoTelem`; liefert das zu sendende Paket
    pub fn telemetry(&self) -> [u8; 8] {
        self.c.call("expressLrsDoTelem");
        self.c.read("telemetryPacket")
    }
    /// Kanäle aus dem zuletzt empfangenen Paket, frühere Werte bleiben. C: `expressLrsSetRcDataFromPayload`
    pub fn channels(&mut self) -> [u16; 16] {
        // SAFETY: Signatur aus rx/expresslrs.h.
        unsafe {
            self.c
                .func::<extern "C" fn(*mut u16, *const u8)>("expressLrsSetRcDataFromPayload")(
                self.channels.as_mut_ptr(),
                self.payload.as_ptr(),
            )
        };
        std::array::from_fn(|i| self.channels[i])
    }
    /// Koppeln anfordern. C: `rxSpiBind`
    pub fn bind(&self) {
        self.c.call("rxSpiBind");
    }
    /// C: `expressLrsStop`
    pub fn stop(&self) {
        self.c.call("expressLrsStop");
    }
    /// Inhalt des nächsten Telemetrierahmens; Byte 2 ersetzt C durch die Art
    pub fn set_frame(&self, frame: &[u8]) {
        let mut b = [0u8; 64];
        b[..frame.len()].copy_from_slice(frame);
        self.c.write("bf_frame", b);
        self.c.write("bf_frame_len", frame.len() as u8);
    }
    /// Antwort auf die nächste MSP-Anfrage, leer: keine
    pub fn set_reply(&self, reply: &[u8]) {
        let mut b = [0u8; 64];
        b[..reply.len()].copy_from_slice(reply);
        self.c.write("bf_msp_reply", b);
        self.c.write("bf_msp_reply_len", reply.len() as u8);
    }
    /// Pegel eines Pins
    pub fn set_pin(&self, pin: u8, high: bool) {
        let mut pins: [bool; 8] = self.c.read("bf_pin");
        pins[usize::from(pin)] = high;
        self.c.write("bf_pin", pins);
    }
    /// Flanke an [`BUSY`] oder [`DIO`]; `false`: Niemand wartet darauf
    pub fn edge(&self, pin: u8) -> bool {
        // SAFETY: Signatur wie in shim-elrs/elrs.c.
        unsafe { self.c.func::<extern "C" fn(u8) -> bool>("bf_edge")(pin) }
    }
    pub fn waits(&self, pin: u8) -> bool {
        // SAFETY: Signatur wie in shim-elrs/elrs.c.
        unsafe { self.c.func::<extern "C" fn(u8) -> bool>("bf_waits")(pin) }
    }
    /// Läuft ein SPI-Zugriff mit DMA?
    pub fn transferring(&self) -> bool {
        self.flag("bf_transferring")
    }
    pub fn transfer_done(&self) {
        self.c.call("bf_transfer_done");
    }
    /// Betriebsart für die Anzeige. C: Argument von `rxSetRfMode`; dazu Art der angeforderten Telemetrierahmen und
    /// alles, was seit dem letzten Aufruf geschah
    pub fn take_log(&self) -> Log {
        let len: u32 = self.c.read("bf_log_len");
        self.c.write("bf_log_len", 0u32);
        let start = self.c.addr("bf_log").cast::<u8>();
        // SAFETY: Der Puffer ist mindestens `len` lang.
        let raw = unsafe { std::slice::from_raw_parts(start, len as usize) };
        parse(raw)
    }
    pub fn state(&self) -> State {
        let mut r = [0i32; 28];
        // SAFETY: Signatur wie in shim-elrs/elrs.c.
        unsafe { self.c.func::<extern "C" fn(*mut i32)>("bf_receiver")(r.as_mut_ptr()) };
        let b = |name: &str| i32::from(self.c.read::<u8>(name));
        let w = |name: &str| i32::from(self.c.read::<u16>(name));
        let t: [i32; 4] = self.c.read("expresslrs_driver.c:timerState");
        let p: [i32; 10] = self.c.read("expresslrs.c:pl");
        let lq: [u32; 6] = self.c.read("expresslrs_common.c:lq");
        State {
            freq: r[0],
            nonce: r[1],
            rate: r[2],
            rssi: r[3],
            snr: r[4],
            rssi_filtered: r[5],
            rsnr_filtered: r[6],
            uplink_lq: r[7],
            hopped: r[8],
            replied: r[9],
            lock_rate: r[10],
            started: r[11],
            timer_state: r[12],
            connection: r[13],
            cycle_multiplier: r[14],
            cycle_ms: r[15],
            cycled_ms: r[16],
            rate_index: r[17],
            next_rate: r[18],
            switch_mode: r[19],
            got_connection_ms: r[20],
            last_sync_ms: r[21],
            last_valid_ms: r[22],
            config_checked_ms: r[23],
            config_changed: r[24],
            binding: r[25],
            reinit: r[26],
            stats_ms: r[27],
            crc_init: w("crcInitializer"),
            model_match: b("connectionHasModelMatch"),
            tx_power: b("expresslrs.c:txPower"),
            wide_index: b("wideSwitchIndex"),
            tlm_denom: b("currTlmDenom"),
            burst_count: b("telemetryBurstCount"),
            burst_max: b("telemetryBurstMax"),
            burst_valid: b("telemBurstValid"),
            next_is_link: i32::from(b("nextTelemetryType") == 1),
            lq: (lq[4] & 0xFF) as i32,
            fhss_index: b("fhssIndex"),
            tock_next: (t[0] >> 8) & 0xFF,
            interval_us: t[1],
            offset_ticks: t[2],
            phase_shift_us: t[3],
            raw_offset_us: p[6],
            previous_raw_us: p[7],
            offset_us: p[8],
            offset_delta_us: p[9],
            sender: b("senderState"),
            sender_offset: b("expresslrs_telemetry.c:currentOffset"),
            sender_package: b("expresslrs_telemetry.c:currentPackage"),
            sender_confirm: b("waitUntilTelemetryConfirm"),
            sender_waits: w("expresslrs_telemetry.c:waitCount"),
            sender_max_waits: w("expresslrs_telemetry.c:maxWaitCount"),
            msp_offset: b("mspCurrentOffset"),
            msp_package: b("mspCurrentPackage"),
            msp_confirm: b("mspConfirm"),
            msp_finished: b("finishedData"),
        }
    }
}

/// Ergebnis von [`CElrs::take_log`]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Log {
    pub events: Vec<Event>,
    /// Zuletzt gemeldete Betriebsart
    pub mode: Option<u8>,
    /// Art der geholten Telemetrierahmen
    pub frames: Vec<u8>,
}

impl Log {
    /// Nur Timer und Funk, ohne Meldungen an die Hauptschleife
    pub fn radio(&self) -> Vec<Event> {
        use Event::*;
        self.events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    TimerSetup(_)
                        | TimerPeriod(_)
                        | TimerStart(_)
                        | TimerStop
                        | Configure { .. }
                        | Power(_)
                        | Receive
                )
            })
            .cloned()
            .collect()
    }
}

fn parse(mut raw: &[u8]) -> Log {
    let mut items: Vec<(u8, &[u8])> = Vec::new();
    while let [kind, len, rest @ ..] = raw {
        let (data, next) = rest.split_at(usize::from(*len));
        items.push((*kind, data));
        raw = next;
    }
    let num = |d: &[u8]| u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
    let kinds: Vec<u8> = items.iter().map(|i| i.0).collect();
    let mut log = Log::default();
    let mut i = 0;
    while let Some(&(kind, d)) = items.get(i) {
        let rest = &kinds[i..];
        let value = |n: usize| num(items[i + n].1);
        let (event, used) = match kind {
            b'B' if rest.starts_with(b"BBP") => (Event::TimerSetup(value(2) as u16), 3),
            b'B' => (Event::TimerSetup(value(1) as u16), 2),
            b'P' if rest.starts_with(b"PCIE") => (Event::TimerStart(value(0) as u16), 4),
            b'P' => (Event::TimerPeriod(value(0) as u16), 1),
            b'D' => (Event::TimerStop, 2),
            b'c' => (
                Event::Configure {
                    bw: d[0],
                    sf: d[1],
                    cr: d[2],
                    freq: num(&d[3..]),
                    preamble: d[7],
                    iq_inverted: d[8] != 0,
                    sync_word: num(&d[9..]),
                    crc_seed: u16::from_le_bytes([d[13], d[14]]),
                    flrc: d[15] != 0,
                },
                1,
            ),
            b'W' => (Event::Power(d[0] as i8), 1),
            b'R' => (Event::Receive, 1),
            b'h' => (Event::Tick, 1),
            b'H' => (Event::Tock, 1),
            b'r' => {
                let linked = rest.starts_with(b"rmnqp");
                (
                    Event::Quality {
                        rssi: value(0) as u16,
                        dbm: value(1) as i16,
                        rsnr: value(2) as i16,
                        lq: value(3) as u16,
                        power: linked.then(|| value(4) as u16),
                    },
                    4 + usize::from(linked),
                )
            }
            b's' => (Event::Save, 1),
            b'M' => (Event::Msp(d.to_vec()), 1),
            b'o' => (Event::Pin(d[0], d[1] != 0), 1),
            b'g' => (Event::ResetDriven(d[1] != 0), 1),
            b'w' => (Event::Delay(num(d)), 1),
            b'T' => (Event::Transfer(d.to_vec()), 1),
            b'S' => (Event::Start(d.to_vec()), 1),
            b'L' => (Event::Listen, 1),
            b'f' => {
                log.mode = Some(num(d) as u8);
                i += 1;
                continue;
            }
            b't' => {
                log.frames.push(d[0]);
                i += 1;
                continue;
            }
            other => panic!("unbekannter Eintrag {}", char::from(other)),
        };
        log.events.push(event);
        i += used;
    }
    log
}
