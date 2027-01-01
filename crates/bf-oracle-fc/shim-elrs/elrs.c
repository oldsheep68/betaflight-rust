// SPDX-License-Identifier: GPL-3.0-or-later
// Umgebung für rx/expresslrs*.c und drivers/rx/rx_sx1280.c: Uhr, Timer, Pins, SPI und die Ziele der Messwerte.
// Alles, was der C-Code nach aussen tut, steht der Reihe nach in bf_log. Kein portierter Code.
#include <string.h>
#include "platform.h"
#include "build/debug.h"
#include "config/feature.h"
#include "drivers/bus_spi.h"
#include "drivers/exti.h"
#include "drivers/io.h"
#include "drivers/timer.h"
#include "drivers/rx/rx_spi.h"
#include "drivers/rx/rx_sx1280.h"
#include "fc/init.h"
#include "fc/runtime_config.h"
#include "pg/rx_spi.h"
#include "pg/rx_spi_expresslrs.h"
#include "rx/rx.h"
#include "rx/rx_spi.h"
#include "rx/expresslrs.h"
#include "rx/expresslrs_common.h"
#include "rx/expresslrs_impl.h"
#include "rx/rx_spi_common.h"
#include "telemetry/crsf.h"
#include "telemetry/telemetry.h"

// ---- Aufzeichnung: Art, Länge, Bytes ----
uint8_t bf_log[1 << 16];
uint32_t bf_log_len;
static void put(char kind, const void *data, uint32_t len)
{
    if (bf_log_len + 2 + len > sizeof(bf_log)) return;
    bf_log[bf_log_len++] = kind;
    bf_log[bf_log_len++] = len;
    if (len) memcpy(bf_log + bf_log_len, data, len);
    bf_log_len += len;
}
static void put32(char kind, uint32_t v) { put(kind, &v, 4); }

// ---- Konfiguration und Zustand der Umgebung ----
rxSpiConfig_t rxSpiConfig_System;
rxExpressLrsSpiConfig_t rxExpressLrsSpiConfig_System;
uint32_t bf_features;
uint32_t bf_sensors = 0xFFFFFFFF;
uint32_t bf_disabled_sensors;
bool bf_voltage = true, bf_current = true;
uint8_t systemState = SYSTEM_STATE_READY;
rssiSource_e rssiSource;
linkQualitySource_e linkQualitySource;
int16_t debug[DEBUG16_VALUE_COUNT];
uint8_t debugMode;

bool featureIsEnabled(const uint32_t mask) { return bf_features & mask; }
bool sensors(uint32_t mask) { return bf_sensors & mask; }
bool telemetryIsSensorEnabled(sensor_e sensor) { return ~bf_disabled_sensors & sensor; }
bool isBatteryVoltageConfigured(void) { return bf_voltage; }
bool isAmperageConfigured(void) { return bf_current; }

uint8_t atomic_BASEPRI;
void __NOP(void) {}
void dbgPinHi(int n) {}
void dbgPinLo(int n) {}

// ---- Uhr ----
uint32_t bf_us;
uint64_t bf_time(void) { return bf_us; }
uint32_t micros(void) { return bf_us; }
uint32_t microsISR(void) { return bf_us; }
uint32_t millis(void) { return bf_us / 1000; }
void delay(uint32_t ms) { put32('w', ms); bf_us += ms * 1000; }

// ---- Timer ----
static timerOvrHandlerRec_t *overflow;
void timerReconfigureTimeBase(const timerHardware_t *t, uint16_t period, uint32_t hz) { put32('B', hz); }
void timerSetPeriod(const timerHardware_t *t, uint32_t period) { put32('P', period); }
void timerSetCounter(const timerHardware_t *t, uint32_t n) { put32('C', n); }
void timerEnable(const timerHardware_t *t) { put('E', 0, 0); }
void timerDisable(const timerHardware_t *t) { put('D', 0, 0); }
void timerEnableInterrupt(const timerHardware_t *t) { put('I', 0, 0); }
void timerChannelOverflowHandlerInit(timerOvrHandlerRec_t *self, timerOvrHandlerCallback *fn) { self->fn = fn; }
void timerConfigUpdateCallback(const timerHardware_t *t, timerOvrHandlerRec_t *cb) { overflow = cb; }
void expressLrsTimerEnableIRQs(const timerHardware_t *t) {}
void bf_timer(void) { overflow->fn(overflow, 0); }

// ---- Pins: 1 Reset, 2 Busy, 3 DIO1, 4 Knopf, 5 LED, 6 CS ----
#define PIN(n) ((IO_t)(uintptr_t)(n))
bool bf_pin[8];
IO_t IOGetByTag(ioTag_t tag) { return PIN(tag); }
bool IORead(IO_t io) { return bf_pin[(uintptr_t)io & 7]; }
static void set(IO_t io, bool on)
{
    const uint8_t v[2] = { (uintptr_t)io & 7, on };
    bf_pin[v[0]] = on;
    if (v[0] != 6) put('o', v, 2);
}
void IOHi(IO_t io) { set(io, true); }
void IOLo(IO_t io) { set(io, false); }
void IOToggle(IO_t io) { set(io, !bf_pin[(uintptr_t)io & 7]); }
void IOInit(IO_t io, resourceOwner_e owner, uint8_t index) {}
void IOConfigGPIO(IO_t io, ioConfig_t cfg)
{
    if ((uintptr_t)io == 1) { const uint8_t v[2] = { 1, cfg == IOCFG_OUT_PP }; put('g', v, 2); }
}
void ioPreinitByTag(ioTag_t tag, uint8_t cfg, ioPreinitPinState_e s) {}

