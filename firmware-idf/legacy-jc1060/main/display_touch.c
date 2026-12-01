#include <inttypes.h>
#include <stdio.h>
#include <string.h>
#include "driver/gpio.h"
#include "driver/i2c_master.h"
#include "driver/ledc.h"
#include "esp_cache.h"
#include "esp_heap_caps.h"
#include "esp_lcd_mipi_dsi.h"
#include "esp_lcd_panel_io.h"
#include "esp_lcd_panel_ops.h"
#if CONFIG_RUZINA_SLINT_UI
#include "driver/ppa.h"
#include "esp_private/dma2d.h"
#include "hal/dma2d_types.h"
#include "soc/dma2d_channel.h"
#endif
#include "esp_ldo_regulator.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "freertos/semphr.h"
#include "sdkconfig.h"
#include "new_panel_commands.h"

/* Single display owner. GPIO21/22 remain untouched; no audio/C6 owner. The
 * diagnostic profile adds touch; the load profile shares only the panel. */
static esp_ldo_channel_handle_t phy_power;
static esp_lcd_dsi_bus_handle_t bus;
static esp_lcd_panel_io_handle_t io;
static esp_lcd_panel_handle_t panel;
static uint16_t *frame;
static bool pwm_ready;
#if CONFIG_RUZINA_SLINT_UI
/* The deck screen draws into the one frame buffer the panel shows; its lanes move at each
   refresh in their own task (`lane_task`). */
static SemaphoreHandle_t refreshed;
static volatile uint32_t refreshes;
static ppa_client_handle_t mover;
/* The lanes' task, woken at each refresh (`lane_task`). */
static TaskHandle_t lane_task_handle;

static IRAM_ATTR bool frame_done(esp_lcd_panel_handle_t panel_handle, esp_lcd_dpi_panel_event_data_t *event, void *context)
{
    (void)panel_handle; (void)event; (void)context;
    BaseType_t woken = pdFALSE;
    refreshes++;
    xSemaphoreGiveFromISR(refreshed, &woken);
    if (lane_task_handle) vTaskNotifyGiveFromISR(lane_task_handle, &woken);
    return woken == pdTRUE;
}

/* Panel refreshes since start, about 61 a second: the clock the waveforms scroll by. */
uint32_t ruzina_panel_refreshes(void) { return refreshes; }

/* A PPA copy must end within BLIT_WAIT_MS: a lane's whole height took 8.1 ms (s190p). On
   s214 one copy under the screensaver's shine never ended, and, waited for without a
   limit, it stood the screen still. One that does not end leaves the PPA to it: from then
   on the copies fail at once, and the screen's lines (`ruzina-screen-lines`) and the lane
   caches (`draw_cache`) are drawn by the CPU instead, as they already are when a copy
   fails. Waited for this way (the driver's non-blocking mode and our own semaphore), the
   shine's copies ran through the PPA for 4 minutes on s218d without one stuck, where the
   driver's blocking mode had stood still within a minute. */
#define BLIT_WAIT_MS 50
static SemaphoreHandle_t blit_done;
static bool ppa_stuck;

static IRAM_ATTR bool blit_ended(ppa_client_handle_t client, ppa_event_data_t *event, void *context)
{
    (void)client; (void)event; (void)context;
    BaseType_t woken = pdFALSE;
    xSemaphoreGiveFromISR(blit_done, &woken);
    return woken == pdTRUE;
}

/* The PPA's client for the blits into frames and lane caches; false once the PPA is
   stuck. */
static bool mover_ready(void)
{
    if (ppa_stuck) return false;
    if (!mover) {
        if (!blit_done && !(blit_done = xSemaphoreCreateBinary())) return false;
        ppa_client_config_t client = {.oper_type = PPA_OPERATION_SRM, .max_pending_trans_num = 1};
        if (ppa_register_client(&client, &mover) != ESP_OK) return false;
        ppa_event_callbacks_t callbacks = {.on_trans_done = blit_ended};
        if (ppa_client_register_event_callbacks(mover, &callbacks) != ESP_OK) {
            ppa_unregister_client(mover);
            mover = NULL;
            return false;
        }
    }
    return true;
}

/* The copy begun last and not yet waited for (`blit_wait`): one at a time. */
static bool blit_pending;
static uint32_t blit_w, blit_h, blit_x, blit_y;

/* Waits up to BLIT_WAIT_MS for the copy begun last: 0 once it is done, or when none is
   under way; -1 if it did not end in time. */
static int32_t blit_wait(void)
{
    if (!blit_pending) return 0;
    blit_pending = false;
    if (xSemaphoreTake(blit_done, pdMS_TO_TICKS(BLIT_WAIT_MS)) == pdTRUE) return 0;
    ppa_stuck = true;
    printf("ppa stuck=1 wait_ms=%d block=%" PRIu32 "x%" PRIu32 " at=%" PRIu32 ",%" PRIu32
           ": the CPU draws from now on\n", BLIT_WAIT_MS, blit_w, blit_h, blit_x, blit_y);
    return -1;
}

/* Begins a PPA copy once the one before it has ended: 0 once begun, -1 if it did not
   begin. The driver keeps its own copy of `blit`. */
