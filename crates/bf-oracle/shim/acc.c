// SPDX-License-Identifier: GPL-3.0-or-later
// Bindeglied für Vergleichstests: Beschleunigungskette des C-Originals mit virtuellem Sensor.
// Kein portierter Code. Direkt eingebunden, damit der modulinterne Zustand zurückgesetzt werden kann.
#include <string.h>
#include "platform.h"
#include "config/feature.h"
#include "drivers/accgyro/accgyro_virtual.h"
#include "sensors/acceleration.c"
#include "sensors/acceleration_init.c"

uint16_t InflightcalibratingA;
bool AccInflightCalibrationMeasurementDone, AccInflightCalibrationSavetoEEProm, AccInflightCalibrationActive;

static bool bf_inflight;
static int bf_saves;
bool featureIsEnabled(const uint32_t mask) { return bf_inflight && mask == FEATURE_INFLIGHT_ACC_CAL; }
void saveConfigAndNotify(void) { bf_saves++; }

void bf_board_align(const int32_t *deg);

// zero[3] und trims[2] entsprechen accZero und accelerometerTrims der Konfiguration.
void bf_acc_init(uint16_t lpfHz, uint16_t sampleRateHz, uint16_t acc1G, uint8_t align, const int16_t *customAlign,
    const int32_t *boardAlign, const int16_t *zero, const int16_t *trims)
{
    memset(&acc, 0, sizeof(acc));
    memset(&accelerationRuntime, 0, sizeof(accelerationRuntime));
    accelerometerConfig_t *cfg = accelerometerConfigMutable();
    memset(cfg, 0, sizeof(*cfg));
    cfg->acc_lpf_hz = lpfHz;
    memcpy(cfg->accZero.raw, zero, 6);
    memcpy(cfg->accelerometerTrims.raw, trims, 4);
    setAccelerationTrims(&cfg->accZero);
    bf_board_align(boardAlign);
    virtualAccDetect(&acc.dev);
    acc.dev.initFn(&acc.dev);
    acc.dev.acc_1G = acc1G;
    acc.dev.acc_1G_rec = 1.0f / acc1G;
    acc.dev.accAlign = align;
    sensorAlignment_t rpy;
    memcpy(rpy.raw, customAlign, 6);
    buildRotationMatrixFromAngles(&acc.dev.rotationMatrix, &rpy);
    acc.sampleRateHz = sampleRateHz;
    accInitFilters();
    bf_saves = 0;
    bf_inflight = false;
    // Zustand der vorigen Folge (statische Vorgängerwerte der Ruckberechnung) mit einer Nullprobe löschen.
    const flightDynamicsTrims_t keep = cfg->accZero;
    memset(&cfg->accZero, 0, sizeof(cfg->accZero));
    virtualAccSet(&acc.dev, 0, 0, 0);
    accUpdate(0);
    cfg->accZero = keep;
    accInitFilters();
}

// Eine Abtastung: adc[3], jerk[3], Betrag und Ruck in Vielfachen von 1 g.
void bf_acc_update(int16_t x, int16_t y, int16_t z, float *adc, float *jerk, float *magnitude, float *jerkMagnitude)
{
    virtualAccSet(&acc.dev, x, y, z);
    accUpdate(0);
    memcpy(adc, acc.accADC.v, 12);
    memcpy(jerk, acc.jerk.v, 12);
    *magnitude = acc.accMagnitude;
    *jerkMagnitude = acc.jerkMagnitude;
}

// Nullpunkte, Trimmung, Kalibrierungsmerker; Rückgabe: Anzahl Speicheraufrufe.
int bf_acc_config(int16_t *zero, int16_t *trims, int16_t *calibrated)
{
    memcpy(zero, accelerometerConfig()->accZero.raw, 6);
    memcpy(trims, accelerometerConfig()->accelerometerTrims.raw, 4);
    *calibrated = accelerometerConfig()->accZero.values.calibrationCompleted;
    return bf_saves;
}

// Kalibrierung im Flug: Funktion einschalten, Messung starten (50 Werte), Ergebnis übernehmen.
void bf_acc_inflight(bool enable, uint16_t cycles, bool save)
{
    bf_inflight = enable;
    InflightcalibratingA = cycles;
    AccInflightCalibrationSavetoEEProm = save;
}
