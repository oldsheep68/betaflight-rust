// SPDX-License-Identifier: GPL-3.0-or-later
// Plattformschicht für das C-Original ohne Threads, Netzwerk und echte Uhr. Kein portierter Code.
#include <setjmp.h>
#include <string.h>

#include "platform.h"

#include "build/debug.h"
#include "common/color.h"
#include "common/maths.h"
#include "config/config.h"
#include "config/config_streamer.h"
#include "config/config_streamer_impl.h"
#include "config/config_eeprom_impl.h"
#include "drivers/accgyro/accgyro_virtual.h"
#include "drivers/dma.h"
#include "drivers/dshot.h"
#include "drivers/io.h"
#include "drivers/light_ws2811strip.h"
#include "drivers/motor_impl.h"
#include "drivers/pwm_output.h"
#include "drivers/pwm_output_impl.h"
#include "drivers/serial.h"
#include "io/serial.h"
#include "drivers/servo_impl.h"
#include "drivers/system.h"
#include "drivers/time.h"
#include "fc/init.h"
#include "fc/rc_modes.h"
#include "pg/motor.h"
#include "pg/pg.h"
#include "pg/rx.h"
#include "rx/rx.h"
#include "scheduler/scheduler.h"
#include "sensors/acceleration.h"

uint8_t atomic_BASEPRI;
uint32_t SystemCoreClock = 1000000;
char _estack, _Min_Stack_Size;

// --- Uhr: läuft nur, wenn der Test oder delay() sie weiterstellt. 1 Takt = 1 us. ---
static uint64_t bf_now;
void bf_time_set(uint64_t us) { bf_now = us; }
uint64_t bf_time(void) { return bf_now; }
uint64_t micros64(void) { return bf_now; }
uint64_t millis64(void) { return bf_now / 1000; }
uint64_t micros64_real(void) { return bf_now; }
uint64_t millis64_real(void) { return bf_now / 1000; }
uint64_t nanos64_real(void) { return bf_now * 1000; }
uint32_t micros(void) { return (uint32_t)bf_now; }
uint32_t microsISR(void) { return (uint32_t)bf_now; }
uint32_t millis(void) { return (uint32_t)(bf_now / 1000); }
uint32_t getCycleCounter(void) { return (uint32_t)bf_now; }
int32_t clockCyclesToMicros(int32_t c) { return c; }
float clockCyclesToMicrosf(int32_t c) { return c; }
int32_t clockCyclesTo10thMicros(int32_t c) { return c * 10; }
int32_t clockCyclesTo100thMicros(int32_t c) { return c * 100; }
uint32_t clockMicrosToCycles(uint32_t us) { return us; }
void delayMicroseconds(uint32_t us) { bf_now += us; }
void delayMicroseconds_real(uint32_t us) { bf_now += us; }
void delay(uint32_t ms) { bf_now += (uint64_t)ms * 1000; }

// --- Neustart: kehrt zum Aufrufer von bf_call zurück. 1 = Neustart, 2 = Bootloader, 3 = failureMode. ---
static jmp_buf bf_jump;
static int bf_jumpActive;
int bf_call(void (*fn)(void))
{
    bf_jumpActive = 1;
    const int code = setjmp(bf_jump);
    if (code == 0) {
        fn();
    }
    bf_jumpActive = 0;
    return code;
}
static void bf_leave(int code) { if (bf_jumpActive) longjmp(bf_jump, code); }
void systemInit(void) {}
void systemReset(void) { bf_leave(1); }
void systemResetToBootloader(bootloaderRequestType_e t) { UNUSED(t); bf_leave(2); }
void failureMode(failureMode_e mode) { UNUSED(mode); bf_leave(3); }
void indicateFailure(failureMode_e mode, int n) { UNUSED(mode); UNUSED(n); }

