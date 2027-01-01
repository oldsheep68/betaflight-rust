// SPDX-License-Identifier: GPL-3.0-or-later
// Der gemeinsame Header des Originals schaltet im Simulator und ohne OSD Funktionen ab, die das Board hat.
#pragma once
#include "../../../ref/betaflight/src/main/platform.h"

#define USE_DYN_NOTCH_FILTER
#define USE_RX_LINK_QUALITY_INFO
#define USE_RX_LINK_UPLINK_POWER
#ifndef USE_CRSF_LINK_STATISTICS
#define USE_CRSF_LINK_STATISTICS
#endif
#define USE_PID_DENOM_CHECK
#define USE_PID_DENOM_OVERCLOCK_LEVEL 2
// sonst übernimmt der Simulator die Lage von aussen und rechnet sie nicht
#define USE_IMU_CALC

// Diese Dateien haben im Simulator abgeschaltete Prüfungen (Yaw-Spin, Überlauf, Kalibrierung, siehe build.rs).
#ifdef BF_BOARD_BEHAVIOUR
#undef ENABLE_SIMULATOR
#define ENABLE_SIMULATOR 0
#endif
// Der Ultraschallsensor braucht Pin-Interrupts, die es hier nicht gibt.
#undef USE_RANGEFINDER_HCSR04