static int32_t blit_start(ppa_srm_oper_config_t *blit)
{
    if (blit_wait() != 0) return -1;
    blit->mode = PPA_TRANS_MODE_NON_BLOCKING;
    xSemaphoreTake(blit_done, 0);
    if (ppa_do_scale_rotate_mirror(mover, blit) != ESP_OK) return -1;
    blit_pending = true;
    blit_w = blit->in.block_w;
    blit_h = blit->in.block_h;
    blit_x = blit->out.block_offset_x;
    blit_y = blit->out.block_offset_y;
    return 0;
}

/* One PPA copy, waited for up to BLIT_WAIT_MS: 0 once it is done, -1 if it failed or did
   not end in time. */
static int32_t blit_run(ppa_srm_oper_config_t *blit)
{
    if (blit_start(blit) != 0) return -1;
    return blit_wait();
}

/* A lane move as a plain 2D-DMA memory-to-memory copy. The PPA's SRM engine moved a lane
   (811 by 220 pixels) in 8.1 ms on s190p, its cache work taking under 0.05 ms: the scaling
   engine is the bottleneck, not the memory. The 2D-DMA copies the same block without it,
   in 2.5 ms on s191p. Up to twelve copies at a time, one in each slot, all from the lanes'
   task (`lane_task`). Each slot's descriptors and transaction are kept. */
#define COPY_SLOTS 12
static dma2d_pool_handle_t copy_pool;
static dma2d_descriptor_t *copy_tx[COPY_SLOTS], *copy_rx[COPY_SLOTS];
static void *copy_slot[COPY_SLOTS];
static dma2d_trans_config_t copy_job[COPY_SLOTS];
static SemaphoreHandle_t copy_done[COPY_SLOTS];
static bool copy_busy[COPY_SLOTS];
static bool copy_failed;

static bool copy_eof(dma2d_channel_handle_t chan, dma2d_event_data_t *event, void *user)
{
    (void)chan;
    (void)event;
    const uintptr_t slot = (uintptr_t)user;
    BaseType_t woken = pdFALSE;
    xSemaphoreGiveFromISR(copy_done[slot], &woken);
    return woken == pdTRUE;
}

static bool copy_picked(uint32_t num, const dma2d_trans_channel_info_t *chans, void *user)
{
    if (num != 2) return false;
    const uintptr_t slot = (uintptr_t)user;
    dma2d_channel_handle_t tx = chans[0].dir == DMA2D_CHANNEL_DIRECTION_TX ? chans[0].chan : chans[1].chan;
    dma2d_channel_handle_t rx = chans[0].dir == DMA2D_CHANNEL_DIRECTION_TX ? chans[1].chan : chans[0].chan;
    dma2d_trigger_t trig = {.periph = DMA2D_TRIG_PERIPH_M2M, .periph_sel_id = SOC_DMA2D_TRIG_PERIPH_M2M_TX};
    dma2d_connect(tx, &trig);
    trig.periph_sel_id = SOC_DMA2D_TRIG_PERIPH_M2M_RX;
    dma2d_connect(rx, &trig);
    dma2d_transfer_ability_t ability = {
        .access_ext_mem = true, .data_burst_length = 128,
        .desc_burst_en = true, .mb_size = DMA2D_MACRO_BLOCK_SIZE_NONE,
    };
    dma2d_set_transfer_ability(tx, &ability);
    dma2d_set_transfer_ability(rx, &ability);
    dma2d_rx_event_callbacks_t cbs = {.on_recv_eof = copy_eof};
    dma2d_register_rx_event_callbacks(rx, &cbs, user);
    dma2d_set_desc_addr(tx, (intptr_t)copy_tx[slot]);
    dma2d_set_desc_addr(rx, (intptr_t)copy_rx[slot]);
    dma2d_start(tx);
    dma2d_start(rx);
    return false;
}

