// SPDX-License-Identifier: GPL-3.0-or-later
// SPI, Uhr und Pins für die C-Treiber: reicht jede CS-Phase an die Simulation in Rust weiter (src/spi.rs).
// Mit DMA bleibt eine Segmentliste liegen, bis spiWait oder der Test sie beendet; erst dann laufen die Rückrufe.
#include <string.h>
#include "platform.h"
#include "build/debug.h"
#include "drivers/bus.h"
#include "drivers/bus_spi.h"
#include "drivers/flash/flash.h"
#include "drivers/io.h"
#include "drivers/light_led.h"
#include "drivers/max7456.h"
#include "drivers/system.h"
#include "drivers/time.h"
#include "io/flashfs.h"
#include "pg/max7456.h"
#include "pg/vcd.h"

typedef struct {
    void (*exchange)(void *ctx, const uint8_t *tx, uint8_t *rx, uint32_t len);
    void (*clock)(void *ctx, uint32_t hz);
    void (*delayUs)(void *ctx, uint32_t us);
    uint32_t (*micros)(void *ctx);
    uint32_t (*millis)(void *ctx);
} bfOps_t;

#define PHASE_MAX 8192

static bfOps_t ops;
static void *ctx;
static busDevice_t bus;
static busSegment_t *pending;
static const extDevice_t *pendingDev;
static uint32_t wantedHz;
static uint32_t polls;

int16_t debug[DEBUG16_VALUE_COUNT];
uint8_t debugMode;

static void run(const extDevice_t *dev, busSegment_t *s)
{
    static uint8_t tx[PHASE_MAX], rx[PHASE_MAX];
    while (s->len) {
        // Segmente bis zum Ende der CS-Phase sammeln
        uint32_t n = 0;
        busSegment_t *last = s;
        for (busSegment_t *p = s; ; p++) {
            if (!p->len) {
                if (!p->u.link.dev) {
                    break;
                }
                p = (busSegment_t *)p->u.link.segments;
            }
            if (n + p->len > PHASE_MAX) {
                __builtin_trap();
            }
            if (p->u.buffers.txData) {
                memcpy(tx + n, p->u.buffers.txData, p->len);
            } else {
                memset(tx + n, 0, p->len);
            }
            n += p->len;
            last = p;
            if (p->negateCS) {
                break;
            }
        }
        ops.exchange(ctx, tx, rx, n);
        n = 0;
        busStatus_e status = BUS_READY;
        for (busSegment_t *p = s; ; p++) {
            if (!p->len) {
                p = (busSegment_t *)p->u.link.segments;
            }
            if (p->u.buffers.rxData) {
                memcpy(p->u.buffers.rxData, rx + n, p->len);
            }
            n += p->len;
            bus.curSegment = p;
            if (p->callback) {
                status = p->callback(dev->callbackArg);
            }
            if (p == last) {
                break;
            }
        }
        if (status == BUS_BUSY) {
            continue; // Phase wiederholen
        }
        s = last + 1;
        if (!s->len && s->u.link.dev) {
            busSegment_t *next = (busSegment_t *)s->u.link.segments;
            s->u.link.dev = NULL; // wie spiIrqHandler: Die Verbindung gilt nur einmal
            s->u.link.segments = NULL;
            s = next;
        }
    }
}

void bf_spi_complete(void)
{
    if (pending) {
        busSegment_t *s = pending;
        run(pendingDev, s);
        pending = NULL;
    }
}

void spiSequence(const extDevice_t *dev, busSegment_t *segments)
{
    bf_spi_complete();
    if (bus.useDMA) {
        pending = segments;
        pendingDev = dev;
        polls = 0;
    } else {
        run(dev, segments);
    }
}
void spiWait(const extDevice_t *dev) { UNUSED(dev); bf_spi_complete(); }
// Fragt C in einer Schleife, endet der Vorgang nach 100 Abfragen, gleich wie in SimSpi.
bool spiIsBusy(const extDevice_t *dev)
{
    UNUSED(dev);
    if (pending && ++polls > 100) {
        bf_spi_complete();
    }
    return pending != NULL;
}
void spiLinkSegments(const extDevice_t *dev, busSegment_t *first, busSegment_t *second)
{
    busSegment_t *end = first;
    while (end->len) {
        end++;
    }
    end->u.link.dev = dev;
    end->u.link.segments = second;
}

