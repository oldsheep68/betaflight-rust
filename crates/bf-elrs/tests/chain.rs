// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der Interrupt-Kette am SX1280 mit dem C-Original: die Folge der
//! Zugriffe vom Interrupt bis zum erneuten Empfang, das Warten auf BUSY, der
//! Abbruch durch den Timer und der Frequenzwechsel. T-1676.
#[path = "common/chip.rs"]
mod common;
use common::*;

use bf_elrs::base::RATES;
use bf_oracle::Rng;

/// Paketnummern der Betriebsarten im Abgleichpaket von Version 3.
/// C: `airRateConfig` und `rateEnumToIndex` in src/main/rx/expresslrs_common.c
const V3_RATES: [u8; 6] = [0, 1, 4, 6, 7, 9];

/// Kennung des Senders; ungleich 0, also kein Kopplungsbetrieb.
const UID: [u8; 6] = [0, 0, 1, 2, 3, 4];
/// Startzeit in µs (wie in den anderen Vergleichstests).
const START_US: u32 = 1_000_000;
/// Abstand eines Pakets vor dem Tock in µs. C: `PACKET_HANDLING_TO_TOCK_ISR_DELAY_US`
const TO_TOCK_US: u32 = 250;

/// C-Empfänger und Rust-Empfänger, die von Anfang an nebeneinander laufen.
struct Rig {
    c: CElrs,
    r: Link<Sx1280<SimBus>>,
    v4: bool,
    rng: Rng,
    /// Uhr in µs, auf beiden Seiten gleich
    now: u32,
    /// Nächster Timer-Überlauf und nächstes Paket (Planzeiten)
    next_overflow: u32,
    next_packet: u32,
    /// Pegel von BUSY
    busy: bool,
    /// Gezählte Start-Ereignisse
    telemetry: u32,
    hops: u32,
}

impl Rig {
    /// Beide Empfänger mit gleichen Einstellungen starten. Die Start-Ereignisse
    /// müssen übereinstimmen; danach laufen beide ohne Kopieren nebeneinander.
    fn new(v4: bool, rate: u8, seed: u32) -> Self {
        let settings = Settings {
            reset_pin: 1,
            busy_pin: 2,
            uid: UID,
            domain: 0,
            rate,
            model: 0xFF,
        };
        let c = CElrs::new(v4, true);
        c.set_time(START_US);
        assert!(c.start(settings, false), "Start v4={v4} rate={rate}");

        let cfg = Config {
            resetIoTag: 1,
            busyIoTag: 2,
            UID,
            domain: 0,
            rateIndex: rate,
            modelId: 0xFF,
        };
        let version = if v4 { Version::V4 } else { Version::V3 };
        let bus = SimBus {
            us: START_US,
            ..Default::default()
        };
        let mut r = Link::new(Sx1280::new(bus), version, cfg);
        assert!(r.hw.begin(), "Baustein v4={v4} rate={rate}");
        r.init();
        r.hw.bus.listen();

        let ce = c_events(&c);
        let re = std::mem::take(&mut r.hw.bus.events);
        assert_eq!(ce, re, "Start-Ereignisse v4={v4} rate={rate}");

        let now = r.hw.bus.us;
        let half = u32::from(RATES[usize::from(rate)].interval) / 2;
        Self {
            c,
            r,
            v4,
            rng: Rng::new(seed),
            now,
            next_overflow: now + half,
            next_packet: now + half - TO_TOCK_US,
            busy: false,
            telemetry: 0,
            hops: 0,
        }
    }

    fn half(&self) -> u32 {
        u32::from(RATES[self.r.rate].interval) / 2
    }

    fn interval(&self) -> u32 {
        u32::from(RATES[self.r.rate].interval)
    }

    fn set_clock(&mut self) {
        self.c.set_time(self.now);
        self.r.hw.bus.us = self.now;
    }

