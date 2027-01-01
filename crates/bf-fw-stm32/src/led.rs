// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/light_led.c

use bf_hal_stm32::clock::ClockSource;

/// Ob die LED bei `now_ms` an ist. Mit HSE: 500 ms an, 500 ms aus;
/// mit HSI: 100 ms an, 100 ms aus.
///
/// C: `src/main/drivers/light_led.c` (Blinkmuster der Status-LED).
pub fn led_on(now_ms: u32, source: ClockSource) -> bool {
    match source {
        ClockSource::Hse => now_ms % 1000 < 500,
        ClockSource::Hsi => now_ms % 200 < 100,
    }
}
