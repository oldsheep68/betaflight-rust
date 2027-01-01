// SPDX-License-Identifier: GPL-3.0-or-later
// Flugzustand für Telemetrie, OSD und Blackbox: überträgt `FlightData` (bf-io/src/data.rs) in die C-Variablen.
// Modulinterne Variablen setzt der Test selbst, siehe bf-io/tests/common/mod.rs.
#include <string.h>
#include "platform.h"
#include "config/feature.h"
#include "drivers/sensor.h"
#include "fc/rc_controls.h"
#include "fc/rc_modes.h"
#include "fc/runtime_config.h"
#include "flight/failsafe.h"
#include "flight/imu.h"
#include "flight/pos_hold.h"
#include "io/gps.h"
#include "pg/motor.h"
#include "rx/rx.h"
#include "sensors/acceleration.h"
#include "sensors/barometer.h"
#include "sensors/battery.h"
#include "sensors/compass.h"
#include "sensors/esc_sensor.h"
#include "sensors/sensors.h"

typedef struct {
    int32_t lat, lon, altCm, homeLat, homeLon, homeAltCm;
    uint32_t hAcc, vAcc, sAcc, headAcc, time;
    uint16_t pdop, hdop, vdop;
    int16_t velocity[3];
    uint16_t speed3d, groundSpeed, groundCourse, distanceToHome;
    int16_t directionToHome;
    uint16_t year, millis;
    uint8_t month, day, hour, min, sec, dateValid, numSat, pad;
} bfGps_t;
typedef struct {
    int32_t amperage, mahDrawn;
    uint16_t voltage, voltageLatest, capacity;
    uint8_t cellCount, state, voltageState, consumptionState, voltageConfigured, amperageConfigured;
    uint16_t vbatMinCell, vbatMaxCell;
} bfBattery_t;
typedef struct {
    int32_t current, consumption;
    uint16_t voltage;
    int16_t rpm;
    uint8_t temperature, dataAge, pad[2];
} bfEscReading_t;
typedef struct {
    bfEscReading_t combined, motors[8];
    uint8_t enabled, motorPoles, pad[2];
} bfEsc_t;
typedef struct {
    uint64_t boxes;
    uint32_t features, sensors, armingDisableFlags;
    int32_t altitudeCm, baroPressure, baroTemperature;
    float baroAltitude, accAdc[3], acc1gRec, magAdc[3], rcData[18], rcCommand[4];
    bfGps_t gps;
    bfBattery_t battery;
    bfEsc_t esc;
    int16_t attitude[3], vario;
    uint16_t rssi, flightModeFlags;
    int16_t gyroTemperature;
    uint8_t armingFlags, stateFlags, failsafeActive, throttleLow, airmode, posHoldFailure, motorCount, channelCount, pad[4];
} bfData_t;

STATIC_ASSERT(ANGLE_MODE == 1 && HORIZON_MODE == 2 && MAG_MODE == 4 && ALT_HOLD_MODE == 8 && POS_HOLD_MODE == 32 && HEADFREE_MODE == 64, modes);
STATIC_ASSERT(sizeof(((failsafeState_t *)0)->active) == 1, failsafe);

uint32_t bf_data_size(void) { return sizeof(bfData_t); }
uint32_t bf_failsafe_active_offset(void) { return offsetof(failsafeState_t, active); }

