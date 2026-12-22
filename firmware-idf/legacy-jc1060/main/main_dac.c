/* MAIN to an external PCM5102A over I2S (docs/boards/JC1060_EXTERNAL_AUDIO_PLAN.md).
 *
 * JP1: BCK GPIO1 (pin 7), LCK GPIO2 (pin 9), DIN GPIO3 (pin 11), XSMT GPIO47 (pin 10).
 * The module's SCK goes to ground: the PCM5102A makes its own clock from BCK, so there is
 * no MCLK pin. 16-bit Philips I2S, stereo, at the controller stream's rate.
 *
 * - Boot: XSMT is driven low (the DAC mutes in hardware) and the channel is made, but
 *   not started: the pins stay quiet until the Settings page chooses the external DAC.
 * - XSMT's power: GPIO39 to 48 have their own IO supply, the P4's internal LDO 4, which
 *   the SD card's path turns on for itself. With the media on a USB stick nothing did,
 *   and GPIO47 could not lift the mute (s316, 2026-12-22): it is turned on here then.
 * - The USB audio fill (`main_out.rs`) calls nothing from IDF or FreeRTOS: its stack
 *   budget has no room for them. It sets the rate it wants and copies MAIN frames into
 *   a ring here. This file's own task starts and stops the stream and moves the ring's
 *   frames to the I2S DMA, which paces it.
 * - Start: the DMA buffers hold silence, the clock starts, then XSMT goes high; frames
 *   flow once the ring holds MAIN_DAC_PRIME frames, and MAIN fades in. Stop (or a new
 *   rate): what the ring still holds, MAIN's fade-out, plays out through the DMA,
 *   followed by silence, then XSMT goes low and the clock stops.
 * - The I2S clock and the FLX4's (its rate follows the deck's own USB frames) come from
 *   the same crystal: `main_dac_stats` shows whether they keep step. Frames that find
 *   the ring full are dropped; a ring that runs empty is primed again, while the DMA
 *   sends silence. */
#include <inttypes.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "driver/gpio.h"
#include "driver/i2s_std.h"
#include "esp_err.h"
#if CONFIG_RUZINA_MEDIA_USB_STICK
#include "esp_ldo_regulator.h"
#endif

#define MAIN_DAC_PORT I2S_NUM_1
#define MAIN_DAC_BCK GPIO_NUM_1
#define MAIN_DAC_LCK GPIO_NUM_2
#define MAIN_DAC_DIN GPIO_NUM_3
#define MAIN_DAC_XSMT GPIO_NUM_47
/* The LDO channel behind GPIO39 to 48 (ESP_LDO_VO4), at the module's logic level. */
#define MAIN_DAC_XSMT_LDO 4
#define MAIN_DAC_XSMT_MV 3300
/* Four DMA buffers of 2.5 ms at 48 kHz: 10 ms. */
#define MAIN_DAC_BUFFERS 4
#define MAIN_DAC_BUFFER_FRAMES 120
/* The ring between the fill and the task: 1024 frames (21 ms at 48 kHz); the fill
 * brings 6 ms at a time, and the task starts moving frames once one fill's worth waits. */
#define MAIN_DAC_RING 1024u
#define MAIN_DAC_PRIME 288u
/* Writes in a row that the driver takes nothing of before the stream counts as failed:
 * at least 20 ticks, 200 ms. */
#define MAIN_DAC_WRITE_FAILURES 20u

static i2s_chan_handle_t main_dac;
static uint32_t main_dac_rate;
static bool main_dac_running;
/* Interleaved left/right frames; `head` is the fill's, `tail` the task's. */
static int16_t main_dac_ring[MAIN_DAC_RING * 2];
static uint32_t main_dac_head, main_dac_tail;
/* The rate `main_out.rs` asks for (0: stopped), and what the task made of it: the rate it
 * runs at, 0 while stopped or starting, -1 when the driver failed. */
static uint32_t main_dac_wanted;
static int32_t main_dac_status;
/* Requests made; the task answers each one with a status, even one that changes nothing
 * it serves (a stop and a start before it looked). */
