// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/motor.c (motorDevInit,
// motorEnable, motorDisable, motorWriteAll), src/platform/common/stm32/dshot_dpwm.c
// und src/platform/STM32/dshot_bitbang.c (DMA-Interrupt-Handler)
//! Motorausgabe der Pilotfirmware auf STM32F4. `init` richtet Treiber,
//! Puffer und Interrupts ein; vorher wird kein Motorpin angefasst
//! (REQ-SAFE-001). `write` sendet je Aufruf einen Takt, die DMA-Interrupts laufen
//! über `on_dma` aus den Handlern in `main.rs`.

use core::cell::{RefCell, UnsafeCell};
use core::mem::MaybeUninit;

use bf_config::pg::Config;
use bf_core::fc::MotorSpeeds;
use bf_hal_api::clock::Clock;
use bf_hal_stm32::mmio::HwMmio;
use bf_hal_stm32::motor::{Mode, Setup, Stream, MAX_MOTORS, MAX_PORTS};
use bf_hal_stm32::time::Stm32Clock;
use bf_msp::flight::EscView;
use cortex_m::interrupt::{free, Mutex};
use cortex_m::peripheral::NVIC;
use stm32_metapac::Interrupt;

use crate::adc::AdcWiring;
use crate::motor_link::MotorAction;
use crate::motor_out::{Buffers, Driver, MotorOut};
use crate::motor_setup::{dshot, Family};

/// Chip-Familie für die Zuordnung der Pins. C: `STM32F405xx`/`STM32F411xE`
#[cfg(feature = "stm32f405")]
const FAMILY: Family = Family::F405;
#[cfg(feature = "stm32f411")]
const FAMILY: Family = Family::F411;

/// Vorrang der Motor-DMA-Interrupts im NVIC. C: `NVIC_PRIO_DSHOT_DMA` =
/// (2, 1) (`src/main/drivers/nvic.h:30`), umgerechnet wie in `uart_hw.rs`:
/// bei `NVIC_PriorityGroup_2` und vier Bits ist das (2 << 2 | 1) << 4 =
/// 0x90. Der Gyro mit 0 geht vor.
const NVIC_PRIO_DSHOT_DMA: u8 = 0x90;

/// C: `ALL_MOTORS`
const ALL_MOTORS: u8 = 255;

/// Eingerichtete Ausgabe: der Treiber über dem HAL und die Aufteilung, aus
/// der `on_dma` den Kanal eines Stroms ergänzt (die Handler in `main.rs`
/// kennen ihn nicht, er hängt von der Konfiguration ab).
struct State {
    out: MotorOut<Driver<HwMmio>>,
    setup: Setup,
}

/// Gesendete DMA-Übertragungen seit dem Start
#[cfg(feature = "pilot-diag")]
pub static SENT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

static STATE: Mutex<RefCell<Option<State>>> = Mutex::new(RefCell::new(None));

/// Puffer der Treiber im SRAM, das der DMA erreicht. `MaybeUninit`, weil
/// die Wortzahl der Port-Puffer in `bf-hal-stm32` privat ist; `init`
/// schreibt den Standardwert hinein, bevor der Treiber sie bekommt. Ein
/// statischer Platz statt `singleton!` hält einen fehlgeschlagenen `init`
/// wiederholbar.
///
/// SAFETY: Nur `init` schreibt hinein, bevor der Treiber eingerichtet und
/// bevor die Interrupts freigegeben werden; danach gehören die Puffer
/// allein dem Treiber in `STATE`.
struct BufferCell(UnsafeCell<MaybeUninit<Buffers>>);

// SAFETY: Siehe `BufferCell`.
unsafe impl Sync for BufferCell {}

static BUFFERS: BufferCell = BufferCell(UnsafeCell::new(MaybeUninit::uninit()));

/// Interrupt des Stroms im NVIC. C: `DMA1_Stream0_IRQn` und folgende
/// (`Stream::irq`), hier als `stm32_metapac::Interrupt`.
fn nvic_irq(stream: Stream) -> Option<Interrupt> {
    Some(match (stream.controller, stream.stream & 7) {
        (1, 0) => Interrupt::DMA1_STREAM0,
        (1, 1) => Interrupt::DMA1_STREAM1,
        (1, 2) => Interrupt::DMA1_STREAM2,
        (1, 3) => Interrupt::DMA1_STREAM3,
        (1, 4) => Interrupt::DMA1_STREAM4,
        (1, 5) => Interrupt::DMA1_STREAM5,
        (1, 6) => Interrupt::DMA1_STREAM6,
        (1, 7) => Interrupt::DMA1_STREAM7,
        (2, 0) => Interrupt::DMA2_STREAM0,
        (2, 1) => Interrupt::DMA2_STREAM1,
        (2, 2) => Interrupt::DMA2_STREAM2,
        (2, 3) => Interrupt::DMA2_STREAM3,
        (2, 4) => Interrupt::DMA2_STREAM4,
        (2, 5) => Interrupt::DMA2_STREAM5,
        (2, 6) => Interrupt::DMA2_STREAM6,
        (2, 7) => Interrupt::DMA2_STREAM7,
        _ => return None,
    })
}

