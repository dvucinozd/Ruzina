/* Why the deck last restarted, for the Web Remote's SETUP page (ruzina_reset_text).
 *
 * With the FLX4 on the FS port and the power on CN2 there is no serial log, so a restart
 * nobody asked for left no trace. IDF knows the kind of reset. A note in LP RAM, which
 * keeps its contents over every reset but a loss of power, adds what IDF does not keep: how
 * long the deck had run, which of its own restarts it was, and where a crash happened. */
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "esp_attr.h"
#include "esp_private/panic_internal.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "riscv/rvruntime-frames.h"

#include "reset_note.h"

#define NOTE_MAGIC 0x525a4e31u
#define DETAIL_BYTES 48

typedef struct {
    uint32_t magic;
    uint32_t resets;    /* since the power came on */
    uint32_t uptime_s;  /* at the last heartbeat */
    uint32_t planned;   /* ruzina_restart_t of the restart the firmware asked for */
    uint32_t crashed;   /* 1 once the panic handler wrote the fields below */
    uint32_t core, pc, ra, cause;
    char detail[DETAIL_BYTES];
} reset_note_t;

static RTC_NOINIT_ATTR reset_note_t note;
static char text[160] = "?";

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

/* First thing at start: turns the note of the run before into the text, and starts a new one. */
void ruzina_reset_note_start(void)
{
    const esp_reset_reason_t reason = esp_reset_reason();
    const bool kept = note.magic == NOTE_MAGIC && reason != ESP_RST_POWERON;
    int n = snprintf(text, sizeof(text), "%s", kind_name(reason));
    if (kept) {
        note.detail[DETAIL_BYTES - 1] = '\0';
        for (char *c = note.detail; *c; c++)
            if (*c < 0x20 || *c > 0x7e) *c = '?';
        if (reason == ESP_RST_SW)
            n += snprintf(text + n, sizeof(text) - n, "%s", planned_name(note.planned));
        n += snprintf(text + n, sizeof(text) - n, " after %" PRIu32 " s, no. %" PRIu32, note.uptime_s,
                      note.resets + 1);
        if (note.crashed == 1)
            snprintf(text + n, sizeof(text) - n, ", core %" PRIu32 " pc %08" PRIx32 " ra %08" PRIx32 " cause %" PRIx32 " %s",
                     note.core, note.pc, note.ra, note.cause, note.detail);
    }
    const uint32_t resets = kept ? note.resets + 1 : 0;
    memset(&note, 0, sizeof(note));
    note.resets = resets;
    note.magic = NOTE_MAGIC;
    printf("reset_note=%s\n", text);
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