// --- Konfigurationsspeicher im RAM ---
void configUnlock(void) {}
configStreamerResult_e configLock(void) { return CONFIG_RESULT_SUCCESS; }
bool loadEEPROMFromFile(void) { return true; }
configStreamerResult_e configWriteWord(uintptr_t address, config_streamer_buffer_type_t *buffer)
{
    if (address < (uintptr_t)eepromData || address + 4 > (uintptr_t)ARRAYEND(eepromData)) {
        return CONFIG_RESULT_FAILURE;
    }
    memcpy((void *)address, buffer, sizeof(*buffer));
    return CONFIG_RESULT_SUCCESS;
}

// --- Motoren: Der letzte Satz Werte bleibt liegen, wie ihn mixer.c geschrieben hat. ---
static float bf_motorValue[MAX_SUPPORTED_MOTORS];
static uint16_t bf_motorPacket[MAX_SUPPORTED_MOTORS];
static uint32_t bf_motorUpdates;
static bool bf_motorsOn;
static uint8_t bf_motorCount;
float *bf_motor_values(void) { return bf_motorValue; }
uint16_t *bf_motor_packets(void) { return bf_motorPacket; }
uint32_t bf_motor_updates(void) { return bf_motorUpdates; }

static bool mEnable(void) { bf_motorsOn = true; return true; }
static void mDisable(void) { bf_motorsOn = false; }
static bool mIsEnabled(unsigned i) { return bf_motorsOn && i < bf_motorCount; }
static void mWriteInt(uint8_t i, uint16_t v)
{
    if (i < MAX_SUPPORTED_MOTORS) {
        bf_motorValue[i] = v;
#ifdef USE_DSHOT
        dshotProtocolControl_t p = { .value = v, .requestTelemetry = false };
        bf_motorPacket[i] = prepareDshotPacket(&p);
#endif
    }
}
static void mWrite(uint8_t i, float v)
{
    mWriteInt(i, lrintf(v));
    if (i < MAX_SUPPORTED_MOTORS) bf_motorValue[i] = v;
}
static void mComplete(void) { bf_motorUpdates++; }
static void mShutdown(void) { memset(bf_motorValue, 0, sizeof(bf_motorValue)); }
static float pwmFromExternal(uint16_t v) { return v; }
static uint16_t pwmToExternal(float v) { return (uint16_t)v; }

static const motorVTable_t pwmVTable = {
    .postInit = motorPostInitNull, .convertExternalToMotor = pwmFromExternal, .convertMotorToExternal = pwmToExternal,
    .enable = mEnable, .disable = mDisable, .isMotorEnabled = mIsEnabled, .decodeTelemetry = motorDecodeTelemetryNull,
    .write = mWrite, .writeInt = mWriteInt, .updateComplete = mComplete, .shutdown = mShutdown,
};
bool motorPwmDevInit(motorDevice_t *device, const motorDevConfig_t *c, uint16_t idle)
{
    UNUSED(c); UNUSED(idle);
    device->vTable = &pwmVTable;
    bf_motorCount = device->count;
    return true;
}
#ifdef USE_DSHOT
bool useDshotTelemetry;
dshotTelemetryCycleCounters_t dshotDMAHandlerCycleCounters;
static const motorVTable_t dshotVTable = {
    .postInit = motorPostInitNull, .convertExternalToMotor = dshotConvertFromExternal,
    .convertMotorToExternal = dshotConvertToExternal,
    .enable = mEnable, .disable = mDisable, .isMotorEnabled = mIsEnabled, .decodeTelemetry = motorDecodeTelemetryNull,
    .write = mWrite, .writeInt = mWriteInt, .updateComplete = mComplete, .shutdown = mShutdown,
};
bool dshotPwmDevInit(motorDevice_t *device, const motorDevConfig_t *c)
{
    device->vTable = &dshotVTable;
    bf_motorCount = device->count;
    useDshotTelemetry = c->useDshotTelemetry;
    return true;
}
#endif

static float bf_servoValue[MAX_SUPPORTED_SERVOS];
float *bf_servo_values(void) { return bf_servoValue; }
void servoDevInit(const servoDevConfig_t *c) { UNUSED(c); }
void servoWrite(uint8_t i, float v) { if (i < MAX_SUPPORTED_SERVOS) bf_servoValue[i] = v; }

