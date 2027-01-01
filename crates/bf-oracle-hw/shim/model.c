// SPDX-License-Identifier: GPL-3.0-or-later
// Modell der STM32F4-Peripherie von 0x40000000 bis 0x4007FFFF. Der Speicher hält die Register, `bf_model_write` ergänzt
// die Nebenwirkungen eines Schreibzugriffs und protokolliert ihn. Der C-Code schreibt auf echte Adressen: Der Bereich ist
// nur lesbar, ein Schreibzugriff löst SIGSEGV aus, der Befehl läuft dann einzeln und das Modell sieht das Ergebnis.
#define _GNU_SOURCE
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <sys/mman.h>
#include <ucontext.h>

#define BASE 0x40000000u
#define SPAN 0x80000u
#define LOG 16384

typedef struct { uint32_t addr, value; } bf_write_t;
typedef struct {
    uint32_t *mem;            // SPAN Bytes
    uint32_t logged, faults;  // Zahl der Einträge
    bf_write_t log[LOG];
    bf_write_t fault[64];     // Regelverstösse: Adresse und Wert
    uint32_t count[16];       // zuletzt geschriebenes NDTR, der Strom lädt es beim Einschalten selbst nach
} bf_model_t;

static uint32_t *reg(bf_model_t *m, uint32_t addr) { return &m->mem[(addr - BASE) / 4]; }

static void fault(bf_model_t *m, uint32_t addr, uint32_t value)
{
    if (m->faults < 64) m->fault[m->faults++] = (bf_write_t){ addr, value };
}

static const uint8_t shifts[4] = { 0, 6, 16, 22 };

// `old`: Wort vor, `value`: Wort nach dem Schreiben, wie es im Speicher stünde
void bf_model_write(bf_model_t *m, uint32_t addr, uint32_t old, uint32_t value)
{
    addr &= ~3u;
    if (addr < BASE || addr >= BASE + SPAN) return;
    if (m->logged < LOG) m->log[m->logged++] = (bf_write_t){ addr, value };
    *reg(m, addr) = value;
    const uint32_t block = addr & ~0x3FFu, off = addr & 0x3FFu;
    if (block == 0x40026000u || block == 0x40026400u) {
        if (off < 8) {
            *reg(m, addr) = old; // LISR, HISR sind nur lesbar
        } else if (off < 16) {
            *reg(m, addr - 8) &= ~value;
            *reg(m, addr) = 0;
        } else {
            const unsigned stream = (off - 16) / 24, r = (off - 16) % 24;
            const uint32_t cr_addr = addr - r, isr = block + (stream / 4) * 4, shift = shifts[stream & 3];
            uint32_t *count = &m->count[(block == 0x40026400u ? 8 : 0) + stream];
            if (r == 0) {
                if ((value & 1) && !(old & 1) && !*reg(m, cr_addr + 4)) *reg(m, cr_addr + 4) = *count;
                if ((value & 1) && !(old & 1) && (*reg(m, isr) >> shift & 0x3D)) fault(m, addr, value); // alte Merker stehen noch
                if ((value & old & 1) && ((value ^ old) & 0x0FFFFFE0)) fault(m, addr, value);           // Umbau im Lauf
                if ((old & 1) && !(value & 1) && *reg(m, cr_addr + 4)) *reg(m, isr) |= 0x20u << shift;  // vorzeitig beendet
            } else if ((*reg(m, cr_addr) & 1) && value != old) {
                fault(m, addr, value);
                *reg(m, addr) = old;
            } else if (r == 4) {
                *count = value;
            }
        }
    } else if (addr >= 0x40020000u && addr < 0x40022400u && off == 0x18) {
        uint32_t *odr = reg(m, block + 0x14);
        *odr = (*odr & ~(value >> 16)) | (value & 0xFFFF);
        *reg(m, addr) = 0;
    } else if (addr < 0x40015000u && off == 0x14) { // EGR eines Timers
        if ((value & 1) && (block < 0x40001800u || block >= 0x40010000u)) *reg(m, block + 0x24) = 0;
        *reg(m, addr) = 0;
    }
}

// Ein Strom überträgt alles, was NDTR verlangt, und meldet TCIF (und HTIF). Rückgabe: Zahl der Einträge, 0 wenn er nicht läuft.
uint32_t bf_model_complete(bf_model_t *m, unsigned controller, unsigned stream)
{
    const uint32_t block = controller == 1 ? 0x40026000u : 0x40026400u;
    uint32_t *s = reg(m, block + 16 + stream * 24);
    if (!(s[0] & 1)) return 0;
    const uint32_t n = s[1];
    s[1] = 0;
    s[0] &= ~1u;
    *reg(m, block + (stream / 4) * 4) |= 0x30u << shifts[stream & 3];
    return n;
}

// `n` Werte sind aus der Peripherie eingetroffen. 1: Der Strom ist damit fertig und meldet sich.
int bf_model_received(bf_model_t *m, unsigned controller, unsigned stream, uint32_t n)
{
    const uint32_t block = controller == 1 ? 0x40026000u : 0x40026400u;
    uint32_t *s = reg(m, block + 16 + stream * 24);
    if (n >= s[1]) {
        bf_model_complete(m, controller, stream);
        return 1;
    }
    s[1] -= n;
    return 0;
}

static bf_model_t *active;
static uint32_t trap_addr, trap_old;
static struct sigaction old_segv, old_trap;

static void on_segv(int sig, siginfo_t *info, void *ctx)
{
    const uintptr_t a = (uintptr_t)info->si_addr;
    if (!active || a < BASE || a >= BASE + SPAN) { // nicht unserer: alter Handler, der Befehl läuft gleich nochmals
        sigaction(SIGSEGV, &old_segv, NULL);
        return;
    }
    trap_addr = (uint32_t)a & ~3u;
    mprotect((void *)(uintptr_t)BASE, SPAN, PROT_READ | PROT_WRITE);
    trap_old = *reg(active, trap_addr);
    ((ucontext_t *)ctx)->uc_mcontext.gregs[REG_EFL] |= 0x100;
}

static void on_trap(int sig, siginfo_t *info, void *ctx)
{
    ((ucontext_t *)ctx)->uc_mcontext.gregs[REG_EFL] &= ~0x100ll;
    bf_model_write(active, trap_addr, trap_old, *reg(active, trap_addr));
    mprotect((void *)(uintptr_t)BASE, SPAN, PROT_READ);
}

// Richtet den Bereich an der echten Adresse ein. 0: in Ordnung
int bf_map(bf_model_t *m)
{
    void *p = mmap((void *)(uintptr_t)BASE, SPAN, PROT_READ | PROT_WRITE,
                   MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE, -1, 0);
    if (p != (void *)(uintptr_t)BASE) return 1;
    m->mem = p;
    active = m;
    struct sigaction sa = { .sa_sigaction = on_segv, .sa_flags = SA_SIGINFO | SA_ONSTACK };
    sigaction(SIGSEGV, &sa, &old_segv);
    sa.sa_sigaction = on_trap;
    sigaction(SIGTRAP, &sa, &old_trap);
    return 0;
}

// Ab jetzt sieht das Modell jeden Schreibzugriff
int bf_protect(int on) { return mprotect((void *)(uintptr_t)BASE, SPAN, on ? PROT_READ : PROT_READ | PROT_WRITE); }

void bf_unmap(void)
{
    active = 0;
    munmap((void *)(uintptr_t)BASE, SPAN);
    sigaction(SIGSEGV, &old_segv, NULL);
    sigaction(SIGTRAP, &old_trap, NULL);
}