void spiReadWriteBuf(const extDevice_t *dev, uint8_t *txData, uint8_t *rxData, int len)
{
    busSegment_t segments[] = {
        {.u.buffers = {txData, rxData}, len, true, NULL},
        {.u.link = {NULL, NULL}, 0, true, NULL},
    };
    spiSequence(dev, segments);
    spiWait(dev);
}
void spiReadRegBuf(const extDevice_t *dev, uint8_t reg, uint8_t *data, uint8_t length)
{
    busSegment_t segments[] = {
        {.u.buffers = {&reg, NULL}, sizeof(reg), false, NULL},
        {.u.buffers = {NULL, data}, length, true, NULL},
        {.u.link = {NULL, NULL}, 0, true, NULL},
    };
    spiSequence(dev, segments);
    spiWait(dev);
}
uint8_t spiReadRegMsk(const extDevice_t *dev, uint8_t reg)
{
    uint8_t data = 0;
    spiReadRegBuf(dev, reg | 0x80, &data, 1);
    return data;
}
void spiWrite(const extDevice_t *dev, uint8_t data) { spiReadWriteBuf(dev, &data, NULL, 1); }
void spiWriteReg(const extDevice_t *dev, uint8_t reg, uint8_t data)
{
    uint8_t buf[2] = { reg, data };
    spiReadWriteBuf(dev, buf, NULL, sizeof(buf));
}

uint16_t spiCalculateDivider(uint32_t hz) { wantedHz = hz; return hz / 1000000; }
uint32_t spiCalculateClock(uint16_t divider) { return divider * 1000000; }
void spiSetClkDivisor(const extDevice_t *dev, uint16_t divider) { UNUSED(dev); ops.clock(ctx, divider * 1000000); }
bool spiSetBusInstance(extDevice_t *dev, uint32_t device) { UNUSED(device); dev->bus = &bus; dev->useDMA = true; return true; }
bool spiUseSDO_DMA(const extDevice_t *dev) { UNUSED(dev); return bus.useDMA; }

static uint8_t pin;
IO_t IOGetByTag(ioTag_t tag) { UNUSED(tag); return (IO_t)&pin; }
bool IOIsFreeOrPreinit(IO_t io) { UNUSED(io); return true; }
void IOInit(IO_t io, resourceOwner_e owner, uint8_t index) { UNUSED(io); UNUSED(owner); UNUSED(index); }
void IOHi(IO_t io) { UNUSED(io); }
void IOLo(IO_t io) { UNUSED(io); }
void IOConfigGPIO(IO_t io, ioConfig_t cfg) { UNUSED(io); UNUSED(cfg); }
void ioPreinitByTag(ioTag_t tag, uint8_t iocfg, ioPreinitPinState_e init) { UNUSED(tag); UNUSED(iocfg); UNUSED(init); }

void delay(timeMs_t ms) { ops.delayUs(ctx, ms * 1000); }
void delayMicroseconds(timeUs_t us) { ops.delayUs(ctx, us); }
timeUs_t micros(void) { return ops.micros(ctx); }
timeUs_t microsISR(void) { return ops.millis(ctx) * 1000; }
timeMs_t millis(void) { return ops.millis(ctx); }

static int failures;
void failureMode(failureMode_e mode) { UNUSED(mode); failures++; }
int bf_failures(void) { return failures; }

void bf_spi_init(const bfOps_t *o, bool dma)
{
    ops = *o;
    bus.busType = BUS_TYPE_SPI;
    bus.useDMA = dma;
}
void bf_spi_ctx(void *c) { ctx = c; }

bool bf_flash_init(void)
{
    static flashConfig_t cfg = { .csTag = 1, .spiDevice = 1 };
    return flashInit(&cfg);
}

static uint32_t written;
static uint32_t writes;
static void onWritten(uintptr_t n) { written += n; writes++; }
// Schreiben mit Rückruf; Ergebnis: angenommene Bytes
uint32_t bf_flash_program(uint32_t address, const uint8_t *a, uint32_t an, const uint8_t *b, uint32_t bn)
{
    const uint8_t *buffers[2] = { a, b };
    uint32_t sizes[2] = { an, bn };
    flashPageProgramBegin(address, onWritten);
    const uint32_t n = flashPageProgramContinue(buffers, sizes, bn ? 2 : 1);
    flashPageProgramFinish();
    return n;
}
void bf_flash_written(uint32_t *bytes, uint32_t *count) { *bytes = written; *count = writes; }

int bf_max_init(uint8_t clock, uint8_t video, int8_t h, int8_t v)
{
    static max7456Config_t cfg;
    static vcdProfile_t vcd;
    cfg.csTag = 1;
    cfg.spiDevice = 1;
    cfg.clockConfig = clock;
    vcd.video_system = video;
    vcd.h_offset = h;
    vcd.v_offset = v;
    return max7456Init(&cfg, &vcd, false);
}