    /// Nach jedem Schritt: Ereignisse, SPI-Besetztzustand, BUSY-Warte und Zustand
    /// müssen übereinstimmen. Liefert die Ereignisse des Schritts.
    fn compare(&mut self, what: &str) -> Vec<Event> {
        let ce = c_events(&self.c);
        let re = std::mem::take(&mut self.r.hw.bus.events);
        assert_eq!(ce, re, "{what}: Ereignisse");
        assert_eq!(
            self.c.transferring(),
            self.r.hw.running.is_some(),
            "{what}: SPI besetzt"
        );
        assert_eq!(
            self.c.waits(BUSY),
            self.r.hw.bus.watching,
            "{what}: wartet auf BUSY"
        );
        let s = self.c.state();
        let r = &self.r;
        assert_eq!(s.freq, r.freq as i32, "{what}: freq");
        assert_eq!(s.nonce, i32::from(r.nonce), "{what}: nonce");
        assert_eq!(s.rate, r.rate as i32, "{what}: rate");
        assert_eq!(s.rssi, i32::from(r.rssi), "{what}: rssi");
        assert_eq!(s.snr, i32::from(r.snr), "{what}: snr");
        assert_eq!(
            s.rssi_filtered,
            i32::from(r.rssi_filtered),
            "{what}: rssi_filtered"
        );
        assert_eq!(
            s.rsnr_filtered,
            i32::from(r.rsnr_filtered),
            "{what}: rsnr_filtered"
        );
        assert_eq!(s.uplink_lq, i32::from(r.uplink_lq), "{what}: uplink_lq");
        assert_eq!(s.hopped, i32::from(r.hopped), "{what}: hopped");
        assert_eq!(s.replied, i32::from(r.replied), "{what}: replied");
        assert_eq!(s.lock_rate, i32::from(r.lock_rate), "{what}: lock_rate");
        assert_eq!(s.started, i32::from(r.started), "{what}: started");
        assert_eq!(s.timer_state, r.lock as i32, "{what}: timer_state");
        assert_eq!(s.connection, r.connection as i32, "{what}: connection");
        assert_eq!(
            s.cycle_multiplier,
            i32::from(r.cycle_multiplier),
            "{what}: cycle_multiplier"
        );
        assert_eq!(s.cycle_ms, i32::from(r.cycle_ms), "{what}: cycle_ms");
        assert_eq!(s.cycled_ms, r.cycled_ms as i32, "{what}: cycled_ms");
        assert_eq!(s.rate_index, i32::from(r.rate_index), "{what}: rate_index");
        assert_eq!(s.next_rate, i32::from(r.next_rate), "{what}: next_rate");
        assert_eq!(s.switch_mode, i32::from(r.hybrid), "{what}: switch_mode");
        assert_eq!(
            s.got_connection_ms, r.got_connection_ms as i32,
            "{what}: got_connection_ms"
        );
        assert_eq!(
            s.last_sync_ms, r.last_sync_ms as i32,
            "{what}: last_sync_ms"
        );
        assert_eq!(
            s.last_valid_ms, r.last_valid_ms as i32,
            "{what}: last_valid_ms"
        );
        assert_eq!(
            s.config_checked_ms, r.config_checked_ms as i32,
            "{what}: config_checked_ms"
        );
        assert_eq!(
            s.config_changed,
            i32::from(r.config_changed),
            "{what}: config_changed"
        );
        assert_eq!(s.binding, i32::from(r.binding), "{what}: binding");
        assert_eq!(s.reinit, i32::from(r.reinit), "{what}: reinit");
        assert_eq!(s.stats_ms, r.stats_ms as i32, "{what}: stats_ms");
        assert_eq!(s.crc_init, i32::from(r.crc_init), "{what}: crc_init");
        assert_eq!(
            s.model_match,
            i32::from(r.model_match),
            "{what}: model_match"
        );
        assert_eq!(s.tx_power, i32::from(r.tx_power), "{what}: tx_power");
        assert_eq!(s.wide_index, i32::from(r.wide_index), "{what}: wide_index");
        assert_eq!(s.tlm_denom, i32::from(r.tlm_denom), "{what}: tlm_denom");
        assert_eq!(
            s.burst_count,
            i32::from(r.burst_count),
            "{what}: burst_count"
        );
        assert_eq!(s.burst_max, i32::from(r.burst_max), "{what}: burst_max");
        assert_eq!(
            s.burst_valid,
            i32::from(r.burst_valid),
            "{what}: burst_valid"
        );
        assert_eq!(
            s.next_is_link,
            i32::from(r.next_is_link),
            "{what}: next_is_link"
        );
        assert_eq!(s.lq, i32::from(r.quality.value), "{what}: lq");
        assert_eq!(
            s.fhss_index,
            i32::from(r.hopper.index),
            "{what}: fhss_index"
        );
        assert_eq!(
            s.tock_next,
            i32::from(r.timer.next == Edge::Tock),
            "{what}: tock_next"
        );
        assert_eq!(s.interval_us, r.timer.interval_us, "{what}: interval_us");
        assert_eq!(s.offset_ticks, r.timer.offset_ticks, "{what}: offset_ticks");
        assert_eq!(s.phase_shift_us, r.timer.shift_us, "{what}: phase_shift_us");
        assert_eq!(s.raw_offset_us, r.phase.raw_us, "{what}: raw_offset_us");
        assert_eq!(
            s.previous_raw_us, r.phase.previous_raw_us,
            "{what}: previous_raw_us"
        );
        assert_eq!(s.offset_us, r.phase.offset_us, "{what}: offset_us");
        assert_eq!(
            s.offset_delta_us, r.phase.delta_us,
            "{what}: offset_delta_us"
        );
        for e in &re {
            if let Event::Start(b) = e {
                match b[0] {
                    0x83 => self.telemetry += 1,
                    0x86 => self.hops += 1,
                    _ => {}
                }
            }
        }
        re
    }

