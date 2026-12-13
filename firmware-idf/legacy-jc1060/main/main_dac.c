/* MAIN to an external PCM5102A over I2S (docs/boards/JC1060_EXTERNAL_AUDIO_PLAN.md).
 *
 * JP1: BCK GPIO1 (pin 7), LCK GPIO2 (pin 9), DIN GPIO3 (pin 11), XSMT GPIO47 (pin 10).
 * The module's SCK goes to ground: the PCM5102A makes its own clock from BCK, so there is
 * no MCLK pin. 16-bit Philips I2S, stereo, at the controller stream's rate.
 *
 * - Boot: XSMT is driven low (the DAC mutes in hardware) and the channel is made, but
 *   not started: the pins stay quiet until the Settings page chooses the external DAC.
 * - Start and stop run on this file's own task, not in the USB audio fill (whose stack has
 *   no room for the I2S driver and printf): `main_out.rs` asks with
 *   `ruzina_main_dac_request` and waits on `ruzina_main_dac_status`. Start fills the DMA
 *   ring with silence, starts the clock, then raises XSMT; MAIN fades in after it.
 * - Write: each USB audio fill queues its MAIN frames without waiting. Frames with no
 *   room are dropped and counted; the DMA sends silence where no frames came (auto
 *   clear) and counts it.
 * - Stop: XSMT low first, then the clock stops.
 *
 * The I2S clock and the FLX4's (its rate follows the deck's own USB frames) come from
 * the same crystal: `main_dac_stats` shows whether they keep step. */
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

#define MAIN_DAC_PORT I2S_NUM_1
#define MAIN_DAC_BCK GPIO_NUM_1
#define MAIN_DAC_LCK GPIO_NUM_2
#define MAIN_DAC_DIN GPIO_NUM_3
#define MAIN_DAC_XSMT GPIO_NUM_47
/* Six buffers of 3 ms at 48 kHz: 18 ms, room for three USB fills of 6 ms. */
#define MAIN_DAC_BUFFERS 6
#define MAIN_DAC_BUFFER_FRAMES 144

static i2s_chan_handle_t main_dac;
/* Set by the DAC's task, read by the USB client task's writes. */
static volatile bool main_dac_running;
static uint32_t main_dac_rate;
/* Frames queued and frames dropped for want of room (USB client task). */
static uint32_t main_dac_written, main_dac_dropped;
/* Buffers the DMA finished, and the times it found no new one (silence sent), from the
 * I2S interrupt. */
static volatile uint32_t main_dac_sent, main_dac_starved;
static uint32_t main_dac_starts;
/* The rate `main_out.rs` asks for (0: stopped), and what the task made of it: the rate it
 * runs at, 0 while stopped or not yet started, -1 when the driver failed. */
static uint32_t main_dac_wanted;
static int32_t main_dac_status;
static TaskHandle_t main_dac_task;
static void main_dac_run(void *arg);

/* The I2S interrupt runs from flash (no CONFIG_I2S_ISR_IRAM_SAFE): IRAM is kept for the
 * USB audio fill. */
static bool main_dac_on_sent(i2s_chan_handle_t chan, i2s_event_data_t *event, void *ctx)
{
    (void)chan; (void)event; (void)ctx;
    main_dac_sent++;
    return false;
}

static bool main_dac_on_starved(i2s_chan_handle_t chan, i2s_event_data_t *event, void *ctx)
{
    (void)chan; (void)event; (void)ctx;
    main_dac_starved++;
    return false;
}

static void main_dac_mute(bool mute)
{
    gpio_set_level(MAIN_DAC_XSMT, mute ? 0 : 1);
}

