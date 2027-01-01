// SPDX-License-Identifier: GPL-3.0-or-later
// Bindeglied für Vergleichstests: Gyro-Kette des C-Originals mit virtuellem Gyro.
// Kein portierter Code. Stubs für Funktionen, die ausserhalb der geprüften Module liegen.
#include <string.h>
#include <pthread.h>
#include "platform.h"
#include "build/debug.h"
#include "common/maths.h"
#include "common/sdft.h"
#include "common/sensor_alignment.h"
#include "common/vector.h"
#include "drivers/accgyro/accgyro_virtual.h"
#include "drivers/sensor.h"
#include "fc/runtime_config.h"
#include "flight/dyn_notch_filter.h"
#include "flight/rpm_filter.h"
#include "io/beeper.h"
#include "pg/dyn_notch.h"
#include "pg/gyrodev.h"
#include "pg/rpm_filter.h"
#include "scheduler/scheduler.h"
#include "sensors/boardalignment.h"
#include "sensors/gyro.h"
#include "sensors/gyro_init.h"
#include "sensors/sensors.h"

// Direkt eingebunden, damit der modulinterne Zustand zwischen zwei Tests zurückgesetzt werden kann.
#include "sensors/boardalignment.c"
#include "sensors/gyro.c"

uint8_t debugMode;
int16_t debug[DEBUG16_VALUE_COUNT];
uint8_t detectedSensors[SENSOR_INDEX_COUNT];
uint8_t detectedGyros[GYRO_COUNT];
bool useDshotTelemetry;

static int bf_motors;
static float bf_motorHz[8], bf_cycleMult = 1.0f;
static uint8_t bf_throttle;

uint32_t micros(void) { return 0; }
void beeper(beeperMode_e mode) { UNUSED(mode); }
void sensorsSet(uint32_t mask) { UNUSED(mask); }
void schedulerResetTaskStatistics(taskId_e id) { UNUSED(id); }
uint16_t getAverageSystemLoadPercent(void) { return 0; }
armingDisableFlags_e getArmingDisableFlags(void) { return 0; }
void writeEEPROM(void) {}
uint8_t calculateThrottlePercentAbs(void) { return bf_throttle; }
uint8_t getMotorCount(void) { return bf_motors; }
float getMotorFrequencyHz(uint8_t m) { return bf_motorHz[m & 7]; }
float schedulerGetCycleTimeMultiplier(void) { return bf_cycleMult; }

// Der C-Zustand ist global; Tests laufen in mehreren Threads.
static pthread_mutex_t bf_mutex = PTHREAD_MUTEX_INITIALIZER;
void bf_lock(void) { pthread_mutex_lock(&bf_mutex); }
void bf_unlock(void) { pthread_mutex_unlock(&bf_mutex); }

void bf_motors_set(bool telemetry, int count, const float *hz, float cycleMult)
{
    useDshotTelemetry = telemetry;
    bf_motors = count;
    for (int i = 0; i < 8; i++) {
        bf_motorHz[i] = i < count ? hz[i] : 0.0f;
    }
    bf_cycleMult = cycleMult;
}
void bf_throttle_set(uint8_t percent) { bf_throttle = percent; }

// Konfigurationsgruppen als Bytes: 10 gyroConfig, 540 gyroDeviceConfig, 2 boardAlignment, 75 dynNotch, rpmFilter.
void bf_gyro_defaults(gyroConfig_t *gc, dynNotchConfig_t *dn, rpmFilterConfig_t *rc)
{
    memset(gc, 0, sizeof(*gc));
    pgResetFn_gyroConfig(gc);
    *dn = (dynNotchConfig_t){ .dyn_notch_min_hz = 100, .dyn_notch_max_hz = 600, .dyn_notch_q = 300, .dyn_notch_count = 3 };
    *rc = (rpmFilterConfig_t){ .rpm_filter_harmonics = 3, .rpm_filter_min_hz = 100, .rpm_filter_fade_range_hz = 50,
        .rpm_filter_q = 500, .rpm_filter_lpf_hz = 150, .rpm_filter_weights = { 100, 100, 100 } };
}

