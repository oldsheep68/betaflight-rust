// SPDX-License-Identifier: GPL-3.0-or-later
// Dateisystem und SD-Karte des C-Originals für Vergleichstests. Kein portierter Code.
#pragma once
#include "../../../ref/betaflight/src/platform/SIMULATOR/target/SITL/target.h"
#undef STATIC_DMA_DATA_AUTO
#define STATIC_DMA_DATA_AUTO static
#undef USE_BLACKBOX_VIRTUAL
#define USE_SPI
#define USE_SDCARD
#define USE_SDCARD_SPI
#define SPI_IO_CS_CFG 0
#define SPI_IO_CS_HIGH_CFG 1
