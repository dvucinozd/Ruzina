/* The Wi-Fi chip's update steps (main/c6_update.h) against a made-up C6. */
#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "c6_update.h"

/* The C6 and the deck as a test sets them, and what the update did. */
static struct {
    bool answers, playing, bad_image, fail_begin, fail_end, fail_activate;
    uint32_t version[3];
    unsigned fail_write; /* this write fails, counted from 1; 0 for none */
} set;
static struct {
    bool held, updated;
    unsigned begins, writes, ends, activates, restarts, unpacked, freed;
    uint32_t bytes, first, last;
} did;
static uint8_t image[C6_FIRMWARE_BYTES], received[C6_FIRMWARE_BYTES];

static bool c6_version(uint32_t version[3])
{
    memcpy(version, set.version, sizeof set.version);
    return set.answers;
}
static bool c6_hold(void) { return did.held = !set.playing; }
static void c6_release(void) { did.held = false; }
static uint8_t *c6_unpack(void)
{
    assert(did.held);
    if (set.bad_image) return NULL;
    ++did.unpacked;
    return image;
}
static void c6_free(uint8_t *bytes)
{
    assert(bytes == image);
    ++did.freed;
}
static int c6_begin(void)
{
    assert(did.held && did.unpacked == 1);
    ++did.begins;
    return set.fail_begin ? -1 : 0;
}
static int c6_write(uint8_t *bytes, uint32_t len)
{
    assert(did.begins == 1 && did.ends == 0 && len > 0 && len <= C6_CHUNK);
    if (++did.writes == set.fail_write) return -1;
    assert(did.bytes + len <= sizeof received);
    memcpy(received + did.bytes, bytes, len);
    if (did.writes == 1) did.first = len;
    did.last = len;
    did.bytes += len;
    return 0;
}
static int c6_end(void)
{
    /* Never before the whole image is over. */
    assert(did.bytes == C6_FIRMWARE_BYTES);
    ++did.ends;
    return set.fail_end ? -1 : 0;
}
static int c6_activate(void)
{
    assert(did.ends == 1);
    ++did.activates;
    return set.fail_activate ? -1 : 0;
}
static void c6_restart(bool updated)
{
    /* The decks stay held until the restart. */
    assert(did.held && did.freed == 1);
    ++did.restarts;
    did.updated = updated;
}

static void with(uint32_t major, uint32_t minor, uint32_t patch)
{
    memset(&set, 0, sizeof set);
    memset(&did, 0, sizeof did);
    memset(received, 0, sizeof received);
    set.answers = true;
    set.version[0] = major;
    set.version[1] = minor;
    set.version[2] = patch;
}
static void expect(const char *result, bool tried, bool pending)
{
    const char *got = c6_update(tried, pending);
    if (strcmp(got, result) != 0) {
        fprintf(stderr, "expected %s, got %s\n", result, got);
        assert(false);
    }
}
static void untouched(void)
{
    assert(!did.held && did.begins == 0 && did.writes == 0 && did.restarts == 0);
}

int main(void)
{
    for (size_t i = 0; i < sizeof image; ++i) image[i] = (uint8_t)(i * 31 + (i >> 8));

    /* The same version and newer ones stay. */
    with(C6_FIRMWARE_MAJOR, C6_FIRMWARE_MINOR, C6_FIRMWARE_PATCH);
    expect("CURRENT", false, false);
    untouched();
    const uint32_t newer[][3] = {{C6_FIRMWARE_MAJOR, C6_FIRMWARE_MINOR, C6_FIRMWARE_PATCH + 1},
                                 {C6_FIRMWARE_MAJOR, C6_FIRMWARE_MINOR + 1, 0},
                                 {C6_FIRMWARE_MAJOR + 1, 0, 0}};
    for (int i = 0; i < 3; ++i) {
        with(newer[i][0], newer[i][1], newer[i][2]);
        expect("CURRENT", false, false);
        untouched();
    }
    /* A C6 that does not say its version is left alone. */
    with(0, 0, 0);
    set.answers = false;
    expect("NO_VERSION", false, false);
    untouched();

    /* The factory's: the whole image, in order, and no activate, which it does not know. */
    with(2, 3, 2);
    expect("UPDATED", false, false);
    assert(did.begins == 1 && did.ends == 1 && did.activates == 0 && did.restarts == 1 && did.updated);
    assert(did.bytes == C6_FIRMWARE_BYTES && memcmp(image, received, sizeof image) == 0);
    /* The first piece holds the image's description, which a newer C6 wants at once. */
    assert(did.first == C6_CHUNK && did.last == C6_FIRMWARE_BYTES - (did.writes - 1) * C6_CHUNK);
    with(2, 5, 12);
    expect("UPDATED", false, false);
    assert(did.activates == 0);
    /* From 2.6.0 it is told to change over. */
    with(2, 6, 0);
    expect("UPDATED", false, false);
    assert(did.activates == 1 && did.updated);
    with(2, 11, 7);
    expect("UPDATED", false, false);
    assert(did.activates == 1 && did.updated);

    /* Not twice in a row, not in an image a restart would undo, not under a playing deck. */
    with(2, 3, 2);
    expect("NOT_TAKEN", true, false);
    untouched();
    with(2, 3, 2);
    expect("AFTER_KEEP", false, true);
    untouched();
    with(2, 3, 2);
    set.playing = true;
    expect("DECK_PLAYS", false, false);
    untouched();

    /* A bad image is never sent, and the decks come back. */
    with(2, 3, 2);
    set.bad_image = true;
    expect("BAD_IMAGE", false, false);
    untouched();

    /* A step the C6 refuses ends it there; the restart brings both up clean. */
    with(2, 3, 2);
    set.fail_begin = true;
    expect("FAILED", false, false);
    assert(did.writes == 0 && did.ends == 0 && did.restarts == 1 && !did.updated);
    const unsigned writes = (C6_FIRMWARE_BYTES + C6_CHUNK - 1) / C6_CHUNK;
    const unsigned at[] = {1, 2, writes};
    for (int i = 0; i < 3; ++i) {
        with(2, 11, 7);
        set.fail_write = at[i];
        expect("FAILED", false, false);
        assert(did.writes == at[i] && did.ends == 0 && did.activates == 0 && did.restarts == 1 && !did.updated);
    }
    with(2, 11, 7);
    set.fail_end = true;
    expect("FAILED", false, false);
    assert(did.activates == 0 && did.restarts == 1 && !did.updated);
    with(2, 11, 7);
    set.fail_activate = true;
    expect("FAILED", false, false);
    assert(did.restarts == 1 && !did.updated);
    puts("c6 update ok");
    return 0;
}
