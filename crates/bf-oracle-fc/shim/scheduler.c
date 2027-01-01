// SPDX-License-Identifier: GPL-3.0-or-later
// scheduler.c unverändert, dazu Zugriff auf den laufenden Task. Kein portierter Code.
#include "scheduler/scheduler.c"

// Einige Module setzen die Statistik des laufenden Tasks zurück (TASK_SELF).
void bf_current_task(task_t *task) { currentTask = task; }
