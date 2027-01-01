// SPDX-License-Identifier: GPL-3.0-or-later
// OSD: Eingaben setzen und lesen, einzelne Elemente zeichnen. Aufbau wie `Values` und `Drawn` in
// bf-io/src/osd/mod.rs und bf-io/tests/common/osd.rs.
#include <string.h>
#include "platform.h"
#include "build/debug.h"
#include "common/filter.h"
#include "blackbox/blackbox.h"
#include "common/time.h"
#include "config/config.h"
#include "drivers/display.h"
#include "drivers/dshot.h"
#include "drivers/time.h"
#include "fc/controlrate_profile.h"
#include "fc/core.h"
#include "fc/rc_adjustments.h"
#include "flight/dyn_notch_filter.h"
#include "flight/gps_rescue.h"
#include "flight/imu.h"
#include "flight/mixer.h"
#include "flight/mixer_init.h"
#include "flight/pid.h"
#include "flight/pos_hold.h"
#include "io/gps.h"
#include "osd/osd.h"
#include "osd/osd_elements.h"
#include "osd/osd_warnings.h"
#include "pg/motor.h"
#include "pg/stats.h"
#include "rx/rc_stats.h"
#include "rx/rx.h"
#include "sensors/acceleration.h"
#include "sensors/battery.h"
#include "sensors/esc_sensor.h"

typedef struct {
    float rpm;
    int32_t current;
    int16_t erpm;
    uint8_t temperature, active, hasTemperature, pad[3];
} bfOsdDshot_t;

typedef struct {
    uint32_t nowUs, flyTimeUs, launchTimeUs, armedTimeUs, distanceFlownCm, totalFlights;
    int32_t adjustmentValue, logNumber;
    uint32_t beaconTimeUs;
    float gForce, whDrawn, earthUp[3], motor[8], motorLow, motorHigh, motorDisarmed;
    bfOsdDshot_t dshot[8];
    int16_t debug[8], rssiDbm, rsnr, coreTemperature, pitchTrim;
    uint16_t auxValue, linkQuality, linkQualityPercent, uplinkMw, vbatFullCell;
    int8_t antenna, throttlePercent;
    uint8_t linkSource, rfMode, osdProfile, pidProfile, rateProfile, batteryProfile;
    uint8_t dshotEnabled, motorsRunning, antiGravity, crashFlip, upright, smallAngle, posHoldReady, gpsHealthy;
    uint8_t rescueConfigured, rescueAvailable, rescueHeadingOk, rescueOk, minSats, use3dSpeed;
    uint8_t launchControl, launchThrottle, tryingToArm, usedMah, visualBeeper, logWorking, logFull;
    uint8_t chirpFinished, chirpSeriesFinished, chirpRepeat, chirpCurrent, chirpAxis;
    char pidName[MAX_PROFILE_NAME_LENGTH + 1], rateName[MAX_PROFILE_NAME_LENGTH + 1], batteryName[MAX_BATTERY_PROFILE_NAME_LENGTH + 1], adjustmentName[28];
    struct { uint8_t valid; uint16_t year; uint8_t month, day, hours, minutes, seconds, pad; } clock;
} bfOsdValues_t;

uint32_t bf_osd_values_size(void) { return sizeof(bfOsdValues_t); }

extern timeUs_t osdFlyTime, osdLaunchTime;
extern bool osdGetVisualBeeperState(void);
extern statistic_t *osdGetStats(void);
extern bool isBlackboxDeviceWorking(void), isBlackboxDeviceFull(void);
extern int32_t blackboxGetLogNumber(void);
extern const char *getAdjustmentsRangeName(void);
extern int getAdjustmentsRangeValue(void);
extern pidProfile_t *currentPidProfile;

static void copyName(char *to, const char *from, unsigned size)
{
    memset(to, 0, size);
    if (from) strncpy(to, from, size - 1);
}

