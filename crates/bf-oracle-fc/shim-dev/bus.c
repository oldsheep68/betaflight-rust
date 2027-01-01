// SPDX-License-Identifier: GPL-3.0-or-later
// Bus, Uhr und Pins für die C-Treiber: reicht jeden Vorgang an die Simulation in Rust weiter (src/device.rs).
#include <string.h>
#include "platform.h"
#include "build/debug.h"
#include "drivers/accgyro/accgyro.h"
#include "drivers/accgyro/accgyro_spi_bmi423.h"
#include "drivers/accgyro/accgyro_spi_icm20689.h"
#include "drivers/accgyro/accgyro_spi_icm40609.h"
#include "drivers/accgyro/accgyro_spi_icm456xx.h"
#include "drivers/accgyro/accgyro_spi_icm56686.h"
#include "drivers/accgyro/accgyro_spi_lsm6dso.h"
#include "drivers/accgyro/accgyro_spi_lsm6dsv16x.h"
#include "drivers/accgyro/accgyro_spi_mpu6500.h"
#include "drivers/accgyro/gyro_sync.h"
#include "drivers/barometer/barometer.h"
#include "drivers/barometer/barometer_2smpb_02b.h"
#include "drivers/barometer/barometer_bmp085.h"
#include "drivers/barometer/barometer_bmp280.h"
#include "drivers/barometer/barometer_bmp388.h"
#include "drivers/barometer/barometer_bmp5xx.h"
#include "drivers/barometer/barometer_dps310.h"
#include "drivers/barometer/barometer_lps.h"
#include "drivers/barometer/barometer_lps22df.h"
#include "drivers/barometer/barometer_ms5611.h"
#include "drivers/barometer/barometer_qmp6988.h"
#include "drivers/bus.h"
#include "drivers/bus_spi.h"
#include "drivers/compass/compass.h"
#include "drivers/compass/compass_ak8963.h"
#include "drivers/compass/compass_ak8975.h"
#include "drivers/compass/compass_ak9916.h"
#include "drivers/compass/compass_bmm350.h"
#include "drivers/compass/compass_hmc5883l.h"
#include "drivers/compass/compass_ist8310.h"
#include "drivers/compass/compass_lis2mdl.h"
#include "drivers/compass/compass_lis3mdl.h"
#include "drivers/compass/compass_mmc560x.h"
#include "drivers/compass/compass_qmc5883.h"
#include "drivers/exti.h"
#include "drivers/io.h"
#include "drivers/system.h"
#include "drivers/time.h"
#include "fc/runtime_config.h"
#include "sensors/gyro.h"

typedef struct {
    bool (*write)(void *ctx, uint8_t addr, uint8_t reg, uint8_t value, bool start);
    bool (*read)(void *ctx, uint8_t addr, uint8_t reg, uint8_t *data, uint32_t len);
    bool (*startRead)(void *ctx, uint8_t addr, uint8_t reg, uint32_t len);
    bool (*busy)(void *ctx, bool *error);
    bool (*finishRead)(void *ctx, uint8_t *data);
    void (*clock)(void *ctx, uint32_t hz);
    void (*release)(void *ctx);
    void (*delayUs)(void *ctx, uint32_t us);
    uint32_t (*micros)(void *ctx);
    void (*writeNext)(void *ctx, uint8_t reg, const uint8_t *data, uint32_t len);
    void (*cs)(void *ctx, bool high);
} bfOps_t;

static bfOps_t ops;
static void *ctx;
static busDevice_t bus;
static baroDev_t baro;
static magDev_t magnet;
static uint8_t *target; // Ziel des laufenden Lesevorgangs
static uint32_t wantedHz;

int16_t debug[DEBUG16_VALUE_COUNT];
uint8_t debugMode;

static uint8_t address(const extDevice_t *dev) { return dev->bus->busType == BUS_TYPE_I2C ? dev->busType_u.i2c.address : 0; }
static uint8_t wr(const extDevice_t *dev, uint8_t reg) { return dev->bus->busType == BUS_TYPE_SPI ? reg & 0x7f : reg; }
static uint8_t rd(const extDevice_t *dev, uint8_t reg) { return dev->bus->busType == BUS_TYPE_SPI ? reg | 0x80 : reg; }

