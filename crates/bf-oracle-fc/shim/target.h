// SPDX-License-Identifier: GPL-3.0-or-later
// Ziel "SITL" des C-Originals mit den Schaltern des Boards JHEF405PRO, soweit sie ohne Hardware
// auskommen. Plattform und Treiber stellt platform.c. Kein portierter Code.
#pragma once
#include "../../../ref/betaflight/src/platform/SIMULATOR/target/SITL/target.h"

#undef ENABLE_RX_UDP
#define ENABLE_RX_UDP 0
#undef DEFAULT_FEATURES
#undef ENABLE_GAZEBO_BRIDGE
#define ENABLE_GAZEBO_BRIDGE 0
#undef ENABLE_SIMULATOR_MULTITHREAD
#define ENABLE_SIMULATOR_MULTITHREAD 0
#undef TASK_EXEC_TIME_CLAMP_US
#undef USE_MAG
#undef USE_VIRTUAL_MAG
#undef USE_FLIGHT_PLAN
#undef USE_VIRTUAL_GPS
#undef USE_BLACKBOX
#undef USE_BLACKBOX_VIRTUAL
#undef USE_MSP_CLI_COMMAND
#undef USE_DSHOT_BITBANG
#undef USE_GYRO_REGISTER_DUMP
#undef USE_DSHOT_DMAR

#define USE_SERVOS
#define USE_RPM_LIMIT
#define USE_BATTERY_CONTINUE
#define USE_RC_STATS

#define USE_SERIALRX
#define USE_SERIALRX_CRSF
#define USE_SERIALRX_FPORT
#define USE_SERIALRX_GHST
#define USE_SERIALRX_IBUS
#define USE_SERIALRX_SBUS
#define USE_SERIALRX_SPEKTRUM
#define USE_SERIALRX_SRXL2
#define USE_SERIALRX_SUMD
#define USE_SERIALRX_SUMH
#define USE_SERIALRX_XBUS

#undef DEFAULT_RX_FEATURE
#define DEFAULT_RX_FEATURE FEATURE_RX_SERIAL

#define USE_DYN_NOTCH_FILTER
#define USE_RPM_FILTER
#define USE_DYN_IDLE
#define USE_RX_LINK_QUALITY_INFO
#define USE_RX_LINK_UPLINK_POWER
#define USE_SPEKTRUM_REAL_RSSI
#define USE_SPEKTRUM_VIRTUAL_RSSI
#define USE_SPEKTRUM_RSSI_PERCENT_CONVERSION
#define USE_TELEMETRY
#define USE_TELEMETRY_SMARTPORT
#define USE_BEEPER
#define USE_LED_STRIP
#define USE_LED_STRIP_STATUS_MODE
#define USE_VTX_COMMON
#define USE_VTX_CONTROL
#define USE_VTX_TABLE
#define USE_PINIOBOX
#define USE_PINIO

// Sensor wie der ICM-42688-P: Gyro 8 kHz, Beschleunigung 1 kHz (gyro_init.c setzt beide aus diesem Namen).
#define VIRTUAL_GYRO_SAMPLE_RATE_HZ (__LINE__ == 305 ? 1000 : 8000)
