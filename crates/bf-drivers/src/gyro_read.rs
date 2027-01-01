// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_mpu.c

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};

/// C: src/main/drivers/accgyro/accgyro.h:101 (`gyroModeSPI_e`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ReadMode {
    Init,
    IntDma,
    Int,
    NoInt,
}

/// C: src/main/drivers/accgyro/accgyro_mpu.c:144 (`mpuGyroStartDmaRead`).
/// Was die Hardware anbietet. Alle Methoden werden auch im Interrupt aufgerufen.
pub trait DmaRead {
    /// C: src/main/drivers/accgyro/accgyro_mpu.c:145 (`curSegment`).
    fn is_busy(&self) -> bool;
    /// C: src/main/drivers/accgyro/accgyro_mpu.c:153 (`spiSequence`).
    fn start(&self);
    /// C: src/main/drivers/accgyro/accgyro_mpu.c:149 (`spiAbortTransfer`).
    fn abort(&self);
}

/// C: src/main/drivers/accgyro/accgyro.h:128 (`detectedEXTI`, `gyroDmaMaxDuration`).
/// Zeiten in CPU-Zyklen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadStats {
    pub exti: u32,
    pub done: u32,
    pub aborted: u32,
    pub min_period: u32,
    pub max_period: u32,
    pub max_dma: u32,
}

/// C: src/main/drivers/accgyro/accgyro_mpu.c:84 (`GYRO_DMA_STALL_LIMIT`).
const GYRO_DMA_STALL_LIMIT: u8 = 4;
/// C: src/main/drivers/accgyro/accgyro_mpu.c:81 (`GYRO_EXTI_DETECT_THRESHOLD`).
const GYRO_EXTI_DETECT_THRESHOLD: u32 = 1000;
/// C: src/main/drivers/accgyro/accgyro_mpu.c:302 (`gyro->gyroDmaMaxDuration = 5`).
const INITIAL_DMA_MAX_DURATION: u32 = 5;

fn mode_from_u8(value: u8) -> ReadMode {
    match value {
        0 => ReadMode::Init,
        1 => ReadMode::IntDma,
        2 => ReadMode::Int,
        _ => ReadMode::NoInt,
    }
}

/// C: src/main/drivers/accgyro/accgyro.h:110 (`gyroDev_t`).
/// Nur Atomics; der Aufrufer legt die Struktur in einem `static`.
pub struct GyroReader {
    mode: AtomicU8,
    exti: AtomicU32,
    last_exti: AtomicU32,
    sync_exti: AtomicU32,
    max_dma: AtomicU32,
    stall_count: AtomicU8,
    started: AtomicU32,
    done: AtomicU32,
    aborted: AtomicU32,
    min_period: AtomicU32,
    max_period: AtomicU32,
    seen_exti: AtomicBool,
    period_measured: AtomicBool,
    data_ready: AtomicBool,
}

impl Default for GyroReader {
    fn default() -> Self {
        Self::new()
    }
}

impl GyroReader {
    /// C: src/main/drivers/accgyro/accgyro.h:110 (`gyroDev_t`).
    pub const fn new() -> Self {
        Self {
            mode: AtomicU8::new(0),
            exti: AtomicU32::new(0),
            last_exti: AtomicU32::new(0),
            sync_exti: AtomicU32::new(0),
            max_dma: AtomicU32::new(0),
            stall_count: AtomicU8::new(0),
            started: AtomicU32::new(0),
            done: AtomicU32::new(0),
            aborted: AtomicU32::new(0),
            min_period: AtomicU32::new(0),
            max_period: AtomicU32::new(0),
            seen_exti: AtomicBool::new(false),
            period_measured: AtomicBool::new(false),
            data_ready: AtomicBool::new(false),
        }
    }

    /// C: src/main/drivers/accgyro/accgyro_mpu.c:156 (`mpuIntExtiHandler`).
    pub fn on_exti(&self, now_cycles: u32, short_period_cycles: u32, dma: &impl DmaRead) {
        let last = self.last_exti.load(Ordering::Relaxed);
        let period_signed = now_cycles.wrapping_sub(last) as i32;
        // This detects the short (~79us) EXTI interval of an MPU6xxx gyro
        if short_period_cycles == 0 || period_signed < short_period_cycles as i32 {
            self.sync_exti.store(
                last.wrapping_add(self.max_dma.load(Ordering::Relaxed)),
                Ordering::Relaxed,
            );
        }
        if self.seen_exti.load(Ordering::Relaxed) {
            let period = now_cycles.wrapping_sub(last);
            if !self.period_measured.load(Ordering::Relaxed) {
                self.min_period.store(period, Ordering::Relaxed);
                self.max_period.store(period, Ordering::Relaxed);
                self.period_measured.store(true, Ordering::Relaxed);
            } else {
                if period < self.min_period.load(Ordering::Relaxed) {
                    self.min_period.store(period, Ordering::Relaxed);
                }
                if period > self.max_period.load(Ordering::Relaxed) {
                    self.max_period.store(period, Ordering::Relaxed);
                }
            }
        }
        self.seen_exti.store(true, Ordering::Relaxed);
        self.last_exti.store(now_cycles, Ordering::Relaxed);

        if self.mode.load(Ordering::Relaxed) == ReadMode::IntDma as u8 {
            self.start_dma_read(dma);
        }
        self.exti.fetch_add(1, Ordering::Relaxed);
    }

