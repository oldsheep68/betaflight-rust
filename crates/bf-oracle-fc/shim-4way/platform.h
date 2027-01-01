// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "../../../ref/betaflight/src/main/platform.h"
// Am PC sind alle Pinarten 0; hier müssen sie unterscheidbar sein.
#undef IOCFG_IPU
#undef IOCFG_OUT_PP
#undef IOCFG_AF_PP
#define IOCFG_IPU 1
#define IOCFG_OUT_PP 2
#define IOCFG_AF_PP 3
#define GPIO_PIN_RESET 0
