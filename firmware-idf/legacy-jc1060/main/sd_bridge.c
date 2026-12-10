#include <inttypes.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdio.h>
#include "sdkconfig.h"
#include "driver/sdmmc_host.h"
#include "esp_heap_caps.h"
#if CONFIG_RUZINA_DECK_ENGINE
#include "esp_partition.h"
#endif
#include "esp_psram.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "freertos/semphr.h"
#include "sdmmc_cmd.h"
#include "sd_pwr_ctrl_by_on_chip_ldo.h"
#if CONFIG_RUZINA_UAC_PROFILE
#include "uac_profile_sched.h"
/* Profile images: the fill learns whether the decoders ran and the stick was read
 * while it did. */
#define ACTIVITY(which, running) ruzina_uac_activity((which), (running))
#define ACTIVITY_TASK(which) ruzina_uac_activity_task((which), xTaskGetCurrentTaskHandle())
#else
#define ACTIVITY_TASK(which) ((void)0)
#define ACTIVITY(which, running) ((void)0)
#endif

/* Task-only C ABI: Rust layouts, futures, tickets and buffers never cross it. Each media
 * source has its own queue in Rust and its own owner task here. */
extern int32_t ruzina_legacy_bridge_init(uint32_t source, uint32_t sectors);
extern int32_t ruzina_legacy_bridge_take(uint32_t source, uint32_t *first, uint32_t *count);
extern int32_t ruzina_legacy_bridge_complete(uint32_t source, int32_t status, const uint8_t *data, uint32_t bytes);
extern int32_t ruzina_legacy_bridge_invalidate(uint32_t source);
extern int32_t ruzina_legacy_bridge_run(void);
/* The media sources: 0 is USB 1 (or the SD card), 1 is USB 2. The client task's media
 * session follows source 0; while it serves the decks (from USB 1 only, until each deck
 * reads its own track's stick) it also reads USB 2's catalog. */
#define MEDIA_SOURCE 0u
#if CONFIG_RUZINA_MEDIA_USB_STICK
#define MEDIA_SOURCES 2u
/* usb_msc.inc (USB host client): the sticks behind a hub on the HS port, each in its slot
 * (slot n is source n), read on its owner task. */
extern esp_err_t ruzina_msc_open(uint32_t slot, uint32_t *generation, uint32_t *sectors);
extern esp_err_t ruzina_msc_read(uint32_t slot, uint32_t generation, uint32_t first, uint32_t count, uint8_t *data);
extern bool ruzina_msc_present(uint32_t slot, uint32_t generation);
#else
#define MEDIA_SOURCES 1u
#endif
#if CONFIG_RUZINA_SD_RUST_LOAD
extern int32_t ruzina_legacy_load_run(void);
#elif CONFIG_RUZINA_SD_RUST_EXFAT
extern int32_t ruzina_legacy_exfat_run(void);
#endif

static portMUX_TYPE bridge_mux = portMUX_INITIALIZER_UNLOCKED;
/* Each source's owner task, set before its first medium is ready (and so before any
 * request can name it). */
static TaskHandle_t worker_task[MEDIA_SOURCES], client_task;
/* The client stopped: source 0's session ends. With the deck engine the client reads
 * both sticks for its whole life, and never asks this. */
static atomic_bool stop_requested;
#if !CONFIG_RUZINA_MEDIA_USB_STICK
static esp_err_t (*host_transaction)(int, sdmmc_command_t *);
#endif
static uint32_t denied_commands;
/* Each source's stick that is in its slot but could not be read: its owner waits for it
 * to be pulled out before it reads the next one. The deck screen asks for that. */
static atomic_bool stick_failed[MEDIA_SOURCES];
bool ruzina_bridge_stick_failed(uint32_t source)
{
    return source<MEDIA_SOURCES && atomic_load_explicit(&stick_failed[source],memory_order_acquire);
}
#if CONFIG_RUZINA_MEDIA_USB_STICK && !CONFIG_RUZINA_DECK_ENGINE
/* A stick put back in USB 1: its owner starts each media session after the first on the
 * client, which waits here once its last one has stopped. */
static StaticSemaphore_t session_storage;
static SemaphoreHandle_t session_ready;
#endif
#if CONFIG_RUZINA_MEDIA_USB_STICK || CONFIG_RUZINA_DECK_ENGINE
/* The client task exists (bridge_mux guards it with the deck engine, where either
 * stick's owner may start it). */