static bool copy_ready(void)
{
    if (copy_failed) return false;
    if (!copy_pool) {
        bool made = true;
        for (int slot = 0; slot < COPY_SLOTS; slot++) {
            copy_tx[slot] = heap_caps_aligned_calloc(64, 1, 64, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA);
            copy_rx[slot] = heap_caps_aligned_calloc(64, 1, 64, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA);
            copy_slot[slot] = heap_caps_calloc(1, SIZEOF_DMA2D_TRANS_T, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
            copy_done[slot] = xSemaphoreCreateBinary();
            made = made && copy_tx[slot] && copy_rx[slot] && copy_slot[slot] && copy_done[slot];
        }
        dma2d_pool_config_t pool = {.pool_id = 0};
        if (!made || dma2d_acquire_pool(&pool, &copy_pool) != ESP_OK) {
            copy_failed = true;
            printf("panel_copy dma2d=UNAVAILABLE\n");
            return false;
        }
    }
    return true;
}

/* Waits for the copy in `slot` to end. A copy that never ends stops the 2D-DMA for good. */
static bool copy_end(uint32_t slot)
{
    if (!copy_busy[slot]) return false;
    copy_busy[slot] = false;
    if (xSemaphoreTake(copy_done[slot], pdMS_TO_TICKS(50)) != pdTRUE) {
        copy_failed = true;
        printf("panel_copy dma2d=TIMEOUT\n");
        return false;
    }
    return true;
}

/* Starts copying the w by h block at (fx, fy) of `from` to (tx, ty) of `to`, in `slot`;
   both are 1024 pixels to a row, `from_h` and `to_h` rows. A frame buffer's rows are synced
   first: the CPU must not write the rows written until `copy_end`, as their cache lines are
   dropped now and one written back later would put old pixels over the copy's. A lane
   cache's are not (`lane_task`). */
static bool copy_begin(uint32_t slot, const uint16_t *from, uint32_t from_h, uint32_t fx, uint32_t fy,
                       uint16_t *to, uint32_t to_h, uint32_t tx, uint32_t ty, uint32_t w, uint32_t h)
{
    if (slot >= COPY_SLOTS || !copy_ready()) return false;
    if (copy_busy[slot] && !copy_end(slot)) return false;
    const uint32_t pbyte = DMA2D_DESCRIPTOR_PBYTE_2B0_PER_PIXEL;
    *copy_tx[slot] = (dma2d_descriptor_t){
        .vb_size = h, .hb_length = w, .err_eof = 0, .dma2d_en = 1, .suc_eof = 1,
        .owner = DMA2D_DESCRIPTOR_BUFFER_OWNER_DMA, .va_size = from_h, .ha_length = 1024, .pbyte = pbyte,
        .y = fy, .x = fx, .mode = DMA2D_DESCRIPTOR_BLOCK_RW_MODE_SINGLE, .buffer = (void *)from, .next = NULL,
    };
    *copy_rx[slot] = (dma2d_descriptor_t){
        .vb_size = h, .hb_length = w, .err_eof = 0, .dma2d_en = 1, .suc_eof = 0,
        .owner = DMA2D_DESCRIPTOR_BUFFER_OWNER_DMA, .va_size = to_h, .ha_length = 1024, .pbyte = pbyte,
        .y = ty, .x = tx, .mode = DMA2D_DESCRIPTOR_BLOCK_RW_MODE_SINGLE, .buffer = to, .next = NULL,
    };
    esp_cache_msync(copy_tx[slot], 64, ESP_CACHE_MSYNC_FLAG_DIR_C2M);
    esp_cache_msync(copy_rx[slot], 64, ESP_CACHE_MSYNC_FLAG_DIR_C2M);
    /* The rows read go to memory first; the rows written are dropped from the cache. */
    if (from_h == 600) {
        esp_cache_msync((void *)(from + fy * 1024), 1024 * h * 2, ESP_CACHE_MSYNC_FLAG_DIR_C2M | ESP_CACHE_MSYNC_FLAG_UNALIGNED);
        esp_cache_msync((void *)(to + ty * 1024), 1024 * h * 2, ESP_CACHE_MSYNC_FLAG_DIR_M2C);
    }
    copy_job[slot] = (dma2d_trans_config_t){
        .tx_channel_num = 1, .rx_channel_num = 1, .channel_flags = DMA2D_CHANNEL_FUNCTION_FLAG_SIBLING,
        .on_job_picked = copy_picked, .user_config = (void *)(uintptr_t)slot,
    };
    xSemaphoreTake(copy_done[slot], 0);
    if (dma2d_enqueue(copy_pool, &copy_job[slot], (dma2d_trans_t *)copy_slot[slot]) != ESP_OK) return false;
    copy_busy[slot] = true;
    return true;
}

/* The lanes as the donor draws them. Each deck's waveform is drawn ahead into a ring
   cache, a 1024-pixel-wide picture of the lane's 220 rows whose column `p mod 1024` holds
   track pixel `p`. At each refresh a task above the deck screen's copies the visible
   window from the cache into the shown frame by the 2D-DMA, around the playhead, whose
   columns it never touches. So the lanes move at every refresh, at the position each one
   is scanned out at, however long the deck screen's frame takes; on s195p a frame that
   ran long held both lanes for a refresh and then jumped them twice as far.
   The phase strip's two halves, each deck's beats, move the same way: on s196p, drawn at
   the deck screen's frames, they still jerked.
   The deck screen draws the cache ahead (`ruzina_lanes_publish`) and keeps its columns in
   memory: it writes them through the PPA, and nothing writes the lanes' rows of the
   frame from the CPU, so neither copy needs its cache lines synced.
   Each lane has two caches: the front one the screen tops up, and a spare one. A window
   drawn anew (a new track, zoom, pitch or a jump) goes into the spare one, which then
   becomes the front, so the lanes never miss a refresh for it; on s197p they missed about
   one in 18 s, and each change of the pitch fader held the phase strip. While a loop
   runs, the spare one holds the window from the loop's start, ready for when the loop
   goes round. */
#define LANE_SLOTS COPY_SLOTS
#define LANES 4                  /* both decks' waveforms, then both halves of the phase strip */
#define LINE_US 26               /* one of the panel's 635 lines at 61 refreshes a second */
#define BLANK_US 900             /* the blanking between a refresh's end and line 0 */
/* A lane as the deck screen publishes it (`LaneModel` in slint_ui.rs, the same layout). */
typedef struct {
    int64_t lo, hi;              /* the track pixels the front cache holds */
    int64_t spare_lo, spare_hi;  /* and the spare one, at the same scale; empty when lo == hi */
    int64_t anchor_us;           /* when the deck was at `anchor_track_us` (esp_timer) */
    int64_t anchor_track_us;
    int64_t loop_from_us, loop_to_us; /* a running loop, or both 0 */
    int32_t rate_x10000;         /* 10000 at normal speed; 0 when the deck stands */
    uint32_t window_ms;
    uint32_t revision;           /* bumped when shown columns change */
    uint8_t front;               /* which cache is the front one: 0 or 1 */
    bool shown;
} lane_model_t;
_Static_assert(sizeof(lane_model_t) == 80, "lane_model_t must match LaneModel in slint_ui.rs");
static lane_model_t lane_models[LANES];
static portMUX_TYPE lane_lock = portMUX_INITIALIZER_UNLOCKED;
static uint16_t *lane_caches[LANES][2];
static uint16_t *lane_frame;
/* Held by the lanes' task through each refresh's copies (`ruzina_lanes_settle`). */
static StaticSemaphore_t lane_pass_storage;
static SemaphoreHandle_t lane_pass;
static uint32_t lane_count, lane_x, lane_y[LANES], lane_h[LANES], lane_w, lane_playhead;

static int64_t floor_div(int64_t a, int64_t b) { return a / b - (a % b != 0 && (a < 0) != (b < 0)); }

/* Copies screen columns [s, e) of lane `d` from `cache`, the lane's left edge at track
   pixel `left`, in one or two blocks; returns the next free slot. */
static uint32_t lane_copy(int d, const uint16_t *cache, int64_t left, uint32_t s, uint32_t e, uint32_t slot)
{
    while (s < e && slot < LANE_SLOTS) {
        const int64_t c = ((left + s) % 1024 + 1024) % 1024;
        uint32_t n = e - s;
        if (c + n > 1024) n = (uint32_t)(1024 - c);
        if (!copy_begin(slot, cache, lane_h[d], (uint32_t)c, 0, lane_frame, 600,
                        lane_x + s, lane_y[d], n, lane_h[d])) break;
        slot++;
        s += n;
    }
    return slot;
}

static void lane_task(void *arg)
{
    (void)arg;
    int64_t shown_left[LANES];
    uint32_t shown_revision[LANES] = {0};
    const uint16_t *shown_cache[LANES] = {0};
    for (int d = 0; d < LANES; d++) shown_left[d] = INT64_MIN;
#if CONFIG_RUZINA_UAC_PROFILE
    uint32_t refreshes_seen = 0, copies = 0, misses = 0, spares = 0, start_max = 0, done_max = 0;
    uint64_t done_total = 0;
    int64_t report_at = esp_timer_get_time() + 20000000;
#endif
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        xSemaphoreTake(lane_pass, portMAX_DELAY);
        const int64_t now = esp_timer_get_time();
        uint32_t slot = 0;
        for (int d = 0; d < (int)lane_count; d++) {
            portENTER_CRITICAL(&lane_lock);
            const lane_model_t m = lane_models[d];
            portEXIT_CRITICAL(&lane_lock);
            if (!m.shown || !m.window_ms || m.hi <= m.lo) {
                shown_left[d] = INT64_MIN;
                continue;
            }
            /* Where the deck is when the beam reaches the lane's middle. */
            const int64_t at = now + BLANK_US + (int64_t)(lane_y[d] + lane_h[d] / 2) * LINE_US;
            int64_t track_us = m.anchor_track_us + (at - m.anchor_us) * m.rate_x10000 / 10000;
            if (m.loop_to_us > m.loop_from_us && track_us >= m.loop_to_us)
                track_us = m.loop_from_us + (track_us - m.loop_from_us) % (m.loop_to_us - m.loop_from_us);
            const int64_t left = floor_div(track_us * lane_w, (int64_t)m.window_ms * 1000) - lane_playhead;
            /* The front cache, or the spare one: a loop gone round. */
            const uint16_t *cache = NULL;
            if (left >= m.lo && left + lane_w <= m.hi) cache = lane_caches[d][m.front & 1];
            else if (left >= m.spare_lo && left + lane_w <= m.spare_hi) {
                cache = lane_caches[d][~m.front & 1];
#if CONFIG_RUZINA_UAC_PROFILE
                spares++;
#endif
            }
            if (!cache) {
#if CONFIG_RUZINA_UAC_PROFILE
                misses++;
#endif
                continue;
            }
            if (left == shown_left[d] && m.revision == shown_revision[d] && cache == shown_cache[d]) continue;
            /* Left of the playhead's three columns, then right of them. */
            slot = lane_copy(d, cache, left, 0, lane_playhead - 1, slot);
            slot = lane_copy(d, cache, left, lane_playhead + 2, lane_w, slot);
            shown_left[d] = left;
            shown_revision[d] = m.revision;
            shown_cache[d] = cache;
        }
#if CONFIG_RUZINA_UAC_PROFILE
        const uint32_t started = (uint32_t)(esp_timer_get_time() - now);
#endif
        for (uint32_t s = 0; s < slot; s++) copy_end(s);
        xSemaphoreGive(lane_pass);
#if CONFIG_RUZINA_UAC_PROFILE
        /* Profile images: refreshes, the copies made and the deck positions the cache did
           not hold yet, and when the copies were started and done after the refresh. */
        refreshes_seen++;
        if (slot) {
            const uint32_t done = (uint32_t)(esp_timer_get_time() - now);
            copies++;
            done_total += done;
            if (done > done_max) done_max = done;
            if (started > start_max) start_max = started;
        }
        if (now >= report_at) {
            printf("lanes refreshes=%" PRIu32 " copied=%" PRIu32 " misses=%" PRIu32 " spares=%" PRIu32 " start_max_us=%" PRIu32
                   " done_mean_us=%" PRIu32 " done_max_us=%" PRIu32 "\n", refreshes_seen, copies, misses,
                   spares, start_max, copies ? (uint32_t)(done_total / copies) : 0, done_max);
            refreshes_seen = copies = misses = spares = start_max = done_max = 0;
            done_total = 0;
            report_at = now + 20000000;
        }
#endif
    }
}