esp_err_t ruzina_main_dac_init(void)
{
    const gpio_config_t xsmt = {.pin_bit_mask = 1ULL << MAIN_DAC_XSMT, .mode = GPIO_MODE_OUTPUT};
    esp_err_t err = gpio_set_level(MAIN_DAC_XSMT, 0);
    if (err == ESP_OK) err = gpio_config(&xsmt);
    if (err == ESP_OK) main_dac_mute(true);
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
    const i2s_event_callbacks_t callbacks = {.on_sent = main_dac_on_sent, .on_send_q_ovf = main_dac_on_starved};
    if (err == ESP_OK) err = i2s_channel_register_event_callback(main_dac, &callbacks, NULL);
    if (err == ESP_OK) main_dac_rate = 48000;
    if (err == ESP_OK && xTaskCreate(main_dac_run, "main_dac", 4096, NULL, 5, &main_dac_task) != pdPASS)
        err = ESP_ERR_NO_MEM;
    if (err != ESP_OK && main_dac) {
        i2s_del_channel(main_dac);
        main_dac = NULL;
    }
    printf("main_dac init=%s port=%d bck=%d lck=%d din=%d xsmt=%d buffers=%dx%d\n", esp_err_to_name(err),
           (int)MAIN_DAC_PORT, (int)MAIN_DAC_BCK, (int)MAIN_DAC_LCK, (int)MAIN_DAC_DIN, (int)MAIN_DAC_XSMT,
           MAIN_DAC_BUFFERS, MAIN_DAC_BUFFER_FRAMES);
    return err;
}

/* 0 once the stream runs at `rate`; negative when the driver failed (MAIN then stays
 * silent). The DAC's task. */
static int32_t main_dac_start(uint32_t rate)
{
    if (!main_dac || rate == 0) return -1;
    if (main_dac_running && rate == main_dac_rate) return 0;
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
    return err == ESP_OK ? 0 : -2;
}

/* The DAC's task. */
static void main_dac_stop(void)
{
    if (!main_dac_running) return;
    main_dac_mute(true);
    esp_err_t err = i2s_channel_disable(main_dac);
    main_dac_running = false;
    printf("main_dac stop result=%s\n", esp_err_to_name(err));
}

static void main_dac_run(void *arg)
{
    (void)arg;
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        const uint32_t wanted = __atomic_load_n(&main_dac_wanted, __ATOMIC_ACQUIRE);
        int32_t status = 0;
        if (wanted == 0) main_dac_stop();
        else status = main_dac_start(wanted) == 0 ? (int32_t)wanted : -1;
        /* A newer request came in meanwhile: its own turn follows. */
        if (__atomic_load_n(&main_dac_wanted, __ATOMIC_ACQUIRE) == wanted)
            __atomic_store_n(&main_dac_status, status, __ATOMIC_RELEASE);
    }
}

/* Asks for the stream at `rate`, or stopped with 0, without waiting. USB client task. */
void ruzina_main_dac_request(uint32_t rate)
{
    if (__atomic_load_n(&main_dac_wanted, __ATOMIC_ACQUIRE) == rate) return;
    __atomic_store_n(&main_dac_status, 0, __ATOMIC_RELEASE);
    __atomic_store_n(&main_dac_wanted, rate, __ATOMIC_RELEASE);
    if (main_dac_task) xTaskNotifyGive(main_dac_task);
    else if (rate) __atomic_store_n(&main_dac_status, -1, __ATOMIC_RELEASE);
}

/* The rate the stream runs at; 0 while stopped or starting; -1 when it failed. */
int32_t ruzina_main_dac_status(void)
{
    return __atomic_load_n(&main_dac_status, __ATOMIC_ACQUIRE);
}

/* Queues interleaved left/right frames without waiting. USB client task. */
void ruzina_main_dac_write(const int16_t *samples, uint32_t frames)
{
    if (!main_dac_running || !samples || frames == 0) return;
    size_t bytes = 0;
    (void)i2s_channel_write(main_dac, samples, frames * 2u * sizeof(int16_t), &bytes, 0);
    const uint32_t queued = (uint32_t)(bytes / (2u * sizeof(int16_t)));
    main_dac_written += queued;
    main_dac_dropped += frames - queued;
}

/* One line every call while the stream runs or has run (the heartbeat calls it every
 * ten seconds): frames queued and sent, dropped frames, and silent buffers. */
void ruzina_main_dac_report(void)
{
    if (!main_dac || main_dac_starts == 0) return;
    printf("main_dac_stats running=%d rate=%" PRIu32 " starts=%" PRIu32 " written=%" PRIu32 " sent=%" PRIu32
           " dropped=%" PRIu32 " starved=%" PRIu32 "\n",
           main_dac_running, main_dac_rate, main_dac_starts, main_dac_written,
           main_dac_sent * (uint32_t)MAIN_DAC_BUFFER_FRAMES, main_dac_dropped, main_dac_starved);
}
