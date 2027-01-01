// SPDX-License-Identifier: GPL-3.0-or-later
//! Funkstrecke für den Vergleich mit C: [`World`] spielt Sender, Uhr und Timer. Jeder Schritt läuft zuerst in C,
//! [`World::rust`] liefert dazu den gleichen Empfänger in Rust.
#![allow(dead_code)]

pub use bf_elrs::*;
pub use bf_oracle::Rng;
pub use bf_oracle_fc::elrs::{CElrs, Event, Log, Settings, State};

/// Zeichnet auf, was der Empfänger verlangt.
#[derive(Clone, Default)]
pub struct Sim {
    pub us: u32,
    pub ms: u32,
    pub stats: (i8, i8),
    pub events: Vec<Event>,
}

impl Hardware for Sim {
    fn micros(&self) -> u32 {
        self.us
    }
    fn millis(&self) -> u32 {
        self.ms
    }
    fn timer_setup(&mut self, reload: u16) {
        self.events.push(Event::TimerSetup(reload));
    }
    fn timer_reload(&mut self, reload: u16) {
        self.events.push(Event::TimerPeriod(reload));
    }
    fn timer_start(&mut self, reload: u16) {
        self.events.push(Event::TimerStart(reload));
    }
    fn timer_stop(&mut self) {
        self.events.push(Event::TimerStop);
    }
    fn configure(&mut self, s: &Setup) {
        self.events.push(Event::Configure {
            bw: s.modulation.bw,
            sf: s.modulation.sf,
            cr: s.modulation.cr,
            freq: s.freq,
            preamble: s.preamble,
            iq_inverted: s.iq_inverted,
            sync_word: s.sync_word,
            crc_seed: s.crc_seed,
            flrc: s.modulation.flrc,
        });
    }
    fn power(&mut self, dbm: i8) {
        self.events.push(Event::Power(dbm));
    }
    fn receive(&mut self) {
        self.events.push(Event::Receive);
    }
    fn stats(&self) -> (i8, i8) {
        self.stats
    }
}

/// Zustand in der Form des C-Originals
pub fn state<H: Hardware>(l: &Link<H>) -> State {
    let b = i32::from;
    State {
        freq: l.freq as i32,
        nonce: l.nonce.into(),
        rate: l.rate as i32,
        rssi: l.rssi.into(),
        snr: l.snr.into(),
        rssi_filtered: l.rssi_filtered.into(),
        rsnr_filtered: l.rsnr_filtered.into(),
        uplink_lq: l.uplink_lq.into(),
        hopped: b(l.hopped),
        replied: b(l.replied),
        lock_rate: b(l.lock_rate),
        started: b(l.started),
        timer_state: l.lock as i32,
        connection: l.connection as i32,
        cycle_multiplier: l.cycle_multiplier.into(),
        cycle_ms: l.cycle_ms.into(),
        cycled_ms: l.cycled_ms as i32,
        rate_index: l.rate_index.into(),
        next_rate: l.next_rate.into(),
        switch_mode: b(l.hybrid),
        got_connection_ms: l.got_connection_ms as i32,
        last_sync_ms: l.last_sync_ms as i32,
        last_valid_ms: l.last_valid_ms as i32,
        config_checked_ms: l.config_checked_ms as i32,
        config_changed: b(l.config_changed),
        binding: b(l.binding),
        reinit: b(l.reinit),
        stats_ms: l.stats_ms as i32,
        crc_init: l.crc_init.into(),
        model_match: b(l.model_match),
        tx_power: l.tx_power.into(),
        wide_index: l.wide_index.into(),
        tlm_denom: l.tlm_denom.into(),
        burst_count: l.burst_count.into(),
        burst_max: l.burst_max.into(),
        burst_valid: b(l.burst_valid),
        next_is_link: b(l.next_is_link),
        lq: l.quality.value.into(),
        fhss_index: l.hopper.index.into(),
        tock_next: b(l.timer.next == Edge::Tock),
        interval_us: l.timer.interval_us,
        offset_ticks: l.timer.offset_ticks,
        phase_shift_us: l.timer.shift_us,
        raw_offset_us: l.phase.raw_us,
        previous_raw_us: l.phase.previous_raw_us,
        offset_us: l.phase.offset_us,
        offset_delta_us: l.phase.delta_us,
        sender: l.sender.state as i32,
        sender_offset: l.sender.offset.into(),
        sender_package: l.sender.package.into(),
        sender_confirm: b(l.sender.confirm),
        sender_waits: l.sender.waits.into(),
        sender_max_waits: l.sender.max_waits.into(),
        msp_offset: l.msp.offset.into(),
        msp_package: l.msp.package.into(),
        msp_confirm: b(l.msp.confirm),
        msp_finished: b(l.msp.finished),
    }
}

