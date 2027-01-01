// SPDX-License-Identifier: GPL-3.0-or-later

use std::cell::Cell;

use bf_drivers::gyro_read::{DmaRead, GyroReader, ReadMode, ReadStats};

struct FakeDma {
    busy: Cell<bool>,
    starts: Cell<u32>,
    aborts: Cell<u32>,
}

impl FakeDma {
    fn new(busy: bool) -> Self {
        Self {
            busy: Cell::new(busy),
            starts: Cell::new(0),
            aborts: Cell::new(0),
        }
    }
}

impl DmaRead for FakeDma {
    fn is_busy(&self) -> bool {
        self.busy.get()
    }
    fn start(&self) {
        self.starts.set(self.starts.get() + 1);
    }
    fn abort(&self) {
        self.aborts.set(self.aborts.get() + 1);
    }
}

fn feed_exti(reader: &GyroReader, dma: &FakeDma, count: u32, step: u32) {
    for i in 1..=count {
        reader.on_exti(i.wrapping_mul(step), 0, dma);
    }
}

#[test]
fn decide_mode_threshold_with_and_without_dma() {
    // 1000 Flanken: nicht mehr als 1000 -> NoInt, mit und ohne DMA.
    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    feed_exti(&reader, &dma, 1000, 100);
    assert_eq!(reader.decide_mode(true), ReadMode::NoInt);
    assert_eq!(reader.mode(), ReadMode::NoInt);
    assert_eq!(reader.stats().max_dma, 5);

    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    feed_exti(&reader, &dma, 1000, 100);
    assert_eq!(reader.decide_mode(false), ReadMode::NoInt);

    // 1001 Flanken: mit DMA -> IntDma, ohne DMA -> Int.
    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    feed_exti(&reader, &dma, 1001, 100);
    assert_eq!(reader.decide_mode(true), ReadMode::IntDma);
    assert_eq!(reader.mode(), ReadMode::IntDma);

    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    feed_exti(&reader, &dma, 1001, 100);
    assert_eq!(reader.decide_mode(false), ReadMode::Int);
    assert_eq!(reader.mode(), ReadMode::Int);
}

#[test]
fn decide_mode_only_from_init() {
    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    feed_exti(&reader, &dma, 1001, 100);
    assert_eq!(reader.decide_mode(false), ReadMode::Int);
    // Spätere Aufrufe ändern nichts, auch mit DMA.
    assert_eq!(reader.decide_mode(true), ReadMode::Int);
    assert_eq!(reader.mode(), ReadMode::Int);

    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    assert_eq!(reader.decide_mode(true), ReadMode::NoInt);
    feed_exti(&reader, &dma, 1001, 100);
    assert_eq!(reader.decide_mode(true), ReadMode::NoInt);
}

fn reader_in_int_dma() -> (GyroReader, FakeDma) {
    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    feed_exti(&reader, &dma, 1001, 100);
    assert_eq!(reader.decide_mode(true), ReadMode::IntDma);
    (reader, dma)
}

#[test]
fn dma_stall_skips_three_then_aborts_on_fourth_and_eighth() {
    let (reader, dma) = reader_in_int_dma();
    dma.busy.set(true);
    let mut now = 100_100u32;

    // 1 ausgelassene Flanke: kein Start, kein Abbruch.
    now = now.wrapping_add(100);
    reader.on_exti(now, 0, &dma);
    assert_eq!((dma.starts.get(), dma.aborts.get()), (0, 0));

    // 3 ausgelassene Flanken insgesamt: weiterhin kein Start.
    for _ in 0..2 {
        now = now.wrapping_add(100);
        reader.on_exti(now, 0, &dma);
    }
    assert_eq!((dma.starts.get(), dma.aborts.get()), (0, 0));

    // 4. Flanke: abbrechen und neu starten.
    now = now.wrapping_add(100);
    reader.on_exti(now, 0, &dma);
    assert_eq!((dma.starts.get(), dma.aborts.get()), (1, 1));
    assert_eq!(reader.stats().aborted, 1);

    // 8. Flanke: Zählung beginnt nach jedem Start neu, erneut abbrechen.
    for _ in 0..4 {
        now = now.wrapping_add(100);
        reader.on_exti(now, 0, &dma);
    }
    assert_eq!((dma.starts.get(), dma.aborts.get()), (2, 2));
    assert_eq!(reader.stats().aborted, 2);
}