// Setzt, was über Kopfdateien erreichbar ist; modulinterne Variablen schreibt der Test vorher.
void bf_osd_apply(const bfOsdValues_t *v)
{
    osdEscDataCombined = getEscSensorData(ESC_SENSOR_COMBINED); // sonst erst in osdUpdate
    osdFlyTime = v->flyTimeUs;
    osdLaunchTime = v->launchTimeUs;
    osdGetStats()->armed_time = v->armedTimeUs;
    GPS_distanceFlownInCm = v->distanceFlownCm;
    statsConfigMutable()->stats_total_flights = v->totalFlights;
    osdGForce = v->gForce;
    osdAuxValue = v->auxValue;
    for (int i = 0; i < 3; i++) rMat.m[NWU_U][i] = v->earthUp[i];
    for (int i = 0; i < 8; i++) {
        motor[i] = v->motor[i];
        debug[i] = v->debug[i];
        dshotTelemetryMotorState_t *m = &dshotTelemetryState.motorState[i];
        m->telemetryData[DSHOT_TELEMETRY_TYPE_eRPM] = v->dshot[i].erpm;
        m->telemetryData[DSHOT_TELEMETRY_TYPE_TEMPERATURE] = v->dshot[i].temperature;
        m->telemetryData[DSHOT_TELEMETRY_TYPE_CURRENT] = v->dshot[i].current;
        m->telemetryTypes = v->dshot[i].active | v->dshot[i].hasTemperature << DSHOT_TELEMETRY_TYPE_TEMPERATURE
            | (v->dshot[i].current != 0) << DSHOT_TELEMETRY_TYPE_CURRENT;
    }
    useDshotTelemetry = v->dshotEnabled;
    motorConfigMutable()->dev.useDshotTelemetry = v->dshotEnabled;
    linkQualitySource = v->linkSource;
    pidRuntime.itermAccelerator = v->antiGravity ? pidRuntime.antiGravityOsdCutoff + 1.0f : pidRuntime.antiGravityOsdCutoff;
    imuConfigMutable()->small_angle = v->smallAngle;
    accelerometerConfigMutable()->accelerometerTrims.raw[FD_PITCH] = v->pitchTrim;
    currentPidProfile->launchControlThrottlePercent = v->launchThrottle;
    gpsConfigMutable()->gps_use_3d_speed = v->use3dSpeed;
    gpsData.state = v->gpsHealthy ? GPS_STATE_RECEIVING_DATA : GPS_STATE_INITIALIZED;
    osdSetVisualBeeperState(v->visualBeeper);
    batteryProfile_t *p = (batteryProfile_t *)currentBatteryProfile;
    p->vbatfullcellvoltage = v->vbatFullCell;
    copyName(p->profileName, v->batteryName, sizeof(p->profileName));
    copyName(currentPidProfile->profileName, v->pidName, sizeof(currentPidProfile->profileName));
    copyName(currentControlRateProfile->profileName, v->rateName, sizeof(currentControlRateProfile->profileName));
    batteryConfigMutable()->isBatteryContinueEnabled = v->usedMah;
    statsConfigMutable()->stats_mah_used = v->usedMah;
#ifdef USE_CHIRP
    pidRuntime.chirp.isFinished = v->chirpFinished;
    pidRuntime.chirpSeriesIsFinished = v->chirpSeriesFinished;
    pidRuntime.chirpRepeat = v->chirpRepeat;
    pidRuntime.chirpRepeatsRemaining = v->chirpRepeat - v->chirpCurrent;
    pidRuntime.chirpAxis = v->chirpAxis;
#endif
}