/* Starts the lanes: lane `d` of `count` is `w` by `h[d]` pixels at (x, y[d]) of `frame`,
   the shown frame buffer, with its playhead in columns playhead - 1 to playhead + 1. Makes
   each lane's two caches, 1024 by h[d] pixels, and returns them in `caches` (lane d's at
   2d and 2d + 1); false if they or the task cannot be had. */
bool ruzina_lanes_start(uint16_t *frame, uint32_t x, uint32_t w, uint32_t playhead, uint32_t count,
                        const uint32_t *y, const uint32_t *h, uint16_t **caches)
{
    if (lane_task_handle || count > LANES) return false;
    if (w > 1024 || playhead < 1 || playhead + 2 > w || !copy_ready()) return false;
    for (uint32_t d = 0; d < count; d++) {
        if (!h[d] || y[d] + h[d] > 600) return false;
        for (int c = 0; c < 2; c++) {
            lane_caches[d][c] = heap_caps_aligned_calloc(64, 1024 * h[d], 2, MALLOC_CAP_SPIRAM);
            if (!lane_caches[d][c]) return false;
            caches[2 * d + c] = lane_caches[d][c];
        }
        lane_y[d] = y[d];
        lane_h[d] = h[d];
    }
    lane_pass = xSemaphoreCreateMutexStatic(&lane_pass_storage);
    lane_frame = frame;
    lane_x = x;
    lane_w = w;
    lane_playhead = playhead;
    lane_count = count;
    /* On the deck screen's core, above it (4) and the SD client (3). */
    return xTaskCreatePinnedToCore(lane_task, "lanes", 4096, NULL, 6, &lane_task_handle, 1) == pdPASS;
}

