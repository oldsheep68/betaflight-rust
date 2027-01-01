// SPDX-License-Identifier: GPL-3.0-or-later
// Uhr, Reglerleitung und serielle Schnittstelle für die C-Seite: reicht alles an die Simulation in Rust weiter
// (src/esc4way.rs).
#include "platform.h"
#include "drivers/io.h"
#include "drivers/light_led.h"
#include "drivers/motor.h"
#include "drivers/serial.h"
#include "drivers/time.h"
#include "io/beeper.h"
#include "io/serial_4way.h"

typedef struct {
    uint32_t (*micros)(void *ctx);
    uint32_t (*millis)(void *ctx);
    void (*delayUs)(void *ctx, uint32_t us);
    bool (*isHigh)(void *ctx, uint8_t esc);
    void (*set)(void *ctx, uint8_t esc, bool high);
    void (*setOutput)(void *ctx, uint8_t esc, bool output);
    void (*led)(void *ctx, bool on);
    uint32_t (*available)(void *ctx);
    uint8_t (*read)(void *ctx);
    void (*write)(void *ctx, uint8_t b);
} bfOps_t;

static bfOps_t ops;
static void *ctx;
static unsigned motors;
static bool released;
// Vor und nach dem eigentlichen Ablauf stellt C nur die Pins um; das gehört nicht zum Vergleich.
static bool quiet;
static serialPort_t port;

// Motor n hat den Pin n + 1
static uint8_t esc(IO_t io) { return (uint8_t)((uintptr_t)io - 1); }

uint32_t micros(void) { return ops.micros(ctx); }
uint32_t millis(void) { return ops.millis(ctx); }
void delayMicroseconds(uint32_t us) { ops.delayUs(ctx, us); }
bool IORead(IO_t io) { return ops.isHigh(ctx, esc(io)); }
static void set(IO_t io, bool high)
{
    if (!quiet) {
        ops.set(ctx, esc(io), high);
    }
}
void IOHi(IO_t io) { set(io, true); }
void IOLo(IO_t io) { set(io, false); }
void IOConfigGPIO(IO_t io, ioConfig_t cfg)
{
    if (cfg == IOCFG_AF_PP) {
        quiet = true; // esc4wayRelease
    }
    if (!quiet) {
        ops.setOutput(ctx, esc(io), cfg == IOCFG_OUT_PP);
    }
}
void ledSet(int led, bool state)
{
    if (led == 0) {
        ops.led(ctx, state);
    }
}
bool motorIsMotorEnabled(unsigned i) { return i < motors; }
IO_t motorGetIo(unsigned i) { return (IO_t)(uintptr_t)(i + 1); }
void motorReleaseIo(unsigned i) { UNUSED(i); }
bool motorReinstateIo(unsigned i) { UNUSED(i); return true; }
void motorDisable(void) {}
void motorEnable(void) { released = true; }
void beeperSilence(void) {}
uint32_t serialRxBytesWaiting(const serialPort_t *p) { UNUSED(p); return ops.available(ctx); }
uint32_t serialTxBytesFree(const serialPort_t *p) { UNUSED(p); return 64; }
uint8_t serialRead(serialPort_t *p) { UNUSED(p); return ops.read(ctx); }
void serialWrite(serialPort_t *p, uint8_t b) { UNUSED(p); ops.write(ctx, b); }
void serialBeginWrite(serialPort_t *p) { UNUSED(p); }
void serialEndWrite(serialPort_t *p) { UNUSED(p); }

void bf_4way_begin(const bfOps_t *table, void *context, unsigned count)
{
    ops = *table;
    ctx = context;
    motors = count;
    released = false;
    quiet = true;
    esc4wayInit();
    quiet = false;
}

void bf_4way_ctx(void *context) { ctx = context; }

// Ein ganzer Ablauf bis zum Befehl „Verlassen"; Rückgabe: Motoren wieder freigegeben
bool bf_4way_run(void)
{
    esc4wayProcess(&port);
    return released;
}