// --- Serielle Schnittstellen: Jeder UART ist ein Paar Ringpuffer, das der Test füllt und leert. ---
#define BF_PORTS 9
#define BF_RING 65536
typedef struct {
    serialPort_t port;
    uint8_t rx[BF_RING], tx[BF_RING];
    uint32_t rxHead, rxTail, txHead, txTail;
    bool open;
} bfPort_t;
static bfPort_t bf_port[BF_PORTS];

static void sWrite(serialPort_t *p, uint8_t c)
{
    bfPort_t *b = (bfPort_t *)p;
    b->tx[b->txHead++ % BF_RING] = c;
}
static uint32_t sRxWaiting(const serialPort_t *p)
{
    const bfPort_t *b = (const bfPort_t *)p;
    return b->rxHead - b->rxTail;
}
static uint32_t sTxFree(const serialPort_t *p) { UNUSED(p); return 1024; }
static uint8_t sRead(serialPort_t *p)
{
    bfPort_t *b = (bfPort_t *)p;
    return b->rxHead == b->rxTail ? 0 : b->rx[b->rxTail++ % BF_RING];
}
static void sBaud(serialPort_t *p, uint32_t baud) { p->baudRate = baud; }
static bool sTxEmpty(const serialPort_t *p) { UNUSED(p); return true; }
static void sMode(serialPort_t *p, portMode_e mode) { p->mode = mode; }
static const struct serialPortVTable sVTable = {
    .serialWrite = sWrite, .serialTotalRxWaiting = sRxWaiting, .serialTotalTxFree = sTxFree, .serialRead = sRead,
    .serialSetBaudRate = sBaud, .isSerialTransmitBufferEmpty = sTxEmpty, .setMode = sMode,
};
static serialPort_t *bf_open(int i, serialReceiveCallbackPtr cb, void *data, uint32_t baud, portMode_e mode, portOptions_e opt)
{
    if (i < 0 || i >= BF_PORTS) return NULL;
    bfPort_t *b = &bf_port[i];
    memset(b, 0, sizeof(*b));
    b->open = true;
    b->port.vTable = &sVTable;
    b->port.rxCallback = cb;
    b->port.rxCallbackData = data;
    b->port.baudRate = baud;
    b->port.mode = mode;
    b->port.options = opt;
    return &b->port;
}
serialPort_t *bf_serial_open_for_test(int i) { return bf_open(i, NULL, NULL, 115200, MODE_RXTX, SERIAL_NOT_INVERTED); }
struct serialPort_s;
serialPort_t *serTcpOpen(serialPortIdentifier_e id, serialReceiveCallbackPtr cb, void *data, uint32_t baud, portMode_e mode, portOptions_e opt)
{
    return bf_open(id - SERIAL_PORT_USART1, cb, data, baud, mode, opt);
}
serialPort_t *uartOpen(serialPortIdentifier_e id, serialReceiveCallbackPtr cb, void *data, uint32_t baud, portMode_e mode, portOptions_e opt)
{
    return bf_open(id - SERIAL_PORT_USART1, cb, data, baud, mode, opt);
}
// Ein empfangenes Byte: wie im Interrupt an den Empfänger melden, sonst in den Puffer.
bool bf_serial_rx(int i, uint8_t c)
{
    if (i < 0 || i >= BF_PORTS || !bf_port[i].open) return false;
    bfPort_t *b = &bf_port[i];
    if (b->port.rxCallback) {
        b->port.rxCallback(c, b->port.rxCallbackData);
    } else {
        b->rx[b->rxHead++ % BF_RING] = c;
    }
    return true;
}
uint32_t bf_serial_tx(int i, uint8_t *out, uint32_t max)
{
    if (i < 0 || i >= BF_PORTS) return 0;
    bfPort_t *b = &bf_port[i];
    uint32_t n = 0;
    while (n < max && b->txTail != b->txHead) out[n++] = b->tx[b->txTail++ % BF_RING];
    return n;
}
uint32_t bf_serial_info(int i, uint32_t *mode, uint32_t *options)
{
    if (i < 0 || i >= BF_PORTS || !bf_port[i].open) return 0;
    *mode = bf_port[i].port.mode;
    *options = bf_port[i].port.options;
    return bf_port[i].port.baudRate;
}