/* Returns once the lanes' task has finished any copies it had begun: from then on it
   copies by what was last published. The deck screen hides the lanes this way before Slint
   draws a page over them; on s201p a copy that began before a page's model said hidden
   put waveforms over the Library. */
void ruzina_lanes_settle(void)
{
    if (!lane_pass) return;
    xSemaphoreTake(lane_pass, portMAX_DELAY);
    xSemaphoreGive(lane_pass);
}

/* Lane `d` from now on (`lane_model_t`). */
void ruzina_lanes_publish(uint32_t d, const lane_model_t *model)
{
    if (d >= LANES || !model) return;
    portENTER_CRITICAL(&lane_lock);
    lane_models[d] = *model;
    portEXIT_CRITICAL(&lane_lock);
}

/* Copies a w by h block of pixels from column `from_x` of `from`, `from_w` to a row, to
   column x of a lane cache of h rows, by the PPA. */
int32_t ruzina_lanes_blit(const uint16_t *from, uint32_t from_w, uint32_t from_x, uint16_t *cache,
                          uint32_t x, uint32_t w, uint32_t h)
{
    if (!w || !h || from_x + w > from_w || x + w > 1024 || h > 600 || !mover_ready()) return -1;
    ppa_srm_oper_config_t blit = {
        .in = {.buffer = from, .pic_w = from_w, .pic_h = h, .block_w = w, .block_h = h,
               .block_offset_x = from_x, .block_offset_y = 0, .srm_cm = PPA_SRM_COLOR_MODE_RGB565},
        .out = {.buffer = cache, .buffer_size = 1024 * h * 2, .pic_w = 1024, .pic_h = h,
                .block_offset_x = x, .block_offset_y = 0, .srm_cm = PPA_SRM_COLOR_MODE_RGB565},
        .rotation_angle = PPA_SRM_ROTATION_ANGLE_0, .scale_x = 1.0f, .scale_y = 1.0f,
    };
    return blit_run(&blit);
}

/* A strip of `pixels` pixels in internal RAM, made on the first call, or NULL. The deck
   screen draws there, Slint's lines and a lane's columns, and the PPA copies them into a
   frame buffer, so the CPU's writes stay off PSRAM: there they slow the USB audio fill on
   the other core, the PPA's copies hardly at all (the s165 boot bench). */