static uint32_t main_dac_asks;
/* Counters: frames queued and dropped by the fill; frames sent, times the ring ran empty
 * and starts by the task. */
static uint32_t main_dac_written, main_dac_dropped, main_dac_sent, main_dac_starved, main_dac_starts;
/* Writes the driver cut short, and the last error it gave. */
static uint32_t main_dac_short_writes;
static esp_err_t main_dac_last_error = ESP_OK;
/* Bytes the I2S DMA finished (its interrupt): the rate the pins really run at. IDF rounds
 * a buffer up to the cache line, so a buffer holds 128 frames, not 120. */
static volatile uint32_t main_dac_dma_bytes;
static volatile uint32_t main_dac_dma_overflows;

/* The I2S interrupt runs from flash (no CONFIG_I2S_ISR_IRAM_SAFE): IRAM is kept for the
 * USB audio fill. */
static bool main_dac_on_sent(i2s_chan_handle_t chan, i2s_event_data_t *event, void *ctx)
{
    (void)chan; (void)ctx;
    main_dac_dma_bytes += (uint32_t)event->size;
    return false;
}

static bool main_dac_on_overflow(i2s_chan_handle_t chan, i2s_event_data_t *event, void *ctx)
{
    (void)chan; (void)event; (void)ctx;
    main_dac_dma_overflows++;
    return false;
}

static void main_dac_mute(bool mute)
{
    gpio_set_level(MAIN_DAC_XSMT, mute ? 0 : 1);
}

/* 0 once the stream runs at `rate`. The DAC's task. */
static esp_err_t main_dac_start(uint32_t rate)
{
    esp_err_t err = ESP_OK;
    if (main_dac_running) {
        main_dac_mute(true);
        err = i2s_channel_disable(main_dac);
        main_dac_running = false;
    }
    if (err == ESP_OK && rate != main_dac_rate) {
        const i2s_std_clk_config_t clock = I2S_STD_CLK_DEFAULT_CONFIG(rate);
        err = i2s_channel_reconfig_std_clock(main_dac, &clock);
        if (err == ESP_OK) main_dac_rate = rate;
    }
    /* Silence in every buffer, so the first frames heard are MAIN's fade-in. */
    static const int16_t silence[MAIN_DAC_BUFFER_FRAMES * 2];
    for (unsigned i = 0; err == ESP_OK && i < MAIN_DAC_BUFFERS; ++i) {
        size_t loaded = 0;
        err = i2s_channel_preload_data(main_dac, silence, sizeof(silence), &loaded);
        if (loaded < sizeof(silence)) break;
    }
    if (err == ESP_OK) err = i2s_channel_enable(main_dac);
    if (err == ESP_OK) {
        main_dac_running = true;
        main_dac_starts++;
        main_dac_mute(false);
    }
    printf("main_dac start rate=%" PRIu32 " result=%s\n", rate, esp_err_to_name(err));
    return err;
}

/* Sends what the ring holds (`main_out.rs` asks for a stop only once its fade-out is
 * queued, and queues nothing after it), then enough silence to push every buffer of it
 * out of the DMA: a buffer the driver hands back has been sent. At most 21 ms of ring
 * and 15 ms of silence. The DAC's task. */