// --- Konfigurationsgruppen als Bytes, Aufbau wie auf dem F405 (-fshort-enums) ---
uint32_t bf_pg_size(uint16_t pgn)
{
    const pgRegistry_t *reg = pgFind(pgn);
    return reg ? pgSize(reg) : 0;
}
bool bf_pg_set(uint16_t pgn, const uint8_t *data, uint32_t len)
{
    const pgRegistry_t *reg = pgFind(pgn);
    if (!reg || pgSize(reg) != len) return false;
    memcpy(reg->address, data, len);
    return true;
}
bool bf_pg_get(uint16_t pgn, uint8_t *data, uint32_t len)
{
    const pgRegistry_t *reg = pgFind(pgn);
    if (!reg || pgSize(reg) != len) return false;
    memcpy(data, reg->address, len);
    return true;
}

// --- Tasks und Sensoren ---
extern task_t tasks[TASK_COUNT];
void bf_current_task(task_t *task);
// Ruft einen Task über seinen Namen aus `tasks` auf (Untername bei SYSTEM). false: unbekannt.
bool bf_task(const char *name)
{
    for (int i = 0; i < TASK_COUNT; i++) {
        const task_attribute_t *a = tasks[i].attribute;
        if (a && a->taskFunc && (strcmp(a->taskName, name) == 0 || (a->subTaskName && strcmp(a->subTaskName, name) == 0))) {
            bf_current_task(&tasks[i]);
            a->taskFunc(micros());
            return true;
        }
    }
    return false;
}
bool bf_rx_check(int32_t deltaUs)
{
    rxFrameCheck(micros(), deltaUs); // im Scheduler nach jedem Gyrotakt
    return rxUpdateCheck(micros(), deltaUs);
}
// Die Beschleunigung zählt wie beim ICM-42688P: 2048 je g. Nach accInit aufrufen.
void bf_acc_scale(void)
{
    acc.dev.acc_1G = 2048;
    acc.dev.acc_1G_rec = 1.0f / 2048;
}
void bf_sensors(const int16_t *g, const int16_t *a)
{
    virtualGyroSet(virtualGyroDev, g[0], g[1], g[2]);
    if (virtualAccDev) virtualAccSet(virtualAccDev, a[0], a[1], a[2]);
}
bool bf_active(int box) { return IS_RC_MODE_ACTIVE((boxId_e)box); }

// --- Übriges ---
void timerInit(void) {}
void IOInitGlobal(void) {}
void IOConfigGPIO(IO_t io, ioConfig_t cfg) { UNUSED(io); UNUSED(cfg); }
void IOHi(IO_t io) { UNUSED(io); }
void IOLo(IO_t io) { UNUSED(io); }
IO_t IOGetByTag(ioTag_t tag) { UNUSED(tag); return NULL; }
void EXTIInit(void) {}
void debugInit(void) {}
void unusedPinsInit(void) {}
bool usbCableIsInserted(void) { return false; }
bool usbCableIsActive(void) { return false; }
void uartPinConfigure(const serialPinConfig_t *c) { UNUSED(c); }
void spektrumBind(rxConfig_t *c) { UNUSED(c); }
bool IORead(IO_t io) { UNUSED(io); return false; }
dmaChannelDescriptor_t dmaDescriptors[1];
int dmaGetHandlerCount(void) { return 0; }
void audioSetupIO(void) {}
void audioGenerateWhiteNoise(void) {}
void audioPlayTone(uint8_t tone) { UNUSED(tone); }
void audioSilence(void) {}
void IOWrite(IO_t io, bool hi) { UNUSED(io); UNUSED(hi); }
void IOToggle(IO_t io) { UNUSED(io); }
void beeperPwmInit(const ioTag_t tag, uint16_t frequency) { UNUSED(tag); UNUSED(frequency); }
void pwmToggleBeeper(void) {}
void pwmWriteBeeper(bool on) { UNUSED(on); }
void ws2811LedStripInit(ioTag_t tag, ledStripFormatRGB_e f) { UNUSED(tag); UNUSED(f); }
#ifdef BF_FULL
static uint8_t bf_ledColor[64][3];
static uint32_t bf_ledFrames;
bool ws2811LedStripHardwareInit(void) { return true; }
void ws2811LedStripStartTransfer(void) { bf_ledFrames++; ws2811LedDataTransferInProgress = false; }
void ws2811LedStripUpdateTransferBuffer(const rgbColor24bpp_t *color, unsigned i)
{
    if (i < 64) {
        memcpy(bf_ledColor[i], color, 3); // r, g, b
    }
}
// Zuletzt gesendete Farben (r, g, b) und Zahl der Übertragungen
const uint8_t *bf_led_colors(void) { return &bf_ledColor[0][0]; }
uint32_t bf_led_frames(void) { return bf_ledFrames; }
#else
bool ws2811LedStripHardwareInit(void) { return false; }
void ws2811LedStripStartTransfer(void) {}
void ws2811LedStripUpdateTransferBuffer(const rgbColor24bpp_t *color, unsigned i) { UNUSED(color); UNUSED(i); }
#endif
int lockMainPID(void) { return 0; }