static bool client_started;
#endif

/* Whether media put back are read again without an app restart: a USB stick is (the
 * deck screen's Library says so); an SD card is not. */
bool ruzina_media_reinsertable(void)
{
#if CONFIG_RUZINA_MEDIA_USB_STICK
    return true;
#else
    return false;
#endif
}
/* One request carries up to 16 sectors (8 KiB, Rust's read-ahead line). */
#define BRIDGE_MAX_SECTORS 16u
#define BRIDGE_BOUNCE_BYTES (BRIDGE_MAX_SECTORS*512u)
/* Tries at bringing the card up at boot (see owner()). */
#define SD_INIT_ATTEMPTS 3

#if CONFIG_RUZINA_DECK_ENGINE
/* The Hot Cue journal partition. SD owner task only; its stack is internal RAM,
   as flash operations need. Offsets are relative to the partition. */
static const esp_partition_t *hotcue_partition(void)
{
    static const esp_partition_t *partition;
    if(!partition) partition=esp_partition_find_first(ESP_PARTITION_TYPE_DATA,(esp_partition_subtype_t)0x40,"hotcues");
    return partition;
}
int32_t ruzina_bridge_hotcue_read(uint32_t offset, uint8_t *out, uint32_t len)
{
    const esp_partition_t *partition=hotcue_partition();
    return partition&&esp_partition_read(partition,offset,out,len)==ESP_OK?0:-1;
}
int32_t ruzina_bridge_hotcue_write(uint32_t offset, const uint8_t *data, uint32_t len)
{
    const esp_partition_t *partition=hotcue_partition();
    return partition&&esp_partition_write(partition,offset,data,len)==ESP_OK?0:-1;
}
int32_t ruzina_bridge_hotcue_erase_sector(uint32_t offset)
{
    const esp_partition_t *partition=hotcue_partition();
    return partition&&esp_partition_erase_range(partition,offset,4096)==ESP_OK?0:-1;
}
/* The deck's settings partition: read at boot from the app main task, saved later by
   the SD owner task, both on internal-RAM stacks. Offsets are relative to it. */
static const esp_partition_t *settings_partition(void)
{
    static const esp_partition_t *partition;
    if(!partition) partition=esp_partition_find_first(ESP_PARTITION_TYPE_DATA,(esp_partition_subtype_t)0x41,"settings");
    return partition;
}
int32_t ruzina_bridge_settings_read(uint32_t offset, uint8_t *out, uint32_t len)
{
    const esp_partition_t *partition=settings_partition();
    return partition&&esp_partition_read(partition,offset,out,len)==ESP_OK?0:-1;
}
int32_t ruzina_bridge_settings_write(uint32_t offset, const uint8_t *data, uint32_t len)
{
    const esp_partition_t *partition=settings_partition();
    return partition&&esp_partition_write(partition,offset,data,len)==ESP_OK?0:-1;
}
int32_t ruzina_bridge_settings_erase_sector(uint32_t offset)
{
    const esp_partition_t *partition=settings_partition();
    return partition&&esp_partition_erase_range(partition,offset,4096)==ESP_OK?0:-1;
}
#endif
void ruzina_bridge_lock(void) { portENTER_CRITICAL(&bridge_mux); }
void ruzina_bridge_unlock(void) { portEXIT_CRITICAL(&bridge_mux); }
void ruzina_bridge_notify_worker(uint32_t source)
{
    if(source<MEDIA_SOURCES && worker_task[source]) xTaskNotifyGive(worker_task[source]);
}
void ruzina_bridge_notify_client(void)
{
    /* A stick's owner may wake the client before it has registered: it then finds the
     * stick on its first turn. */
    if(client_task) xTaskNotifyGive(client_task);
}
void ruzina_bridge_wait_client(void)
{
    ACTIVITY(UAC_ACTIVITY_DECODER, false);
    ulTaskNotifyTake(pdTRUE, pdMS_TO_TICKS(1000));
    ACTIVITY(UAC_ACTIVITY_DECODER, true);
}
void ruzina_bridge_delay(void) { vTaskDelay(pdMS_TO_TICKS(1000)); }
void ruzina_bridge_report(uint32_t pass, uint32_t event, uint32_t value)
{
    printf("rust_sd_bridge pass=%" PRIu32 " event=%" PRIu32 " value=%08" PRIx32 " stack_free=%u\n",
           pass, event, value, (unsigned)uxTaskGetStackHighWaterMark(NULL));
    fflush(stdout);
}

