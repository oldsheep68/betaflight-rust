// SPDX-License-Identifier: GPL-3.0-or-later
// Flash- und OSD-Treiber des C-Originals für Vergleichstests; den Bus stellt bus.c. Kein portierter Code.
#pragma once
#include "../../../ref/betaflight/src/platform/SIMULATOR/target/SITL/target.h"
// wie auf dem Board: Die Puffer leben über den Aufruf hinaus
#undef STATIC_DMA_DATA_AUTO
#define STATIC_DMA_DATA_AUTO static
#define USE_SPI
#define USE_FLASH_CHIP
#define USE_FLASH_SPI
#define USE_FLASHFS
#define USE_FLASH_TOOLS
#define USE_FLASH_M25P16
#define USE_FLASH_FM25V02A
#define USE_FLASH_W25N
#define USE_FLASH_W25N01G
#define USE_FLASH_W25N02K
#define USE_FLASH_W25M
#define USE_FLASH_W25M512
#define USE_FLASH_W25M02G
#define USE_MAX7456
#define SPI_IO_CS_CFG 0