void bf_data_apply(const bfData_t *d)
{
    featureConfigMutable()->enabledFeatures = d->features;
    featureInit();
    sensorsClear(~0u);
    sensorsSet(d->sensors);
    boxBitmask_t boxes = { 0 };
    memcpy(&boxes, &d->boxes, sizeof(boxes) < sizeof(d->boxes) ? sizeof(boxes) : sizeof(d->boxes));
    rcModeUpdate(&boxes);
    armingFlags = d->armingFlags;
    stateFlags = d->stateFlags;
    flightModeFlags = d->flightModeFlags;
    baro.pressure = d->baroPressure;
    baro.temperature = d->baroTemperature;
    baro.altitude = d->baroAltitude;
    acc.dev.acc_1G_rec = d->acc1gRec;
    for (int i = 0; i < 3; i++) {
        acc.accADC.v[i] = d->accAdc[i];
        mag.magADC.v[i] = d->magAdc[i];
        attitude.raw[i] = d->attitude[i];
    }
    memcpy(rcData, d->rcData, sizeof(d->rcData));
    memcpy(rcCommand, d->rcCommand, sizeof(d->rcCommand));
    rxRuntimeState.channelCount = d->channelCount;

    const bfGps_t *g = &d->gps;
    gpsSol.llh.lat = g->lat;
    gpsSol.llh.lon = g->lon;
    gpsSol.llh.altCm = g->altCm;
    GPS_home_llh.lat = g->homeLat;
    GPS_home_llh.lon = g->homeLon;
    GPS_home_llh.altCm = g->homeAltCm;
    gpsSol.acc.hAcc = g->hAcc;
    gpsSol.acc.vAcc = g->vAcc;
    gpsSol.acc.sAcc = g->sAcc;
    gpsSol.acc.headAcc = g->headAcc;
    gpsSol.time = g->time;
    gpsSol.dateTime.year = g->year;
    gpsSol.dateTime.month = g->month;
    gpsSol.dateTime.day = g->day;
    gpsSol.dateTime.hour = g->hour;
    gpsSol.dateTime.min = g->min;
    gpsSol.dateTime.sec = g->sec;
    gpsSol.dateTime.millis = g->millis;
    gpsSol.dateTime.valid = g->dateValid;
    gpsSol.dop.pdop = g->pdop;
    gpsSol.dop.hdop = g->hdop;
    gpsSol.dop.vdop = g->vdop;
    gpsSol.velned.velN = g->velocity[0];
    gpsSol.velned.velE = g->velocity[1];
    gpsSol.velned.velD = g->velocity[2];
    gpsSol.speed3d = g->speed3d;
    gpsSol.groundSpeed = g->groundSpeed;
    gpsSol.groundCourse = g->groundCourse;
    gpsSol.numSat = g->numSat;
    GPS_distanceToHome = g->distanceToHome;
    GPS_directionToHome = g->directionToHome;

    const bfBattery_t *b = &d->battery;
    batteryConfigMutable()->voltageMeterSource = b->voltageConfigured ? VOLTAGE_METER_ADC : VOLTAGE_METER_NONE;
    batteryConfigMutable()->currentMeterSource = b->amperageConfigured ? CURRENT_METER_ADC : CURRENT_METER_NONE;
    batteryProfile_t *p = (batteryProfile_t *)currentBatteryProfile;
    p->batteryCapacity = b->capacity;
    p->vbatmincellvoltage = b->vbatMinCell;
    p->vbatmaxcellvoltage = b->vbatMaxCell;
    motorConfigMutable()->motorPoleCount = d->esc.motorPoles;
}
static void setEsc(escSensorData_t *to, const bfEscReading_t *from)
{
    *to = (escSensorData_t){ .dataAge = from->dataAge, .temperature = from->temperature, .voltage = from->voltage,
        .current = from->current, .consumption = from->consumption, .rpm = from->rpm };
}
void bf_esc_apply(const bfEsc_t *e, escSensorData_t *combined, escSensorData_t *motors)
{
    setEsc(combined, &e->combined);
    for (int i = 0; i < MAX_SUPPORTED_MOTORS; i++) setEsc(&motors[i], &e->motors[i]);
}
bool bf_pos_hold_failure(void) { return posHoldFailure(); }
// Muss zu `throttle_low` passen, das der Test aus denselben Kanälen ableitet.
bool bf_throttle_low(void) { return calculateThrottleStatus() == THROTTLE_LOW; }
