/* Black Pill (WeAct MiniSTM32F4x1, STM32F411CEU6), Quarz 25 MHz: C-Vergleichsfirmware fuer den Rust-Port.
 * Keine Motoren, keine Sensoren. SPDX-License-Identifier: GPL-3.0-or-later */
#pragma once

#define FC_TARGET_MCU     STM32F411

#define BOARD_NAME        BLACKPILLF411
#define MANUFACTURER_ID   CUST

#define SYSTEM_HSE_MHZ    25
#define LED0_PIN          PC13