// Liest alle Werte so, wie die Elemente sie sehen.
void bf_osd_read(bfOsdValues_t *v)
{
    memset(v, 0, sizeof(*v));
    v->nowUs = micros();
    v->flyTimeUs = osdFlyTime;
    v->launchTimeUs = osdLaunchTime;
    v->armedTimeUs = osdGetStats()->armed_time;
    v->distanceFlownCm = GPS_distanceFlownInCm;
    v->totalFlights = statsConfig()->stats_total_flights;
    v->beaconTimeUs = getLastDshotBeaconCommandTimeUs();
    v->gForce = osdGForce;
    v->whDrawn = getWhDrawn();
    for (int i = 0; i < 3; i++) v->earthUp[i] = rMat.m[NWU_U][i];
    v->motorLow = getMotorOutputLow();
    v->motorHigh = getMotorOutputHigh();
    v->motorDisarmed = mixerRuntime.disarmMotorOutput;
    for (int i = 0; i < 8; i++) {
        v->motor[i] = motor[i];
        v->debug[i] = debug[i];
        escSensorData_t s = { 0 };
        const dshotTelemetryMotorState_t *m = &dshotTelemetryState.motorState[i];
        v->dshot[i].active = getDshotSensorData(&s, i);
        v->dshot[i].rpm = getDshotRpm(i);
        v->dshot[i].erpm = s.rpm;
        v->dshot[i].current = s.current;
        v->dshot[i].temperature = m->telemetryData[DSHOT_TELEMETRY_TYPE_TEMPERATURE];
        v->dshot[i].hasTemperature = m->telemetryTypes >> DSHOT_TELEMETRY_TYPE_TEMPERATURE & 1;
    }
    v->dshotEnabled = useDshotTelemetry;
    v->rssiDbm = getRssiDbm();
    v->rsnr = getRsnr();
    v->pitchTrim = accelerometerConfig()->accelerometerTrims.raw[FD_PITCH];
    v->auxValue = osdAuxValue;
    v->linkQuality = rxGetLinkQuality();
    v->linkQualityPercent = rxGetLinkQualityPercent();
    v->uplinkMw = rxGetUplinkTxPwrMw();
    v->vbatFullCell = currentBatteryProfile->vbatfullcellvoltage;
    v->antenna = getActiveAntenna();
    v->throttlePercent = calculateThrottlePercent();
    v->linkSource = linkQualitySource;
    v->rfMode = rxGetRfMode();
    v->osdProfile = getCurrentOsdProfileIndex();
    v->pidProfile = getCurrentPidProfileIndex();
    v->rateProfile = getCurrentControlRateProfileIndex();
    v->batteryProfile = getCurrentBatteryProfileIndex();
    v->motorsRunning = areMotorsRunning();
    v->antiGravity = pidOsdAntiGravityActive();
    v->crashFlip = isCrashFlipModeActive();
    v->upright = isUpright();
    v->smallAngle = imuConfig()->small_angle;
    v->posHoldReady = posHoldReady();
    v->gpsHealthy = gpsIsHealthy();
    v->rescueConfigured = gpsRescueIsConfigured();
    v->rescueAvailable = gpsRescueIsAvailable();
    v->rescueHeadingOk = gpsRescueIsHeadingOK();
    v->rescueOk = gpsRescueIsOK();
    v->minSats = gpsRescueConfig()->minSats;
    v->use3dSpeed = gpsConfig()->gps_use_3d_speed;
    v->launchControl = isLaunchControlActive();
    v->launchThrottle = currentPidProfile->launchControlThrottlePercent;
    v->tryingToArm = isTryingToArm();
    v->usedMah = hasUsedMAh();
    v->visualBeeper = osdGetVisualBeeperState();
    v->logWorking = isBlackboxDeviceWorking();
    v->logFull = isBlackboxDeviceFull();
    v->logNumber = blackboxGetLogNumber();
#ifdef USE_CHIRP
    v->chirpFinished = pidChirpIsFinished();
    v->chirpSeriesFinished = pidChirpSeriesIsFinished();
    v->chirpRepeat = pidChirpGetRepeatTotal();
    v->chirpCurrent = pidChirpGetRepeatCurrent();
    v->chirpAxis = pidChirpGetChirpAxis();
#endif
    copyName(v->pidName, currentPidProfile->profileName, sizeof(v->pidName));
    copyName(v->rateName, currentControlRateProfile->profileName, sizeof(v->rateName));
    copyName(v->batteryName, currentBatteryProfile->profileName, sizeof(v->batteryName));
    copyName(v->adjustmentName, getAdjustmentsRangeName(), sizeof(v->adjustmentName));
    v->adjustmentValue = getAdjustmentsRangeValue();
    dateTime_t utc, local;
    v->clock.valid = rtcGetDateTime(&utc);
    if (v->clock.valid) {
        dateTimeUTCToLocal(&utc, &local);
        v->clock.year = local.year;
        v->clock.month = local.month;
        v->clock.day = local.day;
        v->clock.hours = local.hours;
        v->clock.minutes = local.minutes;
        v->clock.seconds = local.seconds;
    }
}

