// Treibt den unveränderten C-Scheduler mit simulierter Zeit und schreibt den Ablauf nach stdout.
// Aufruf: drv 0..4. 0 bis 2 ohne Gyro-Interrupt, 3 und 4 mit (Kopplung und Messung der Gyro-Rate), 4 zusätzlich überlastet mit OSD.
// Zeitmodell: getCycleCounter() erhöht die Zeit bei jedem Aufruf um 17 Takte, micros() nicht. 168 Takte = 1 us.
#include <stdio.h>
#include <string.h>
#include "platform.h"
#include "scheduler/scheduler.h"
#include "sensors/gyro.h"
#include "build/debug.h"
#include "pg/scheduler.h"

static uint32_t cycles;
uint32_t getCycleCounter(void) { cycles += 17; return cycles; }
uint32_t micros(void) { return cycles / 168; }
uint32_t millis(void) { return micros() / 1000; }
uint32_t clockMicrosToCycles(uint32_t us) { return us * 168; }
int32_t clockCyclesTo10thMicros(int32_t c) { return 10 * c / 168; }
int32_t clockCyclesTo100thMicros(int32_t c) { return 100 * c / 168; }

int16_t debug[DEBUG16_VALUE_COUNT];
uint8_t debugMode;
int32_t debug_all[4][8]; // gen.sh leitet DEBUG_SET hierher um, unabhängig von debugMode
static int which;
static uint32_t rx_checks, rx_delta_sum, failsafe_ticks, pid_calls;
// Gyro-Interrupt Nr. n (ab 0) kommt bei Takt 5000 + n * period + (n % 5) * 7. In Ablauf 4 meldet er nur jeden achten Zeitpunkt (gyroShortPeriod).
static gyroDev_t gyroDev;
gyroDev_t *gyroActiveDev(void)
{
    if (which < 3) return &gyroDev; // gyroModeSPI = 0 = GYRO_EXTI_NO_INT
    const uint32_t period = which == 3 ? 20900 : 21130;
    uint32_t n = cycles < 5000 ? 0 : (cycles - 5000) / period;
    if (n > 0 && cycles < 5000 + n * period + (n % 5) * 7) n--;
    gyroDev.gyroModeSPI = GYRO_EXTI_INT;
    gyroDev.detectedEXTI = n + 1;
    gyroDev.gyroShortPeriod = which == 4 ? 1 : 0;
    if (which == 4) n &= ~7u;
    gyroDev.gyroSyncEXTI = 5000 + n * period + (n % 5) * 7;
    return &gyroDev;
}
bool gyroFilterReady(void) { return true; }
bool pidLoopReady(void) { return which < 3 || (pid_calls++ & 1) == 0; } // 3 und 4: nur jeder zweite Durchlauf
bool rxFrameCheck(timeUs_t t, timeDelta_t d) { (void)t; rx_checks++; rx_delta_sum += d; return false; }
void failsafeCheckDataFailurePeriod(void) { failsafe_ticks++; }
void failsafeUpdateState(void) {}
schedulerConfig_t schedulerConfig_System = { 25, 25, 10, 0 };

typedef struct { char id; int task; int period, prio, cost, jitter, event; } def_t;
static const def_t *defs; static int defCount;
static char trace[600000]; static int len; static unsigned runs[TASK_COUNT];
static task_attribute_t attrs[TASK_COUNT];
task_t tasks[TASK_COUNT];
task_t *getTask(unsigned i) { return &tasks[i]; }

static void run(const def_t *d, timeUs_t t)
{
    cycles += 168 * (d->cost + (runs[d->task] % 4) * d->jitter); // Laufzeit = cost + (Laufnummer mod 4) * jitter
    runs[d->task]++;
    if (len < (int)sizeof(trace) - 1) trace[len++] = d->id;
    if (d->id == 'S') taskSystemLoad(t);
}
#define F(N) static void f##N(timeUs_t t) { run(&defs[N], t); } \
             static bool c##N(timeUs_t t, timeDelta_t dt) { (void)t; if (which == 4) cycles += 350; return dt >= defs[N].event; }
F(0) F(1) F(2) F(3) F(4) F(5) F(6) F(7) F(8)
static void (*const fn[])(timeUs_t) = { f0, f1, f2, f3, f4, f5, f6, f7, f8 };
static bool (*const ck[])(timeUs_t, timeDelta_t) = { c0, c1, c2, c3, c4, c5, c6, c7, c8 };