/// Der gleiche Empfänger in Rust, aus dem Zustand von C gebildet; `hw.events` ist leer.
pub fn copy(c: &CElrs, v4: bool) -> Link<Sim> {
    let s = c.state();
    let us: u32 = c.c.read("bf_us");
    let hw = Sim {
        us,
        ms: us / 1000,
        stats: (c.c.read("bf_rssi"), c.c.read("bf_snr")),
        events: Vec::new(),
    };
    let set = c.settings();
    let cfg = Config {
        resetIoTag: set.reset_pin,
        busyIoTag: set.busy_pin,
        UID: set.uid,
        domain: set.domain,
        rateIndex: set.rate,
        modelId: set.model,
    };
    let version = if v4 { Version::V4 } else { Version::V3 };
    let mut l = Link::new(hw, version, cfg);
    let on = |v: i32| v != 0;
    l.uid = if on(s.binding) {
        [0, 1, 2, 3, 4, 5]
    } else {
        set.uid
    };
    l.crc = Crc(c.c.read("crc14tab"));
    l.crc_init = s.crc_init as u16;
    l.hopper = Hopper {
        sequence: c.c.read("fhssSequence"),
        index: s.fhss_index as u8,
    };
    let q: [u32; 6] = c.c.read("expresslrs_common.c:lq");
    l.quality = Quality {
        array: [q[0], q[1], q[2], q[3]],
        value: q[4] as u8,
        index: (q[4] >> 8) as u8,
        mask: q[5],
    };
    l.timer = Timer {
        running: c.c.read::<u8>("expresslrs_driver.c:timerState") != 0,
        next: if on(s.tock_next) {
            Edge::Tock
        } else {
            Edge::Tick
        },
        interval_us: s.interval_us,
        offset_ticks: s.offset_ticks,
        shift_us: s.phase_shift_us,
    };
    let epr: [u32; 3] = c.c.read("eprState");
    let p: [i32; 10] = c.c.read("expresslrs.c:pl");
    l.phase.internal = (epr[2] & 0xFF != 0).then_some(epr[0]);
    l.phase.external = (epr[2] >> 8 & 0xFF != 0).then_some(epr[1]);
    l.phase.filter.fp = p[0];
    l.phase.delta_filter.fp = p[3];
    l.phase.raw_us = s.raw_offset_us;
    l.phase.previous_raw_us = s.previous_raw_us;
    l.phase.offset_us = s.offset_us;
    l.phase.delta_us = s.offset_delta_us;
    let (data, len) = c.sender_data();
    l.sender = Sender {
        data,
        len,
        offset: s.sender_offset as u8,
        last: c.c.read("bytesLastPayload"),
        package: s.sender_package as u8,
        confirm: on(s.sender_confirm),
        waits: s.sender_waits as u16,
        max_waits: s.sender_max_waits as u16,
        state: [
            SenderState::Idle,
            SenderState::Pending,
            SenderState::Sending,
            SenderState::WaitConfirm,
            SenderState::Resync,
            SenderState::ResyncThenSend,
        ][s.sender as usize],
    };
    l.msp = Receiver {
        data: c.c.read("mspBuffer"),
        offset: s.msp_offset as u8,
        package: s.msp_package as u8,
        confirm: on(s.msp_confirm),
        finished: on(s.msp_finished),
    };
    l.rate = s.rate as usize;
    l.freq = s.freq as u32;
    l.nonce = s.nonce as u8;
    l.rssi = s.rssi as i8;
    l.snr = s.snr as i8;
    l.rssi_filtered = s.rssi_filtered as i8;
    l.rsnr_filtered = s.rsnr_filtered as i8;
    l.rssi_filter.fp = c.c.read("expresslrs.c:rssiFilter");
    l.rsnr_filter.fp = c.c.read("expresslrs.c:rsnrFilter");
    let mean: [i32; 2] = c.c.read("expresslrs.c:snrFilter");
    l.snr_mean.accumulator = mean[0];
    l.snr_mean.count = mean[1];
    l.uplink_lq = s.uplink_lq as u8;
    l.hopped = on(s.hopped);
    l.replied = on(s.replied);
    l.lock_rate = on(s.lock_rate);
    l.started = on(s.started);
    l.lock = [
        TimerLock::Disconnected,
        TimerLock::Tentative,
        TimerLock::Locked,
    ][s.timer_state as usize];
    l.connection = [
        Connection::Connected,
        Connection::Tentative,
        Connection::Disconnected,
        Connection::Pending,
    ][s.connection as usize];
    l.model_match = on(s.model_match);
    l.cycle_multiplier = s.cycle_multiplier as u8;
    l.cycle_ms = s.cycle_ms as u16;
    l.cycled_ms = s.cycled_ms as u32;
    l.rate_index = s.rate_index as u8;
    l.next_rate = s.next_rate as u8;
    l.hybrid = on(s.switch_mode);
    l.got_connection_ms = s.got_connection_ms as u32;
    l.last_sync_ms = s.last_sync_ms as u32;
    l.last_valid_ms = s.last_valid_ms as u32;
    l.config_checked_ms = s.config_checked_ms as u32;
    l.stats_ms = s.stats_ms as u32;
    l.config_changed = on(s.config_changed);
    l.binding = on(s.binding);
    l.bind_requested = c.c.read::<u8>("bindRequested") != 0;
    l.reinit = on(s.reinit);
    l.payload = c.payload();
    l.received = c.c.read::<u8>("rfPacketStatus") != 0;
    l.wide_index = s.wide_index as u8;
    l.tx_power = s.tx_power as u8;
    l.tlm_denom = s.tlm_denom as u8;
    l.next_is_link = on(s.next_is_link);
    l.burst_count = s.burst_count as u8;
    l.burst_max = s.burst_max as u8;
    l.burst_valid = on(s.burst_valid);
    l.frame = c.next_frame();
    l
}