uint16_t *ruzina_panel_strip(uint32_t pixels)
{
    static uint16_t *strip;
    static uint32_t made;
    if (!strip && pixels) {
        strip = heap_caps_aligned_calloc(64, pixels, 2, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA);
        made = strip ? pixels : 0;
    }
    return made == pixels ? strip : NULL;
}

/* A copy of the `w` by `h` pixels at column `from_x` of `from`, `from_w` to a row, to
   (x, y) of frame buffer `to`; false if it does not fit or the PPA cannot copy. */
static bool panel_blit_config(ppa_srm_oper_config_t *blit, const uint16_t *from, uint32_t from_w,
                              uint32_t from_x, uint16_t *to, uint32_t x, uint32_t y, uint32_t w,
                              uint32_t h)
{
    if (!w || !h || from_x + w > from_w || x + w > 1024 || y + h > 600 || !mover_ready()) return false;
    *blit = (ppa_srm_oper_config_t){
        .in = {.buffer = from, .pic_w = from_w, .pic_h = h, .block_w = w, .block_h = h,
               .block_offset_x = from_x, .block_offset_y = 0, .srm_cm = PPA_SRM_COLOR_MODE_RGB565},
        .out = {.buffer = to, .buffer_size = 1024 * 600 * 2, .pic_w = 1024, .pic_h = 600,
                .block_offset_x = x, .block_offset_y = y, .srm_cm = PPA_SRM_COLOR_MODE_RGB565},
        .rotation_angle = PPA_SRM_ROTATION_ANGLE_0, .scale_x = 1.0f, .scale_y = 1.0f,
    };
    return true;
}

/* Copies the `w` by `h` pixels at column `from_x` of `from`, `from_w` to a row, to (x, y)
   of frame buffer `to`, in hardware. The PPA driver invalidates the rows of `to`, so the
   caller writes them back before. */
int32_t ruzina_panel_blit(const uint16_t *from, uint32_t from_w, uint32_t from_x, uint16_t *to,
                          uint32_t x, uint32_t y, uint32_t w, uint32_t h)
{
    ppa_srm_oper_config_t blit;
    if (!panel_blit_config(&blit, from, from_w, from_x, to, x, y, w, h)) return -1;
    return blit_run(&blit);
}

/* As `ruzina_panel_blit`, but returns once the copy has begun, after the one before it has
   ended, so the deck screen draws its next lines meanwhile. `from` and the rows of `to`
   are the PPA's until `ruzina_panel_blit_wait`. */
int32_t ruzina_panel_blit_start(const uint16_t *from, uint32_t from_w, uint32_t from_x, uint16_t *to,
                                uint32_t x, uint32_t y, uint32_t w, uint32_t h)
{
    ppa_srm_oper_config_t blit;
    if (!panel_blit_config(&blit, from, from_w, from_x, to, x, y, w, h)) return -1;
    return blit_start(&blit);
}

/* Waits for the copy `ruzina_panel_blit_start` began last: 0 once it is done, or if none is
   under way; -1 if it did not end in time. */
int32_t ruzina_panel_blit_wait(void) { return blit_wait(); }

/* Waits for the end of the next refresh. */
void ruzina_panel_wait_refresh(void)
{
    xSemaphoreTake(refreshed, 0);
    xSemaphoreTake(refreshed, pdMS_TO_TICKS(50));
}

#endif

static esp_err_t brightness(unsigned duty)
{
    esp_err_t err = ledc_set_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0, duty);
    return err == ESP_OK ? ledc_update_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0) : err;
}

/* The deck's brightness setting, 10 to 100 percent of the 10-bit PWM. Before the panel
 * is up it is kept for the panel's start, so a failed panel stays dark. */
static bool lit;
static uint32_t backlight_percent = 25;
static unsigned backlight_duty(void) { return backlight_percent * 1023u / 100u; }
void ruzina_display_backlight(uint32_t percent)
{
    if (percent < 10) percent = 10;
    if (percent > 100) percent = 100;
    backlight_percent = percent;
    if (lit) brightness(backlight_duty());
}

/* Brings up the New_Panel with one driver-owned RGB565 framebuffer. `fill`
 * paints it before scanout starts; the backlight stays off until then. On
 * failure the backlight is off and handles are retained until app restart. */
