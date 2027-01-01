// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/motor.c und src/platform/STM32/dshot_bitbang.c

//! Motorausgabe des G4, gleiche Bedienung wie `motor_hw` des F4. Vor `init` wird kein Motorpin angefasst
//! (REQ-SAFE-001).

use core::cell::{RefCell, UnsafeCell};
use core::mem::MaybeUninit;

use bf_config::pg::Config;
use bf_core::fc::MotorSpeeds;
use bf_hal_api::clock::Clock;
use bf_hal_g4::dshot_port::{Buffers, DmaChannel, DshotPort, Setup, MAX_MOTORS};
use bf_hal_g4::mmio::HwMmio;
use bf_hal_g4::time::Stm32Clock;
use bf_msp::flight::EscView;
use cortex_m::interrupt::{free, Mutex};
use cortex_m::peripheral::NVIC;
use stm32_metapac::Interrupt;

use crate::adc_g4::AdcWiring;
use crate::motor_link::MotorAction;
use crate::motor_out::MotorOut;
use crate::motor_setup_g4::{dma_index, dshot};

/// Wie auf dem F4. C: `NVIC_PRIO_DSHOT_DMA`
const NVIC_PRIO_DSHOT_DMA: u8 = 0x90;
/// C: `ALL_MOTORS`
const ALL_MOTORS: u8 = 255;

struct State {
    out: MotorOut<DshotPort<HwMmio>>,
    setup: Setup,
}

/// Gesendete DMA-Übertragungen seit dem Start
#[cfg(feature = "pilot-diag")]
pub static SENT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

static STATE: Mutex<RefCell<Option<State>>> = Mutex::new(RefCell::new(None));

struct BufferCell(UnsafeCell<MaybeUninit<Buffers>>);

// SAFETY: Nur `init` schreibt hinein, bevor der Treiber sie bekommt und die Interrupts freigegeben sind.
unsafe impl Sync for BufferCell {}

static BUFFERS: BufferCell = BufferCell(UnsafeCell::new(MaybeUninit::uninit()));

fn nvic_irq(dma: DmaChannel) -> Option<Interrupt> {
    Some(match (dma.controller, dma.channel) {
        (1, 1) => Interrupt::DMA1_CHANNEL1,
        (1, 2) => Interrupt::DMA1_CHANNEL2,
        (1, 3) => Interrupt::DMA1_CHANNEL3,
        (1, 4) => Interrupt::DMA1_CHANNEL4,
        _ => return None,
    })
}

/// Belegte DMA-Kanäle: Gyro an DMA2 Kanal 6 und 7, dazu die Analogwandler.
pub fn busy(adc: Option<&AdcWiring>, _gyro_tx: u8) -> u16 {
    let gyro = [6, 7].map(|channel| DmaChannel {
        controller: 2,
        channel,
    });
    let adc = adc.iter().flat_map(|w| w.devices.iter().flatten());
    let adc = adc.map(|d| DmaChannel {
        controller: 1,
        channel: d.dma_channel,
    });
    gyro.into_iter()
        .chain(adc)
        .fold(0, |mask, dma| mask | 1 << dma_index(dma))
}

/// Richtet Ausgabe, Puffer und Interrupts ein. `period_us`: Abstand der `write`-Aufrufe. `false`: schon eingerichtet oder mit dieser Konfiguration nicht möglich.
pub fn init(cfg: &Config, sysclk_hz: u32, count: usize, busy: u16, period_us: u32) -> bool {
    if free(|cs| STATE.borrow(cs).borrow().is_some()) {
        return false;
    }
    let Some(setup) = dshot(cfg, sysclk_hz, count, busy) else {
        return false;
    };
    let irqs = setup.pacers.map(|p| p.and_then(|p| nvic_irq(p.dma)));
    // SAFETY: `init` ist der einzige Schreiber; ein zweiter Aufruf bricht oben ab, ein gescheiterter startet keinen DMA.
    let buffers: &'static mut Buffers = unsafe {
        let cell = &mut *BUFFERS.0.get();
        &mut *cell.write(Buffers::default())
    };
    let Some(mut out) = MotorOut::with_port(HwMmio, &setup, count, cfg, period_us, buffers) else {
        return false;
    };
    out.enable(Stm32Clock.millis());
    free(|cs| {
        // SAFETY: Nur NVIC-Register. Der Zustand steht in `STATE`, bevor die Sperre fällt.
        unsafe {
            let mut nvic = cortex_m::Peripherals::steal().NVIC;
            for irq in irqs.into_iter().flatten() {
                nvic.set_priority(irq, NVIC_PRIO_DSHOT_DMA);
                NVIC::unmask(irq);
            }
        }
        *STATE.borrow(cs).borrow_mut() = Some(State { out, setup });
    });
    true
}

