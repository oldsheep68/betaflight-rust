// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#ifdef STM32F411xE
#include "../../../ref/betaflight/src/platform/STM32/target/STM32F411/target.h"
#else
#include "../../../ref/betaflight/src/platform/STM32/target/STM32F405/target.h"
#endif
// Der Bitband-Bereich existiert auf dem PC nicht; der gewöhnliche Dekoder rechnet dasselbe
#undef USE_DSHOT_BITBAND
#define decode_bb_bitband decode_bb
// Je nach Bau gewählt; hier immer dabei
#ifndef USE_LED_STRIP
#define USE_LED_STRIP
#endif
#ifndef USE_LED_STRIP_STATUS_MODE
#define USE_LED_STRIP_STATUS_MODE
#endif