bool busRawWriteRegister(const extDevice_t *dev, uint8_t reg, uint8_t data) { return ops.write(ctx, address(dev), reg, data, false); }
bool busRawWriteRegisterStart(const extDevice_t *dev, uint8_t reg, uint8_t data) { return ops.write(ctx, address(dev), reg, data, true); }
bool busRawReadRegisterBuffer(const extDevice_t *dev, uint8_t reg, uint8_t *data, uint8_t len) { return ops.read(ctx, address(dev), reg, data, len); }
bool busRawReadRegisterBufferStart(const extDevice_t *dev, uint8_t reg, uint8_t *data, uint8_t len)
{
    if (!ops.startRead(ctx, address(dev), reg, len)) {
        return false;
    }
    target = data;
    if (dev->bus->busType == BUS_TYPE_SPI) {
        ops.finishRead(ctx, target); // SPI wartet
    }
    return true;
}
bool busWriteRegister(const extDevice_t *dev, uint8_t reg, uint8_t data) { return busRawWriteRegister(dev, wr(dev, reg), data); }
bool busWriteRegisterStart(const extDevice_t *dev, uint8_t reg, uint8_t data) { return busRawWriteRegisterStart(dev, wr(dev, reg), data); }
bool busReadRegisterBuffer(const extDevice_t *dev, uint8_t reg, uint8_t *data, uint8_t len) { return busRawReadRegisterBuffer(dev, rd(dev, reg), data, len); }
bool busReadRegisterBufferStart(const extDevice_t *dev, uint8_t reg, uint8_t *data, uint8_t len) { return busRawReadRegisterBufferStart(dev, rd(dev, reg), data, len); }
uint8_t busReadRegister(const extDevice_t *dev, uint8_t reg)
{
    uint8_t data = 0;
    busReadRegisterBuffer(dev, reg, &data, 1);
    return data;
}
bool busBusy(const extDevice_t *dev, bool *error)
{
    if (dev->bus->busType != BUS_TYPE_I2C) {
        return false;
    }
    bool failed = false;
    if (ops.busy(ctx, &failed)) {
        return true;
    }
    if (error) {
        *error = failed;
    }
    ops.finishRead(ctx, target);
    return false;
}
void busDeviceRegister(const extDevice_t *dev) { UNUSED(dev); }

uint16_t spiCalculateDivider(uint32_t hz) { wantedHz = hz; return 1; }
void spiSetClkDivisor(const extDevice_t *dev, uint16_t divider) { UNUSED(dev); UNUSED(divider); ops.clock(ctx, wantedHz); }
uint8_t spiReadRegMsk(const extDevice_t *dev, uint8_t reg) { return busReadRegister(dev, reg); }
bool spiReadRegMskBufRB(const extDevice_t *dev, uint8_t reg, uint8_t *data, uint8_t len) { return busReadRegisterBuffer(dev, reg, data, len); }
void spiWriteReg(const extDevice_t *dev, uint8_t reg, uint8_t data) { busRawWriteRegister(dev, reg, data); }
bool spiWriteRegRB(const extDevice_t *dev, uint8_t reg, uint8_t data) { return busRawWriteRegister(dev, reg, data); }
void spiWriteRegBuf(const extDevice_t *dev, uint8_t reg, uint8_t *data, uint32_t length) { UNUSED(dev); ops.writeNext(ctx, reg, data, length); }
void spiDmaEnable(const extDevice_t *dev, bool enable) { UNUSED(dev); UNUSED(enable); }

// Kein Interruptpin angeschlossen: IOGetByTag liefert wie auf Boards ohne EOC-Leitung NULL.
IO_t IOGetByTag(ioTag_t tag) { UNUSED(tag); return NULL; }
void IOInit(IO_t io, resourceOwner_e owner, uint8_t index) { UNUSED(io); UNUSED(owner); UNUSED(index); }
void IORelease(IO_t io) { if (io) { UNUSED(io); } ops.release(ctx); } // nur QMP6988 ohne Pin: gibt CS frei
bool IORead(IO_t io) { UNUSED(io); return false; }
// Nur die Gyrotreiber bekommen einen CS-Pin; bei den anderen gehört CS nicht zum Vergleich.
#define GYRO_CS ((IO_t)2)
void IOHi(IO_t io) { if (io == GYRO_CS) { ops.cs(ctx, true); } }
void IOLo(IO_t io) { if (io == GYRO_CS) { ops.cs(ctx, false); } }
void IOConfigGPIO(IO_t io, ioConfig_t cfg) { UNUSED(io); UNUSED(cfg); }
void ioPreinitByIO(const IO_t io, uint8_t iocfg, ioPreinitPinState_e init) { UNUSED(io); UNUSED(iocfg); UNUSED(init); ops.release(ctx); }
void EXTIHandlerInit(extiCallbackRec_t *cb, extiHandlerCallback *fn) { UNUSED(cb); UNUSED(fn); }
void EXTIConfig(IO_t io, extiCallbackRec_t *cb, int prio, ioConfig_t cfg, extiTrigger_t t) { UNUSED(io); UNUSED(cb); UNUSED(prio); UNUSED(cfg); UNUSED(t); }
void EXTIRelease(IO_t io) { UNUSED(io); }
void EXTIEnable(IO_t io) { UNUSED(io); }