int main(int argc, char **argv)
{
    static const def_t k8[] = { {'G',TASK_GYRO,125,-1,20,1,0}, {'F',TASK_FILTER,125,-1,10,0,0}, {'P',TASK_PID,125,-1,40,2,0},
        {'L',TASK_ACCEL,1000,3,30,1,0}, {'A',TASK_ATTITUDE,10000,3,25,0,0}, {'S',TASK_SYSTEM,100000,3,5,0,0}, {'R',TASK_RX,30000,4,15,3,4000}, {'E',TASK_SERIAL,10000,2,22,4,0} };
    static const def_t over[] = { {'G',TASK_GYRO,125,-1,30,1,0}, {'F',TASK_FILTER,125,-1,20,0,0}, {'P',TASK_PID,125,-1,55,3,0},
        {'L',TASK_ACCEL,1000,3,90,5,0}, {'A',TASK_ATTITUDE,2000,3,60,0,0}, {'S',TASK_SYSTEM,100000,3,5,0,0}, {'R',TASK_RX,30000,4,40,9,4000}, {'E',TASK_SERIAL,10000,2,300,0,0} };
    static const def_t k1[] = { {'G',TASK_GYRO,1000,-1,20,1,0}, {'F',TASK_FILTER,1000,-1,10,0,0}, {'P',TASK_PID,1000,-1,40,2,0},
        {'L',TASK_ACCEL,1000,3,30,1,0}, {'A',TASK_ATTITUDE,10000,3,25,0,0}, {'S',TASK_SYSTEM,100000,3,5,0,0}, {'R',TASK_RX,30000,4,15,3,4000}, {'E',TASK_SERIAL,10000,2,22,4,0} };
    static const def_t osd[] = { {'G',TASK_GYRO,125,-1,30,1,0}, {'F',TASK_FILTER,125,-1,20,0,0}, {'P',TASK_PID,125,-1,40,3,0},
        {'L',TASK_ACCEL,1000,3,20,5,0}, {'A',TASK_ATTITUDE,10000,3,25,0,0}, {'S',TASK_SYSTEM,100000,3,5,0,0}, {'R',TASK_RX,30000,4,60,9,4000}, {'E',TASK_SERIAL,10000,2,300,0,0}, {'O',TASK_OSD,83333,1,70,8,20000} };
    which = argc > 1 ? argv[1][0] - '0' : 0;
    const uint32_t dur = which < 3 ? 250000 : 7000000; // ab 3 lang genug für zwei Messungen der Gyro-Rate (je 25000 Interrupts)
    defs = which == 1 ? over : which == 2 ? k1 : which == 4 ? osd : k8; defCount = which == 4 ? 9 : 8;
    if (which == 3) schedulerConfig_System.debugTask = TASK_ACCEL;
    if (which == 4) { schedulerConfig_System.rxRelaxDeterminism = 2; schedulerConfig_System.osdRelaxDeterminism = 3; schedulerConfig_System.debugTask = TASK_RX; }
    static const task_attribute_t idle = { "-", NULL, NULL, NULL, 1000000, 1 };
    for (int i = 0; i < TASK_COUNT; i++) { memcpy(&attrs[i], &idle, sizeof(idle)); tasks[i].attribute = &attrs[i]; }
    for (int i = 0; i < defCount; i++) {
        const def_t *d = &defs[i];
        const task_attribute_t a = { "x", NULL, d->event ? ck[i] : NULL, fn[i], d->period, d->prio };
        memcpy(&attrs[d->task], &a, sizeof(a));
        printf("task %c id=%d period_us=%d prio=%d cost_us=%d jitter_us=%d event_after_us=%d\n", d->id, d->task, d->period, d->prio, d->cost, d->jitter, d->event);
    }
    printf("config rx_relax=%d osd_relax=%d debug_task=%d\n", schedulerConfig_System.rxRelaxDeterminism, schedulerConfig_System.osdRelaxDeterminism, schedulerConfig_System.debugTask);
    schedulerInit();
    for (int i = 0; i < defCount; i++) setTaskEnabled(defs[i].task, true);
    schedulerEnableGyro();
    while (cycles < 168 * dur) scheduler();
    // Ablauf in Blöcken zu 100; lange Abläufe nur bis Zeichen 2000, der Rest steckt in der Prüfsumme (FNV-1a über alle Zeichen).
    const int show = which < 3 ? len : 2000;
    for (int i = 0; i < show; i += 100) printf("trace %.*s\n", show - i < 100 ? show - i : 100, trace + i);
    uint32_t h = 2166136261u; for (int i = 0; i < len; i++) h = (h ^ (uint8_t)trace[i]) * 16777619u;
    printf("trace_len %d\ntrace_fnv1a %u\n", len, h);
    for (int i = 0; i < defCount; i++) printf("runs %c %u anticipated=%u late=%u max_us=%u total_us=%u states_max_us=%u age=%u\n", defs[i].id, runs[defs[i].task], tasks[defs[i].task].anticipatedExecutionTime,
        tasks[defs[i].task].lateCount, tasks[defs[i].task].maxExecutionTimeUs, tasks[defs[i].task].totalExecutionTimeUs, tasks[defs[i].task].maxStatesExecTimeUs, tasks[defs[i].task].taskAgePeriods);
    cfCheckFuncInfo_t cf; getCheckFuncInfo(&cf);
    printf("check max_us=%u total_us=%u avg_us=%u avg_delta_us=%u\n", cf.maxExecutionTimeUs, cf.totalExecutionTimeUs, cf.averageExecutionTimeUs, cf.averageDeltaTimeUs);
    printf("hooks rx_checks=%u rx_delta_sum=%u failsafe=%u late_percent=%u\n", rx_checks, rx_delta_sum, failsafe_ticks, getCpuPercentageLate());
    static const char *const names[] = { "scheduler", "determinism", "timing", "task" };
    for (int m = 0; m < 4; m++) { printf("debug %s", names[m]); for (int i = 0; i < 8; i++) printf(" %d", (int)debug_all[m][i]); printf("\n"); }
    printf("load %u\nend_cycles %u\n", getAverageSystemLoadPercent(), cycles);
}
