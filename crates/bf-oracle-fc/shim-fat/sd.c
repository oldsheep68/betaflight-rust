// SPDX-License-Identifier: GPL-3.0-or-later
// SPI, Uhr und Pins für den Kartentreiber des C-Originals: Jedes Byte geht an die Karte in Rust (src/sd.rs).
// Kein portierter Code.
#include <string.h>
#include "platform.h"
#include "drivers/bus.h"
#include "drivers/bus_spi.h"
#include "drivers/io.h"
#include "pg/bus_spi.h"
#include "pg/sdcard.h"
#include "drivers/sdcard.h"
#include "drivers/sdcard_impl.h"
#include "drivers/time.h"

typedef struct {
    uint8_t (*exchange)(void *ctx, uint8_t tx);
    void (*select)(void *ctx, bool low);
    void (*clock)(void *ctx, uint32_t hz);
    void (*delayUs)(void *ctx, uint32_t us);
    uint32_t (*millis)(void *ctx);
    bool (*inserted)(void *ctx);
} bfSd_t;

static bfSd_t ops;
static void *ctx;
static busDevice_t bus;
static bool keepHigh; // CS-Pin als Eingang, siehe IOConfigGPIO in sdcardSpi_init
static busSegment_t *pending;
static const extDevice_t *pendingDev;

static void run(const extDevice_t *dev, busSegment_t *s)
{
    for (; s->len; s++) {
        bus.curSegment = s;
        busStatus_e status;
        do {
            if (!keepHigh) {
                ops.select(ctx, true);
            }
            for (int i = 0; i < s->len; i++) {
                const uint8_t rx = ops.exchange(ctx, s->u.buffers.txData ? s->u.buffers.txData[i] : 0xFF);
                if (s->u.buffers.rxData) {
                    s->u.buffers.rxData[i] = rx;
                }
            }
            status = s->callback ? s->callback(dev->callbackArg) : BUS_READY;
        } while (status == BUS_BUSY);
        if (s->negateCS) {
            ops.select(ctx, false);
        }
        if (status == BUS_ABORT) {
            return;
        }
    }
}
void bf_sd_complete(void)
{
    if (pending) {
        busSegment_t *s = pending;
        pending = NULL;
        run(pendingDev, s);
    }
}
// Nur das Senden eines Blocks läuft ohne spiWait weiter. Der Test beendet es mit bf_sd_complete.
void spiSequence(const extDevice_t *dev, busSegment_t *segments)
{
    bf_sd_complete();
    if (segments[2].len == SDCARD_BLOCK_SIZE && segments[2].u.buffers.txData) {
        pending = segments;
        pendingDev = dev;
    } else {
        run(dev, segments);
    }
}
void spiWait(const extDevice_t *dev) { UNUSED(dev); bf_sd_complete(); }
bool spiIsBusy(const extDevice_t *dev) { UNUSED(dev); return pending != NULL; }
void spiRelease(const extDevice_t *dev) { UNUSED(dev); ops.select(ctx, false); }
bool spiUseDMA(const extDevice_t *dev) { UNUSED(dev); return true; }
void spiReadWriteBuf(const extDevice_t *dev, uint8_t *tx, uint8_t *rx, int len) { UNUSED(dev); UNUSED(tx); UNUSED(rx); UNUSED(len); __builtin_trap(); }
bool spiSetBusInstance(extDevice_t *dev, uint32_t device) { UNUSED(device); dev->bus = &bus; return true; }
static uint32_t wantedHz;
uint16_t spiCalculateDivider(uint32_t hz) { wantedHz = hz; return 0; }
void spiSetClkDivisor(const extDevice_t *dev, uint16_t divisor) { UNUSED(dev); UNUSED(divisor); ops.clock(ctx, wantedHz); }

IO_t IOGetByTag(ioTag_t tag) { return (IO_t)(uintptr_t)tag; }
void IOInit(IO_t io, resourceOwner_e owner, uint8_t index) { UNUSED(io); UNUSED(owner); UNUSED(index); }
void IOConfigGPIO(IO_t io, ioConfig_t cfg) { if (io == (IO_t)(uintptr_t)1) { keepHigh = cfg == SPI_IO_CS_HIGH_CFG; } }
void IOHi(IO_t io) { UNUSED(io); ops.select(ctx, false); }
bool IORead(IO_t io) { UNUSED(io); return ops.inserted(ctx); }
void ioPreinitByTag(ioTag_t tag, uint8_t cfg, ioPreinitPinState_e state) { UNUSED(tag); UNUSED(cfg); UNUSED(state); }
void delay(timeMs_t ms) { ops.delayUs(ctx, ms * 1000); }
void delayMicroseconds(timeUs_t us) { ops.delayUs(ctx, us); }
timeMs_t millis(void) { return ops.millis(ctx); }

spiPinConfig_t spiPinConfig_SystemArray[SPIDEV_COUNT];

void bf_sd_start(void *context, const bfSd_t *functions)
{
    ops = *functions;
    ctx = context;
    static sdcardConfig_t cfg = { .device = 1, .cardDetectTag = 2, .chipSelectTag = 1, .mode = SDCARD_MODE_SPI };
    sdcard_init(&cfg);
}

static int doneKind;
static uint32_t doneSector;
static bool doneOk;
static uint8_t buffer[SDCARD_BLOCK_SIZE];
static void onDone(sdcardBlockOperation_e op, uint32_t sector, uint8_t *data, uint32_t arg)
{
    UNUSED(arg);
    doneKind = op == SDCARD_BLOCK_OPERATION_READ ? 1 : 2;
    doneSector = sector;
    doneOk = data != NULL;
}
bool bf_sd_poll(void) { return sdcard_poll(); }
int bf_sd_done(uint32_t *sector, bool *ok) { const int kind = doneKind; *sector = doneSector; *ok = doneOk; doneKind = 0; return kind; }
const uint8_t *bf_sd_block(void) { return buffer; }
bool bf_sd_read(uint32_t sector) { return sdcard_readBlock(sector, buffer, onDone, 0); }
int bf_sd_begin(uint32_t sector, uint32_t count) { return sdcard_beginWriteBlocks(sector, count); }
int bf_sd_write(uint32_t sector, const uint8_t *data)
{
    memcpy(buffer, data, sizeof(buffer));
    return sdcard_writeBlock(sector, buffer, onDone, 0);
}
// Zustand (sdcardState_e), Fehler in Folge, Version, hohe Kapazität, Blöcke, Restblöcke
void bf_sd_state(uint32_t *to)
{
    to[0] = sdcard.state;
    to[1] = sdcard.failureCount;
    to[2] = sdcard.version;
    to[3] = sdcard.highCapacity;
    to[4] = sdcard.metadata.numBlocks;
    to[5] = sdcard.multiWriteBlocksRemain;
    to[6] = sdcard_isInserted() && sdcard_isFunctional();
}
void bf_sd_info(sdcardMetadata_t *to) { *to = sdcard.metadata; }
