/* Why the deck last restarted, for the Web Remote's SETUP page (ruzina_reset_text).
 *
 * With the FLX4 on the FS port and the power on CN2 there is no serial log, so a restart
 * nobody asked for left no trace. IDF knows the kind of reset. A note in LP RAM, which
 * keeps its contents over every reset but a loss of power, adds what IDF does not keep: how
 * long the deck had run, which of its own restarts it was, and where a crash happened.
 *
 * A core stuck so hard that not even the watchdog's interrupt runs leaves no crash. For that
 * the chip itself keeps the address each core was at when the reset came, and each core's tick
 * notes its count and its task: the core with fewer ticks stopped first. */
#include <inttypes.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "esp_attr.h"
#include "esp_cpu.h"
#include "esp_freertos_hooks.h"
#include "esp_private/panic_internal.h"
#include "esp_rom_sys.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "soc/assist_debug_reg.h"
#include "soc/soc.h"
#include "riscv/rvruntime-frames.h"

#include "reset_note.h"

#define NOTE_MAGIC 0x525a4e32u
#define DETAIL_BYTES 48
#define TASK_WORDS 3

typedef struct {
    uint32_t magic;
    uint32_t resets;    /* since the power came on */
    uint32_t uptime_s;  /* at the last heartbeat */
    uint32_t planned;   /* ruzina_restart_t of the restart the firmware asked for */
    uint32_t crashed;   /* 1 once the panic handler wrote the fields below */
    uint32_t core, pc, ra, cause;
    char detail[DETAIL_BYTES];
    uint32_t ticks[2];              /* each core's ticks since start */
    uint32_t task[2][TASK_WORDS];   /* the name of the task its last tick interrupted */
} reset_note_t;

static RTC_NOINIT_ATTR reset_note_t note;
static char text[256] = "?";

static const char *kind_name(esp_reset_reason_t reason)
{
    switch (reason) {
        case ESP_RST_POWERON: return "POWER ON";
        case ESP_RST_BROWNOUT: return "POWER DIP (brownout)";
        case ESP_RST_PWR_GLITCH: return "POWER GLITCH";
        case ESP_RST_SW: return "RESTART";
        case ESP_RST_PANIC: return "CRASH";
        case ESP_RST_INT_WDT: return "INTERRUPT WATCHDOG";
        case ESP_RST_TASK_WDT: return "TASK WATCHDOG";
        case ESP_RST_WDT: return "WATCHDOG";
        case ESP_RST_CPU_LOCKUP: return "CPU LOCKUP";
        case ESP_RST_EXT: return "RESET PIN";
        default: return "OTHER";
    }
}

static const char *planned_name(uint32_t planned)
{
    switch (planned) {
        case RUZINA_RESTART_CONSOLE: return " by R on the serial console";
        case RUZINA_RESTART_STICK: return " for a stick put back";
        case RUZINA_RESTART_UPDATE: return " into new firmware";
        default: return "";
    }
}

/* Each core's tick, also with the flash cache off: internal RAM only, so the name is read
 * straight from the task's control block. */
extern void *volatile pxCurrentTCBs[];
static void IRAM_ATTR note_tick(void)
{
    const int core = esp_cpu_get_core_id();
    const uint8_t *tcb = pxCurrentTCBs[core];
    note.ticks[core]++;
    if (!tcb) return;
    const uint32_t *name = (const uint32_t *)(tcb + offsetof(StaticTask_t, ucDummy7));
    for (int i = 0; i < TASK_WORDS; i++) note.task[core][i] = name[i];
}
_Static_assert(offsetof(StaticTask_t, ucDummy7) % 4 == 0, "the task's name is read by words");
_Static_assert(configMAX_TASK_NAME_LEN >= TASK_WORDS * 4, "the task's name is shorter than its copy");

static void printable(char *s, size_t bytes)
{
    s[bytes - 1] = '\0';
    for (; *s; s++)
        if (*s < 0x20 || *s > 0x7e) *s = '?';
}

/* The addresses the cores were at when the reset came. IDF resets core 1 again as it starts
 * it, which may record a new address, so they are read just before: esp_cpu_unstall(1) is the
 * first thing it does there. */