/// Belegte DMA-Ströme: der Gyro an SPI1 mit DMA2 Strom 2 und `gyro_tx` (D-14), dazu der Strom des Analogwandlers.
pub fn busy(adc: Option<&AdcWiring>, gyro_tx: u8) -> u16 {
    let adc = adc.map(|w| w.dma);
    [Some((2, 3)), Some((gyro_tx, 3)), adc]
        .into_iter()
        .flatten()
        .fold(0, |mask, (stream, channel)| {
            let stream = Stream {
                controller: 2,
                stream,
                channel,
            };
            mask | 1 << stream.index()
        })
}

/// Ruft `f` für jeden Strom auf, den die Ausgabe benutzt, mit seinem
/// Besitzer: beim Burst die Timernummer (Motoren desselben Timers teilen
/// den Strom absichtlich), sonst `None`. C: die Allozierung in
/// `dshotPwmDevInit` und `dshotBitbangDevInit`.
fn for_each_stream(setup: &Setup, mut f: impl FnMut(Stream, Option<u8>)) {
    match setup.mode {
        Mode::Channels => {
            for line in setup.lines.iter().flatten() {
                if let Some(stream) = line.stream {
                    f(stream, None);
                }
            }
        }
        Mode::Burst => {
            for line in setup.lines.iter().flatten() {
                if let Some(stream) = line.update {
                    f(stream, Some(line.tim));
                }
            }
        }
        Mode::Port => {
            for pacer in setup.pacers.iter().flatten() {
                f(pacer.stream, None);
            }
        }
    }
}

/// Ströme der Aufteilung gegen `busy` und untereinander prüfen.
/// `motor_setup::dshot` prüft `busy` nur für die Taktgeber des Bitbang;
/// für Kanäle und Burst holt `init` das hier nach. Doppelt vergebene
/// Ströme lehnt C über die Besitzer-Registry ab (`dmaAllocate`); das gilt
/// hier für alle Betriebsarten, beim Burst teilen nur Motoren desselben
/// Timers ihren Strom. `false`: ein Strom ist belegt oder doppelt.
fn streams_ok(setup: &Setup, busy: u16) -> bool {
    let mut accepted: [Option<(Stream, Option<u8>)>; MAX_MOTORS + MAX_PORTS] =
        [None; MAX_MOTORS + MAX_PORTS];
    let mut count = 0usize;
    let mut ok = true;
    for_each_stream(setup, |stream, owner| {
        if !ok {
            return;
        }
        if (busy >> stream.index()) & 1 == 1 {
            ok = false;
            return;
        }
        for slot in accepted.iter().take(count).flatten() {
            let (other, other_owner) = *slot;
            if (other.controller, other.stream) == (stream.controller, stream.stream)
                && !(owner.is_some() && owner == other_owner)
            {
                ok = false;
                return;
            }
        }
        if let Some(slot) = accepted.get_mut(count) {
            *slot = Some((stream, owner));
            count += 1;
        } else {
            ok = false;
        }
    });
    ok
}

/// Den vollen Strom (mit Kanal) zu Controller und Stromnummer aus der
/// Aufteilung; `None`, wenn die Ausgabe den Strom nicht benutzt.
fn find_stream(setup: &Setup, stream: Stream) -> Option<Stream> {
    let mut found = None;
    for_each_stream(setup, |candidate, _| {
        if found.is_none()
            && (candidate.controller, candidate.stream) == (stream.controller, stream.stream)
        {
            found = Some(candidate);
        }
    });
    found
}

