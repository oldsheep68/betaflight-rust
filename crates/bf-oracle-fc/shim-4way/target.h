// SPDX-License-Identifier: GPL-3.0-or-later
// ESC-Durchleitung des C-Originals für Vergleichstests; Leitung und Uhr stellt line.c. Kein portierter Code.
#pragma once
#include "../../../ref/betaflight/src/platform/SIMULATOR/target/SITL/target.h"
#undef USE_VIRTUAL_LED
#undef USE_VIRTUAL_ESC
#define USE_SERIAL_4WAY_BLHELI_BOOTLOADER
#define USE_SERIAL_4WAY_BLHELI_INTERFACE
#ifndef BF_ONLY_BLHELI
#define USE_SERIAL_4WAY_SK_BOOTLOADER
#else
#undef USE_SERIAL_4WAY_SK_BOOTLOADER
#endif