// ---- Flanken ----
static extiCallbackRec_t *handler[8];
static bool enabled[8];
void EXTIHandlerInit(extiCallbackRec_t *cb, extiHandlerCallback *fn) { cb->fn = fn; }
void EXTIConfig(IO_t io, extiCallbackRec_t *cb, int prio, ioConfig_t cfg, extiTrigger_t trigger) { handler[(uintptr_t)io & 7] = cb; }
void EXTIEnable(IO_t io)
{
    enabled[(uintptr_t)io & 7] = true;
    if ((uintptr_t)io == 3) put('L', 0, 0);
}
void EXTIDisable(IO_t io) { enabled[(uintptr_t)io & 7] = false; }
// Flanke am Pin; liefert, ob jemand darauf wartet
bool bf_edge(uint8_t pin)
{
    if (!enabled[pin] || !handler[pin]) return false;
    handler[pin]->fn(handler[pin]);
    return true;
}
bool bf_waits(uint8_t pin) { return enabled[pin]; }

// ---- SPI: Der Baustein antwortet über bf_chip ----
void (*bf_chip)(void *ctx, uint8_t *data, uint32_t len);
void *bf_chip_ctx;
static busDevice_t bus;
static busSegment_t *pending;
bool spiSetBusInstance(extDevice_t *dev, uint32_t device) { dev->bus = &bus; return true; }
void spiSetClkDivisor(const extDevice_t *dev, uint16_t d) {}
uint16_t spiCalculateDivider(uint32_t hz) { return 1; }
void spiSetClkPhasePolarity(const extDevice_t *dev, bool leading) {}
void spiDmaEnable(const extDevice_t *dev, bool on) {}
bool spiIsBusy(const extDevice_t *dev) { return pending; }
static void now(uint8_t *data, uint32_t len) { put('T', data, len); bf_chip(bf_chip_ctx, data, len); }
void spiReadWriteBuf(const extDevice_t *dev, uint8_t *tx, uint8_t *rx, int len)
{
    uint8_t b[64];
    memcpy(b, tx, len);
    now(b, len);
    if (rx) memcpy(rx, b, len);
}
uint8_t spiReadWrite(const extDevice_t *dev, uint8_t d) { now(&d, 1); return d; }
void spiWrite(const extDevice_t *dev, uint8_t d) { now(&d, 1); }
void spiWriteReg(const extDevice_t *dev, uint8_t reg, uint8_t d) { uint8_t b[2] = { reg, d }; now(b, 2); }
void spiWriteRegBuf(const extDevice_t *dev, uint8_t reg, uint8_t *d, uint32_t len) { uint8_t b[64] = { reg }; memcpy(b + 1, d, len); now(b, len + 1); }
uint8_t spiReadReg(const extDevice_t *dev, uint8_t reg) { uint8_t b[2] = { reg, 0 }; now(b, 2); return b[1]; }
void spiReadRegBuf(const extDevice_t *dev, uint8_t reg, uint8_t *d, uint8_t len) { uint8_t b[64] = { reg }; now(b, len + 1); memcpy(d, b + 1, len); }
// Ein Vorgang mit DMA: Bytes bis zum Ende der Auswahl zusammengefasst, ohne Sendedaten 0
void spiSequence(const extDevice_t *dev, busSegment_t *s)
{
    uint8_t b[64];
    uint32_t n = 0;
    for (busSegment_t *p = s; p->len; p++) {
        if (p->u.buffers.txData) memcpy(b + n, p->u.buffers.txData, p->len); else memset(b + n, 0, p->len);
        n += p->len;
    }
    put('S', b, n);
    pending = s;
}
bool bf_transferring(void) { return pending; }
void bf_transfer_done(void)
{
    busSegment_t *s = pending;
    uint8_t b[64];
    uint32_t n = 0;
    pending = NULL;
    for (busSegment_t *p = s; p->len; p++) {
        if (p->u.buffers.txData) memcpy(b + n, p->u.buffers.txData, p->len); else memset(b + n, 0, p->len);
        n += p->len;
    }
    bf_chip(bf_chip_ctx, b, n);
    n = 0;
    for (busSegment_t *p = s; p->len; p++) {
        if (p->u.buffers.rxData) memcpy(p->u.buffers.rxData, b + n, p->len);
        n += p->len;
        bus.curSegment = p;
        if (p->callback) p->callback((uintptr_t)rxSpiGetDevice());
    }
}

