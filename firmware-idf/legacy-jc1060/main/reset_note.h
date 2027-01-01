/* Why the deck last restarted (reset_note.c). */
#pragma once

typedef enum {
    RUZINA_RESTART_CONSOLE = 1,
    RUZINA_RESTART_STICK,
    RUZINA_RESTART_UPDATE,
    /* After the Wi-Fi chip's update (c6_update.h). */
    RUZINA_RESTART_C6,
    RUZINA_RESTART_C6_FAILED,
} ruzina_restart_t;

void ruzina_reset_note_start(void);
void ruzina_reset_note_alive(void);
/* esp_restart, with its reason kept for the next start. */
void ruzina_restart(ruzina_restart_t why);
const char *ruzina_reset_text(void);
/* The firmware's own reason for the restart before this start, 0 without one. */
ruzina_restart_t ruzina_reset_planned(void);