#[test]
fn dma_start_when_free_resets_stall_count() {
    let (reader, dma) = reader_in_int_dma();
    let mut now = 100_100u32;
    dma.busy.set(true);
    for _ in 0..2 {
        now = now.wrapping_add(100);
        reader.on_exti(now, 0, &dma);
    }
    assert_eq!((dma.starts.get(), dma.aborts.get()), (0, 0));

    dma.busy.set(false);
    now = now.wrapping_add(100);
    reader.on_exti(now, 0, &dma);
    assert_eq!((dma.starts.get(), dma.aborts.get()), (1, 0));

    // Nach dem Start beginnt die Zählung neu: drei Auslassungen, dann Abbruch.
    dma.busy.set(true);
    for _ in 0..3 {
        now = now.wrapping_add(100);
        reader.on_exti(now, 0, &dma);
    }
    assert_eq!((dma.starts.get(), dma.aborts.get()), (1, 0));
    now = now.wrapping_add(100);
    reader.on_exti(now, 0, &dma);
    assert_eq!((dma.starts.get(), dma.aborts.get()), (2, 1));
}

#[test]
fn no_dma_start_outside_int_dma() {
    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    reader.on_exti(100, 0, &dma);
    assert_eq!(dma.starts.get(), 0);
    assert_eq!(reader.decide_mode(false), ReadMode::NoInt);
    reader.on_exti(200, 0, &dma);
    assert_eq!(dma.starts.get(), 0);
}

#[test]
fn cycle_counter_wraps_at_u32_max() {
    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    // Erste Flanke zählt nicht für min/max.
    reader.on_exti(u32::MAX - 10, 0, &dma);
    reader.on_exti(0, 0, &dma); // Abstand 11 über den Umlauf
    reader.on_exti(10, 0, &dma); // Abstand 10
    let stats = reader.stats();
    assert_eq!(stats.exti, 3);
    assert_eq!(stats.min_period, 10);
    assert_eq!(stats.max_period, 11);

    // Dauer über den Umlauf: letzte Flanke 10, Abschluss bei 5+... hier
    // eigene Instanz, um die Dauer sauber zu messen.
    let reader = GyroReader::new();
    reader.on_exti(u32::MAX - 10, 0, &dma);
    reader.on_dma_done(5); // Dauer 16 über den Umlauf
    assert_eq!(reader.stats().max_dma, 16);
    assert_eq!(reader.stats().done, 1);
}

#[test]
fn short_period_sync_only_on_short_intervals() {
    // MPU-6000: abwechselnd 79 und 171, short_period 82.
    let (reader, dma) = reader_in_int_dma();
    // decide_mode hat max_dma = 5 gesetzt.
    let mut now = 100_100u32;
    let first_sync = reader.sync_cycles();

    now = now.wrapping_add(79);
    reader.on_exti(now, 82, &dma);
    let after_short = reader.sync_cycles();
    // Kurze Flanke: sync = letzte Flanke + max_dma.
    assert_eq!(after_short, 100_100 + 5);
    assert_ne!(after_short, first_sync);

    now = now.wrapping_add(171);
    reader.on_exti(now, 82, &dma);
    // Lange Flanke: sync bleibt.
    assert_eq!(reader.sync_cycles(), after_short);

    now = now.wrapping_add(79);
    reader.on_exti(now, 82, &dma);
    assert_eq!(reader.sync_cycles(), now.wrapping_sub(79) + 5);

    // short_period 0: jede Flanke setzt sync.
    now = now.wrapping_add(171);
    reader.on_exti(now, 0, &dma);
    assert_eq!(reader.sync_cycles(), now.wrapping_sub(171) + 5);
}

