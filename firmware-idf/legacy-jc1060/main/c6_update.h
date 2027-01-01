/* The deck's own update of its Wi-Fi chip, the ESP32-C6: the steps and when they may run.
 *
 * The firmware for the C6 comes inside the deck's (c6/, packed by tools/pack_c6.py). At
 * start, before the access point, the deck asks the C6 for its version; an older one gets
 * the deck's. No internet, no PC and no second USB cable.
 *
 * What keeps a C6 from being left without firmware:
 * - The image is unpacked and its SHA-256 checked before anything is sent.
 * - The C6 writes it to its other slot and checks it itself (ota_end). Until then it
 *   starts its old firmware, so a cut in between costs nothing.
 * - Once the C6 has been asked to write, the deck always restarts, which resets the C6
 *   too: whichever firmware it holds then starts clean.
 * - A start that follows such a restart does not update again, so a C6 that does not take
 *   the image cannot keep the deck restarting. The next start after that tries again.
 *
 * The steps themselves (`c6_*` below) belong to the includer: wifi_remote.c has the real
 * ones, and a host test (tools/tests/c6_update_test.c) its own. */
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "c6_firmware.h"

/* As Espressif's own host_performs_slave_ota example sends it. */
#define C6_CHUNK 1500

/* The C6's firmware version; false when it does not say. */
static bool c6_version(uint32_t version[3]);
/* Takes the decks, with none playing, and shows UPDATING WI-FI CHIP; false if one plays. */
static bool c6_hold(void);
static void c6_release(void);
/* The image, unpacked and its checksum right; NULL otherwise. */
static uint8_t *c6_unpack(void);
static void c6_free(uint8_t *image);
/* ESP-Hosted's update calls: 0 when the C6 took the step. */
static int c6_begin(void);
static int c6_write(uint8_t *bytes, uint32_t len);
static int c6_end(void);
static int c6_activate(void);
/* Restarts the deck and with it the C6. */
static void c6_restart(bool updated);

static bool c6_older(const uint32_t have[3])
{
    static const uint32_t ours[3] = {C6_FIRMWARE_MAJOR, C6_FIRMWARE_MINOR, C6_FIRMWARE_PATCH};
    for (int i = 0; i < 3; ++i)
        if (have[i] != ours[i]) return have[i] < ours[i];
    return false;
}

/* From 2.6.0 the C6 changes over only when told to; before, ota_end does it. */
static bool c6_wants_activate(const uint32_t have[3])
{
    return have[0] > 2 || (have[0] == 2 && have[1] >= 6);
}

static bool c6_send(uint8_t *image, const uint32_t have[3])
{
    if (c6_begin() != 0) return false;
    for (uint32_t at = 0; at < C6_FIRMWARE_BYTES;) {
        const uint32_t left = C6_FIRMWARE_BYTES - at;
        const uint32_t len = left < C6_CHUNK ? left : C6_CHUNK;
        if (c6_write(image + at, len) != 0) return false;
        at += len;
    }
    if (c6_end() != 0) return false;
    return !c6_wants_activate(have) || c6_activate() == 0;
}

/* One start's check. `tried`: this start follows an update's restart. `pending`: the
 * deck's own firmware is new and not yet kept; a restart now would undo it. Returns what
 * happened, for the log; after a send it does not return on the board. */
static const char *c6_update(bool tried, bool pending)
{
    uint32_t have[3] = {0};
    if (!c6_version(have)) return "NO_VERSION";
    if (!c6_older(have)) return "CURRENT";
    if (tried) return "NOT_TAKEN";
    if (pending) return "AFTER_KEEP";
    if (!c6_hold()) return "DECK_PLAYS";
    uint8_t *image = c6_unpack();
    if (!image) {
        c6_release();
        return "BAD_IMAGE";
    }
    const bool updated = c6_send(image, have);
    c6_free(image);
    c6_restart(updated);
    return updated ? "UPDATED" : "FAILED";
}
