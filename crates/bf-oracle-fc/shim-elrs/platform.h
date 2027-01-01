// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "../../../ref/betaflight/src/main/platform.h"
// common_post.h schaltet dies ohne serielle Empfänger und OSD wieder aus
#undef USE_MSP_OVER_TELEMETRY
#define USE_MSP_OVER_TELEMETRY
#undef USE_RX_LINK_UPLINK_POWER
#define USE_RX_LINK_UPLINK_POWER
#undef USE_RX_RSSI_DBM
#define USE_RX_RSSI_DBM
#undef USE_RX_RSNR
#define USE_RX_RSNR
#undef USE_RX_LINK_QUALITY_INFO
#define USE_RX_LINK_QUALITY_INFO