// ---- Messwerte und Speichern ----
void setRssi(uint16_t v, rssiSource_e s) { put32('r', v); }
void setRssiDirect(uint16_t v, rssiSource_e s) { put32('r', v); }
void setRssiDbm(int16_t v, rssiSource_e s) { put32('m', (int32_t)v); }
void setRssiDbmDirect(int16_t v, rssiSource_e s) { put32('m', (int32_t)v); }
void setRsnr(int16_t v) { put32('n', (int32_t)v); }
void setRsnrDirect(int16_t v) { put32('n', (int32_t)v); }
void setLinkQualityDirect(uint16_t v) { put32('q', v); }
void rxSetRfMode(uint8_t v) { put32('f', v); }
void rxSetUplinkTxPwrMw(uint16_t v) { put32('p', v); }
void saveConfigAndNotify(void) { put('s', 0, 0); }

// ---- Telemetrie: Rahmen und MSP kommen vom Test ----
uint8_t bf_frame[64];
uint8_t bf_frame_len;
uint8_t bf_msp_reply[64];
uint8_t bf_msp_reply_len;
int getCrsfFrame(uint8_t *frame, crsfFrameType_e type)
{
    const uint8_t t = type;
    put('t', &t, 1);
    memcpy(frame, bf_frame, bf_frame_len);
    if (bf_frame_len > 2) frame[2] = type;
    return bf_frame_len;
}
int getCrsfMspFrame(uint8_t *frame, uint8_t *payload, const uint8_t size) { memcpy(frame, payload, size); return size; }
bool bufferCrsfMspFrame(uint8_t *start, int len) { put('M', start, len); return true; }
bool handleCrsfMspFrameBuffer(mspResponseFnPtr reply) { if (bf_msp_reply_len) reply(bf_msp_reply, bf_msp_reply_len); return false; }

// ---- Einstieg ----
static rxRuntimeState_t runtime;
bool bf_start(bool telemetry)
{
    static rxSpiExtiConfig_t exti;
    bf_features = telemetry ? FEATURE_TELEMETRY | FEATURE_GPS : 0;
    rxSpiConfig_System.extiIoTag = 3;
    rxSpiConfig_System.csnTag = 6;
    rxExpressLrsSpiConfig_System.resetIoTag = 1;
    rxExpressLrsSpiConfig_System.busyIoTag = 2;
    rxSpiDeviceInit(rxSpiConfig());
    const bool ok = expressLrsSpiInit(rxSpiConfig(), &runtime, &exti);
    rxSpiExtiInit(exti.ioConfig, exti.trigger);
    return ok;
}
void rxSpiEnableExti(void) { rxSpiExtiInit(IOCFG_IPD, BETAFLIGHT_EXTI_TRIGGER_RISING); }
// Felder von `receiver`, Reihenfolge wie `RECEIVER` in src/elrs.rs
extern elrsReceiver_t receiver;
void bf_receiver(int32_t *v)
{
    const elrsReceiver_t *r = &receiver;
    const int32_t all[] = {
        r->currentFreq, r->nonceRX, r->modParams->index, r->rssi, r->snr, r->rssiFiltered, r->rsnrFiltered, r->uplinkLQ,
        r->alreadyFhss, r->alreadyTelemResp, r->lockRFmode, r->started, r->timerState, r->connectionState,
        r->rfModeCycleMultiplier, r->cycleIntervalMs, r->rfModeCycledAtMs, r->rateIndex, r->nextRateIndex, r->switchMode,
        r->gotConnectionMs, r->lastSyncPacketMs, r->lastValidPacketMs, r->configCheckedAtMs, r->configChanged,
        r->inBindingMode, r->initializeReceiverPending, r->statsUpdatedAtMs,
    };
    memcpy(v, all, sizeof(all));
}

#ifdef BF_NO_CHIP
// Nur das Funkprotokoll: Der Baustein ist durch seine Aufrufe ersetzt.
int8_t bf_rssi, bf_snr;
bool sx1280Init(IO_t reset, IO_t busy) { return true; }
void sx1280Config(const uint8_t bw, const uint8_t sfbt, const uint8_t cr, const uint32_t freq, const uint8_t preamble, const bool iq,
    const uint32_t sync, const uint16_t seed, const bool flrc)
{
    const uint8_t v[] = { bw, sfbt, cr, freq, freq >> 8, freq >> 16, freq >> 24, preamble, iq, sync, sync >> 8, sync >> 16, sync >> 24, seed, seed >> 8, flrc };
    put('c', v, sizeof(v));
}
void sx1280StartReceiving(void) { put('R', 0, 0); }
void sx1280ISR(void) {}
void sx1280HandleFromTock(void) { put('H', 0, 0); }
bool sx1280HandleFromTick(void) { put('h', 0, 0); return false; }
void sx1280GetLastPacketStats(int8_t *rssi, int8_t *snr) { *rssi = bf_rssi; *snr = bf_snr; }
void sx1280AdjustFrequency(int32_t *offset, const uint32_t freq) {}
void sx1280SetOutputPower(const int8_t power) { put('W', &power, 1); }
#endif
