#!/bin/sh
# Erzeugt contracts/golden/scheduler-{0..4}.txt aus dem C-Original. Änderungen am Original:
# F-002 (Division durch null), F-012 (Streuung in float statt int32), DEBUG_SET schreibt immer nach debug_all,
# und die Auslastung wird auch im Simulator gerechnet (dort setzt das Original sie auf 0, auf dem F405 nicht).
set -e
S=$(cd "$(dirname "$0")/../.." && pwd); R=$S/../ref/betaflight; T=$(mktemp -d)
# Der Grenzwert TASK_EXEC_TIME_CLAMP_US gilt nur in SITL (100); auf dem F405 ist er 0 = aus.
sed -e '/#include "scheduler.h"/a #undef TASK_EXEC_TIME_CLAMP_US\n#define TASK_EXEC_TIME_CLAMP_US 0' -e 's#lateTaskCount / taskCount;#lateTaskCount / (taskCount ? taskCount : 1);#' \
  -e 's#deviationCycles \* deviationCycles#(float)deviationCycles * (float)deviationCycles#' -e 's/#if ENABLE_SIMULATOR/#if 0/' \
  -e '/#include "scheduler.h"/a #undef DEBUG_SET\nextern int32_t debug_all[4][8];\n#define DBG_DEBUG_SCHEDULER 0\n#define DBG_DEBUG_SCHEDULER_DETERMINISM 1\n#define DBG_DEBUG_TIMING_ACCURACY 2\n#define DBG_DEBUG_TASK 3\n#define DEBUG_SET(m, i, v) (debug_all[DBG_##m][i] = (v))' "$R/src/main/scheduler/scheduler.c" > "$T/scheduler.c"
# SITL schaltet das OSD ab, der F405 hat es: geänderte target.h vor dem Original suchen.
sed 's/^#undef USE_OSD$/#define USE_OSD/' "$R/src/platform/SIMULATOR/target/SITL/target.h" > "$T/target.h"
gcc -std=gnu17 -O2 -ffp-contract=off -DUSE_LATE_TASK_STATISTICS -DSIMULATOR_BUILD -DSITL \
  '-DTARGET_BOARD_IDENTIFIER="SITL"' '-D__TARGET__="SITL"' -DTARGET_FLASH_SIZE=2048 -DFLASH_SIZE=2048 -DHSE_VALUE=8000000 -DFC_VERSION_PATCH_LEVEL=2 \
  -I"$T" -I"$R/src/main" -I"$R/src/main/scheduler" -I"$R/src/main/target" -I"$R/src/platform/SIMULATOR/target/SITL" \
  -I"$R/src/platform/SIMULATOR/include" -I"$R/src/platform/SIMULATOR" -I"$R/src/platform/common" \
  "$S/oracle/scheduler/driver.c" "$T/scheduler.c" -o "$T/drv" -lm
for i in 0 1 2 3 4; do "$T/drv" $i > "$S/contracts/golden/scheduler-$i.txt"; done
