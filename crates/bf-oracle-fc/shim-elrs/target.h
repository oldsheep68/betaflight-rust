// SPDX-License-Identifier: GPL-3.0-or-later
// ExpressLRS-Empfänger am SPI des C-Originals für Vergleichstests, siehe elrs.c. Kein portierter Code.
#pragma once
#include "../../../ref/betaflight/src/platform/SIMULATOR/target/SITL/target.h"
// wie auf dem Board: Die Puffer leben über den Aufruf hinaus
#undef STATIC_DMA_DATA_AUTO
#define STATIC_DMA_DATA_AUTO static
#undef USE_RX_SX127X
#undef USE_TELEMETRY_CRSF
#define USE_SPI
#define USE_EXTI
#define USE_RX_SPI
#define USE_RX_EXPRESSLRS
#define USE_RX_SX1280
#define USE_TELEMETRY
#define USE_TELEMETRY_CRSF
#define USE_MSP_OVER_TELEMETRY
#define USE_RX_RSSI_DBM
#define USE_RX_RSNR
#define USE_RX_LINK_QUALITY_INFO
#define USE_RX_LINK_UPLINK_POWER
#define SPI_IO_CS_CFG 0
#define SPI_IO_CS_HIGH_CFG 1
#undef RX_EXPRESSLRS_TIMER_INSTANCE
#define RX_EXPRESSLRS_TIMER_INSTANCE ((void *)1)
#undef FAST_IRQ_HANDLER
#define FAST_IRQ_HANDLER
#undef FAST_CODE_PREF
#define FAST_CODE_PREF
