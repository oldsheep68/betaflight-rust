// SPDX-License-Identifier: GPL-3.0-or-later
// Messwerte für Positionsschätzung, Autopilot und GPS Rescue: überträgt `Scene` (bf-nav/tests/common/mod.rs)
// in die C-Variablen. Kein portierter Code.
#include <string.h>
#include "platform.h"
#include "common/vector.h"
#include "fc/runtime_config.h"
#include "flight/imu.h"
#include "flight/pid.h"
#include "io/gps.h"
#include "scheduler/scheduler.h"
#include "sensors/acceleration.h"
#include "sensors/barometer.h"
#include "sensors/opticalflow.h"
#include "sensors/rangefinder.h"
#include "sensors/sensors.h"

typedef struct {
    float accAdc[3], acc1gRec, rMat[9];
    int32_t lat, lon, altCm;
    uint32_t hAcc, vAcc, sAcc;
    float baroAltitude;
    uint32_t baroTimeUs;
    int32_t baroIntervalUs, rangeAltitudeCm;
    uint32_t rangeTimeUs;
    int32_t rangeIntervalUs;
    uint32_t rangeValidMs, flowTimeUs, flowDelayMs, flowGyroDelayUs;
    float flowRates[2];
    uint32_t sensors;
    int16_t velocity[3], attitude[3], flowQuality;
    uint8_t flowValid[2], stateFlags, armingFlags, numSat, pad;
    uint16_t flightModeFlags, pad2;
} bfNav_t;

extern rangefinder_t rangefinder; // nicht im Header

uint32_t bf_nav_size(void) { return sizeof(bfNav_t); }

void bf_nav_apply(const bfNav_t *n)
{
    memcpy(&acc.accADC, n->accAdc, sizeof(n->accAdc));
    acc.dev.acc_1G_rec = n->acc1gRec;
    memcpy(&rMat, n->rMat, sizeof(n->rMat));
    memcpy(&attitude, n->attitude, sizeof(n->attitude));
    gpsSol.llh.lat = n->lat;
    gpsSol.llh.lon = n->lon;
    gpsSol.llh.altCm = n->altCm;
    gpsSol.acc.hAcc = n->hAcc;
    gpsSol.acc.vAcc = n->vAcc;
    gpsSol.acc.sAcc = n->sAcc;
    gpsSol.velned.velN = n->velocity[0];
    gpsSol.velned.velE = n->velocity[1];
    gpsSol.velned.velD = n->velocity[2];
    gpsSol.numSat = n->numSat;
    baro.altitude = n->baroAltitude;
    baro.lastDataTimeUs = n->baroTimeUs;
    baro.dataIntervalUs = n->baroIntervalUs;
    rangefinder.calculatedAltitude = n->rangeAltitudeCm;
    rangefinder.lastDataTimeUs = n->rangeTimeUs;
    rangefinder.dataIntervalUs = n->rangeIntervalUs;
    rangefinder.lastValidResponseTimeMs = n->rangeValidMs;
    opticalflow_t *flow = (opticalflow_t *)getOpticalFlowData();
    flow->timeStampUs = n->flowTimeUs;
    flow->dev.delayMs = n->flowDelayMs;
    flow->dev.gyroDelayUs = n->flowGyroDelayUs;
    flow->processedFlowRates.x = n->flowRates[0];
    flow->processedFlowRates.y = n->flowRates[1];
    flow->flowRateValid[0] = n->flowValid[0];
    flow->flowRateValid[1] = n->flowValid[1];
    flow->quality = n->flowQuality;
    sensorsClear(~0u);
    sensorsSet(n->sensors);
    stateFlags = n->stateFlags;
    armingFlags = n->armingFlags;
    flightModeFlags = n->flightModeFlags;
}

void bf_current_task(task_t *task);

// `autopilotTaskIntervalUs` misst den Abstand der Aufrufe des laufenden Tasks.
void bf_nav_interval(int32_t us)
{
    static task_t navTask;
    navTask.taskLatestDeltaTimeUs = us;
    bf_current_task(&navTask);
}

// Zustand, den GPS Rescue zusätzlich liest.
void bf_nav_rescue(bool gpsHealthy, bool crashRecovery)
{
    gpsData.state = gpsHealthy ? GPS_STATE_RECEIVING_DATA : GPS_STATE_UNKNOWN;
    pidRuntime.inCrashRecoveryMode = crashRecovery;
}