/// Ein Schritt der Funkstrecke
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Der Baustein hat ein Paket empfangen; `time_us` ist der Zeitpunkt des Interrupts
    Packet {
        data: [u8; 8],
        time_us: u32,
        rssi: i8,
        snr: i8,
    },
    /// Nach jedem Paket und jedem `Tock`: Frequenz wechseln?
    Hop,
    /// Nach jedem Paket: Telemetrie senden?
    TelemetryDue,
    /// Telemetriepaket bilden
    Telemetry,
    /// Überlauf des Timers
    Timer,
    /// Hauptschleife
    Poll,
}

/// Was C in diesem Schritt getan hat
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Rückgabewert: Paket gültig, Wechsel fällig, Telemetrie fällig, neues Paket seit dem letzten `Poll`
    pub flag: bool,
    pub telemetry: [u8; 8],
    /// Timer und Funk
    pub events: Vec<Event>,
    pub report: Option<Report>,
    pub save: bool,
    /// Zuletzt gemeldete Betriebsart
    pub mode: Option<u8>,
    pub request: Option<[u8; 8]>,
}

/// Paketnummern der Betriebsarten im Abgleichpaket, Version 3 und 4
const V3_RATES: [u8; 6] = [0, 1, 4, 6, 7, 9];
const V4_RATES: [u8; 6] = [33, 32, 29, 27, 24, 21];
const INTERVAL: [u32; 6] = [1000, 2000, 2000, 4000, 6666, 20000];
const HOP: [u8; 6] = [2, 2, 4, 4, 4, 2];

/// Der Sender
#[derive(Clone)]
pub struct Tx {
    pub on: bool,
    pub uid: [u8; 6],
    pub rate: usize,
    /// 0 keine Telemetrie, 1 bis 7: 1:128 bis 1:2
    pub ratio: u8,
    pub hybrid: bool,
    /// Modellnummer, 0xFF: ausgeschaltet
    pub model: u8,
    /// Sendet das Kopplungspaket statt Kanäle
    pub bind: bool,
    nonce: u8,
    index: u8,
    packets: u32,
    /// Abweichung der Uhr in ppm
    pub ppm: i64,
    telemetry_confirm: bool,
    telemetry_package: u8,
    /// Noch zu sendende MSP-Nachricht, Stück, letzte gesehene Bestätigung
    msp: Vec<u8>,
    msp_package: usize,
    msp_confirm: bool,
    msp_tries: u32,
}