void delay(timeMs_t ms) { ops.delayUs(ctx, ms * 1000); }
void delayMicroseconds(timeUs_t us) { ops.delayUs(ctx, us); }
timeUs_t micros(void) { return ops.micros(ctx); }
timeMs_t millis(void) { return ops.micros(ctx) / 1000; }

void bf_dev_init(const bfOps_t *o, bool spi)
{
    ops = *o;
    bus.busType = spi ? BUS_TYPE_SPI : BUS_TYPE_I2C;
    baro.dev.bus = &bus;
    magnet.dev.bus = &bus;
}
void bf_dev_ctx(void *c) { ctx = c; }

static bool bmp085(baroDev_t *b) { static const bmp085Config_t cfg; return bmp085Detect(&cfg, b); }
static bool bmp388(baroDev_t *b) { static const bmp388Config_t cfg; return bmp388Detect(&cfg, b); }
static bool bmp5xx(baroDev_t *b) { static const bmp5xxConfig_t cfg; uint8_t chip; return bmp5xxDetect(&cfg, b, &chip); }

static const struct { const char *name; bool (*detect)(baroDev_t *); } baros[] = {
    { "2smpb_02b", baro2SMPB02BDetect }, { "bmp085", bmp085 }, { "bmp280", bmp280Detect }, { "bmp388", bmp388 }, { "bmp5xx", bmp5xx },
    { "dps310", baroDPS310Detect }, { "lps", lpsDetect }, { "lps22df", lps22dfDetect }, { "ms5611", ms5611Detect }, { "qmp6988", qmp6988Detect },
};
static const struct { const char *name; bool (*detect)(magDev_t *); } mags[] = {
    { "ak8963", ak8963Detect }, { "ak8975", ak8975Detect }, { "ak9916", ak9916Detect }, { "bmm350", bmm350Detect }, { "hmc5883l", hmc5883lDetect }, { "ist8310", ist8310Detect },
    { "lis2mdl", lis2mdlDetect }, { "lis3mdl", lis3mdlDetect }, { "mmc560x", mmc560xDetect }, { "qmc5883l", qmc5883lDetect }, { "qmc5883p", qmc5883pDetect },
};

bool bf_baro_detect(const char *name)
{
    for (unsigned i = 0; i < ARRAYLEN(baros); i++) {
        if (!strcmp(name, baros[i].name)) {
            return baros[i].detect(&baro);
        }
    }
    return false;
}
// Schritte in der Reihenfolge von baroUpdate()
bool bf_baro_step(uint32_t step)
{
    switch (step) {
    case 0: return baro.start_ut(&baro);
    case 1: return baro.read_ut(&baro);
    case 2: return baro.get_ut(&baro);
    case 3: return baro.start_up(&baro);
    case 4: return baro.read_up(&baro);
    default: return baro.get_up(&baro);
    }
}
void bf_baro_info(bool *combined, uint32_t *ut, uint32_t *up) { *combined = baro.combined_read; *ut = baro.ut_delay; *up = baro.up_delay; }
void bf_baro_calculate(int32_t *p, int32_t *t) { baro.calculate(p, t); }

bool bf_mag_detect(const char *name)
{
    for (unsigned i = 0; i < ARRAYLEN(mags); i++) {
        if (!strcmp(name, mags[i].name)) {
            return mags[i].detect(&magnet);
        }
    }
    return false;
}
bool bf_mag_init(void) { return magnet.init(&magnet); }
bool bf_mag_read(int16_t *data) { return magnet.read(&magnet, data); }
uint32_t bf_mag_odr(void) { return magnet.magOdrHz; }
bool bf_busy(void) { return busBusy(&baro.dev, NULL); }
uint8_t bf_dev_address(bool isMag) { return address(isMag ? &magnet.dev : &baro.dev); }
void bf_dev_address_set(uint8_t a)
{
    if (bus.busType == BUS_TYPE_I2C) {
        baro.dev.busType_u.i2c.address = magnet.dev.busType_u.i2c.address = a;
    }
}