    /// Ein Schritt: Übertragung beenden.
    fn act_transfer(&mut self) -> Vec<Event> {
        assert!(self.r.hw.running.is_some(), "keine Übertragung");
        self.c.transfer_done();
        let rx = self.r.hw.bus.finish();
        self.r.on_transfer(&rx);
        self.compare("Transfer")
    }

    /// Laufende Kette bis zum Ende oder bis zum Warten auf BUSY abarbeiten.
    fn force_complete(&mut self) {
        for _ in 0..64 {
            if self.r.hw.running.is_none() {
                break;
            }
            self.act_transfer();
        }
    }

    /// BUSY-Pegel setzen; beim Fallen die Flanke auslösen.
    fn set_busy(&mut self, high: bool) {
        if high == self.busy {
            return;
        }
        let was_watching = self.r.hw.bus.watching;
        self.busy = high;
        self.c.set_pin(BUSY, high);
        self.r.hw.bus.busy = high;
        if !high {
            let waited = self.c.edge(BUSY);
            assert_eq!(waited, was_watching, "BUSY-Flanke");
            if self.r.hw.bus.watching {
                self.r.on_busy();
            }
        }
        self.compare("BUSY");
    }

    /// Hauptschleife; nur bei BUSY 0 und ohne laufende Übertragung, sonst
    /// bliebe C in `sx1280PollBusy` bei stehender Uhr hängen.
    fn act_poll(&mut self) {
        if self.busy || self.r.hw.running.is_some() {
            return;
        }
        self.c.poll();
        self.r.poll(true);
        self.compare("Poll");
    }

    /// Zufälliges Paket ablegen und Flanke an DIO1.
    fn act_dio(&mut self) {
        let mut packet = [0u8; 8];
        self.rng.bytes(&mut packet);
        let irq = self.rng.next_u32() as u16;
        let status = [self.rng.next_u32() as u8, self.rng.next_u32() as u8];
        let start = self.rng.next_u32() as u8;
        self.c.chip().receive(&packet, start, irq, status);
        self.r.hw.bus.chip.receive(&packet, start, irq, status);
        assert!(self.c.edge(DIO), "DIO-Flanke");
        self.r.on_dio();
        self.compare("DIO");
    }

    /// Gültiges Paket wie in `tests/common/mod.rs` (`transmit`): Abgleich mit
    /// passender Kennung oder Kanalpaket. Bei FLRC auch mit fehlerhaften
    /// Interruptbits.
    fn build_packet(&mut self, sync: bool) -> ([u8; 8], u16) {
        let rate = self.r.rate;
        let nonce = self.r.nonce;
        let mut p = [0u8; 8];
        let init;
        if sync {
            p[0] = 2;
            p[1] = self.r.hopper.index;
            p[2] = nonce;
            if self.v4 {
                p[3] = RATES[rate].v4;
                p[4] = 1 | 7 << 1; // Hybrid, Telemetrie 1:2
                p[5] = UID[4];
                p[6] = UID[5];
            } else {
                p[3] = 1 | 7 << 1 | V3_RATES[rate] << 4;
                p[4] = UID[3];
                p[5] = UID[4];
                p[6] = UID[5];
            }
            init = self.r.crc_init;
        } else {
            self.rng.bytes(&mut p[1..7]);
            p[6] &= !0x40;
            init = if self.v4 {
                self.r.crc_init ^ u16::from(nonce)
            } else {
                self.r.crc_init
            };
        }
        let crc = self.c.crc(&p, init);
        p[0] |= ((crc >> 8) as u8) << 2;
        p[7] = crc as u8;
        let irq = if RATES[rate].modulation.flrc {
            match self.rng.next_u32() % 8 {
                0 => 0x42, // RX_DONE | CRC_ERROR
                1 => 0x0A, // RX_DONE | SYNCWORD_ERROR
                2 => 0x02, // RX_DONE ohne SYNCWORD_VALID
                _ => 0x06, // RX_DONE | SYNCWORD_VALID
            }
        } else {
            0x02
        };
        (p, irq)
    }