static uint32_t stopped_pc[2];
static bool stopped_read;
void __real_esp_cpu_unstall(int core_id);
void IRAM_ATTR __wrap_esp_cpu_unstall(int core_id)
{
    if (!stopped_read) {
        stopped_pc[0] = REG_READ(ASSIST_DEBUG_CORE_0_RCD_PDEBUGPC_REG);
        stopped_pc[1] = REG_READ(ASSIST_DEBUG_CORE_1_RCD_PDEBUGPC_REG);
        stopped_read = true;
    }
    __real_esp_cpu_unstall(core_id);
}

/* First thing at start: turns the note of the run before into the text, and starts a new one. */
void ruzina_reset_note_start(void)
{
    const esp_reset_reason_t reason = esp_reset_reason();
    const bool kept = note.magic == NOTE_MAGIC && reason != ESP_RST_POWERON;
    int n = snprintf(text, sizeof(text), "%s", kind_name(reason));
    if (kept) {
        printable(note.detail, sizeof(note.detail));
        n += snprintf(text + n, sizeof(text) - n, "%s", planned_name(note.planned));
        n += snprintf(text + n, sizeof(text) - n, " after %" PRIu32 " s, no. %" PRIu32, note.uptime_s,
                      note.resets + 1);
        n += snprintf(text + n, sizeof(text) - n, ", rst %02x %02x", (unsigned)esp_rom_get_reset_reason(0),
                      (unsigned)esp_rom_get_reset_reason(1));
        for (int core = 0; core < 2; core++) {
            char *task = (char *)note.task[core];
            printable(task, sizeof(note.task[core]));
            n += snprintf(text + n, sizeof(text) - n, ", c%d %08" PRIx32 " %s %" PRIu32, core, stopped_pc[core], task,
                          note.ticks[core]);
        }
        if (note.crashed == 1)
            snprintf(text + n, sizeof(text) - n, ", core %" PRIu32 " pc %08" PRIx32 " ra %08" PRIx32 " cause %" PRIx32 " %s",
                     note.core, note.pc, note.ra, note.cause, note.detail);
    }
    const uint32_t resets = kept ? note.resets + 1 : 0;
    memset(&note, 0, sizeof(note));
    note.resets = resets;
    note.magic = NOTE_MAGIC;
    printf("reset_note=%s\n", text);
    /* The ROM turns the recording on; make sure of it. */
    REG_SET_BIT(ASSIST_DEBUG_CORE_0_RCD_EN_REG, ASSIST_DEBUG_CORE_0_RCD_RECORDEN | ASSIST_DEBUG_CORE_0_RCD_PDEBUGEN);
    REG_SET_BIT(ASSIST_DEBUG_CORE_1_RCD_EN_REG, ASSIST_DEBUG_CORE_1_RCD_RECORDEN | ASSIST_DEBUG_CORE_1_RCD_PDEBUGEN);
    for (int core = 0; core < 2; core++)
        if (esp_register_freertos_tick_hook_for_cpu(note_tick, core) != ESP_OK) printf("reset_note tick=NOT_REGISTERED\n");
}

/* Once a second, from the heartbeat. */
void ruzina_reset_note_alive(void)
{
    note.uptime_s = (uint32_t)(esp_timer_get_time() / 1000000);
}

void ruzina_restart(ruzina_restart_t why)
{
    note.planned = why;
    esp_restart();
}

const char *ruzina_reset_text(void) { return text; }

/* A crash or an interrupt watchdog: keeps where it was, then goes on as IDF does. Runs with
 * the flash cache possibly off, so from internal RAM, on what the panic handler has there. */
void __real_esp_panic_handler(panic_info_t *info);
void IRAM_ATTR __wrap_esp_panic_handler(panic_info_t *info)
{
    if (note.crashed != 1) {
        const RvExcFrame *frame = info->frame;
        note.core = (uint32_t)info->core;
        if (frame) {
            note.pc = (uint32_t)frame->mepc;
            note.ra = (uint32_t)frame->ra;
            note.cause = (uint32_t)frame->mcause;
        }
        const char *from = g_panic_abort ? g_panic_abort_details : info->reason;
        for (int i = 0; from && from[i] && i < DETAIL_BYTES - 1; i++) note.detail[i] = from[i];
        note.crashed = 1;
    }
    __real_esp_panic_handler(info);
}