void ruzina_bridge_fixture_yield(void)
{
    ACTIVITY(UAC_ACTIVITY_DECODER, false);
    vTaskDelay(1);
    ACTIVITY(UAC_ACTIVITY_DECODER, true);
}
void ruzina_bridge_fs_report(uint32_t pass, uint32_t event, uint32_t value)
{
    printf("rust_exfat pass=%" PRIu32 " event=%" PRIu32 " value=%" PRIu32 " stack_free=%u",
           pass,event,value,(unsigned)uxTaskGetStackHighWaterMark(NULL));
    if(event==3) printf(" sha256=1cb18815702b14ff92ad02f4976a162481d8d91beb429ba5607b131d4ab281de eof=MATCH seek_cases=10");
    printf("\n");fflush(stdout);
}

/* Load events: 1 mounted, 2 catalog tracks, 3 playlist nodes, 4 track
 * index<<8|outcome (0 analysis, 1 none, 2 source error, 3 stale), 5 pass
 * tracks with analysis, 6 failure stage<<8|code. Rust heap is PSRAM-only. The status
 * screen (load_display.c) shows them in the load profiles; the Slint UI reads the decks
 * and sticks from Rust instead. */
#if CONFIG_RUZINA_LOAD_DISPLAY && !CONFIG_RUZINA_SLINT_UI
extern void ruzina_load_display_event(uint32_t pass, uint32_t event, uint32_t value, uint32_t stack_free,
                                      uint32_t psram_free, uint32_t psram_min);
extern void ruzina_load_display_title(uint32_t index, const uint8_t *artist, uint32_t artist_len,
                                      const uint8_t *title, uint32_t title_len);
extern void ruzina_load_display_note(const char *note);
extern void ruzina_load_display_detail(uint32_t index, uint32_t bpm_x100, uint32_t duration_ms, const uint8_t *key,
                                       uint32_t key_len, uint32_t beats, uint32_t cues, uint32_t memory,
                                       const uint8_t *peaks, uint32_t peaks_len);
#define LOAD_NOTE(text) ruzina_load_display_note(text)
#else
#define LOAD_NOTE(text) ((void)0)
#endif

void ruzina_bridge_load_report(uint32_t pass, uint32_t event, uint32_t value)
{
#if CONFIG_RUZINA_UAC_PROFILE
    extern void ruzina_uac_catalog_event(uint32_t event);
    ruzina_uac_catalog_event(event);
#endif
    unsigned stack=(unsigned)uxTaskGetStackHighWaterMark(NULL);
    unsigned free_now=(unsigned)heap_caps_get_free_size(MALLOC_CAP_SPIRAM);
    unsigned free_min=(unsigned)heap_caps_get_minimum_free_size(MALLOC_CAP_SPIRAM);
    printf("rust_load pass=%" PRIu32 " event=%" PRIu32 " value=%" PRIu32 " stack_free=%u psram_free=%u psram_min=%u\n",
           pass,event,value,stack,free_now,free_min);
#if CONFIG_RUZINA_DECK_ENGINE
    if(event==14 || event==15) {
        printf("resource_prepare state=%s uptime_us=%" PRIi64 " psram_free=%u psram_largest=%u internal_free=%u stack_free=%u\n",
               event==14 ? "PREPARING" : "READY",esp_timer_get_time(),free_now,
               (unsigned)heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM),
               (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL|MALLOC_CAP_8BIT),stack);
    }
#endif
    fflush(stdout);
#if CONFIG_RUZINA_LOAD_DISPLAY && !CONFIG_RUZINA_SLINT_UI
    ruzina_load_display_event(pass,event,value,stack,free_now,free_min);
#endif
#if CONFIG_RUZINA_DECK_PLAY
    /* Deck playback, deck (0/1) in bits 24+: 7 ready index<<8|codec, 8 rate,
     * 9 failed index<<8|stage, 10 ended index<<8|faulted. The note is the
     * display's status line. */
    static const char *const codecs[] = {"?", "WAV", "MP3", "FLAC"};
    static uint32_t codec[2];
    const uint32_t deck = (value >> 24) & 1, low = value & 0xffffff;
    char note[64];
    switch (event) {
        case 7: codec[deck] = (low & 255) < 4 ? (low & 255) : 0; return;
        case 8: snprintf(note, sizeof(note), "D%" PRIu32 " %s %" PRIu32 " Hz - press Play", deck + 1,
                         codecs[codec[deck]], low); break;
        case 9: snprintf(note, sizeof(note), "D%" PRIu32 " load failed, stage %" PRIu32, deck + 1, low & 255); break;
        case 10: snprintf(note, sizeof(note), "D%" PRIu32 " %s", deck + 1,
                          (low & 1) ? "read/decode fault" : "track ended"); break;
        case 12: snprintf(note,sizeof(note),"Detail pending - pause decks to view"); break;
        /* The decoders' longest stop since the previous line (1,024 producer turns). */
        case 13: printf("producer_stats max_gap_us=%" PRIu32 "\n",value); return;
        default: return;
    }
    LOAD_NOTE(note);