    /// Planmäßiges gültiges Paket ablegen und Flanke auslösen.
    fn deliver_scheduled(&mut self) {
        let sync =
            self.r.connection == Connection::Disconnected || self.rng.next_u32().is_multiple_of(4);
        let (packet, irq) = self.build_packet(sync);
        let start = self.rng.next_u32() as u8;
        let status = [self.rng.next_u32() as u8, self.rng.next_u32() as u8];
        self.c.chip().receive(&packet, start, irq, status);
        self.r.hw.bus.chip.receive(&packet, start, irq, status);
        assert!(self.c.edge(DIO), "DIO-Flanke");
        self.r.on_dio();
    }

    /// Uhr vorrücken und genau ein fälliges Planereignis ausführen.
    fn act_clock(&mut self) {
        let half = self.half();
        let interval = self.interval();
        let next_due = self.next_overflow.min(self.next_packet);
        if next_due > self.now {
            let span = next_due - self.now;
            self.now += 1 + self.rng.next_u32() % span;
            self.set_clock();
            self.compare("Uhr");
        }
        if self.next_overflow <= self.now && self.next_overflow <= self.next_packet {
            // Einen Tick während einer laufenden Übertragung auslassen: So
            // entsteht nie ein Abbruch mit laufender Übertragung. Der Shim des
            // C-Originals wartet in dem Fall nicht wie die Hardware auf die
            // Warteschlange des Busses, sondern überschreibt sie.
            if self.r.timer.next == Edge::Tick && self.r.hw.running.is_some() {
                self.next_overflow += half;
                return;
            }
            self.now = self.next_overflow;
            self.set_clock();
            self.next_overflow += half;
            self.c.timer();
            self.r.on_overflow();
            self.compare("Überlauf");
        } else if self.next_packet <= self.now {
            let at = self.next_packet;
            self.next_packet += interval;
            // Nur in Ruhe ablegen, damit das Paket sauber verarbeitet wird.
            if self.r.hw.running.is_none()
                && self.r.hw.since.is_none()
                && self.r.hw.waiting.is_none()
                && !self.busy
            {
                self.now = at;
                self.set_clock();
                self.deliver_scheduled();
                self.compare("Paket");
                self.force_complete();
            }
        }
    }

    /// Einen Überlauf zur Planzeit ausführen (für die gerichteten Tests).
    fn fire_overflow(&mut self) -> Vec<Event> {
        if self.next_overflow > self.now {
            self.now = self.next_overflow;
            self.set_clock();
        }
        let half = self.half();
        self.next_overflow += half;
        self.c.timer();
        self.r.on_overflow();
        self.compare("Überlauf")
    }

    /// Uhr um `delta` µs vorrücken.
    fn advance_clock(&mut self, delta: u32) {
        self.now += delta;
        self.set_clock();
        self.compare("Uhr");
    }

    /// Zufälliger Schritt mit gewichteter Auswahl.
    fn step_random(&mut self) {
        let running = self.r.hw.running.is_some();
        let can_poll = !self.busy && !running;
        let w_clock = 3u32;
        let w_transfer = if running { 6 } else { 0 };
        let w_busy = 2u32;
        let w_poll = if can_poll { 2 } else { 0 };
        let w_dio = 2u32;
        let total = w_clock + w_transfer + w_busy + w_poll + w_dio;
        let mut pick = self.rng.next_u32() % total;
        if pick < w_clock {
            self.act_clock();
            return;
        }
        pick -= w_clock;
        if pick < w_transfer {
            self.act_transfer();
            return;
        }
        pick -= w_transfer;
        if pick < w_busy {
            let high = self.rng.next_u32() & 1 != 0;
            self.set_busy(high);
            return;
        }
        pick -= w_busy;
        if pick < w_poll {
            self.act_poll();
            return;
        }
        self.act_dio();
    }

    /// Zufällige Schritte, bis die Verbindung steht.
    fn connect(&mut self) {
        for _ in 0..60_000 {
            self.step_random();
            if self.r.connection == Connection::Connected {
                return;
            }
        }
        panic!("v4={}: keine Verbindung", self.v4);
    }