static const struct {
    const char *name;
    uint8_t (*spiDetect)(const extDevice_t *);
    bool (*gyroDetect)(gyroDev_t *);
    bool (*accDetect)(accDev_t *);
} gyros[] = {
    { "mpu6500", mpu6500SpiDetect, mpu6500SpiGyroDetect, mpu6500SpiAccDetect },
    { "icm20689", icm20689SpiDetect, icm20689SpiGyroDetect, icm20689SpiAccDetect },
    { "lsm6dsv16x", lsm6dsv16xSpiDetect, lsm6dsv16xSpiGyroDetect, lsm6dsv16xSpiAccDetect },
    { "lsm6dsk320x", lsm6dsk320xSpiDetect, lsm6dsk320xSpiGyroDetect, lsm6dsk320xSpiAccDetect },
    { "icm456xx", icm456xxSpiDetect, icm456xxSpiGyroDetect, icm456xxSpiAccDetect },
    { "lsm6dso", lsm6dsoDetect, lsm6dsoSpiGyroDetect, lsm6dsoSpiAccDetect },
    { "bmi423", bmi423Detect, bmi423SpiGyroDetect, bmi423SpiAccDetect },
    { "icm56686", icm56686SpiDetect, icm56686SpiGyroDetect, icm56686SpiAccDetect },
    { "icm40609", icm40609SpiDetect, icm40609SpiGyroDetect, icm40609SpiAccDetect },
};

gyroConfig_t gyroConfig_System;
uint8_t armingFlags;
static gyroDev_t gyroDev;
static accDev_t accDev;
static bool failed;

void failureMode(failureMode_e mode) { UNUSED(mode); failed = true; }
uint32_t getCycleCounter(void) { return 0; }
uint32_t clockMicrosToCycles(uint32_t us) { return us; }

// Ergebnis: Wert aus mpuSensor_e, 0 nicht erkannt
uint32_t bf_gyro_detect(uint32_t index)
{
    memset(&gyroDev, 0, sizeof(gyroDev));
    memset(&accDev, 0, sizeof(accDev));
    gyroDev.dev.bus = &bus;
    gyroDev.dev.busType_u.spi.csnPin = GYRO_CS;
    accDev.gyro = &gyroDev;
    gyroDev.mpuDetectionResult.sensor = gyros[index].spiDetect(&gyroDev.dev);
    accDev.mpuDetectionResult = gyroDev.mpuDetectionResult;
    return gyroDev.mpuDetectionResult.sensor;
}
// Wie gyroInitSensor() und danach accInit()
bool bf_gyro_init(uint32_t index, uint8_t lpf)
{
    failed = false;
    gyroDev.hardware_lpf = gyroConfig_System.gyro_hardware_lpf = lpf;
    if (!gyros[index].gyroDetect(&gyroDev)) {
        return false;
    }
    gyroDev.gyroSampleRateHz = gyroSetSampleRate(&gyroDev);
    gyroDev.initFn(&gyroDev);
    if (gyros[index].accDetect(&accDev)) {
        accDev.initFn(&accDev);
    }
    return !failed;
}
int32_t bf_gyro_index(const char *name)
{
    for (unsigned i = 0; i < ARRAYLEN(gyros); i++) {
        if (!strcmp(name, gyros[i].name)) {
            return i;
        }
    }
    return -1;
}
void bf_gyro_info(float *f, uint16_t *n)
{
    f[0] = gyroDev.scale;
    f[1] = gyroDev.tempScale;
    f[2] = gyroDev.tempZero;
    n[0] = gyroDev.gyroSampleRateHz;
    n[1] = gyroDev.accSampleRateHz;
    n[2] = accDev.acc_1G;
}

// Nur für das laufende Lesen gebraucht, das hier nicht verglichen wird
void spiSequence(const extDevice_t *dev, busSegment_t *segments) { UNUSED(dev); UNUSED(segments); failed = true; }
void spiWait(const extDevice_t *dev) { UNUSED(dev); }
bool spiUseDMA(const extDevice_t *dev) { UNUSED(dev); return false; }
void spiAbortTransfer(const extDevice_t *dev) { UNUSED(dev); }
bool spiSetBusInstance(extDevice_t *dev, uint32_t device) { UNUSED(dev); UNUSED(device); return false; }
void ioPreinitByTag(ioTag_t tag, uint8_t iocfg, ioPreinitPinState_e init) { UNUSED(tag); UNUSED(iocfg); UNUSED(init); }
void __disable_irq(void) {}
void __enable_irq(void) {}