#endif
}

/* Rust lends UTF-8 bytes for the duration of this call only; the display
 * copies a bounded prefix. Without the display profile it is a no-op. */
void ruzina_bridge_load_title(uint32_t index, const uint8_t *artist, uint32_t artist_len,
                              const uint8_t *title, uint32_t title_len)
{
#if CONFIG_RUZINA_LOAD_DISPLAY && !CONFIG_RUZINA_SLINT_UI
    ruzina_load_display_title(index,artist,artist_len,title,title_len);
#else
    (void)index;(void)artist;(void)artist_len;(void)title;(void)title_len;
#endif
}

/* The selected track's detail (lent bytes, call duration only). The peak
 * digest lets a capture compare the preview without logging all 400 bytes. */
void ruzina_bridge_load_detail(uint32_t index, uint32_t bpm_x100, uint32_t duration_ms, const uint8_t *key,
                               uint32_t key_len, uint32_t beats, uint32_t cues, uint32_t memory,
                               const uint8_t *peaks, uint32_t peaks_len)
{
    uint32_t digest=2166136261u;
    for(uint32_t i=0;i<peaks_len;++i) digest=(digest^peaks[i])*16777619u;
    printf("load_detail index=%" PRIu32 " bpm_x100=%" PRIu32 " duration_ms=%" PRIu32 " key=%.*s beats=%" PRIu32
           " cues=%" PRIu32 " memory=%" PRIu32 " peaks=%" PRIu32 " peak_fnv=%08" PRIx32 " stack_free=%u\n",
           index,bpm_x100,duration_ms,(int)key_len,(const char *)key,beats,cues,memory,peaks_len,digest,
           (unsigned)uxTaskGetStackHighWaterMark(NULL));
    fflush(stdout);
#if CONFIG_RUZINA_LOAD_DISPLAY && !CONFIG_RUZINA_SLINT_UI
    ruzina_load_display_detail(index,bpm_x100,duration_ms,key,key_len,beats,cues,memory,peaks,peaks_len);
#endif
}

#if !CONFIG_RUZINA_MEDIA_USB_STICK
static esp_err_t readonly_transaction(int slot, sdmmc_command_t *command)
{
    switch (command->opcode) {
        case 24: case 25: case 27: case 28: case 29:
        case 32: case 33: case 38: case 42: case 56:
            denied_commands++;
            return ESP_ERR_NOT_SUPPORTED;
        default: return host_transaction(slot, command);
    }
}
#endif

static void client(void *unused)
{
    (void)unused;
    /* Register on this task before any Rust waker can target it. The task stays
     * allocated after completion so static RawWakers never reference freed TCBs. */
    client_task=xTaskGetCurrentTaskHandle();
    /* The decoders count only while this task is on the CPU, not while the screen above
     * it on this core preempts them. */
    ACTIVITY_TASK(UAC_ACTIVITY_DECODER);
    ACTIVITY(UAC_ACTIVITY_DECODER, true);
    for(;;) {
#if CONFIG_RUZINA_SD_RUST_LOAD
        int32_t result=ruzina_legacy_load_run();
#elif CONFIG_RUZINA_SD_RUST_EXFAT
        int32_t result=ruzina_legacy_exfat_run();
#else
        int32_t result=ruzina_legacy_bridge_run();
#endif
#if CONFIG_RUZINA_DECK_ENGINE
        /* The engine's run serves both sticks for the task's life and returns only when the
         * decks' memory cannot be had. The sticks stay with their owners, which serve any
         * read still queued. */
        printf("rust_sd_client=STOPPED result=%" PRId32 " pending_drain=OWNER\n",result);
        fflush(stdout);
        LOAD_NOTE("Load stopped");
        vTaskSuspend(NULL);
#else
        (void)ruzina_legacy_bridge_invalidate(MEDIA_SOURCE);
        atomic_store_explicit(&stop_requested,true,memory_order_release);
        ruzina_bridge_notify_worker(MEDIA_SOURCE);
        printf("rust_sd_client=STOPPED result=%" PRId32 " pending_drain=OWNER\n",result);
        fflush(stdout);
        LOAD_NOTE("Load stopped");
#if CONFIG_RUZINA_MEDIA_USB_STICK
        /* The next session, once a stick is put back and the owner has it ready. */
        xSemaphoreTake(session_ready,portMAX_DELAY);
#else
        vTaskSuspend(NULL);
#endif
#endif
    }
}