esp_err_t ruzina_panel_start(void (*fill)(uint16_t *frame), uint16_t **frame_out)
{
    esp_err_t err;
#define TRY(call) do { err = (call); if (err != ESP_OK) goto fail; } while (0)
    ledc_timer_config_t timer = {.speed_mode=LEDC_LOW_SPEED_MODE, .duty_resolution=LEDC_TIMER_10_BIT,
        .timer_num=LEDC_TIMER_1, .freq_hz=20000, .clk_cfg=LEDC_AUTO_CLK};
    TRY(ledc_timer_config(&timer));
    ledc_channel_config_t pwm = {.gpio_num=23, .speed_mode=LEDC_LOW_SPEED_MODE,
        .channel=LEDC_CHANNEL_0, .timer_sel=LEDC_TIMER_1, .duty=0};
    TRY(ledc_channel_config(&pwm)); pwm_ready = true;
    esp_ldo_channel_config_t power = {.chan_id=3, .voltage_mv=2500};
    TRY(esp_ldo_acquire_channel(&power, &phy_power));
    esp_lcd_dsi_bus_config_t dsi = {.bus_id=0, .num_data_lanes=2, .phy_clk_src=MIPI_DSI_PHY_CLK_SRC_DEFAULT,
        .lane_bit_rate_mbps=750};
    TRY(esp_lcd_new_dsi_bus(&dsi, &bus));
    esp_lcd_dbi_io_config_t dbi = {.virtual_channel=0, .lcd_cmd_bits=8, .lcd_param_bits=8};
    TRY(esp_lcd_new_panel_io_dbi(bus, &dbi, &io));
    gpio_config_t reset = {.pin_bit_mask=1ULL << 0, .mode=GPIO_MODE_OUTPUT};
    TRY(gpio_config(&reset));
    TRY(gpio_set_level(0, 1)); vTaskDelay(pdMS_TO_TICKS(10));
    TRY(gpio_set_level(0, 0)); vTaskDelay(pdMS_TO_TICKS(10));
    TRY(gpio_set_level(0, 1)); vTaskDelay(pdMS_TO_TICKS(120));
    for (unsigned i=0; i<sizeof(new_panel_commands)/sizeof(new_panel_commands[0]); ++i) {
        const panel_command_t *cmd = &new_panel_commands[i];
        TRY(esp_lcd_panel_io_tx_param(io, cmd->command, cmd->data, cmd->length));
        if (cmd->delay_ms) vTaskDelay(pdMS_TO_TICKS(cmd->delay_ms));
    }
    esp_lcd_dpi_panel_config_t dpi = {.virtual_channel=0, .dpi_clk_src=MIPI_DSI_DPI_CLK_SRC_DEFAULT,
        .dpi_clock_freq_mhz=52, .in_color_format=LCD_COLOR_FMT_RGB565,
        .out_color_format=LCD_COLOR_FMT_RGB565,
        .num_fbs=1,
        .video_timing={.h_size=1024,.v_size=600,.hsync_back_porch=136,.hsync_pulse_width=24,
            .hsync_front_porch=160,.vsync_back_porch=21,.vsync_pulse_width=2,.vsync_front_porch=12}};
    TRY(esp_lcd_new_panel_dpi(bus, &dpi, &panel));
    void *frame_storage = NULL;
    TRY(esp_lcd_dpi_panel_get_frame_buffer(panel, 1, &frame_storage));
#if CONFIG_RUZINA_SLINT_UI
    refreshed = xSemaphoreCreateBinary();
    if (!refreshed) { err = ESP_ERR_NO_MEM; goto fail; }
    esp_lcd_dpi_panel_event_callbacks_t callbacks = {.on_frame_buf_complete = frame_done};
    TRY(esp_lcd_dpi_panel_register_event_callbacks(panel, &callbacks, NULL));
#endif
    frame = frame_storage;
    fill(frame);
    TRY(esp_cache_msync(frame, 1024*600*2, ESP_CACHE_MSYNC_FLAG_DIR_C2M));
    TRY(esp_lcd_panel_init(panel));
    TRY(brightness(backlight_duty()));
    lit = true;
    printf("S6_DISPLAY_INIT commands=60 lanes=2 mbps=750 pixel_mhz=52 size=1024x600 format=RGB565 framebuffer_bytes=1228800 backlight_percent=%" PRIu32 "\n", backlight_percent);
    *frame_out = frame;
    return ESP_OK;
fail:
    printf("s6_error=%s backlight=OFF\n", esp_err_to_name(err));
    if (pwm_ready) brightness(0);
    return err;
#undef TRY
}

/* GT911 polling over I2C0 (GPIO7/8); the reset and IRQ lines stay untouched. */
static i2c_master_bus_handle_t i2c;
void ruzina_rtc_start(i2c_master_bus_handle_t bus);
static i2c_master_dev_handle_t touch;
static uint16_t touch_width, touch_height;

static esp_err_t read_touch(uint16_t reg, uint8_t *data, size_t size)
{
    uint8_t address[2] = {reg >> 8, reg & 255};
    return i2c_master_transmit_receive(touch, address, 2, data, size, 100);
}

