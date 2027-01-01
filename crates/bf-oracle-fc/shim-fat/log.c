// SPDX-License-Identifier: GPL-3.0-or-later
// Flugschreiber des C-Originals mit der Speicherkarte als Ziel, über fat.c. Kein portierter Code.
#include "blackbox/blackbox_io.c"

blackboxConfig_t blackboxConfig_System = { .device = BLACKBOX_DEVICE_SDCARD };

// Der Zweig für die serielle Schnittstelle wird nie benutzt
uint8_t debugMode;
int16_t debug[DEBUG16_VALUE_COUNT];
uint32_t targetPidLooptime;
const uint32_t baudRates[BAUD_COUNT];
bool sdcard_isInserted(void) { return true; }
bool sdcard_isFunctional(void) { return true; }
#define NEVER { __builtin_trap(); }
timeMs_t millis(void) { return 0; } // nur für DEBUG_BB_OUTPUT
uint32_t serialTxBytesFree(const serialPort_t *p) { UNUSED(p); NEVER }
void serialWrite(serialPort_t *p, uint8_t c) { UNUSED(p); UNUSED(c); NEVER }
void serialPrint(serialPort_t *p, const char *s) { UNUSED(p); UNUSED(s); NEVER }
bool isSerialTransmitBufferEmpty(const serialPort_t *p) { UNUSED(p); NEVER }
void closeSerialPort(serialPort_t *p) { UNUSED(p); NEVER }
void mspSerialAllocatePorts(void) NEVER
void mspSerialReleasePortIfAllocated(serialPort_t *p) { UNUSED(p); }
serialPort_t *findSharedSerialPort(uint16_t mask, serialPortFunction_e f) { UNUSED(mask); UNUSED(f); return NULL; }
serialPort_t *openSerialPort(serialPortIdentifier_e id, serialPortFunction_e f, serialReceiveCallbackPtr cb, void *d, uint32_t baud, portMode_e m, portOptions_e o)
{
    UNUSED(id); UNUSED(f); UNUSED(cb); UNUSED(d); UNUSED(baud); UNUSED(m); UNUSED(o);
    NEVER
}
portSharing_e determinePortSharing(serialPortIdentifier_e id, serialPortFunction_e f) { UNUSED(id); UNUSED(f); NEVER }