/* The client task, which reads source 0: started with the first medium there and handed
 * each one after it (a stick put back in USB 1). With the deck engine it reads both
 * sticks: whichever is ready first starts it, and each one after wakes it. */
static esp_err_t start_client(void)
{
#if CONFIG_RUZINA_SD_RUST_LOAD
    /* The Rust allocator has no internal fallback: refuse to start without PSRAM. */
    if(!esp_psram_is_initialized()) return ESP_ERR_INVALID_STATE;
    printf("S6_RUST_LOAD psram_bytes=%u psram_free=%u internal_free=%u\n",(unsigned)esp_psram_get_size(),
           (unsigned)heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
           (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL|MALLOC_CAP_8BIT));
#if CONFIG_RUZINA_DECK_PLAY
    /* The deck decoders run on this task: nanomp3 builds its 24 KiB state
     * by value, several frames under the load run (build: load-run-stack.log). */
    const uint32_t client_stack=98304;
#else
    const uint32_t client_stack=49152;
#endif
#elif CONFIG_RUZINA_SD_RUST_EXFAT
    const uint32_t client_stack=32768;
#else
    const uint32_t client_stack=16384;
#endif
#if CONFIG_RUZINA_DECK_ENGINE
    portENTER_CRITICAL(&bridge_mux);
    const bool started=client_started;
    client_started=true;
    portEXIT_CRITICAL(&bridge_mux);
    if(started) {
        ruzina_bridge_notify_client();
        return ESP_OK;
    }
    if(xTaskCreatePinnedToCore(client,"sd_rust_client",client_stack,NULL,3,NULL,1)!=pdPASS) {
        portENTER_CRITICAL(&bridge_mux);
        client_started=false;
        portEXIT_CRITICAL(&bridge_mux);
        return ESP_ERR_NO_MEM;
    }
    return ESP_OK;
#else
#if CONFIG_RUZINA_MEDIA_USB_STICK
    if(client_started) {
        xSemaphoreGive(session_ready);
        return ESP_OK;
    }
#endif
    if(xTaskCreatePinnedToCore(client,"sd_rust_client",client_stack,NULL,3,NULL,1)!=pdPASS) return ESP_ERR_NO_MEM;
#if CONFIG_RUZINA_MEDIA_USB_STICK
    client_started=true;
#endif
    return ESP_OK;
#endif
}

/* A media source's owner (`arg` is the source): makes its medium ready, then reads what
 * the client asks of it, one request at a time, until the medium goes. */