static void main_dac_drain(int16_t *chunk)
{
    if (!main_dac_running) return;
    for (;;) {
        const uint32_t tail = main_dac_tail;
        const uint32_t queued = __atomic_load_n(&main_dac_head, __ATOMIC_ACQUIRE) - tail;
        if (queued == 0 || queued > MAIN_DAC_RING) break;
        const uint32_t frames = queued < MAIN_DAC_BUFFER_FRAMES ? queued : MAIN_DAC_BUFFER_FRAMES;
        for (uint32_t i = 0; i < frames; ++i) {
            const uint32_t at = (tail + i) % MAIN_DAC_RING;
            chunk[2 * i] = main_dac_ring[2 * at];
            chunk[2 * i + 1] = main_dac_ring[2 * at + 1];
        }
        size_t bytes = 0;
        (void)i2s_channel_write(main_dac, chunk, frames * 2u * sizeof(int16_t), &bytes, 50);
        const uint32_t taken = (uint32_t)(bytes / (2u * sizeof(int16_t)));
        if (taken == 0) break;
        __atomic_store_n(&main_dac_tail, tail + taken, __ATOMIC_RELEASE);
        main_dac_sent += taken;
    }
    /* A DMA buffer is 128 frames (IDF rounds 120 up to the cache line): one more than
     * the DMA holds, and the last of MAIN has left. */
    memset(chunk, 0, MAIN_DAC_BUFFER_FRAMES * 2u * sizeof(int16_t));
    for (uint32_t sent = 0; sent < (MAIN_DAC_BUFFERS + 1) * 128u; sent += MAIN_DAC_BUFFER_FRAMES) {
        size_t bytes = 0;
        if (i2s_channel_write(main_dac, chunk, MAIN_DAC_BUFFER_FRAMES * 2u * sizeof(int16_t), &bytes, 50) != ESP_OK)
            break;
    }
}

/* The DAC's task. */
static void main_dac_stop(void)
{
    if (!main_dac_running) return;
    main_dac_mute(true);
    const esp_err_t err = i2s_channel_disable(main_dac);
    main_dac_running = false;
    printf("main_dac stop result=%s\n", esp_err_to_name(err));
}

static void main_dac_run(void *arg)
{
    (void)arg;
    static int16_t chunk[MAIN_DAC_BUFFER_FRAMES * 2];
    uint32_t serving = 0, answered = 0, failures = 0;
    bool primed = false;
    for (;;) {
        const uint32_t asks = __atomic_load_n(&main_dac_asks, __ATOMIC_ACQUIRE);
        if (asks != answered) {
            const uint32_t wanted = __atomic_load_n(&main_dac_wanted, __ATOMIC_ACQUIRE);
            int32_t status = 0;
            if (wanted != serving) {
                main_dac_drain(chunk);
                if (wanted == 0) main_dac_stop();
                else status = main_dac_start(wanted) == ESP_OK ? (int32_t)wanted : -1;
                /* Anything the fill queued for the old stream after the drain is dropped. */
                __atomic_store_n(&main_dac_tail, __atomic_load_n(&main_dac_head, __ATOMIC_ACQUIRE), __ATOMIC_RELEASE);
                primed = false;
                failures = 0;
                serving = wanted;
            } else if (wanted) {
                /* Asked again for the rate it serves: answer again, or the request's
                 * status, cleared when it was made, would stay "starting" for good. */
                status = main_dac_running ? (int32_t)wanted : -1;
            }
            /* A newer request read with an older count is answered again next turn. */
            answered = asks;
            __atomic_store_n(&main_dac_status, status, __ATOMIC_RELEASE);
        }
        if (!main_dac_running) {
            vTaskDelay(pdMS_TO_TICKS(10));
            continue;
        }
        const uint32_t tail = main_dac_tail;
        const uint32_t queued = __atomic_load_n(&main_dac_head, __ATOMIC_ACQUIRE) - tail;
        if (!primed && queued < MAIN_DAC_PRIME) {
            vTaskDelay(1); /* one tick, 10 ms */
            continue;
        }
        if (queued == 0) {
            /* Ran empty: the DMA sends silence until the ring is primed again. */
            main_dac_starved++;
            primed = false;
            continue;
        }
        primed = true;
        const uint32_t frames = queued < MAIN_DAC_BUFFER_FRAMES ? queued : MAIN_DAC_BUFFER_FRAMES;
        for (uint32_t i = 0; i < frames; ++i) {
            const uint32_t at = (tail + i) % MAIN_DAC_RING;
            chunk[2 * i] = main_dac_ring[2 * at];
            chunk[2 * i + 1] = main_dac_ring[2 * at + 1];
        }
        size_t bytes = 0;
        /* Waits up to 50 ms (the timeout is in milliseconds) for a free DMA buffer: the
         * I2S clock paces this task. Only the frames the driver took leave the ring. */
        const esp_err_t err = i2s_channel_write(main_dac, chunk, frames * 2u * sizeof(int16_t), &bytes, 50);
        const uint32_t taken = (uint32_t)(bytes / (2u * sizeof(int16_t)));
        __atomic_store_n(&main_dac_tail, tail + taken, __ATOMIC_RELEASE);
        main_dac_sent += taken;
        if (err != ESP_OK || taken < frames) {
            main_dac_short_writes++;
            main_dac_last_error = err;
        }
        if (taken) {
            failures = 0;
        } else if (++failures >= MAIN_DAC_WRITE_FAILURES) {
            /* The driver takes nothing, write after write: stop the stream and report the
             * DAC failed, as after a failed start, until the next request. */
            printf("main_dac failed writes=%" PRIu32 " error=%s\n", failures, esp_err_to_name(err));
            main_dac_stop();
            __atomic_store_n(&main_dac_status, -1, __ATOMIC_RELEASE);
            failures = 0;
        } else {
            /* An error that comes back at once would keep this task, above the screen's,
             * from ever waiting. */
            vTaskDelay(1);
        }
    }
}