// --- Werte, die nur die Statistik nach dem Flug braucht ---
typedef struct {
    uint32_t totalTimeS, totalDistM, fullThrottleUs, fullThrottleCount;
    int32_t maxFft;
    float dshotRpmAverage, accMagnitude;
    uint8_t escMaxTemp[8], notchActive;
    int8_t averageThrottle;
    uint8_t logDevice, logUsedPercent;
} bfOsdTotals_t;

void bf_osd_totals(const bfOsdTotals_t *set, bfOsdTotals_t *v)
{
    if (set) {
        statsConfigMutable()->stats_total_time_s = set->totalTimeS;
        statsConfigMutable()->stats_total_dist_m = set->totalDistM;
        acc.accMagnitude = set->accMagnitude;
        for (int i = 0; i < 8; i++) dshotTelemetryState.motorState[i].maxTemp = set->escMaxTemp[i];
    }
    memset(v, 0, sizeof(*v));
    v->totalTimeS = statsConfig()->stats_total_time_s;
    v->totalDistM = statsConfig()->stats_total_dist_m;
    v->fullThrottleUs = RcStatsGetFullThrottleTimeUs();
    v->fullThrottleCount = RcStatsGetFullThrottleCounter();
    v->averageThrottle = RcStatsGetAverageThrottle();
    v->logDevice = blackboxConfig()->device;
    v->maxFft = getMaxFFT();
    v->notchActive = isDynNotchActive();
    v->dshotRpmAverage = getDshotRpmAverage();
    v->accMagnitude = acc.accMagnitude;
    for (int i = 0; i < 8; i++) v->escMaxTemp[i] = dshotTelemetryState.motorState[i].maxTemp;
}

// --- Einzelnes Element zeichnen ---
typedef struct {
    uint8_t text[96], offsetX, offsetY, draw, rendered, attr, cellCount, cells[4][3];
} bfOsdDrawn_t;
static bfOsdDrawn_t *bf_drawn;
static int captureString(displayPort_t *d, uint8_t x, uint8_t y, uint8_t attr, const char *s)
{
    UNUSED(d); UNUSED(attr);
    if (bf_drawn->cellCount < 4) {
        uint8_t *c = bf_drawn->cells[bf_drawn->cellCount++];
        c[0] = x;
        c[1] = y;
        c[2] = s[0];
    }
    return 0;
}
extern const osdElementDrawFn osdElementDrawFunction[OSD_ITEM_COUNT], osdElementBackgroundFunction[OSD_ITEM_COUNT];

// false: Das Element hat keine solche Funktion.
bool bf_osd_draw(uint8_t item, bool background, uint8_t type, uint8_t x, uint8_t y, bfOsdDrawn_t *out)
{
    static const displayPortVTable_t table = { .writeString = captureString };
    static displayPort_t port = { .vTable = &table, .rows = 32, .cols = 64 };
    const osdElementDrawFn fn = background ? osdElementBackgroundFunction[item] : osdElementDrawFunction[item];
    memset(out, 0, sizeof(*out));
    if (!fn) return false;
    bf_drawn = out;
    osdElementParms_t e = { .item = item, .elemPosX = x, .elemPosY = y, .type = type, .buff = (char *)out->text,
        .osdDisplayPort = &port, .drawElement = true, .rendered = true };
    osdSetActiveElementTypeForTest(type); // die Uhr liest die Darstellung aus `activeElement`
    fn(&e);
    out->offsetX = e.elemOffsetX;
    out->offsetY = e.elemOffsetY;
    out->draw = e.drawElement;
    out->rendered = e.rendered;
    out->attr = e.attr;
    return true;
}
