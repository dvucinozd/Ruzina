/* Why the deck last restarted (reset_note.c). */
#pragma once

typedef enum {
    RUZINA_RESTART_CONSOLE = 1,
    RUZINA_RESTART_STICK,
    RUZINA_RESTART_UPDATE,
} ruzina_restart_t;

void ruzina_reset_note_start(void);
void ruzina_reset_note_alive(void);
/* esp_restart, with its reason kept for the next start. */
void ruzina_restart(ruzina_restart_t why);
const char *ruzina_reset_text(void);