// Startet die ganze Kette: Konfiguration setzen, virtuelles Gyro erkennen, Filter für die Zykluszeit einrichten.
bool bf_gyro_init(const gyroConfig_t *gc, const dynNotchConfig_t *dn, const rpmFilterConfig_t *rc,
    uint8_t align, const int16_t *customAlign, const int32_t *boardAlign, uint32_t sampleLooptime, uint32_t pidDenom,
    bool overflowProtection, int maxYawRate)
{
    memset(&gyro, 0, sizeof(gyro));
    memset(gyroFilteredDownsampled, 0, sizeof(gyroFilteredDownsampled));
    overflowDetected = yawSpinDetected = firstArmingCalibrationWasStarted = false;
    overflowTimeUs = yawSpinTimeUs = 0;
    *gyroConfigMutable() = *gc;
    *dynNotchConfigMutable() = *dn;
    *rpmFilterConfigMutable() = *rc;
    gyroDeviceConfig_t *dc = gyroDeviceConfigMutable(0);
    memset(dc, 0, sizeof(*dc));
    dc->alignment = align;
    memcpy(dc->customAlignment.raw, customAlign, 6);
    const boardAlignment_t ba = { boardAlign[0], boardAlign[1], boardAlign[2] };
    standardBoardAlignment = true;
    initBoardAlignment(&ba);
    if (!gyroInit()) {
        return false;
    }
    gyro.sampleLooptime = sampleLooptime;
    gyro.targetLooptime = sampleLooptime * pidDenom;
    gyroInitFilters();
    gyro.scale = gyro.gyroSensor[0].gyroDev.scale = GYRO_SCALE_2000DPS; // wie ein echter Sensor, das virtuelle Gyro liefert 1.0
    gyro.gyroHasOverflowProtection = overflowProtection;
    initYawSpinRecovery(maxYawRate);
    gyroStartCalibration(false);
    return true;
}

// Eine Abtastung. Liefert, ob die Kalibrierung abgeschlossen ist.
bool bf_gyro_sample(int16_t x, int16_t y, int16_t z)
{
    virtualGyroSet(&gyro.gyroSensor[0].gyroDev, x, y, z);
    gyroUpdate();
    return gyroIsCalibrationComplete();
}
void bf_gyro_filter(uint32_t nowUs, float *adc, float *filtered, float *downsampled, bool *overflow, bool *spin)
{
    gyroFiltering(nowUs);
    for (int i = 0; i < 3; i++) {
        adc[i] = gyro.gyroADC[i];
        filtered[i] = gyro.gyroADCf[i];
        downsampled[i] = gyroGetFilteredDownsampled(i);
    }
    *overflow = gyroOverflowDetected();
    *spin = gyroYawSpinDetected();
}
void bf_gyro_zero(float *zero) { memcpy(zero, gyro.gyroSensor[0].gyroDev.gyroZero, 12); }
void bf_board_align(const int32_t *deg)
{
    const boardAlignment_t ba = { deg[0], deg[1], deg[2] };
    standardBoardAlignment = true;
    initBoardAlignment(&ba);
}
unsigned bf_sdft_size(void) { return sizeof(sdft_t); }

// Unveränderte Kopie aus src/main/flight/pid.c:1728; pid.c selbst zieht zu viele Abhängigkeiten nach.
float dynLpfCutoffFreq(float throttle, uint16_t dynLpfMin, uint16_t dynLpfMax, uint8_t expo)
{
    const float expof = expo / 10.0f;
    const float curve = throttle * (1 - throttle) * expof + throttle;
    return (dynLpfMax - dynLpfMin) * curve + dynLpfMin;
}