    /// Ruhe herstellen: keine Kette, kein Warten, BUSY 0.
    fn idle(&mut self) {
        self.set_busy(false);
        for _ in 0..128 {
            self.force_complete();
            if self.r.hw.running.is_none()
                && self.r.hw.waiting.is_none()
                && self.r.hw.since.is_none()
            {
                return;
            }
            self.fire_overflow();
        }
        panic!("v4={}: wird nicht idle", self.v4);
    }

    /// Ketten abarbeiten, bis wieder Ruhe ist.
    fn settle(&mut self) {
        self.idle();
    }
}

/// Zufällige Interruptfolgen über beide Versionen und die Betriebsarten 0, 2
/// und 5: Zugriffe, Zustand und Zähler müssen mit dem C-Original übereinstimmen.
#[test]
fn random_interrupts_match_c() {
    const STEPS: u32 = 200_000;
    let mut telemetry = 0;
    let mut hops = 0;
    for v4 in [false, true] {
        for rate in [0u8, 2, 5] {
            let seed = 1000 + u32::from(rate) + if v4 { 100 } else { 0 };
            let mut g = Rig::new(v4, rate, seed);
            g.act_poll();
            for _ in 0..STEPS {
                g.step_random();
            }
            eprintln!(
                "v4={v4} rate={rate}: telemetrie={} spruenge={} connection={:?} schritte={STEPS}",
                g.telemetry, g.hops, g.r.connection
            );
            telemetry += g.telemetry;
            hops += g.hops;
        }
    }
    assert!(telemetry >= 1000, "gesendete Telemetriepakete: {telemetry}");
    assert!(hops >= 1000, "Frequenzwechsel: {hops}");
}

/// BUSY hängt länger als 1 ms: Der nächste Tick bricht die Kette ab, `Listen`
/// erscheint, und der offene Frequenzwechsel wird beim nächsten Tock nachgeholt.
#[test]
fn busy_hang_aborts_and_tock_retries_hop() {
    for v4 in [false, true] {
        let mut g = Rig::new(v4, 2, 7);
        g.act_poll();
        g.connect();
        g.idle();
        // BUSY hängt: ein fälliger Frequenzwechsel wartet auf den Pin.
        g.set_busy(true);
        let mut fired = 0;
        while g.r.hw.waiting != Some(Op::SetFrequency) {
            g.fire_overflow();
            fired += 1;
            assert!(fired < 128, "v4={v4}: kein Frequenzwechsel");
        }
        assert!(g.r.hw.hop_pending, "v4={v4}: hop_pending");
        assert!(g.r.hw.bus.watching, "v4={v4}: watching");
        assert!(g.c.waits(BUSY), "v4={v4}: C wartet auf BUSY");
        // Uhr über die Timeout-Grenze schieben, dann bricht der nächste Tick ab.
        g.advance_clock(2000);
        while g.r.timer.next != Edge::Tick {
            g.fire_overflow();
        }
        let events = g.fire_overflow();
        assert!(
            events.contains(&Event::Listen),
            "v4={v4}: Listen fehlt: {events:?}"
        );
        assert!(g.r.hw.since.is_none(), "v4={v4}: since");
        assert!(g.r.hw.waiting.is_none(), "v4={v4}: waiting");
        assert!(!g.r.hw.bus.watching, "v4={v4}: watching");
        assert!(!g.c.waits(BUSY), "v4={v4}: C wartet auf BUSY");
        assert!(g.r.hw.hop_pending, "v4={v4}: Wechsel bleibt offen");
        // Der nächste Tock holt den Wechsel nach.
        while g.r.timer.next != Edge::Tock {
            g.fire_overflow();
        }
        g.fire_overflow();
        assert_eq!(
            g.r.hw.waiting,
            Some(Op::SetFrequency),
            "v4={v4}: Tock holt den Wechsel nach"
        );
        // BUSY fällt: der Wechsel wird gesendet und die Kette läuft zu Ende.
        g.set_busy(false);
        assert_eq!(g.r.hw.running, Some(Op::SetFrequency), "v4={v4}: gesendet");
        g.settle();
        assert!(!g.r.hw.hop_pending, "v4={v4}: hop_pending");
        assert!(g.r.hw.since.is_none(), "v4={v4}: since");
    }
}

