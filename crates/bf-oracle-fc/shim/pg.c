// SPDX-License-Identifier: GPL-3.0-or-later
// pg.c unverändert, dazu vom Test vorgegebene Standardwerte. Kein portierter Code.
#define pgResetAll bf_pgResetAll_original
#include "pg/pg.c"
#undef pgResetAll

static uint8_t bf_defaults[8192];
static const pgRegistry_t *bf_defaultReg[128];
static uint16_t bf_defaultAt[128];
static int bf_defaultCount, bf_defaultUsed;

// Standardwerte des Boards statt derer des Simulators, wirkt bei jedem Zurücksetzen (auch in `diff`).
bool bf_pg_default(uint16_t pgn, const uint8_t *data, uint32_t len)
{
    const pgRegistry_t *reg = pgFind(pgn);
    if (!reg || pgSize(reg) != len || bf_defaultCount == 128 || bf_defaultUsed + len > sizeof(bf_defaults)) return false;
    memcpy(&bf_defaults[bf_defaultUsed], data, len);
    bf_defaultReg[bf_defaultCount] = reg;
    bf_defaultAt[bf_defaultCount++] = bf_defaultUsed;
    bf_defaultUsed += len;
    return true;
}
void pgResetAll(void)
{
    bf_pgResetAll_original();
    for (int i = 0; i < bf_defaultCount; i++) {
        memcpy(bf_defaultReg[i]->address, &bf_defaults[bf_defaultAt[i]], pgSize(bf_defaultReg[i]));
    }
}