// --- Empfänger: Rahmenstatus und Rohkanäle ohne die Aufbereitung in rx.c ---
extern rxRuntimeState_t rxRuntimeState;
uint8_t bf_rx_status(void) { return rxRuntimeState.rcFrameStatusFn(&rxRuntimeState); }
bool bf_rx_process(void) { return rxRuntimeState.rcProcessFrameFn(&rxRuntimeState); }
uint8_t bf_rx_channels(void) { return rxRuntimeState.channelCount; }
float bf_rx_raw(uint8_t ch) { return rxRuntimeState.rcReadRawFn(&rxRuntimeState, ch); }
uint32_t bf_rx_frame_time(void) { return rxRuntimeState.lastRcFrameTimeUs; }

#ifdef BF_FULL
// --- Bildschirm: Zeichen und Attribute je Zelle, für OSD und CMS ---
#include "drivers/display.h"
#include "osd/osd.h"
#define BF_COLS 64
#define BF_ROWS 32
static uint8_t bf_cell[2][BF_ROWS][BF_COLS]; // [0] Zeichen, [1] Attribut
static uint32_t bf_draws;
static displayPort_t bf_screenPort;

// Antworten des Geräts, ein Bit je Frage: 0 Übertragung läuft, 1 nicht bereit, 2 heartbeat meldet Arbeit, 3 drawScreen nicht fertig
uint8_t bf_screen_answers;
// Aufrufe der Reihe nach: 'c' löschen, 'w' löschen und warten, 'b' Beginn, 'e' Ende, 'r' neu zeichnen, 'd' übertragen
char bf_screen_calls[256];
uint32_t bf_screen_call_count;
// µs, um die jeder Zugriff auf den Bildschirm die Uhr weiterstellt
uint32_t bf_screen_cost;
// Freier Platz im Ausgabepuffer; zählt nur mit, wenn bf_screen_counts gesetzt ist
uint32_t bf_screen_room = 1024;
bool bf_screen_counts;
static void dLog(char c)
{
    bf_now += bf_screen_cost;
    if (bf_screen_call_count < sizeof(bf_screen_calls)) bf_screen_calls[bf_screen_call_count++] = c;
}