/// Ist DIO1 bei `listen` schon 1, läuft die Kette sofort weiter.
#[test]
fn dio_high_at_listen_continues_chain() {
    for v4 in [false, true] {
        let mut g = Rig::new(v4, 2, 11);
        g.act_poll();
        g.idle();
        // DIO1 hoch legen und ein Paket ablegen.
        g.c.set_pin(DIO, true);
        g.r.hw.bus.dio = true;
        g.act_dio();
        // Bei jedem Listen startet die Kette sofort neu.
        let mut listens = 0;
        for _ in 0..24 {
            if g.r.hw.running.is_none() {
                break;
            }
            let events = g.act_transfer();
            if events.contains(&Event::Listen) {
                listens += 1;
            }
        }
        assert!(listens > 0, "v4={v4}: Kette lief nicht sofort weiter");
        // DIO1 wieder runter, die Kette läuft zu Ende.
        g.c.set_pin(DIO, false);
        g.r.hw.bus.dio = false;
        g.settle();
        assert!(g.r.hw.since.is_none(), "v4={v4}: since");
        assert!(g.r.hw.running.is_none(), "v4={v4}: running");
    }
}

/// Grenze des BUSY-Timeout: Nach genau 1000 µs bricht der Tick die wartende
/// Kette nicht ab, nach 1001 µs schon. Der Abbruch mitten in der Kette
/// verwirft den wartenden Schritt; eine neue Flanke an DIO1 startet danach
/// wieder eine Kette. C: `sx1280HandleFromTick`,
/// src/main/drivers/rx/rx_sx1280.c:172
#[test]
fn busy_timeout_boundary_and_chain_restart() {
    for v4 in [false, true] {
        for before_tick in [1000u32, 1001] {
            // Betriebsart 3: halber Intervall 2000 µs, genug Spielraum für die Grenze.
            let mut g = Rig::new(v4, 3, 31);
            g.act_poll();
            g.idle();
            // BUSY hängt, die Kette wartet auf den Pin statt zu übertragen.
            g.set_busy(true);
            while g.r.timer.next != Edge::Tick {
                g.fire_overflow();
            }
            let tick_at = g.next_overflow;
            // Die Kette beginnt `before_tick` µs vor dem Tick.
            g.now = tick_at - before_tick;
            g.set_clock();
            g.act_dio();
            assert_eq!(
                g.r.hw.waiting,
                Some(Op::GetIrq),
                "v4={v4} vor={before_tick}: waiting"
            );
            assert!(g.r.hw.bus.watching, "v4={v4} vor={before_tick}: watching");
            let events = g.fire_overflow();
            if before_tick == 1000 {
                // Grenze erreicht, aber nicht überschritten: kein Abbruch.
                assert!(
                    !events.contains(&Event::Listen),
                    "v4={v4}: Abbruch schon bei 1000"
                );
                assert_eq!(g.r.hw.waiting, Some(Op::GetIrq), "v4={v4}: waiting");
                assert!(g.r.hw.bus.watching, "v4={v4}: watching");
                assert!(g.c.waits(BUSY), "v4={v4}: C wartet auf BUSY");
                // BUSY fällt: der wartende Schritt läuft doch noch.
                g.set_busy(false);
                assert_eq!(g.r.hw.running, Some(Op::GetIrq), "v4={v4}: GetIrq läuft");
                g.force_complete();
            } else {
                // Überschritten: der Tick bricht die Kette ab.
                assert!(
                    events.contains(&Event::Listen),
                    "v4={v4}: Listen fehlt: {events:?}"
                );
                assert!(g.r.hw.since.is_none(), "v4={v4}: since");
                assert!(g.r.hw.waiting.is_none(), "v4={v4}: waiting");
                assert!(!g.r.hw.bus.watching, "v4={v4}: watching");
                assert!(!g.c.waits(BUSY), "v4={v4}: C wartet auf BUSY");
                // BUSY fällt: der verworfene Schritt darf nicht nachholen.
                g.set_busy(false);
                assert!(g.r.hw.running.is_none(), "v4={v4}: nichts läuft");
                // Eine neue Flanke an DIO1 startet wieder eine Kette.
                g.act_dio();
                assert_eq!(g.r.hw.running, Some(Op::GetIrq), "v4={v4}: Neustart");
                g.force_complete();
            }
            g.settle();
            assert!(g.r.hw.since.is_none(), "v4={v4} vor={before_tick}: since");
            assert!(
                g.r.hw.running.is_none(),
                "v4={v4} vor={before_tick}: running"
            );
        }
    }
}