/// Richtet Ausgabe, Puffer und Interrupts ein. `false`: Protokoll ist nicht
/// DShot, Aufteilung unmöglich, ein Strom ist belegt oder doppelt oder die
/// Ausgabe ist schon eingerichtet. `period_us`: Abstand der `write`-Aufrufe. Vor dem ersten gültigen Auftrag wird kein
/// Motorpin angefasst; scheitert `init` erst im Treiber, können Pins schon als
/// Ausgänge konfiguriert sein (wie in C, dort bei Bitbang ohne Telemetrie auf
/// high, F-119).
///
/// C: `motorDevInit` (`src/main/drivers/motor.c:299`) mit `dshotPwmDevInit`
/// (`src/platform/common/stm32/dshot_dpwm.c:164`) und `dshotBitbangDevInit`
/// (`src/platform/STM32/dshot_bitbang.c:854`); die Freigabe der Interrupts
/// mit `NVIC_PRIO_DSHOT_DMA` entspricht `motor_DMA_IRQHandler`.
pub fn init(cfg: &Config, sysclk_hz: u32, count: usize, busy: u16, period_us: u32) -> bool {
    if free(|cs| STATE.borrow(cs).borrow().is_some()) {
        return false;
    }
    let Some(setup) = dshot(cfg, FAMILY, sysclk_hz, count, busy) else {
        return false;
    };
    if !streams_ok(&setup, busy) {
        return false;
    }
    // SAFETY: `init` ist der einzige Schreiber und läuft, bevor der Treiber
    // die Puffer bekommt und bevor die Interrupts freigegeben werden; ein
    // zweiter `init` bricht oben mit `false` ab. Ein fehlgeschlagener
    // `init` startet keinen DMA, der die Puffer benutzte.
    let buffers: &'static mut Buffers = unsafe {
        let cell = &mut *BUFFERS.0.get();
        &mut *cell.write(Buffers::default())
    };
    let Some(mut out) = MotorOut::new(HwMmio, &setup, count, cfg, period_us, buffers) else {
        return false;
    };
    // C: `motorEnable` nach `motorDevInit`; ab hier sendet die Hauptschleife.
    out.enable(Stm32Clock.millis());
    free(|cs| {
        // SAFETY: Nur NVIC-Register. Die Interrupts sind in diesem
        // Abschnitt gesperrt; der Zustand steht in `STATE`, bevor die
        // Sperre fällt und ein Handler feuern kann.
        unsafe {
            let mut nvic = cortex_m::Peripherals::steal().NVIC;
            for_each_stream(&setup, |stream, _| {
                if let Some(irq) = nvic_irq(stream) {
                    nvic.set_priority(irq, NVIC_PRIO_DSHOT_DMA);
                    NVIC::unmask(irq);
                }
            });
        }
        *STATE.borrow(cs).borrow_mut() = Some(State { out, setup });
    });
    true
}

/// Ein Takt der Ausgabe. Wartet höchstens so lange auf Antworten, wie
/// `MotorOut::ready` verlangt; das Warten läuft ausserhalb des kritischen
/// Abschnitts, jeder Zugriff ist ein eigener kurzer Abschnitt. Ohne
/// Einrichtung geschieht nichts.
///
/// C: `motorWriteAll` (`src/main/drivers/motor.c:79`) mit `bbTelemetryWait`
/// (`src/platform/STM32/dshot_bitbang.c:531`).
pub fn write(values: &[f32; MAX_MOTORS]) {
    let start = Stm32Clock.micros();
    loop {
        let waited = Stm32Clock.micros().wrapping_sub(start);
        let done = free(|cs| {
            STATE
                .borrow(cs)
                .borrow_mut()
                .as_mut()
                .is_none_or(|state| state.out.ready(waited))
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

/// Ausgabe abschalten und ihre Interrupts sperren. Ohne Einrichtung
/// geschieht nichts. Läuft vor `Reboot`, `BootloaderRom` und im Absturz;
/// aus dem Absturz-Handler heraus kann ein kritischer Abschnitt der
/// Hauptschleife noch offen sein, deshalb `try_borrow_mut` — in dem Fall
/// gilt ohnehin der bevorstehende Neustart.
///
/// C: `motorDisable` (`src/main/drivers/motor.c:353`).
pub fn disable() {
    free(|cs| {
        let Ok(mut cell) = STATE.borrow(cs).try_borrow_mut() else {
            return;
        };
        let Some(state) = cell.as_mut() else {
            return;
        };
        state.out.disable();
        for_each_stream(&state.setup, |stream, _| {
            if let Some(irq) = nvic_irq(stream) {
                NVIC::mask(irq);
            }
        });
    });
}

/// Interrupt eines DMA-Stroms, aus den Handlern in `main.rs`. Geprüft
/// werden Controller und Stromnummer; den Kanal ergänzt die Aufteilung.
/// Ohne Einrichtung oder für einen fremden Strom geschieht nichts.
///
/// C: `motor_DMA_IRQHandler` (`src/platform/STM32/pwm_output_dshot.c`) und
/// `bbDMAIrqHandler` (`src/platform/STM32/dshot_bitbang.c`).
pub fn on_dma(stream: Stream) {
    #[cfg(feature = "pilot-diag")]
    SENT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let now_us = Stm32Clock.micros();
    free(|cs| {
        let mut cell = STATE.borrow(cs).borrow_mut();
        let Some(state) = cell.as_mut() else {
            return;
        };
        let Some(full) = find_stream(&state.setup, stream) else {
            return;
        };
        state.out.on_interrupt(full, now_us);
    });
}