impl Tx {
    fn denom(&self) -> u32 {
        if self.ratio == 0 {
            1
        } else {
            1 << (8 - self.ratio)
        }
    }
    /// MSP-Nachricht an den Empfänger, höchstens 65 Bytes; überholt eine laufende.
    pub fn send_msp(&mut self, message: &[u8]) {
        self.msp = message.to_vec();
        self.msp_package = 1;
        self.msp_tries = 0;
    }
    /// Neue Modellnummer für den Empfänger
    pub fn set_model(&mut self, model: u8) {
        self.model = model;
        self.send_msp(&[0, 0, 0, 0, 0, 0, 0, 45, 0x0A, model]);
    }
    fn heard(&mut self, p: &[u8; 8], v4: bool) {
        // Telemetrie: wie der stückweise Empfänger im Sender
        let (data, index, last, confirm) = if v4 {
            (true, p[1] & 0x7F, 127, Some(p[1] >> 7))
        } else if p[1] & 3 == 1 {
            (false, 0, 63, Some(p[4] >> 7))
        } else {
            (true, p[1] >> 2, 63, None)
        };
        if data {
            let n = &mut self.telemetry_package;
            let ok = if index == last || (index == 0 && *n > 1) {
                *n = 1;
                true
            } else if index == *n {
                *n += 1;
                true
            } else if index == 1 && *n > 1 {
                *n = 2;
                true
            } else {
                false
            };
            self.telemetry_confirm ^= ok;
        }
        if let Some(c) = confirm {
            let c = c != 0;
            if c != self.msp_confirm {
                self.msp_confirm = c;
                if self.msp_tries > 0 && !self.msp.is_empty() {
                    self.msp_tries = 0;
                    self.msp_package += 1;
                    if (self.msp_package - 1) * 5 >= self.msp.len().max(6) {
                        self.msp.clear();
                    }
                }
            }
        }
    }
}

pub struct World {
    pub c: CElrs,
    pub v4: bool,
    pub tx: Tx,
    pub rng: Rng,
    /// Anteil verlorener und verfälschter Pakete in Promille
    pub loss: u32,
    pub damage: u32,
    /// Schwankung der Paketzeit in µs
    pub jitter: u32,
    /// Zeit in µs
    pub now: u64,
    timer_at: Option<u64>,
    packet_at: u64,
    poll_at: u64,
    queue: std::collections::VecDeque<Step>,
    period: u64,
}

pub const UID: [u8; 6] = [0, 0, 11, 22, 33, 44];