#[test]
fn first_flank_does_not_count_for_period_stats_and_reset_restarts() {
    let reader = GyroReader::new();
    let dma = FakeDma::new(false);
    reader.on_exti(0, 0, &dma);
    assert_eq!(reader.stats().min_period, 0);
    assert_eq!(reader.stats().max_period, 0);
    reader.on_exti(100, 0, &dma);
    reader.on_exti(150, 0, &dma); // Abstand 50
    assert_eq!(reader.stats().min_period, 50);
    assert_eq!(reader.stats().max_period, 100);

    reader.reset_period_stats();
    assert_eq!(reader.stats().min_period, 0);
    assert_eq!(reader.stats().max_period, 0);

    // Erste Flanke nach dem Reset zählt nicht.
    reader.on_exti(180, 0, &dma);
    assert_eq!(reader.stats().min_period, 0);
    assert_eq!(reader.stats().max_period, 0);
    reader.on_exti(220, 0, &dma); // Abstand 40
    assert_eq!(reader.stats().min_period, 40);
    assert_eq!(reader.stats().max_period, 40);
    // Zählerstände bleiben erhalten.
    assert_eq!(reader.stats().exti, 5);
}

#[test]
fn dma_done_max_is_monotonic_and_data_ready_once_per_completion() {
    let (reader, dma) = reader_in_int_dma();
    let mut now = 100_100u32;

    now = now.wrapping_add(100);
    reader.on_exti(now, 0, &dma);
    reader.on_dma_done(now.wrapping_add(3));
    assert_eq!(reader.stats().max_dma, 5); // Anfangswert 5 bleibt
    assert!(reader.take_data_ready());
    assert!(!reader.take_data_ready());
    assert!(!reader.take_data_ready());

    now = now.wrapping_add(100);
    reader.on_exti(now, 0, &dma);
    reader.on_dma_done(now.wrapping_add(10));
    assert_eq!(reader.stats().max_dma, 10);
    assert!(reader.take_data_ready());
    assert!(!reader.take_data_ready());

    now = now.wrapping_add(100);
    reader.on_exti(now, 0, &dma);
    reader.on_dma_done(now.wrapping_add(7));
    assert_eq!(reader.stats().max_dma, 10);
    assert_eq!(reader.stats().done, 3);
}

#[test]
fn copy_guard_detects_start_between_begin_and_end() {
    let (reader, dma) = reader_in_int_dma();
    assert_eq!(reader.begin_copy(&dma), Some(0));
    assert!(reader.end_copy(0));

    // Beginn eines Vorgangs dazwischen: end_copy ist falsch.
    reader.on_exti(100_200, 0, &dma);
    assert!(!reader.end_copy(0));

    assert_eq!(reader.begin_copy(&dma), Some(1));
    assert!(reader.end_copy(1));

    // Läuft gerade ein Vorgang, liefert begin_copy None.
    dma.busy.set(true);
    assert_eq!(reader.begin_copy(&dma), None);
    dma.busy.set(false);
    assert_eq!(reader.begin_copy(&dma), Some(1));
}

#[test]
fn copy_guard_retry_up_to_three_then_keeps_old_value() {
    // Aufrufer wiederholt höchstens dreimal; sonst alter Wert.
    let (reader, dma) = reader_in_int_dma();
    let mut now = 100_100u32;
    let mut attempts = 0;
    let mut copied = false;
    while attempts < 3 {
        attempts += 1;
        let token = match reader.begin_copy(&dma) {
            Some(t) => t,
            None => continue,
        };
        // Simulierter Vorgangsbeginn während des Kopierens.
        now = now.wrapping_add(100);
        reader.on_exti(now, 0, &dma);
        if reader.end_copy(token) {
            copied = true;
            break;
        }
    }
    assert_eq!(attempts, 3);
    assert!(!copied); // alter Wert behalten
}

// --- Modell für die Zufallsfolgen ---

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn delta(&mut self) -> u32 {
        match self.below(10) {
            0 => 79,
            1 => 171,
            2 => 100,
            _ => 1 + (self.below(200) as u32),
        }
    }
}

struct Model {
    mode: ReadMode,
    exti: u32,
    last: u32,
    sync: u32,
    max_dma: u32,
    stall: u8,
    started: u32,
    done: u32,
    aborted: u32,
    min_period: u32,
    max_period: u32,
    seen: bool,
    measured: bool,
    data_ready: bool,
}

