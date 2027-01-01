// SPDX-License-Identifier: GPL-3.0-or-later
// Umgebung der STM32F4-Treiber auf dem PC: Uhr, Konfiguration, Merkmale
#include <string.h>
#include "platform.h"
#include "build/debug.h"
#include "common/color.h"
#include "common/filter.h"
#include "common/utils.h"
#include "config/feature.h"
#include "drivers/dma.h"
#include "drivers/dma_reqmap.h"
#include "drivers/dshot.h"
#include "drivers/dshot_command.h"
#include "drivers/io.h"
#include "drivers/motor.h"
#include "drivers/light_ws2811strip.h"
#include "drivers/motor_impl.h"
#include "drivers/pwm_output.h"
#include "drivers/resource.h"
#include "drivers/servo_impl.h"
#include "drivers/timer.h"
#include "platform/dma.h"
#include "platform/timer.h"
#include "platform/light_ws2811strip_stm32.h"
#include "fc/rc_controls.h"
#include "pg/motor.h"
#include "pg/pg.h"
#include "pg/pg_ids.h"
#include "pg/timerio.h"
#include "pg/timerup.h"

SCB_Type bf_scb = { .AIRCR = 0x05FA0500 }; // NVIC_PRIORITYGROUP_2
DWT_Type bf_dwt;
CoreDebug_Type bf_core_debug;
NVIC_Type bf_nvic;
SysTick_Type bf_systick;
uint32_t SystemCoreClock;
uint32_t bf_time, bf_step; // jeder Aufruf von micros() rückt um bf_step weiter
void (*bf_hook)(uint32_t); // danach mit der neuen Zeit aufgerufen
uint32_t bf_features;
int16_t debug[DEBUG16_VALUE_COUNT];
uint8_t debugMode;

timeUs_t micros(void)
{
    if (bf_step) {
        bf_time += bf_step;
        if (bf_hook) bf_hook(bf_time);
    }
    return bf_time;
}
timeMs_t millis(void) { return bf_time / 1000; }
uint32_t getCycleCounter(void) { return bf_time; }
void delayMicroseconds(timeUs_t us) { bf_time += us; }
bool featureIsEnabled(const uint32_t mask) { return bf_features & mask; }
uint16_t getBatteryVoltage(void) { return 0; }
void dbgPinHi(int i) { UNUSED(i); }
void dbgPinLo(int i) { UNUSED(i); }
int tfp_sprintf(char *s, const char *fmt, ...) { *s = 0; return 0; }
void schedulerIgnoreTaskStateTime(void) {}
// Rechnungen, die hier niemand braucht
float pt1FilterGain(float f, float dt) { return 1; }
void pt1FilterInit(pt1Filter_t *f, float k) {}
float pt1FilterApply(pt1Filter_t *f, float v) { return v; }

uint32_t fnv_update(uint32_t hash, const void *data, uint32_t length) { return hash; }
PG_REGISTER(flight3DConfig_t, flight3DConfig, PG_MOTOR_3D_CONFIG, 0);

// Gruppe aus der Konfiguration des Tests; `size` prüft den Aufbau. 0: in Ordnung
int bf_config_write(unsigned pgn, const uint8_t *data, unsigned size)
{
    const pgRegistry_t *reg = pgFind(pgn);
    if (!reg) return 1;
    if ((unsigned)(reg->size & PGR_SIZE_MASK) != size) return 2;
    memcpy(reg->address, data, size);
    return 0;
}

// Zuordnung nach timerIOConfig: Timernummer << 24 | Kanal << 16 | Ausgabe << 8 | AF, 0: keine
uint32_t bf_timer(unsigned tag)
{
    const timerHardware_t *t = timerGetConfiguredByTag(tag);
    return t ? timerGetTIMNumber(t) << 24 | t->channel << 16 | t->output << 8 | t->alternateFunction : 0;
}
uint32_t bf_timer_clock(unsigned tag)
{
    const timerHardware_t *t = timerGetConfiguredByTag(tag);
    return t ? timerClock(t) : 0;
}

// Verdrahtung am Boardstart: C ruft vorher IOInitGlobal und timerInit
void bf_start(void)
{
    IOInitGlobal();
    timerInit();
}
void bf_claim_dma(unsigned controller, unsigned stream) { dmaAllocate((controller - 1) * 8 + stream + 1, OWNER_ADC, 0); }
bool bf_claim_timer(unsigned tag) { return timerAllocate(tag, OWNER_LED_STRIP, 0) != NULL; }
void bf_motor_init(unsigned count)
{
    float unused[5];
    motorInitEndpoints(motorConfig(), 1, &unused[0], &unused[1], &unused[2], &unused[3], &unused[4]);
    motorDevInit(count);
}

// Zuletzt gelesener Rohwert der Drehzahlmeldung, Zahl der gelesenen und der ungültigen Pakete
void bf_telemetry(unsigned motor, uint32_t *out)
{
    out[0] = dshotTelemetryState.motorState[motor].rawValue;
    out[1] = dshotTelemetryState.readCount;
    out[2] = dshotTelemetryState.invalidPacketCount;
}
// Strom des ganzen Timers für den Burst: Controller << 8 | Strom << 4 | Kanal, 0: keiner
uint32_t bf_timer_up(unsigned tag)
{
    const timerHardware_t *t = timerGetConfiguredByTag(tag);
    if (!t || !t->dmaTimUPRef) return 0;
    const int id = dmaGetIdentifier(t->dmaTimUPRef) - 1;
    return (id / 8 + 1) << 8 | (id % 8) << 4 | t->dmaTimUPChannel >> 25;
}
// Strom des Kanals nach timerIOConfig, Aufbau wie oben
uint32_t bf_timer_dma(unsigned tag)
{
    const dmaChannelSpec_t *d = dmaGetChannelSpecByTimer(timerGetConfiguredByTag(tag));
    if (!d) return 0;
    const int id = dmaGetIdentifier(d->ref) - 1;
    return (id / 8 + 1) << 8 | (id % 8) << 4 | d->channel >> 25;
}

// LED-Streifen: Länge des Puffers in Wörtern
unsigned bf_led_size(void) { return WS2811_DMA_BUFFER_SIZE; }
void bf_led_color(unsigned index, uint8_t r, uint8_t g, uint8_t b)
{
    const rgbColor24bpp_t c = { .rgb = { .r = r, .g = g, .b = b } };
    ws2811LedStripUpdateTransferBuffer(&c, index);
}
void bf_servo_init(const uint8_t *tags, unsigned center, unsigned rate)
{
    servoDevConfig_t c = { .servoCenterPulse = center, .servoPwmRate = rate };
    memcpy(c.ioTags, tags, sizeof(c.ioTags));
    servoDevInit(&c);
}
STATIC_ASSERT(MAX_SUPPORTED_SERVOS == 8, servos);

#define H(d, s) case d * 8 + s: DMA ## d ## _Stream ## s ## _IRQHandler(); break;
#define P(d, s) void DMA ## d ## _Stream ## s ## _IRQHandler(void);
#define EACH(X) X(1,0) X(1,1) X(1,2) X(1,3) X(1,4) X(1,5) X(1,6) X(1,7) X(2,0) X(2,1) X(2,2) X(2,3) X(2,4) X(2,5) X(2,6) X(2,7)
EACH(P)
void bf_irq(unsigned controller, unsigned stream)
{
    switch (controller * 8 + stream) { EACH(H) }
}