esp_err_t ruzina_main_dac_init(void)
{
    const gpio_config_t xsmt = {.pin_bit_mask = 1ULL << MAIN_DAC_XSMT, .mode = GPIO_MODE_OUTPUT};
    esp_err_t err = gpio_set_level(MAIN_DAC_XSMT, 0);
    if (err == ESP_OK) err = gpio_config(&xsmt);
    if (err == ESP_OK) main_dac_mute(true);
#if CONFIG_RUZINA_MEDIA_USB_STICK
    /* After XSMT is set low, so the DAC stays muted as its pin gets power. Held for good.
     * A failure leaves the DAC muted by GPIO47 but not a module whose XSMT is tied high:
     * it is logged, and the stream still starts. */
    static esp_ldo_channel_handle_t xsmt_power;
    const esp_ldo_channel_config_t ldo = {.chan_id = MAIN_DAC_XSMT_LDO, .voltage_mv = MAIN_DAC_XSMT_MV};
    const esp_err_t powered = esp_ldo_acquire_channel(&ldo, &xsmt_power);
    printf("main_dac xsmt_ldo=%d mv=%d result=%s\n", MAIN_DAC_XSMT_LDO, MAIN_DAC_XSMT_MV, esp_err_to_name(powered));
#endif
    i2s_chan_config_t chan = I2S_CHANNEL_DEFAULT_CONFIG(MAIN_DAC_PORT, I2S_ROLE_MASTER);
    chan.dma_desc_num = MAIN_DAC_BUFFERS;
    chan.dma_frame_num = MAIN_DAC_BUFFER_FRAMES;
    chan.auto_clear_after_cb = true;
    if (err == ESP_OK) err = i2s_new_channel(&chan, &main_dac, NULL);
    const i2s_std_config_t std = {
        .clk_cfg = I2S_STD_CLK_DEFAULT_CONFIG(48000),
        .slot_cfg = I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_16BIT, I2S_SLOT_MODE_STEREO),
        .gpio_cfg = {
            .mclk = I2S_GPIO_UNUSED,
            .bclk = MAIN_DAC_BCK,
            .ws = MAIN_DAC_LCK,
            .dout = MAIN_DAC_DIN,
            .din = I2S_GPIO_UNUSED,
        },
    };
    if (err == ESP_OK) err = i2s_channel_init_std_mode(main_dac, &std);
    const i2s_event_callbacks_t callbacks = {.on_sent = main_dac_on_sent, .on_send_q_ovf = main_dac_on_overflow};
    if (err == ESP_OK) err = i2s_channel_register_event_callback(main_dac, &callbacks, NULL);
    if (err == ESP_OK) main_dac_rate = 48000;
    /* On the screen's core, above its tasks: a DMA buffer lasts 2.5 ms, and the task only
     * copies one at a time before it waits again. The USB audio fill keeps core 0. */
    if (err == ESP_OK && xTaskCreatePinnedToCore(main_dac_run, "main_dac", 4096, NULL, 15, NULL, 1) != pdPASS)
        err = ESP_ERR_NO_MEM;
    if (err != ESP_OK && main_dac) {
        i2s_del_channel(main_dac);
        main_dac = NULL;
    }
    printf("main_dac init=%s port=%d bck=%d lck=%d din=%d xsmt=%d buffers=%dx%d ring=%u\n", esp_err_to_name(err),
           (int)MAIN_DAC_PORT, (int)MAIN_DAC_BCK, (int)MAIN_DAC_LCK, (int)MAIN_DAC_DIN, (int)MAIN_DAC_XSMT,
           MAIN_DAC_BUFFERS, MAIN_DAC_BUFFER_FRAMES, MAIN_DAC_RING);
    return err;
}