impl Model {
    fn new() -> Self {
        Self {
            mode: ReadMode::Init,
            exti: 0,
            last: 0,
            sync: 0,
            max_dma: 0,
            stall: 0,
            started: 0,
            done: 0,
            aborted: 0,
            min_period: 0,
            max_period: 0,
            seen: false,
            measured: false,
            data_ready: false,
        }
    }
    fn stats(&self) -> ReadStats {
        ReadStats {
            exti: self.exti,
            done: self.done,
            aborted: self.aborted,
            min_period: self.min_period,
            max_period: self.max_period,
            max_dma: self.max_dma,
        }
    }
    fn on_exti(&mut self, now: u32, short: u32, busy: bool, fake: &FakeDma) {
        let period_signed = now.wrapping_sub(self.last) as i32;
        if short == 0 || period_signed < short as i32 {
            self.sync = self.last.wrapping_add(self.max_dma);
        }
        if self.seen {
            let period = now.wrapping_sub(self.last);
            if !self.measured {
                self.min_period = period;
                self.max_period = period;
                self.measured = true;
            } else {
                if period < self.min_period {
                    self.min_period = period;
                }
                if period > self.max_period {
                    self.max_period = period;
                }
            }
        }
        self.seen = true;
        self.last = now;
        if self.mode == ReadMode::IntDma {
            if busy {
                self.stall = self.stall.wrapping_add(1);
                if self.stall < 4 {
                    self.exti = self.exti.wrapping_add(1);
                    return;
                }
                fake.aborts.set(fake.aborts.get() + 1);
                self.aborted = self.aborted.wrapping_add(1);
            }
            self.stall = 0;
            fake.starts.set(fake.starts.get() + 1);
            self.started = self.started.wrapping_add(1);
        }
        self.exti = self.exti.wrapping_add(1);
    }
    fn on_dma_done(&mut self, now: u32) {
        let duration = now.wrapping_sub(self.last) as i32;
        if duration > self.max_dma as i32 {
            self.max_dma = duration as u32;
        }
        self.done = self.done.wrapping_add(1);
        self.data_ready = true;
    }
    fn decide_mode(&mut self, has_dma: bool) -> ReadMode {
        if self.mode != ReadMode::Init {
            return self.mode;
        }
        self.max_dma = 5;
        self.mode = if self.exti > 1000 {
            if has_dma {
                ReadMode::IntDma
            } else {
                ReadMode::Int
            }
        } else {
            ReadMode::NoInt
        };
        self.mode
    }
    fn reset_period_stats(&mut self) {
        self.min_period = 0;
        self.max_period = 0;
        self.seen = false;
        self.measured = false;
    }
}

#[test]
fn random_event_sequences_match_model() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let reader = GyroReader::new();
    let fake = FakeDma::new(false);
    let mut model = Model::new();
    let mut now: u32 = 0;

    for _ in 0..200_000 {
        match rng.below(8) {
            0 | 1 => {
                now = now.wrapping_add(rng.delta());
                let short = match rng.below(4) {
                    0 => 0,
                    1 => 82,
                    _ => 100,
                };
                fake.busy.set(rng.below(3) == 0);
                let busy = fake.busy.get();
                reader.on_exti(now, short, &fake);
                model.on_exti(now, short, busy, &fake);
            }
            2 => {
                now = now.wrapping_add(rng.below(30) as u32);
                reader.on_dma_done(now);
                model.on_dma_done(now);
            }
            3 => {
                let has_dma = rng.below(2) == 0;
                assert_eq!(reader.decide_mode(has_dma), model.decide_mode(has_dma));
            }
            4 => {
                let expected = model.data_ready;
                model.data_ready = false;
                assert_eq!(reader.take_data_ready(), expected);
            }
            5 => {
                fake.busy.set(rng.below(3) == 0);
                let busy = fake.busy.get();
                let expected = if busy { None } else { Some(model.started) };
                assert_eq!(reader.begin_copy(&fake), expected);
                if let Some(token) = expected {
                    assert_eq!(reader.end_copy(token), model.started == token);
                }
            }
            6 => {
                let token = rng.below(10) as u32;
                assert_eq!(reader.end_copy(token), model.started == token);
            }
            _ => {
                reader.reset_period_stats();
                model.reset_period_stats();
            }
        }
        assert_eq!(reader.mode(), model.mode);
        assert_eq!(reader.sync_cycles(), model.sync);
        assert_eq!(reader.stats(), model.stats());
    }
    // Kein verlorener Zählerstand: exti, done und aborted aus dem Modell
    // sind die sichtbaren Werte, Starts/Abrüche der Attrappe stimmen mit.
    assert_eq!(fake.starts.get(), model.started);
    assert_eq!(fake.aborts.get(), model.aborted);
}