static int dZero(displayPort_t *d) { UNUSED(d); return 0; }
static int dClear(displayPort_t *d, displayClearOption_e o)
{
    UNUSED(d);
    dLog(o == DISPLAY_CLEAR_WAIT ? 'w' : 'c');
    memset(bf_cell[0], ' ', sizeof(bf_cell[0]));
    memset(bf_cell[1], 0, sizeof(bf_cell[1]));
    return 0;
}
static bool dDraw(displayPort_t *d) { UNUSED(d); dLog('d'); bf_draws++; return bf_screen_answers >> 3 & 1; }
static int dSize(const displayPort_t *d) { return d->rows * d->cols; }
static int dSys(displayPort_t *d, uint8_t x, uint8_t y, displayPortSystemElement_e e) { UNUSED(d); UNUSED(x); UNUSED(y); UNUSED(e); return 0; }
static void dCell(displayPort_t *d, uint8_t x, uint8_t y, uint8_t attr, uint8_t c)
{
    if (x < d->cols && y < d->rows) {
        bf_cell[0][y][x] = c;
        bf_cell[1][y][x] = attr;
    }
}
static int dChar(displayPort_t *d, uint8_t x, uint8_t y, uint8_t attr, uint8_t c)
{
    bf_now += bf_screen_cost;
    dCell(d, x, y, attr, c);
    return 0;
}
static int dString(displayPort_t *d, uint8_t x, uint8_t y, uint8_t attr, const char *s)
{
    bf_now += bf_screen_cost;
    const int n = bf_screen_counts ? strlen(s) : 0;
    for (; *s && x < d->cols; s++, x++) {
        dCell(d, x, y, attr, (uint8_t)*s);
    }
    return n;
}
static bool dBusy(const displayPort_t *d) { UNUSED(d); return bf_screen_answers & 1; }
static int dHeartbeat(displayPort_t *d) { UNUSED(d); return bf_screen_answers >> 2 & 1; }
static void dBegin(displayPort_t *d, displayTransactionOption_e o) { UNUSED(d); UNUSED(o); dLog('b'); }
static void dCommit(displayPort_t *d) { UNUSED(d); dLog('e'); }
static bool dTrue(const displayPort_t *d) { UNUSED(d); return true; }
static void dRedraw(displayPort_t *d) { UNUSED(d); dLog('r'); }
static uint32_t dFree(const displayPort_t *d) { UNUSED(d); return bf_screen_room; }
static bool dReady(displayPort_t *d, bool rescan) { UNUSED(d); UNUSED(rescan); return !(bf_screen_answers >> 1 & 1); }

static uint8_t bf_background;
static bool dBackground(displayPort_t *d, displayPortBackground_e b) { UNUSED(d); bf_background = b; return true; }
// Zahl der Benutzer, dazu mal 256 die Art des Hintergrunds
uint32_t bf_screen_state(void) { extern displayPort_t *bf_screen_port(void); return bf_screen_port()->grabCount | bf_background << 8; }

static const displayPortVTable_t bf_screenVTable = {
    .grab = dZero, .release = dZero, .clearScreen = dClear, .drawScreen = dDraw, .screenSize = dSize, .writeSys = dSys,
    .writeString = dString, .writeChar = dChar, .isTransferInProgress = dBusy, .heartbeat = dHeartbeat, .redraw = dRedraw,
    .setBackgroundType = dBackground, .beginTransaction = dBegin, .commitTransaction = dCommit,
    .isSynced = dTrue, .txBytesFree = dFree, .checkReady = dReady,
};

// Meldet einen Bildschirm dieser Grösse an; danach zeichnet der C-Code hierhin.
void bf_screen_init(uint8_t cols, uint8_t rows)
{
    displayInit(&bf_screenPort, &bf_screenVTable, DISPLAYPORT_DEVICE_TYPE_MSP);
    bf_screenPort.cols = cols;
    bf_screenPort.rows = rows;
    dClear(&bf_screenPort, 0);
    osdInit(&bf_screenPort, OSD_DISPLAYPORT_DEVICE_MSP);
}
displayPort_t *bf_screen_port(void) { return &bf_screenPort; }
const uint8_t *bf_screen_cells(void) { return &bf_cell[0][0][0]; }
uint32_t bf_screen_draws(void) { return bf_draws; }
void bf_screen_clear(void) { dClear(&bf_screenPort, 0); }
#endif

#ifdef BF_FULL
// Speicher, der einen Neustart übersteht (Backup-Register); hier genügt der laufende Prozess.
#include "drivers/persistent.h"
static uint32_t bf_persistent[PERSISTENT_OBJECT_COUNT];
uint32_t persistentObjectRead(persistentObjectId_e id) { return bf_persistent[id]; }
void persistentObjectWrite(persistentObjectId_e id, uint32_t value) { bf_persistent[id] = value; }
#endif