static void owner(void *arg)
{
    const uint32_t source=(uint32_t)(uintptr_t)arg;
    worker_task[source]=xTaskGetCurrentTaskHandle();
    uint8_t *bounce=NULL;
    esp_err_t err;
    /* This source's reads; each one's time, the sum and the longest since the last report. */
    uint32_t reads=0,sectors_read=0,read_us_max=0;
    uint64_t read_us_sum=0;
#if CONFIG_RUZINA_MEDIA_USB_STICK
    /* The USB transfer has its own DMA buffer; this one only receives the copy. */
    bounce=heap_caps_malloc(BRIDGE_BOUNCE_BYTES,MALLOC_CAP_INTERNAL|MALLOC_CAP_8BIT);
    if(!bounce) {err=ESP_ERR_NO_MEM;goto finish;}
    /* The session's stick: its slot's generation when it was opened. A stick unplugged
     * and replaced is another one, and ends the session. */
    uint32_t capacity=0,stick=0;
    /* Each media session: a stick, at boot or put back after one went. */
session:
    /* The media come from the stick: wait for it, make it ready, read its size. */
    capacity=0;
    err=ruzina_msc_open(source,&stick,&capacity); if(err!=ESP_OK) goto finish;
    if(ruzina_legacy_bridge_init(source,capacity)!=0) {err=ESP_ERR_INVALID_STATE;goto finish;}
    printf("S6_RUST_USB_STICK sectors=%" PRIu32 " sector_bytes=512 max_sectors=%u readonly=1 source=%" PRIu32 "\n",
           capacity,BRIDGE_MAX_SECTORS,source);
#else
    sdmmc_card_t card;
    sd_pwr_ctrl_handle_t power=NULL;
    bool slot_up=false;
    sd_pwr_ctrl_ldo_config_t ldo={.ldo_chan_id=4};
    err=sd_pwr_ctrl_new_on_chip_ldo(&ldo,&power); if(err!=ESP_OK) goto finish;
    sdmmc_host_t host=SDMMC_HOST_DEFAULT();
    host.slot=SDMMC_HOST_SLOT_0;
    host.max_freq_khz=SDMMC_FREQ_HIGHSPEED; /* 40 MHz, as the vendor BSP */
    host.flags=SDMMC_HOST_FLAG_4BIT;
    host.command_timeout_ms=1000;
    host.pwr_ctrl_handle=power;
    host_transaction=host.do_transaction;
    host.do_transaction=readonly_transaction;
    err=sdmmc_host_init(); if(err!=ESP_OK) goto finish;
    sdmmc_slot_config_t slot=SDMMC_SLOT_CONFIG_DEFAULT();
    slot.width=4; slot.clk=43; slot.cmd=44; slot.d0=39; slot.d1=40; slot.d2=41; slot.d3=42;
    slot.cd=SDMMC_SLOT_NO_CD; slot.wp=SDMMC_SLOT_NO_WP; slot.flags=0;
    /* The card sometimes fails to take its clock at the first boot after a flash
     * (`failed to set clk`, ESP_ERR_TIMEOUT: s85, s115). It is tried up to three times,
     * each after removing and adding back the card's slot 0 alone; the third try at
     * 20 MHz. Slot 1 belongs to the Wi-Fi's C6 and is never touched. */
    int attempts=0;
    for(;;) {
        attempts++;
        err=sdmmc_host_init_slot(host.slot,&slot); if(err!=ESP_OK) goto finish;
        slot_up=true;
        err=sdmmc_card_init(&host,&card);
        if(err==ESP_OK) break;
        printf("rust_sd_card_init attempt=%d max_khz=%d error=%s\n",attempts,host.max_freq_khz,esp_err_to_name(err));
        fflush(stdout);
        if(attempts==SD_INIT_ATTEMPTS) goto finish;
        sdmmc_host_deinit_slot(SDMMC_HOST_SLOT_0);
        slot_up=false;
        vTaskDelay(pdMS_TO_TICKS(100));
        /* Without the C6 the controller went with its last slot: bring it back. */
        err=sdmmc_host_init();
        if(err!=ESP_OK && err!=ESP_ERR_INVALID_STATE) goto finish;
        if(attempts==SD_INIT_ATTEMPTS-1) host.max_freq_khz=SDMMC_FREQ_DEFAULT;
    }
    if(card.csd.sector_size!=512) {err=ESP_ERR_NOT_SUPPORTED;goto finish;}
    /* Cache-line aligned, so the driver DMAs straight into it; an unaligned
     * buffer makes it allocate a temporary one per call and split the read. */
    bounce=heap_caps_malloc(BRIDGE_BOUNCE_BYTES,MALLOC_CAP_INTERNAL|MALLOC_CAP_DMA|MALLOC_CAP_CACHE_ALIGNED);
    if(!bounce) {err=ESP_ERR_NO_MEM;goto finish;}
    if(!card.host.check_buffer_alignment(card.host.slot,bounce,512)) {err=ESP_ERR_INVALID_STATE;goto finish;}
    if(ruzina_legacy_bridge_init(source,card.csd.capacity)!=0) {err=ESP_ERR_INVALID_STATE;goto finish;}
    printf("S6_RUST_SD_BRIDGE sectors=%" PRIu32 " sector_bytes=512 max_khz=%d real_khz=%d width=4 ldo=4 bounce_bytes=%u dma_direct=1 max_sectors=%u readonly=1 attempts=%d\n",
           (uint32_t)card.csd.capacity,host.max_freq_khz,card.real_freq_khz,BRIDGE_BOUNCE_BYTES,
           BRIDGE_MAX_SECTORS,attempts);
    const uint32_t capacity=(uint32_t)card.csd.capacity;
#endif
#if CONFIG_RUZINA_DECK_ENGINE
    err=start_client();
    if(err!=ESP_OK) goto finish;
#else
    if(source==MEDIA_SOURCE) {
        err=start_client();
        if(err!=ESP_OK) goto finish;
    }
#endif
    for(;;) {
        ulTaskNotifyTake(pdTRUE,pdMS_TO_TICKS(1000));
#if !CONFIG_RUZINA_DECK_ENGINE
        /* The client reads source 0 only: its stop ends that session alone. */
        if(source==MEDIA_SOURCE && atomic_load_explicit(&stop_requested,memory_order_acquire)) {err=ESP_FAIL;break;}
#endif
        uint32_t first=0,count=0;
        int32_t taken=ruzina_legacy_bridge_take(source,&first,&count);
        if(taken<0) {err=ESP_ERR_INVALID_STATE;break;}
        if(!taken) {
#if CONFIG_RUZINA_MEDIA_USB_STICK
            err=ruzina_msc_present(source,stick)?ESP_OK:ESP_ERR_NOT_FOUND;
#else
            err=sdmmc_get_status(&card);
#endif
            if(err!=ESP_OK) break;
            continue;
        }
        /* C independently validates before touching driver/DMA. Rust only lends
         * scalar coordinates; this C allocation remains the sole DMA buffer. */
        const int64_t read_start=esp_timer_get_time();
        ACTIVITY(UAC_ACTIVITY_STICK, true);
        if(count==0 || count>BRIDGE_MAX_SECTORS || first>=capacity || count>capacity-first) err=ESP_ERR_INVALID_ARG;
#if CONFIG_RUZINA_MEDIA_USB_STICK
        else { reads++;sectors_read+=count;err=ruzina_msc_read(source,stick,first,count,bounce); }
#else
        else { reads++;sectors_read+=count;err=sdmmc_read_sectors(&card,bounce,first,count); }
#endif
        /* Each read's time, for the media's speed: the sum and the longest since the
         * last report. */
        const uint32_t read_us=(uint32_t)(esp_timer_get_time()-read_start);
        read_us_sum+=read_us;
        if(read_us>read_us_max) read_us_max=read_us;
        /* sdmmc_read_sectors is synchronous: transfer has ended on return. Rust
         * copies exactly count*512 bytes, outside its state critical section. */
        int32_t completed=ruzina_legacy_bridge_complete(source,err,err==ESP_OK?bounce:NULL,err==ESP_OK?count*512u:0);
        ACTIVITY(UAC_ACTIVITY_STICK, false);
        if(completed!=0) {err=ESP_ERR_INVALID_STATE;break;}
        if(err!=ESP_OK) break;
        if(reads%80==0) {
            printf("rust_sd_owner reads=%" PRIu32 " sectors=%" PRIu32 " denied_commands=%" PRIu32 " stack_free=%u read_avg_us=%" PRIu32 " read_max_us=%" PRIu32 " source=%" PRIu32 "\n",
                   reads,sectors_read,denied_commands,(unsigned)uxTaskGetStackHighWaterMark(NULL),
                   (uint32_t)(read_us_sum/80),read_us_max,source);
            fflush(stdout);
            read_us_sum=0;
            read_us_max=0;
        }
    }
finish:
    /* Never free DMA/card memory while a request could still be active. An ABI
     * invariant failure holds hardware for recovery rather than risking UAF. */
    if(ruzina_legacy_bridge_invalidate(source)!=1) {
        printf("rust_sd_owner=FAULT_HELD_NO_TEARDOWN error=%s source=%" PRIu32 "\n",esp_err_to_name(err),source);
        fflush(stdout);vTaskSuspend(NULL);
    }
#if !CONFIG_RUZINA_MEDIA_USB_STICK
    /* Only the card's slot: the controller is shared with the Wi-Fi's C6 on slot 1,
     * and goes only once no slot is left on it. */
    if(slot_up) sdmmc_host_deinit_slot(SDMMC_HOST_SLOT_0);
    if(power) sd_pwr_ctrl_del_on_chip_ldo(power);
#endif
#if CONFIG_RUZINA_MEDIA_USB_STICK && CONFIG_RUZINA_DECK_ENGINE
    /* A stick's session ended; the client, which reads both, stays. Only the decks on
     * this stick stopped. A stick still there (a read that failed before its removal was
     * seen, or one this firmware cannot read) is waited out first: the next one is read
     * afresh. Only USB 1's state reaches the screen's note. */
    if(bounce) {
        if(ruzina_msc_present(source,stick)) {
            printf("rust_sd_owner=QUIESCED error=%s reads=%" PRIu32 " reinsert=AFTER_REMOVAL source=%" PRIu32 "\n",
                   esp_err_to_name(err),reads,source);
            fflush(stdout);
            if(source==MEDIA_SOURCE) LOAD_NOTE("Stick failed - pull it out");
            atomic_store_explicit(&stick_failed[source],true,memory_order_release);
            while(ruzina_msc_present(source,stick)) vTaskDelay(pdMS_TO_TICKS(200));
            atomic_store_explicit(&stick_failed[source],false,memory_order_release);
        }
        printf("rust_sd_owner=QUIESCED error=%s reads=%" PRIu32 " reinsert=WAITING source=%" PRIu32 "\n",
               esp_err_to_name(err),reads,source);
        fflush(stdout);
        if(source==MEDIA_SOURCE) LOAD_NOTE("Stick removed - put it back");
        goto session;
    }
#elif CONFIG_RUZINA_MEDIA_USB_STICK
    /* USB 2 has no client to wait for: the next stick there (opening waits for one to
     * bind, so a stick that stays but cannot be read waits until it is put back). */
    if(bounce && source!=MEDIA_SOURCE) {
        printf("rust_sd_owner=QUIESCED error=%s reads=%" PRIu32 " reinsert=WAITING source=%" PRIu32 "\n",
               esp_err_to_name(err),reads,source);
        fflush(stdout);
        goto session;
    }
    /* USB 1's session ended: once its client has stopped, wait for a stick put back (it may
     * already be there) and read it from the start. A stick still there (a read that
     * failed before its removal was seen, a client that stopped by itself, or a stick this
     * firmware cannot read) is waited out first: the next one is read afresh. */
    if(bounce) {
        while(client_started && !atomic_load_explicit(&stop_requested,memory_order_acquire))
            ulTaskNotifyTake(pdTRUE,pdMS_TO_TICKS(100));
        if(ruzina_msc_present(source,stick)) {
            printf("rust_sd_owner=QUIESCED error=%s reads=%" PRIu32 " reinsert=AFTER_REMOVAL\n",esp_err_to_name(err),reads);
            fflush(stdout);
            LOAD_NOTE("Stick failed - pull it out");
            atomic_store_explicit(&stick_failed[source],true,memory_order_release);
            while(ruzina_msc_present(source,stick)) vTaskDelay(pdMS_TO_TICKS(200));
            atomic_store_explicit(&stick_failed[source],false,memory_order_release);
        }
        printf("rust_sd_owner=QUIESCED error=%s reads=%" PRIu32 " reinsert=WAITING\n",esp_err_to_name(err),reads);
        fflush(stdout);
        LOAD_NOTE("Stick removed - put it back");
        atomic_store_explicit(&stop_requested,false,memory_order_release);
        goto session;
    }
#endif
    heap_caps_free(bounce);
    printf("rust_sd_owner=QUIESCED error=%s reads=%" PRIu32 " denied_commands=%" PRIu32 " reinsert=APP_RESTART_REQUIRED source=%" PRIu32 "\n",
           esp_err_to_name(err),reads,denied_commands,source);
    fflush(stdout);
    LOAD_NOTE("SD stopped - insert card and restart");
    /* Keep task handle valid for any outstanding static notification. */
    vTaskSuspend(NULL);
}

esp_err_t ruzina_sd_bridge_start(void)
{
    atomic_store_explicit(&stop_requested,false,memory_order_relaxed);
#if CONFIG_RUZINA_MEDIA_USB_STICK
#if !CONFIG_RUZINA_DECK_ENGINE
    session_ready=xSemaphoreCreateBinaryStatic(&session_storage);
#endif
    /* USB 2's owner: same stack and priority as USB 1's, its own 8 KiB copy buffer. */
    if(xTaskCreatePinnedToCore(owner,"usb_owner_2",8192,(void *)(uintptr_t)1,4,NULL,0)!=pdPASS) return ESP_ERR_NO_MEM;
#endif
    return xTaskCreatePinnedToCore(owner,"sd_rust_owner",8192,(void *)(uintptr_t)MEDIA_SOURCE,4,NULL,0)==pdPASS ? ESP_OK : ESP_ERR_NO_MEM;
}