/* Finds the controller, checks its ID and reads the current RAM config size. */
esp_err_t ruzina_touch_start(void)
{
    esp_err_t err;
#define TRY(call) do { err = (call); if (err != ESP_OK) return err; } while (0)
    i2c_master_bus_config_t wire = {.i2c_port=0, .sda_io_num=7, .scl_io_num=8,
        .clk_source=I2C_CLK_SRC_DEFAULT, .glitch_ignore_cnt=7, .flags.enable_internal_pullup=true};
    TRY(i2c_new_master_bus(&wire, &i2c));
    /* The real-time clock shares this bus (rtc.c). */
    ruzina_rtc_start(i2c);
    uint16_t address = 0;
    if (i2c_master_probe(i2c, 0x5d, 100) == ESP_OK) address=0x5d;
    else if (i2c_master_probe(i2c, 0x14, 100) == ESP_OK) address=0x14;
    if (!address) return ESP_ERR_NOT_FOUND;
    i2c_device_config_t dev = {.dev_addr_length=I2C_ADDR_BIT_LEN_7, .device_address=address, .scl_speed_hz=100000};
    TRY(i2c_master_bus_add_device(i2c, &dev, &touch));
    uint8_t id[4], dimensions[4];
    TRY(read_touch(0x8140, id, sizeof(id)));
    if (memcmp(id, "911", 3) != 0) return ESP_ERR_INVALID_RESPONSE;
    TRY(read_touch(0x8048, dimensions, sizeof(dimensions)));
    touch_width=dimensions[0] | dimensions[1]<<8; touch_height=dimensions[2] | dimensions[3]<<8;
    if (touch_width<2 || touch_height<2 || touch_width>4096 || touch_height>4096) return ESP_ERR_INVALID_RESPONSE;
    printf("S6_TOUCH_ID address=0x%02x id=%02x%02x%02x%02x config_size=%ux%u mode=POLLING reset_irq=UNTOUCHED\n",
           address,id[0],id[1],id[2],id[3],touch_width,touch_height);
    return ESP_OK;
#undef TRY
}

/* One poll: returns the reported point count (0..5) with the first point in
 * raw and panel coordinates, and adds failed transfers to `errors`. */
unsigned ruzina_touch_poll(unsigned *raw_x, unsigned *raw_y, unsigned *x, unsigned *y, uint32_t *errors)
{
    if (!touch) return 0; /* not started, or its start failed */
    uint8_t status;
    unsigned count = 0;
    esp_err_t err = read_touch(0x814e, &status, 1);
    if (err == ESP_OK && (status & 0x80)) {
        count = status & 15;
        uint8_t points[40];
        if (count > 5) { (*errors)++; count = 0; }
        if (count && read_touch(0x814f, points, count * 8) == ESP_OK) {
            *raw_x = points[1] | points[2] << 8;
            *raw_y = points[3] | points[4] << 8;
            /* Input dimensions come from the chip's current RAM config,
             * never assumed from a stale 800x480 BSP calibration message. */
            *x = *raw_x * 1023u / (touch_width - 1u);
            *y = *raw_y * 599u / (touch_height - 1u);
            if (*x > 1023) *x = 1023;
            if (*y > 599) *y = 599;
        } else if (count) { (*errors)++; count = 0; }
        /* Acknowledge only the ready status byte, never persistent config. */
        const uint8_t clear[] = {0x81, 0x4e, 0};
        if (i2c_master_transmit(touch, clear, sizeof(clear), 100) != ESP_OK) (*errors)++;
    } else if (err != ESP_OK) (*errors)++;
    return count;
}

#if CONFIG_RUZINA_DISPLAY_TOUCH
static void touch_task(void *unused)
{
    (void)unused;
    uint32_t samples = 0, errors = 0;
    int64_t report = 0;
    for (;;) {
        unsigned x, y, mapped_x, mapped_y;
        unsigned count = ruzina_touch_poll(&x, &y, &mapped_x, &mapped_y, &errors);
        if (count)
            printf("touch_sample=%" PRIu32 " count=%u raw=%u,%u mapped=%u,%u\n",
                   ++samples, count, x, y, mapped_x, mapped_y);
        if (esp_timer_get_time() - report > 5000000) {
            printf("touch_health samples=%" PRIu32 " errors=%" PRIu32 "\n", samples, errors);
            report = esp_timer_get_time();
        }
        vTaskDelay(pdMS_TO_TICKS(40));
    }
}

/* Fill exactly one driver-owned framebuffer before scanout starts. No
 * active-frame CPU writes, alternate owner, or source DMA buffer lifetime. */
static void stripes(uint16_t *fb)
{
    const uint16_t colors[] = {0xf800,0x07e0,0x001f,0xffff,0x0000,0xffe0,0x07ff,0xf81f};
    for (unsigned y=0; y<600; ++y) {
        for (unsigned x=0; x<1024; ++x) {
            bool marker=(x<32&&y<32)||(x>=992&&y<32)||(x<32&&y>=568)||(x>=992&&y>=568);
            fb[y*1024+x] = marker ? 0xffff : colors[x/128];
        }
    }
}

esp_err_t ruzina_display_touch_start(void)
{
    esp_err_t err;
#define TRY(call) do { err = (call); if (err != ESP_OK) goto fail; } while (0)
    uint16_t *fb;
    err = ruzina_panel_start(stripes, &fb);
    if (err != ESP_OK) return err;

    TRY(ruzina_touch_start());
    if (xTaskCreate(touch_task,"s6_touch",4096,NULL,1,NULL)!=pdPASS) {err=ESP_ERR_NO_MEM;goto fail;}
    printf("s6_readiness=AWAITING_OPERATOR_COLORS_CORNERS_AND_TOUCH\n");
    return ESP_OK;
fail:
    printf("s6_error=%s backlight=OFF\n", esp_err_to_name(err));
    if (pwm_ready) brightness(0);
    /* Retain failed peripheral handles for diagnostics until controlled app
     * restart. No concurrent task exists on these initialization-failure paths. */
    return err;
#undef TRY
}
#endif