/// Ein Takt der Ausgabe; das Warten auf Antworten läuft ausserhalb der Sperre. C: `motorWriteAll`
pub fn write(values: &[f32; MAX_MOTORS]) {
    let start = Stm32Clock.micros();
    loop {
        let waited = Stm32Clock.micros().wrapping_sub(start);
        let done = free(|cs| {
            let mut state = STATE.borrow(cs).borrow_mut();
            state.as_mut().is_none_or(|s| s.out.ready(waited))
        });
        if done {
            break;
        }
    }
    let now_us = Stm32Clock.micros();
    free(|cs| {
        if let Some(state) = STATE.borrow(cs).borrow_mut().as_mut() {
            state.out.send(values, now_us);
        }
    });
    // Je Motor eine eigene Sperre, damit der DMA-Interrupt dazwischen auf Empfang umschalten kann
    while free(|cs| {
        let mut state = STATE.borrow(cs).borrow_mut();
        state.as_mut().is_some_and(|s| s.out.decode_next(now_us))
    }) {}
}

/// Auftrag des Flugreglers; während die Ausgabe noch nicht bereit ist, verfällt ein Befehl wie in C.
///
/// C: src/main/drivers/dshot_command.c:185 (dshotCommandWrite), src/main/drivers/dshot.c:361 (dshotCleanTelemetryData)
pub fn perform(action: MotorAction) {
    let now_ms = Stm32Clock.millis();
    free(|cs| {
        let mut state = STATE.borrow(cs).borrow_mut();
        let Some(state) = state.as_mut() else { return };
        match action {
            MotorAction::Command(command) => {
                let _ = state.out.command(ALL_MOTORS, command, now_ms);
            }
            MotorAction::CleanTelemetry => {
                if let Some(telemetry) = state.out.telemetry() {
                    telemetry.clean();
                }
            }
        }
    });
}

/// Letzte Antworten der Regler auswerten; `None` ohne bidirektionales DShot.
///
/// C: src/main/drivers/dshot.c:264 (updateDshotTelemetry)
pub fn speeds() -> Option<MotorSpeeds> {
    free(|cs| {
        let mut state = STATE.borrow(cs).borrow_mut();
        state.as_mut().and_then(|s| s.out.speeds())
    })
}

/// Meldungen der Regler für die App; ohne Telemetrie bleibt `out` unverändert.
pub fn esc_views(out: &mut [EscView; 8]) {
    free(|cs| {
        if let Some(state) = STATE.borrow(cs).borrow().as_ref() {
            state.out.esc_views(out);
        }
    });
}

/// Die Regler haben lange genug Signal für Befehle; ohne Ausgabe nie.
///
/// C: src/main/drivers/dshot_command.c:150 (dshotStreamingCommandsAreEnabled)
pub fn commands_ready() -> bool {
    let now_ms = Stm32Clock.millis();
    free(|cs| {
        let mut state = STATE.borrow(cs).borrow_mut();
        state.as_mut().is_some_and(|s| s.out.commands_ready(now_ms))
    })
}

/// Ausgabe abschalten, auch aus dem Absturz heraus. C: `motorDisable`
pub fn disable() {
    free(|cs| {
        let Ok(mut cell) = STATE.borrow(cs).try_borrow_mut() else {
            return;
        };
        let Some(state) = cell.as_mut() else {
            return;
        };
        state.out.disable();
        for irq in state.setup.pacers.iter().flatten() {
            if let Some(irq) = nvic_irq(irq.dma) {
                NVIC::mask(irq);
            }
        }
    });
}

/// Interrupt von DMA1, Kanal 1 bis 4. C: `bbDMAIrqHandler`
pub fn on_dma(channel: u8) {
    #[cfg(feature = "pilot-diag")]
    SENT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let dma = DmaChannel {
        controller: 1,
        channel,
    };
    let now_us = Stm32Clock.micros();
    free(|cs| {
        if let Some(state) = STATE.borrow(cs).borrow_mut().as_mut() {
            if state.setup.pacers.iter().flatten().any(|p| p.dma == dma) {
                state.out.on_interrupt(dma, now_us);
            }
        }
    });
}