    /// C: src/main/drivers/accgyro/accgyro_mpu.c:129 (`mpuIntCallback`).
    pub fn on_dma_done(&self, now_cycles: u32) {
        let duration = now_cycles.wrapping_sub(self.last_exti.load(Ordering::Relaxed)) as i32;
        if duration > self.max_dma.load(Ordering::Relaxed) as i32 {
            self.max_dma.store(duration as u32, Ordering::Relaxed);
        }
        self.done.fetch_add(1, Ordering::Relaxed);
        self.data_ready.store(true, Ordering::Release);
    }

    /// C: src/main/drivers/accgyro/accgyro_mpu.c:293 (`mpuGyroReadSPI`, `GYRO_EXTI_INIT`).
    pub fn decide_mode(&self, has_dma: bool) -> ReadMode {
        if self.mode.load(Ordering::Relaxed) != ReadMode::Init as u8 {
            return mode_from_u8(self.mode.load(Ordering::Relaxed));
        }
        self.max_dma
            .store(INITIAL_DMA_MAX_DURATION, Ordering::Relaxed);
        let next = if self.exti.load(Ordering::Relaxed) > GYRO_EXTI_DETECT_THRESHOLD {
            if has_dma {
                ReadMode::IntDma
            } else {
                ReadMode::Int
            }
        } else {
            ReadMode::NoInt
        };
        self.mode.store(next as u8, Ordering::Relaxed);
        next
    }

    /// C: src/main/drivers/accgyro/accgyro.h:127 (`gyroModeSPI`).
    pub fn mode(&self) -> ReadMode {
        mode_from_u8(self.mode.load(Ordering::Relaxed))
    }

    /// C: src/main/drivers/accgyro/gyro_sync.c:37 (`gyroSyncCheckUpdate`).
    pub fn take_data_ready(&self) -> bool {
        self.data_ready.swap(false, Ordering::Acquire)
    }

    /// C: src/main/drivers/accgyro/accgyro_mpu.c:348 (`GYRO_EXTI_INT_DMA`).
    /// Schutz fuer das Kopieren des Puffers, den C nicht tut: nur, wenn
    /// gerade kein DMA-Vorgang laeuft.
    pub fn begin_copy(&self, dma: &impl DmaRead) -> Option<u32> {
        if dma.is_busy() {
            None
        } else {
            Some(self.started.load(Ordering::Relaxed))
        }
    }

    /// C: src/main/drivers/accgyro/accgyro_mpu.c:348 (`GYRO_EXTI_INT_DMA`).
    /// Wahr, wenn seither kein Vorgang begonnen hat.
    pub fn end_copy(&self, token: u32) -> bool {
        self.started.load(Ordering::Relaxed) == token
    }

    /// C: src/main/drivers/accgyro/accgyro_mpu.c:166 (`gyroSyncEXTI`).
    pub fn sync_cycles(&self) -> u32 {
        self.sync_exti.load(Ordering::Relaxed)
    }

    /// C: src/main/drivers/accgyro/accgyro.h:128 (`detectedEXTI`).
    pub fn stats(&self) -> ReadStats {
        ReadStats {
            exti: self.exti.load(Ordering::Relaxed),
            done: self.done.load(Ordering::Relaxed),
            aborted: self.aborted.load(Ordering::Relaxed),
            min_period: self.min_period.load(Ordering::Relaxed),
            max_period: self.max_period.load(Ordering::Relaxed),
            max_dma: self.max_dma.load(Ordering::Relaxed),
        }
    }

    /// C: src/main/drivers/accgyro/accgyro_mpu.c:129 (`mpuIntCallback`).
    pub fn reset_period_stats(&self) {
        self.min_period.store(0, Ordering::Relaxed);
        self.max_period.store(0, Ordering::Relaxed);
        self.seen_exti.store(false, Ordering::Relaxed);
        self.period_measured.store(false, Ordering::Relaxed);
    }

    /// C: src/main/drivers/accgyro/accgyro_mpu.c:144 (`mpuGyroStartDmaRead`).
    fn start_dma_read(&self, dma: &impl DmaRead) {
        if dma.is_busy() {
            // A DMA read takes a small fraction of a sample period, so one still
            // in progress this many data ready interrupts later has lost its
            // completion and will never finish
            let count = self
                .stall_count
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_add(1);
            if count < GYRO_DMA_STALL_LIMIT {
                return;
            }
            dma.abort();
            self.aborted.fetch_add(1, Ordering::Relaxed);
        }
        self.stall_count.store(0, Ordering::Relaxed);
        dma.start();
        self.started.fetch_add(1, Ordering::Relaxed);
    }
}