impl World {
    /// Sender und Empfänger mit gleicher Kennung und Betriebsart; der Empfänger ist gestartet.
    pub fn new(v4: bool, rate: u8, seed: u32) -> Self {
        let settings = Settings {
            reset_pin: 1,
            busy_pin: 2,
            uid: UID,
            domain: 0,
            rate,
            model: 0xFF,
        };
        Self::with(v4, settings, seed)
    }
    pub fn with(v4: bool, settings: Settings, seed: u32) -> Self {
        let c = CElrs::new(v4, false);
        let start = 1_000_000;
        c.set_time(start);
        assert!(c.start(settings, true));
        let mut frame = [0u8; 23];
        frame.copy_from_slice(&std::array::from_fn::<u8, 23, _>(|i| i as u8 * 7 + 1));
        c.set_frame(&frame);
        let mut w = Self {
            c,
            v4,
            tx: Tx {
                on: true,
                uid: settings.uid,
                rate: settings.rate.into(),
                ratio: 5,
                hybrid: false,
                model: settings.model,
                bind: false,
                nonce: 17,
                index: 33,
                packets: 0,
                ppm: [15, 1500, -1500][seed as usize % 3],
                telemetry_confirm: false,
                telemetry_package: 1,
                msp: Vec::new(),
                msp_package: 1,
                msp_confirm: false,
                msp_tries: 0,
            },
            rng: Rng::new(seed),
            loss: 20,
            damage: 20,
            jitter: 5,
            now: start.into(),
            timer_at: None,
            packet_at: u64::from(start) + 3000,
            poll_at: u64::from(start) + 500,
            queue: Default::default(),
            period: 0,
        };
        w.follow(&w.c.take_log());
        w
    }
    /// Der Empfänger in Rust im jetzigen Zustand von C
    pub fn rust(&self) -> Link<Sim> {
        copy(&self.c, self.v4)
    }
    pub fn below(&mut self, n: u32) -> u32 {
        self.rng.next_u32() % n
    }
    /// Der simulierte Timer
    fn follow(&mut self, log: &Log) {
        for e in &log.events {
            match *e {
                Event::TimerSetup(p) | Event::TimerPeriod(p) => self.period = u64::from(p) + 1,
                Event::TimerStart(p) => {
                    self.period = u64::from(p) + 1;
                    self.timer_at = Some(self.now + self.period);
                }
                Event::TimerStop => self.timer_at = None,
                _ => {}
            }
        }
    }
    fn wire_freq(&self) -> u32 {
        if self.tx.bind {
            return self.c.state().freq as u32;
        }
        // Die Folge hängt nur von der Kennung ab, der Empfänger kennt sie schon.
        let sequence: [u8; SEQUENCE] = self.c.c.read("fhssSequence");
        let spread: u32 = self.c.c.read("freqSpread");
        let start = (2_400_400_000.0 / (52_000_000.0 / 262_144.0)) as u32;
        start + spread * u32::from(sequence[usize::from(self.tx.index) % SEQUENCE]) / 256
    }
    /// Nächstes Paket des Senders; `None`: Pause für Telemetrie, verloren oder auf einer anderen Frequenz
    fn transmit(&mut self) -> Option<[u8; 8]> {
        let (rate, denom, hop) = (self.tx.rate, self.tx.denom(), HOP[self.tx.rate]);
        let nonce = self.tx.nonce;
        let freq = self.wire_freq();
        let sync_channel = self.tx.index.is_multiple_of(80);
        self.tx.packets += 1;
        let n = self.tx.packets;
        let quiet = !self.tx.on || (denom > 1 && u32::from(nonce).is_multiple_of(denom));
        let index = self.tx.index;
        self.tx.nonce = nonce.wrapping_add(1);
        if self.tx.nonce.is_multiple_of(hop) {
            self.tx.index = (index + 1) % SEQUENCE as u8;
        }
        if quiet || self.below(1000) < self.loss {
            return None;
        }
        let s = self.c.state();
        let heard = freq == s.freq as u32 && rate == s.rate as usize;
        if !heard && !self.tx.bind {
            return None;
        }
        let uid = self.tx.uid;
        let msp = self.tx.msp.len();
        let mut p;
        let mut init = u16::from(uid[4]) << 8 | u16::from(uid[5]);
        init ^= if self.v4 { 4 << 8 } else { 3 };
        let mut slot = 0;
        if self.tx.bind {
            init = if self.v4 { 4 } else { 0 };
            p = [1, 1, 9, uid[2], uid[3], uid[4], uid[5], 0];
        } else if (sync_channel && nonce % hop == 1) || n.is_multiple_of(150) {
            let known = if self.tx.model == 0xFF {
                0
            } else {
                !self.tx.model & 0x3F
            };
            let last = uid[5] ^ known;
            let mode = u8::from(self.tx.hybrid) | self.tx.ratio << 1;
            p = if self.v4 {
                [2, index, nonce, V4_RATES[rate], mode, uid[4], last, 0]
            } else {
                let b = mode | V3_RATES[rate] << 4;
                [2, index, nonce, b, uid[3], uid[4], last, 0]
            };
        } else if msp > 0 && n.is_multiple_of(5) {
            self.tx.msp_tries += 1;
            if self.tx.msp_tries > 400 {
                self.tx.msp.clear();
            }
            let i = self.tx.msp_package;
            let count = msp.max(6).div_ceil(5);
            let byte = |k: usize| self.tx.msp.get((i - 1) * 5 + k).copied().unwrap_or(0);
            let id = if i >= count { 0 } else { i as u8 };
            p = [1, id, byte(0), byte(1), byte(2), byte(3), byte(4), 0];
        } else {
            let r = [self.rng.next_u32(), self.rng.next_u32()];
            p = [0; 8];
            for (i, b) in p[1..7].iter_mut().enumerate() {
                *b = (r[i / 4] >> (8 * (i % 4))) as u8;
            }
            p[6] = p[6] & !0x40 | u8::from(self.tx.telemetry_confirm) << 6;
            if !self.v4 && !self.tx.hybrid {
                slot = nonce % hop + 1;
            }
        }
        if self.v4 && p[0] != 2 {
            init ^= u16::from(if self.tx.bind { s.nonce as u8 } else { nonce });
        }
        let kind = p[0];
        p[0] |= slot << 2;
        let crc = self.c.crc(&p, init);
        p[0] = kind | (crc >> 8 << 2) as u8;
        p[7] = crc as u8;
        if self.below(1000) < self.damage {
            let bit = self.below(64) as usize;
            p[bit / 8] ^= 1 << (bit % 8);
        }
        Some(p)
    }
    /// Der nächste Schritt; die Uhr von C steht danach auf seinem Zeitpunkt.
    pub fn next(&mut self) -> Step {
        loop {
            if let Some(step) = self.queue.pop_front() {
                return step;
            }
            let timer = self.timer_at.unwrap_or(u64::MAX);
            let at = timer.min(self.packet_at).min(self.poll_at);
            self.now = at;
            self.c.set_time(at as u32);
            if at == timer {
                self.timer_at = None;
                return Step::Timer;
            }
            if at == self.poll_at {
                self.poll_at += u64::from(500 + self.below(1500));
                return Step::Poll;
            }
            let interval = u64::from(INTERVAL[self.tx.rate]);
            let drift = interval as i64 * self.tx.ppm * i64::from(self.tx.packets) / 1_000_000;
            let last = interval as i64 * self.tx.ppm * (i64::from(self.tx.packets) - 1) / 1_000_000;
            self.packet_at += (interval as i64 + drift - last) as u64;
            if let Some(data) = self.transmit() {
                let late = self.below(self.jitter + 1);
                let time_us = (at as u32).wrapping_add(late);
                // Lesen aus dem Baustein dauert
                self.now += u64::from(late) + 120;
                self.c.set_time(self.now as u32);
                let rssi = -40 - self.below(80) as i8;
                let snr = self.below(120) as i8 - 60;
                self.c.c.write("bf_rssi", rssi);
                self.c.c.write("bf_snr", snr);
                self.queue.push_back(Step::Hop);
                self.queue.push_back(Step::TelemetryDue);
                return Step::Packet {
                    data,
                    time_us,
                    rssi,
                    snr,
                };
            }
        }
    }
    /// Führt den Schritt in C aus.
    pub fn apply(&mut self, step: Step) -> Outcome {
        let mut out = Outcome::default();
        match step {
            Step::Packet {
                data,
                time_us,
                rssi,
                snr,
            } => out.flag = self.c.packet(&data, time_us, rssi, snr),
            Step::Hop => out.flag = self.c.hop_due(),
            Step::TelemetryDue => {
                out.flag = self.c.telemetry_due();
                if out.flag {
                    self.queue.push_back(Step::Telemetry);
                }
            }
            Step::Telemetry => {
                out.telemetry = self.c.telemetry();
                if self.below(1000) >= self.loss {
                    self.tx.heard(&out.telemetry, self.v4);
                }
            }
            Step::Timer => {
                let tock = self.c.state().tock_next != 0;
                self.c.timer();
                if tock {
                    self.queue.push_back(Step::Hop);
                }
            }
            Step::Poll => out.flag = self.c.poll(),
        }
        let log = self.c.take_log();
        self.follow(&log);
        if step == Step::Timer {
            self.timer_at = Some(self.now + self.period);
        }
        out.events = log.radio();
        out.mode = log.mode;
        for e in &log.events {
            match e {
                Event::Quality {
                    rssi,
                    dbm,
                    rsnr,
                    lq,
                    power,
                } => {
                    out.report = Some(Report {
                        rssi: *rssi,
                        dbm: *dbm,
                        rsnr: *rsnr,
                        lq: *lq,
                        power: *power,
                    })
                }
                Event::Save => out.save = true,
                Event::Msp(m) => out.request = m.as_slice().try_into().ok(),
                _ => {}
            }
        }
        out
    }
    /// Läuft in C, bis `done` zutrifft, höchstens `ms`; liefert, ob es zutraf.
    pub fn run(&mut self, ms: u64, mut done: impl FnMut(&State) -> bool) -> bool {
        let end = self.now + ms * 1000;
        while self.now < end {
            let step = self.next();
            self.apply(step);
            if done(&self.c.state()) {
                return true;
            }
        }
        false
    }
    /// Läuft in C, bis die Verbindung steht.
    pub fn connect(&mut self) {
        assert!(self.run(20_000, |s| s.connection == 0), "keine Verbindung");
    }
}

/// Vergleicht den ganzen Zustand.
#[track_caller]
pub fn same(r: &Link<Sim>, c: &CElrs, what: &str) {
    let (r, c) = (state(r), c.state());
    assert!(r == c, "{what}\n{}", r.diff(&c));
}