/* Asks for the stream at `rate`, or stopped with 0. USB client task: no IDF calls. */
void ruzina_main_dac_request(uint32_t rate)
{
    if (!main_dac) {
        __atomic_store_n(&main_dac_status, rate ? -1 : 0, __ATOMIC_RELEASE);
        return;
    }
    if (__atomic_load_n(&main_dac_wanted, __ATOMIC_ACQUIRE) == rate) return;
    __atomic_store_n(&main_dac_status, 0, __ATOMIC_RELEASE);
    __atomic_store_n(&main_dac_wanted, rate, __ATOMIC_RELEASE);
    __atomic_fetch_add(&main_dac_asks, 1, __ATOMIC_RELEASE);
}

/* The rate the stream runs at; 0 while stopped or starting; -1 when it failed. */
int32_t ruzina_main_dac_status(void)
{
    return __atomic_load_n(&main_dac_status, __ATOMIC_ACQUIRE);
}

/* Copies interleaved left/right frames into the ring. USB client task: no IDF calls. */
void ruzina_main_dac_write(const int16_t *samples, uint32_t frames)
{
    if (!samples) return;
    const uint32_t head = main_dac_head;
    const uint32_t room = MAIN_DAC_RING - (head - __atomic_load_n(&main_dac_tail, __ATOMIC_ACQUIRE));
    const uint32_t queued = frames < room ? frames : room;
    for (uint32_t i = 0; i < queued; ++i) {
        const uint32_t at = (head + i) % MAIN_DAC_RING;
        main_dac_ring[2 * at] = samples[2 * i];
        main_dac_ring[2 * at + 1] = samples[2 * i + 1];
    }
    __atomic_store_n(&main_dac_head, head + queued, __ATOMIC_RELEASE);
    main_dac_written += queued;
    main_dac_dropped += frames - queued;
}

/* One line every call once the stream has run (the heartbeat calls it every ten
 * seconds): frames queued, sent and dropped, and the times the ring ran empty. */
void ruzina_main_dac_report(void)
{
    if (!main_dac || main_dac_starts == 0) return;
    printf("main_dac_stats running=%d rate=%" PRIu32 " starts=%" PRIu32 " written=%" PRIu32 " sent=%" PRIu32
           " dropped=%" PRIu32 " starved=%" PRIu32 " queued=%" PRIu32 " dma_frames=%" PRIu32
           " dma_overflows=%" PRIu32 " short_writes=%" PRIu32 " last_error=%s uptime_ms=%" PRIu32 "\n",
           main_dac_running, main_dac_rate, main_dac_starts, main_dac_written, main_dac_sent, main_dac_dropped,
           main_dac_starved, main_dac_head - main_dac_tail, main_dac_dma_bytes / (2u * (uint32_t)sizeof(int16_t)),
           main_dac_dma_overflows, main_dac_short_writes, esp_err_to_name(main_dac_last_error),
           (uint32_t)(xTaskGetTickCount() * portTICK_PERIOD_MS));
}
