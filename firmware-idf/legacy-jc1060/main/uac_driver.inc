#include "uac_timing.h"
/* Rust (controller_audio.rs); every call runs on the client task. */
extern int32_t ruzina_legacy_uac_select(const uint8_t *config, uint32_t len, int32_t high_speed, uint32_t *out);
extern uint32_t ruzina_legacy_uac_control(uint32_t step, uint8_t *out);
extern uint32_t ruzina_legacy_uac_fill(uint8_t *buffer, uint32_t capacity, uint32_t *sizes, uint32_t packets);
extern void ruzina_legacy_uac_stats(uint32_t *out);
extern void ruzina_legacy_uac_reject(uint32_t *out);
extern int32_t ruzina_legacy_uac_feedback(const uint8_t *bytes, uint32_t len);
extern void ruzina_legacy_uac_feedback_stats(uint32_t *out);
extern uint32_t ruzina_legacy_uac2_clock_begin(uint8_t *out, uint32_t *reply);
extern int32_t ruzina_legacy_uac2_clock_done(int32_t ok, const uint8_t *bytes, uint32_t len, uint32_t now_ms,
                                             uint8_t *out, uint32_t *out_len, uint32_t *reply, uint32_t *wait_ms);
extern void ruzina_legacy_uac2_clock_status(uint32_t *out);
#if CONFIG_RUZINA_DECK_PLAY
extern void ruzina_legacy_play_diagnostics(uint32_t *out);
#endif
#if CONFIG_RUZINA_DECK_MIX
#include <stdatomic.h>
#include "esp_timer.h"
#include "fill_gap.h"
#if CONFIG_RUZINA_DECK_ENGINE
#include "esp_heap_caps.h"
#endif
/* Rust (deck_mix.rs): rendered frames, underrun blocks per deck, buffered
 * frames and rate per deck, limited MAIN samples. */
extern void ruzina_legacy_mix_stats(uint32_t *out);
#if CONFIG_RUZINA_DECK_ENGINE
/* Rust (deck_engine.rs, deck_mix.rs): position ms and flags per deck;
 * unexecuted effects and refused loads. */
extern void ruzina_legacy_engine_status(uint32_t *out);
extern void ruzina_legacy_engine_counters(uint32_t *out);
/* Rust (deck_mix.rs): Censor per deck: blocks held, starts, backward frames, history
 * edges, forced ends. */
extern void ruzina_legacy_censor_stats(uint32_t *out);
#endif
/* Longest Rust fill of one transfer (six 1 ms packets of both decks). */
static uint32_t uac_fill_max_us;
static uac_fill_timing_t uac_fill_timing;
static bool uac_any_iso_submitted;
#elif CONFIG_RUZINA_DECK_PLAY
/* Rust (deck_play.rs): played frames, underrun packets, buffered frames, rate. */
extern void ruzina_legacy_play_stats(uint32_t *out);
#endif

/* Four isochronous OUT transfers of six 1 ms packets keep 24 ms queued. At
 * high speed a 1 ms bInterval is 8 microframes, and esp-usb fits at most
 * (64 - 3) microframes per ISOC transfer, so 7 packets is the hard ceiling:
 * 8 failed on the board with ESP_ERR_INVALID_SIZE. A UAC2 alternate sends a
 * packet every 125 us microframe: 48 of them are the same 6 ms per transfer,
 * within the 61. */
#define UAC_TRANSFERS 4
#define UAC_MAX_PACKETS 48
static int uac_packets = 6;
enum { UAC_OFF = -1, UAC_SET_ALT, UAC_SET_RATE, UAC_STREAMING, UAC_CLOCK };
static usb_transfer_t *uac_ctrl, *uac_iso[UAC_TRANSFERS];
static bool uac_ctrl_busy, uac_iso_busy[UAC_TRANSFERS];
static uint8_t uac_interface = 0xff;
static int uac_step = UAC_OFF;
/* interface, alt, endpoint, mps, channels, bytes, rate, freq_control, feedback endpoint
 * (0: none), feedback refresh exponent (UAC1) or interval (UAC2), UAC2 clock source and
 * its AudioControl interface */
static uint32_t uac_info[12];
/* 1: UAC1, 2: UAC2 (clock negotiated over EP0 first; it does not stream yet). */
static int32_t uac_kind;
/* The UAC2 clock request to send, and when, while the clock settles after SET CUR. */
static uint8_t uac_clock_setup[12];
static uint32_t uac_clock_len, uac_clock_reply;
static bool uac_clock_waiting;
static TickType_t uac_clock_at;
/* An asynchronous device's explicit feedback: one 3-byte isochronous IN packet per frame,
 * kept in flight beside the OUT pool while the stream runs. */
static usb_transfer_t *uac_fb;
static bool uac_fb_busy;
static uint32_t uac_fb_errors;
static uint32_t uac_completed, uac_iso_errors, uac_packet_errors, uac_ctrl_errors, uac_fill_errors;
static uint32_t uac_submit_errors, uac_generation;
#if CONFIG_RUZINA_PRODUCER_PROFILE
#include "producer_service.h"
extern uint32_t ruzina_legacy_producer_profile_snapshot(uint32_t *out,uint32_t len);
static producer_service_t producer_service;
#endif
static uac_recovery_t uac_health;
static bool uac_report_pending;
static uint32_t uac_log_drops;
#if CONFIG_RUZINA_UAC_PROFILE
#include "uac_profile_record.h"
extern void ruzina_legacy_uac_profile_begin(void);
extern uint32_t ruzina_legacy_uac_profile_end(uint32_t *out,uint32_t len);
extern uint32_t ruzina_legacy_fx_word(void);
extern uint32_t ruzina_legacy_keylock_starts(void);
static uac_profile_record_t uac_profile_worst, uac_profile_over, uac_profile_headroom;
static uac_profile_distribution_t uac_profile_distribution;
static uac_profile_classes_t uac_profile_classes;
/* The overlap counts go to the logger beside its queue, not in the snapshot both tasks keep
 * on their stacks: the report copies them only once the logger has printed the last. */
static uac_profile_overlap_t uac_profile_overlap, uac_profile_overlap_logged;
static _Atomic bool uac_profile_overlap_handed;
static uac_sched_stamp_t uac_cal_before,uac_cal_after;
static uac_irq_stamp_t uac_irq_cal_before,uac_irq_cal_after;
static uint32_t uac_cal_generation;
static bool uac_cal_passed,uac_irq_cal_passed;
static uint32_t uac_profile_ordinal;
static bool uac_profile_seen, uac_profile_over_seen, uac_profile_headroom_seen;
#endif
typedef struct { uint32_t generation; unsigned slot; } uac_context_t;
static uac_context_t uac_context[UAC_TRANSFERS], uac_control_context, uac_fb_context;
static void uac_start_stream(enum uac_fill_phase phase);
static void uac_begin_selected(void);
#if CONFIG_RUZINA_DECK_ENGINE
extern uint32_t ruzina_legacy_resources_state(void);
static bool uac_wait_resources;
#endif

static void uac_start_poll(void)
{
#if CONFIG_RUZINA_DECK_ENGINE
    if (!uac_wait_resources) return;
    if (gone || !device) { uac_wait_resources=false; return; }
    uint32_t state=ruzina_legacy_resources_state();
    if (state==0 || state==1) return;
#if CONFIG_RUZINA_MEDIA_USB_STICK
    /* The stick went before the decks were ready: a stick put back prepares them again. */
    if (state==3) return;
#endif
    uac_wait_resources=false;
    if (state!=2) {
        uac_step=UAC_OFF; uac_health.state=UAC_HEALTH_FAULT_HELD;
        printf("usb_uac unavailable=RESOURCE_INIT_FAILED\n"); return;
    }
    uac_begin_selected();
#endif
}

#if CONFIG_RUZINA_DECK_MIX
/* The fills as the screen's core sees them (fill_gap.h): odd edges while one runs, the
 * last one's start and end, and the period between them. The screen waits for a gap
 * before each step of memory work, asleep, so the decoders keep their core meanwhile;
 * the fill's end wakes it. */
static _Atomic uint32_t uac_fill_edges, uac_fill_start_us, uac_fill_end_us, uac_fill_period_us;
static _Atomic(TaskHandle_t) uac_gap_waiter;
/* The decoders wait the same way, on a semaphore of their own: their task's notifications
 * wake the Rust executor, and a wait here must not take those. */
static _Atomic(SemaphoreHandle_t) uac_decoder_gap;
static _Atomic bool uac_decoder_waiting;
static void uac_fill_began(uint32_t now)
{
    const uint32_t previous=atomic_load_explicit(&uac_fill_start_us,memory_order_relaxed);
    atomic_store_explicit(&uac_fill_period_us,
        fill_gap_period(previous,now,atomic_load_explicit(&uac_fill_period_us,memory_order_relaxed)),
        memory_order_relaxed);
    atomic_store_explicit(&uac_fill_start_us,now,memory_order_relaxed);
    atomic_fetch_add_explicit(&uac_fill_edges,1,memory_order_acq_rel);
}
static void uac_fill_ended(uint32_t now)
{
    atomic_store_explicit(&uac_fill_end_us,now,memory_order_relaxed);
    atomic_fetch_add_explicit(&uac_fill_edges,1,memory_order_acq_rel);
    TaskHandle_t waiter=atomic_load_explicit(&uac_gap_waiter,memory_order_acquire);
    if (waiter) xTaskNotifyGive(waiter);
    SemaphoreHandle_t decoder=atomic_load_explicit(&uac_decoder_gap,memory_order_acquire);
    if (decoder && atomic_load_explicit(&uac_decoder_waiting,memory_order_acquire)) xSemaphoreGive(decoder);
}
static fill_gap_t uac_fill_gap(void)
{
    return (fill_gap_t){.running=(atomic_load_explicit(&uac_fill_edges,memory_order_acquire)&1u)!=0,
        .start_us=atomic_load_explicit(&uac_fill_start_us,memory_order_relaxed),
        .end_us=atomic_load_explicit(&uac_fill_end_us,memory_order_relaxed),
        .period_us=atomic_load_explicit(&uac_fill_period_us,memory_order_relaxed)};
}
/* The screen's task only: returns once a step of `budget_us` may start, after at most
 * three fills or ticks; the microseconds it waited. */
uint32_t ruzina_uac_wait_gap(uint32_t budget_us)
{
    const uint32_t start=(uint32_t)esp_timer_get_time();
    TaskHandle_t self=xTaskGetCurrentTaskHandle();
    for (unsigned turn=0;turn<3;++turn) {
        (void)ulTaskNotifyTake(pdTRUE,0);
        atomic_store_explicit(&uac_gap_waiter,self,memory_order_release);
        if (fill_gap_open(uac_fill_gap(),(uint32_t)esp_timer_get_time(),budget_us)) break;
        (void)ulTaskNotifyTake(pdTRUE,1);
    }
    atomic_store_explicit(&uac_gap_waiter,NULL,memory_order_release);
    return (uint32_t)esp_timer_get_time()-start;
}
/* The decoders' task only, before a decode turn of up to `budget_us`: as
 * ruzina_uac_wait_gap. On s230p a decoder running during a Master Tempo fill took 3.9 % of
 * them over 3 ms, and 40 % with a screen frame as well. */
uint32_t ruzina_uac_decoder_wait_gap(uint32_t budget_us)
{
    static StaticSemaphore_t storage;
    SemaphoreHandle_t gap=atomic_load_explicit(&uac_decoder_gap,memory_order_acquire);
    if (!gap) {
        gap=xSemaphoreCreateBinaryStatic(&storage);
        atomic_store_explicit(&uac_decoder_gap,gap,memory_order_release);
    }
    const uint32_t start=(uint32_t)esp_timer_get_time();
    for (unsigned turn=0;turn<3;++turn) {
        (void)xSemaphoreTake(gap,0);
        atomic_store_explicit(&uac_decoder_waiting,true,memory_order_release);
        if (fill_gap_open(uac_fill_gap(),(uint32_t)esp_timer_get_time(),budget_us)) break;
        (void)xSemaphoreTake(gap,1);
    }
    atomic_store_explicit(&uac_decoder_waiting,false,memory_order_release);
    return (uint32_t)esp_timer_get_time()-start;
}
#endif

static bool uac_refill(usb_transfer_t *transfer, enum uac_fill_phase phase)
{
    uint32_t sizes[UAC_MAX_PACKETS];
#if CONFIG_RUZINA_UAC_PROFILE
    if (phase==UAC_FILL_CALLBACK) uac_timing_increment(&uac_profile_ordinal);
    uac_profile_record_t profile={.generation=uac_generation,.phase=(uint32_t)phase,
        .ordinal=phase==UAC_FILL_CALLBACK ? uac_profile_ordinal : 0,
        .uptime_us=(uint32_t)esp_timer_get_time(),.health=(uint32_t)uac_health.state,
        .catalog=ruzina_uac_catalog_phase(),.log_drops=uac_log_drops};
    for (unsigned i=0;i<UAC_TRANSFERS;++i) if (uac_iso_busy[i]) profile.pool_mask |= 1u<<i;
    ruzina_legacy_engine_status(profile.flags);
    profile.fx=ruzina_legacy_fx_word();
    bool bound=ruzina_uac_sched_bind(xTaskGetCurrentTaskHandle());
    ruzina_legacy_uac_profile_begin();
    uac_sched_stamp_t sched_before=ruzina_uac_sched_stamp();
    uac_irq_stamp_t irq_before=ruzina_uac_irq_stamp();
    const uac_activity_stamp_t activity_before=ruzina_uac_activity_stamp();
#endif
#if CONFIG_RUZINA_DECK_MIX
    int64_t start = esp_timer_get_time();
    uac_fill_began((uint32_t)start);
#endif
    uint32_t bytes = ruzina_legacy_uac_fill(transfer->data_buffer, (uint32_t)transfer->data_buffer_size,
                                            sizes, (uint32_t)uac_packets);
#if CONFIG_RUZINA_DECK_MIX
    int64_t elapsed = esp_timer_get_time() - start;
    uint32_t took = elapsed > UINT32_MAX ? UINT32_MAX : (uint32_t)elapsed;
    uac_fill_ended((uint32_t)(start + elapsed));
#if CONFIG_RUZINA_UAC_PROFILE
    const uac_activity_stamp_t activity_after=ruzina_uac_activity_stamp();
    uac_irq_stamp_t irq_after=ruzina_uac_irq_stamp();
    uac_sched_stamp_t sched_after=ruzina_uac_sched_stamp();
    profile.whole_us=took;
    profile.overlap=uac_profile_overlap_of(activity_before,activity_after);
    profile.rust_valid=ruzina_legacy_uac_profile_end(profile.rust,UAC_PROFILE_WORDS)==UAC_PROFILE_WORDS;
    /* What happened during the fill itself: a keylock started over (flag 512). */
    const uint32_t starts=ruzina_legacy_keylock_starts();
    if(starts&1u) profile.flags[1]|=512u;
    if(starts&2u) profile.flags[3]|=512u;
    uac_profile_schedule(&profile,sched_before,sched_after);
    profile.calibration_passed=uac_cal_passed && uac_cal_generation==uac_generation;
    profile.sched_valid &= bound && profile.calibration_passed;
    uac_profile_interrupts(&profile,irq_before,irq_after);
    profile.irq_calibration_passed=uac_irq_cal_passed && uac_cal_generation==uac_generation;
    profile.irq_valid &= profile.irq_calibration_passed;
    if (phase==UAC_FILL_CALLBACK) {
        uac_profile_distribute(&uac_profile_distribution,&profile);
        uac_profile_overlap_count(&uac_profile_overlap,uac_profile_classify(&uac_profile_classes,&profile),&profile);
        if (!uac_profile_seen || took>uac_profile_worst.whole_us) { uac_profile_worst=profile;uac_profile_seen=true; }
        if (took>=6000) { uac_profile_over=profile;uac_profile_over_seen=true; }
        if (took>3000 && took<6000) { uac_profile_headroom=profile;uac_profile_headroom_seen=true; }
    }
#endif
    if (took > uac_fill_max_us) uac_fill_max_us = took;
    uac_timing_record(&uac_fill_timing,phase,took,uac_any_iso_submitted,!bytes);
#else
    (void)phase;
#endif
    if (!bytes) { uac_fill_errors++; return false; }
    for (int i = 0; i < uac_packets; ++i) transfer->isoc_packet_desc[i].num_bytes = (int)sizes[i];
    transfer->num_bytes = (int)bytes;
    return true;
}

static void uac_iso_done(usb_transfer_t *transfer)
{
    const uac_context_t *context = transfer->context;
    if (!uac_recovery_current(&uac_health, context->generation)) return;
#if CONFIG_RUZINA_PRODUCER_PROFILE
    producer_service_callback(&producer_service,(uint64_t)esp_timer_get_time());
#endif
    unsigned index = context->slot;
    uac_iso_busy[index] = false;
    if (transfer->status==USB_TRANSFER_STATUS_NO_DEVICE) {
        uac_health.state=UAC_HEALTH_STOPPING; uac_step=UAC_OFF; return;
    }
    if (transfer->status==USB_TRANSFER_STATUS_CANCELED && uac_health.state==UAC_HEALTH_STREAMING)
        uac_recovery_fault(&uac_health);
    if (transfer->status == USB_TRANSFER_STATUS_COMPLETED) {
        uac_completed++;
        /* A lost isochronous packet is a dropped millisecond, not a broken
         * endpoint: count it and keep streaming (no halt/flush/restart). */
        for (int i = 0; i < uac_packets; ++i)
            if (transfer->isoc_packet_desc[i].status != USB_TRANSFER_STATUS_COMPLETED)
                uac_packet_errors++;
    } else if (transfer->status != USB_TRANSFER_STATUS_NO_DEVICE
            && transfer->status != USB_TRANSFER_STATUS_CANCELED) {
        uac_iso_errors++; uac_recovery_fault(&uac_health);
    }
    /* Keep the stream running: refill this transfer and queue it again. */
    if (uac_step == UAC_STREAMING && uac_health.state == UAC_HEALTH_STREAMING && device && !gone) {
        if (!uac_refill(transfer,UAC_FILL_CALLBACK)) uac_recovery_fault(&uac_health);
        else if (usb_host_transfer_submit(transfer) == ESP_OK) {
            uac_iso_busy[index] = true; uac_recovery_healthy(&uac_health);
        }
        else { uac_submit_errors++; uac_recovery_fault(&uac_health); }
    }
    if (uac_completed && uac_completed % 1000 == 0) uac_report_pending = true;
}

/* Single latest snapshot: USB work never blocks on formatted serial output. */
typedef struct {
#if CONFIG_RUZINA_PRODUCER_PROFILE
    uint32_t producers[3*PRODUCER_PROFILE_WORDS],producer_mask;
    producer_service_t service;
#endif
    uint32_t completed, stats[3], iso_errors, packet_errors, submit_errors, log_drops;
    uint32_t feedback_endpoint, feedback[4], feedback_errors;
#if CONFIG_RUZINA_DECK_PLAY
    uint32_t diagnostics[4];
#endif
#if CONFIG_RUZINA_DECK_MIX
    uint32_t mix[8], fill_max_us;
    uint32_t generation;
    uac_fill_timing_t timing;
#if CONFIG_RUZINA_UAC_PROFILE
    uac_profile_record_t worst, over, headroom;
    uac_profile_distribution_t distribution;
    uac_profile_classes_t classes;
    uac_sched_stamp_t cal_before,cal_after;
    uac_irq_stamp_t irq_cal_before,irq_cal_after;
    uint32_t cal_generation;
    bool profile_seen, over_seen, headroom_seen, cal_passed, irq_cal_passed;
#endif
#if CONFIG_RUZINA_DECK_ENGINE
    uint32_t engine[4], counters[2], censor[10], usb_stack_free;
#endif
#elif CONFIG_RUZINA_DECK_PLAY
    uint32_t play[4];
#endif
} uac_log_snapshot_t;
static QueueHandle_t uac_log_queue;

#if CONFIG_RUZINA_UAC_PROFILE
static void uac_log_profile(const char *name,const uac_profile_record_t *r,bool seen) {
    bool partition=uac_profile_partition(r);
    printf("uac_profile kind=%s seen=%u gen=%" PRIu32 " ordinal=%" PRIu32 " uptime_us=%" PRIu32
           " phase=%" PRIu32 " busy=%" PRIu32 " health=%" PRIu32 " catalog=%" PRIu32
           " d1_flags=%" PRIu32 " d2_flags=%" PRIu32 " drops=%" PRIu32 " whole_us=%" PRIu32
           " rust_us=%" PRIu32 " partition_valid=%u outer_us=%" PRIu32 " packets=%" PRIu32 " blocks=%" PRIu32
           " sched_valid=%" PRIu32 " sched_window_us=%" PRIu32 " away_us=%" PRIu32 " switches=%" PRIu32
           " overlap=%" PRIu32 "\n",
           name,(unsigned)seen,r->generation,r->ordinal,r->uptime_us,r->phase,r->pool_mask,r->health,r->catalog,
           r->flags[1],r->flags[3],r->log_drops,r->whole_us,r->rust[0],(unsigned)partition,
           partition?r->whole_us-r->rust[0]:0,r->rust[2],r->rust[3],r->sched_valid,r->sched_window_us,r->sched_away_us,r->sched_switches,r->overlap);
    printf("uac_profile_cause kind=%s gen=%" PRIu32 " ordinal=%" PRIu32 " calibration=%" PRIu32
           " away_before=%" PRIu32 " away_after=%" PRIu32 " switches_before=%" PRIu32 " switches_after=%" PRIu32
           " irq_calibration=%" PRIu32 " irq_valid=%" PRIu32 " irq_window_us=%" PRIu32 " irq_dispatch_us=%" PRIu32 " irq_entries=%" PRIu32 " irq_nested=%" PRIu32 "\n",
           name,r->generation,r->ordinal,r->calibration_passed,r->sched_away_before,r->sched_away_after,
           r->sched_switches_before,r->sched_switches_after,r->irq_calibration_passed,r->irq_valid,r->irq_window_us,r->irq_us,r->irq_entries,r->irq_nested);
    static const char *const stages[8]={"init","transport","control","graph","progress","copy","pack","other"};
    for(unsigned i=0;i<8;++i)
        printf("uac_profile_stage kind=%s gen=%" PRIu32 " ordinal=%" PRIu32 " stage=%s us=%" PRIu32 " segments=%" PRIu32 "\n",
               name,r->generation,r->ordinal,stages[i],r->rust[4+i],r->rust[12+i]);
}
#endif

#if CONFIG_RUZINA_DECK_ENGINE
static void uac_log_resources(const uac_log_snapshot_t *sample)
{
    /* Heap walks and formatting stay on the low-priority logger, never
     * in an audio refill. Values are asynchronous global observations. */
    printf("engine_resources generation=%" PRIu32 " usb_stack_free=%" PRIu32
           " logger_stack_free=%u internal_free=%u internal_min=%u internal_largest=%u"
           " psram_free=%u psram_min=%u psram_largest=%u\n",
           sample->generation,sample->usb_stack_free,(unsigned)uxTaskGetStackHighWaterMark(NULL),
           (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL|MALLOC_CAP_8BIT),
           (unsigned)heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL|MALLOC_CAP_8BIT),
           (unsigned)heap_caps_get_largest_free_block(MALLOC_CAP_INTERNAL|MALLOC_CAP_8BIT),
           (unsigned)heap_caps_get_free_size(MALLOC_CAP_SPIRAM|MALLOC_CAP_8BIT),
           (unsigned)heap_caps_get_minimum_free_size(MALLOC_CAP_SPIRAM|MALLOC_CAP_8BIT),
           (unsigned)heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM|MALLOC_CAP_8BIT));
}
#endif

static void uac_log_task(void *unused)
{
    (void)unused;
    uac_log_snapshot_t sample;
    for (;;) {
        if (xQueueReceive(uac_log_queue, &sample, portMAX_DELAY) != pdTRUE) continue;
#if CONFIG_RUZINA_PRODUCER_PROFILE
        static const char *const producer_stages[]={"poll","decode","step","read","push","decode_other"};
        for(unsigned deck=0;deck<2;++deck) {
            if(!(sample.producer_mask & (1u<<deck))) {
                printf("producer_profile unavailable=1 deck=%u generation=%" PRIu32 "\n",deck+1,sample.generation);
                continue;
            }
            const uint32_t *p=&sample.producers[deck*PRODUCER_PROFILE_WORDS];
            printf("producer_profile deck=%u generation=%" PRIu32 " schema=%" PRIu32 " seq=%" PRIu32
                   " uptime_us=%" PRIu64 " epoch=%" PRIu32 " index=%" PRIu32 " rate=%" PRIu32
                   " playing=%" PRIu32 " pitch=%" PRId32 " supply_us=%" PRIu32 " busy=%" PRIu32
                   " frames=%" PRIu32 " logical_read_bytes=%" PRIu32 " invalid=%" PRIu32 " saturated=%" PRIu32 " max_service_gap_us=%" PRIu32 "\n",
                   deck+1,sample.generation,p[0],p[1],producer_profile_u64(p+2),p[4],p[5],p[6],p[7],(int32_t)p[8],p[9],
                   p[10],p[11],p[12],p[13],p[14],p[15]);
            for(unsigned stage=0;stage<6;++stage) {
                const uint32_t *m=p+16+4*stage;
                printf("producer_profile_stage deck=%u seq=%" PRIu32 " stage=%s calls=%" PRIu32 " total_us=%" PRIu64 " max_us=%" PRIu32 "\n",
                       deck+1,p[1],producer_stages[stage],m[0],producer_profile_u64(m+1),m[3]);
            }
        }
        if(sample.producer_mask & 4u) {
            const uint32_t *p=sample.producers+2*PRODUCER_PROFILE_WORDS;
            printf("producer_owner generation=%" PRIu32 " seq=%" PRIu32 " uptime_us=%" PRIu64 " turns=%" PRIu32
                   " wall_us=%" PRIu64 " polls_us=%" PRIu64 " other_including_idle_us=%" PRIu64
                   " max_turn_us=%" PRIu32 " invalid=%" PRIu32 " saturated=%" PRIu32 "\n",
                   sample.generation,p[1],producer_profile_u64(p+2),p[16],producer_profile_u64(p+17),producer_profile_u64(p+21),
                   producer_profile_u64(p+37),p[19],p[13],p[14]);
        } else printf("producer_owner unavailable=1\n");
        const producer_service_t *service=&sample.service;
        const producer_service_metric_t *metrics[]={&service->handle,&service->tail,&service->callback_gap};
        static const char *const names[]={"handle_events_wall","client_tail_wall","callback_entry_gap"};
        for(unsigned i=0;i<3;++i) printf("producer_usb_service generation=%" PRIu32 " stage=%s count=%" PRIu32
            " total_us=%" PRIu64 " max_us=%" PRIu32 " invalid=%" PRIu32 " saturated=%" PRIu32 "\n",
            service->generation,names[i],metrics[i]->count,metrics[i]->total_us,metrics[i]->max_us,service->invalid,service->saturated);
#endif
#if CONFIG_RUZINA_DECK_PLAY
        printf("producer_water low_us=%" PRIu32 "/%" PRIu32 " prime_max_us=%" PRIu32 "/%" PRIu32 " log_drops=%" PRIu32 "\n",
            sample.diagnostics[0],sample.diagnostics[1],sample.diagnostics[2],sample.diagnostics[3],sample.log_drops);
#endif
        printf("usb_uac_stats transfers=%" PRIu32 " packets=%" PRIu32 " frames=%" PRIu32 " tone_packets=%" PRIu32
               " iso_errors=%" PRIu32 " packet_errors=%" PRIu32 " submit_errors=%" PRIu32 "\n",
               sample.completed, sample.stats[0], sample.stats[1], sample.stats[2],
               sample.iso_errors, sample.packet_errors, sample.submit_errors);
        if (sample.feedback_endpoint)
            printf("usb_uac_feedback ep=%02" PRIx32 " updates=%" PRIu32 " empty=%" PRIu32 " invalid=%" PRIu32
                   " frames_q16=%" PRIu32 " errors=%" PRIu32 "\n", sample.feedback_endpoint, sample.feedback[0],
                   sample.feedback[1], sample.feedback[2], sample.feedback[3], sample.feedback_errors);
#if CONFIG_RUZINA_DECK_MIX
        printf("deck_mix_stats rendered=%" PRIu32 " underruns=%" PRIu32 "/%" PRIu32 " buffered=%" PRIu32 "/%" PRIu32
               " rate=%" PRIu32 "/%" PRIu32 " limited=%" PRIu32 " fill_max_us=%" PRIu32 "\n",
               sample.mix[0],sample.mix[1],sample.mix[2],sample.mix[3],sample.mix[4],sample.mix[5],sample.mix[6],sample.mix[7],sample.fill_max_us);
        printf("uac_fill_first generation=%" PRIu32 " seen=%u phase=%u us=%" PRIu32 " after_iso_submit=%u\n",
               sample.generation,(unsigned)sample.timing.first_connection_seen,
               (unsigned)sample.timing.first_connection_phase,sample.timing.first_connection_us,
               (unsigned)sample.timing.first_connection_after_iso_submit);
        static const char *const phase_names[UAC_FILL_PHASE_COUNT]={"initial_prefill","recovery_prefill","callback"};
        for (unsigned i=0;i<UAC_FILL_PHASE_COUNT;++i) {
            const uac_fill_phase_stats_t *p=&sample.timing.phase[i];
            printf("uac_fill_phase phase=%s generation=%" PRIu32 " scope=BOOT count=%" PRIu32
                   " first_us=%" PRIu32 " first_after_iso_submit=%u max_us=%" PRIu32
                   " max_after_iso_submit=%u gt_3000=%" PRIu32 " ge_6000=%" PRIu32 " failures=%" PRIu32 "\n",
                   phase_names[i],sample.generation,p->count,p->first_us,(unsigned)p->first_after_iso_submit,
                   p->max_us,(unsigned)p->max_after_iso_submit,p->gt_3000,p->ge_6000,p->failures);
        }
#if CONFIG_RUZINA_UAC_PROFILE
        printf("uac_profile_calibration gen=%" PRIu32 " passed=%u before_valid=%u after_valid=%u"
               " wall_before=%" PRIu32 " wall_after=%" PRIu32 " away_before=%" PRIu32 " away_after=%" PRIu32
               " switches_before=%" PRIu32 " switches_after=%" PRIu32 "\n",
               sample.cal_generation,(unsigned)sample.cal_passed,(unsigned)sample.cal_before.valid,(unsigned)sample.cal_after.valid,
               sample.cal_before.wall_us,sample.cal_after.wall_us,sample.cal_before.away_us,sample.cal_after.away_us,
               sample.cal_before.switches,sample.cal_after.switches);
        printf("uac_profile_irq_calibration gen=%" PRIu32 " passed=%u before_valid=%u after_valid=%u"
               " entries_before=%" PRIu32 " entries_after=%" PRIu32 " us_before=%" PRIu32 " us_after=%" PRIu32
               " nested_before=%" PRIu32 " nested_after=%" PRIu32 " wall_before=%" PRIu32 " wall_after=%" PRIu32 "\n",
               sample.cal_generation,(unsigned)sample.irq_cal_passed,(unsigned)sample.irq_cal_before.valid,(unsigned)sample.irq_cal_after.valid,
               sample.irq_cal_before.entries,sample.irq_cal_after.entries,sample.irq_cal_before.us,sample.irq_cal_after.us,
               sample.irq_cal_before.nested,sample.irq_cal_after.nested,sample.irq_cal_before.wall_us,sample.irq_cal_after.wall_us);
        uac_log_profile("worst",&sample.worst,sample.profile_seen);
        uac_log_profile("latest_over",&sample.over,sample.over_seen);
        uac_log_profile("latest_headroom",&sample.headroom,sample.headroom_seen);
        printf("uac_profile_distribution gen=%" PRIu32 " scope=BOOT samples=%" PRIu32 " valid=%" PRIu32
               " upper_us=50,100,250,500,1000,3000,INF\n",sample.generation,sample.distribution.samples,sample.distribution.valid);
        static const char *const hist_names[]={"whole","init","transport","control","graph","progress","copy","pack","other"};
        for(unsigned i=0;i<9;++i) {
            const uint32_t *bins=i ? sample.distribution.stage[i-1] : sample.distribution.whole;
            printf("uac_profile_hist gen=%" PRIu32 " samples=%" PRIu32 " stage=%s max_us=%" PRIu32 " bins=%" PRIu32 ",%" PRIu32 ",%" PRIu32
                   ",%" PRIu32 ",%" PRIu32 ",%" PRIu32 ",%" PRIu32 "\n",sample.generation,sample.distribution.samples,hist_names[i],
                   i ? sample.distribution.max[i-1] : sample.timing.phase[UAC_FILL_CALLBACK].max_us,
                   bins[0],bins[1],bins[2],bins[3],bins[4],bins[5],bins[6]);
        }
        static const char *const class_names[]={"plain","fx_filter","fx_echo","fx_flanger","fx_delay","fx_tail","pad_fx","scratch","master_tempo","mt_scratch","mt_start"};
        for(unsigned i=0;i<UAC_PROFILE_CLASSES;++i) {
            const uac_profile_class_t *c=&sample.classes.c[i];
            printf("uac_profile_class gen=%" PRIu32 " class=%s fills=%" PRIu32 " mean_us=%" PRIu32 " graph_fills=%" PRIu32
                   " graph_mean_us=%" PRIu32 " over_3000=%" PRIu32 " max_us=%" PRIu32 "\n",sample.generation,class_names[i],
                   c->fills,c->fills ? (uint32_t)(c->whole_sum/c->fills) : 0,c->graph_fills,
                   c->graph_fills ? (uint32_t)(c->graph_sum/c->graph_fills) : 0,c->over,c->max_us);
        }
        if(atomic_load_explicit(&uac_profile_overlap_handed,memory_order_acquire)) {
            static const char *const overlap_classes[2]={"plain","master_tempo"};
            for(unsigned k=0;k<2;++k) for(unsigned i=0;i<UAC_OVERLAPS;++i) {
                const uac_profile_class_t *c=&uac_profile_overlap_logged.c[k][i];
                if(!c->fills) continue;
                printf("uac_profile_overlap gen=%" PRIu32 " class=%s phase=%u screen=%u decoder=%u stick=%u move=%u flush=%u fills=%" PRIu32
                       " mean_us=%" PRIu32 " graph_fills=%" PRIu32 " graph_mean_us=%" PRIu32 " over_3000=%" PRIu32 " max_us=%" PRIu32 "\n",
                       sample.generation,overlap_classes[k],(i>>3)&1u,i&1u,(i>>1)&1u,(i>>2)&1u,(i>>4)&1u,(i>>5)&1u,c->fills,
                       (uint32_t)(c->whole_sum/c->fills),c->graph_fills,c->graph_fills ? (uint32_t)(c->graph_sum/c->graph_fills) : 0,
                       c->over,c->max_us);
            }
            atomic_store_explicit(&uac_profile_overlap_handed,false,memory_order_release);
        }
        printf("uac_profile_logger stack_free=%u\n",(unsigned)uxTaskGetStackHighWaterMark(NULL));
#endif
#if CONFIG_RUZINA_DECK_ENGINE
        uac_log_resources(&sample);
        printf("deck_engine_stats d1_ms=%" PRIu32 " d1_flags=%" PRIu32 " d2_ms=%" PRIu32 " d2_flags=%" PRIu32
               " unsupported=%" PRIu32 " refused_loads=%" PRIu32 "\n",
               sample.engine[0],sample.engine[1],sample.engine[2],sample.engine[3],sample.counters[0],sample.counters[1]);
        if(sample.censor[0] || sample.censor[5]) {
            printf("deck_censor_stats d1=%" PRIu32 "/%" PRIu32 "/%" PRIu32 "/%" PRIu32 "/%" PRIu32
                   " d2=%" PRIu32 "/%" PRIu32 "/%" PRIu32 "/%" PRIu32 "/%" PRIu32 "\n",
                   sample.censor[0],sample.censor[1],sample.censor[2],sample.censor[3],sample.censor[4],
                   sample.censor[5],sample.censor[6],sample.censor[7],sample.censor[8],sample.censor[9]);
        }
#endif
#elif CONFIG_RUZINA_DECK_PLAY
        printf("deck_play_stats played=%" PRIu32 " underruns=%" PRIu32 " buffered=%" PRIu32 " rate=%" PRIu32 "\n",
               sample.play[0],sample.play[1],sample.play[2],sample.play[3]);
#endif
    }
}

static void uac_report(void)
{
    if (!uac_report_pending) return;
    uac_report_pending = false;
    uac_log_snapshot_t sample={.completed=uac_completed,.iso_errors=uac_iso_errors,
        .packet_errors=uac_packet_errors,.submit_errors=uac_submit_errors};
    ruzina_legacy_uac_stats(sample.stats);
    sample.feedback_endpoint=uac_info[8]; sample.feedback_errors=uac_fb_errors;
    if (uac_info[8]) ruzina_legacy_uac_feedback_stats(sample.feedback);
#if CONFIG_RUZINA_PRODUCER_PROFILE
    sample.producer_mask=ruzina_legacy_producer_profile_snapshot(sample.producers,3*PRODUCER_PROFILE_WORDS);
    sample.service=producer_service;
#endif
#if CONFIG_RUZINA_DECK_PLAY
    ruzina_legacy_play_diagnostics(sample.diagnostics);
#endif
#if CONFIG_RUZINA_DECK_MIX
    ruzina_legacy_mix_stats(sample.mix); sample.fill_max_us=uac_fill_max_us;
    sample.generation=uac_generation; sample.timing=uac_fill_timing;
#if CONFIG_RUZINA_UAC_PROFILE
    sample.worst=uac_profile_worst;sample.over=uac_profile_over;
    sample.headroom=uac_profile_headroom; sample.headroom_seen=uac_profile_headroom_seen;
    sample.distribution=uac_profile_distribution;
    sample.classes=uac_profile_classes;
    /* Up to 128 lines: every fifth report, about every 30 s. */
    static unsigned overlap_reports;
    if(++overlap_reports%5==0 && !atomic_load_explicit(&uac_profile_overlap_handed,memory_order_acquire)) {
        uac_profile_overlap_logged=uac_profile_overlap;
        atomic_store_explicit(&uac_profile_overlap_handed,true,memory_order_release);
    }
    sample.cal_before=uac_cal_before; sample.cal_after=uac_cal_after;
    sample.irq_cal_before=uac_irq_cal_before; sample.irq_cal_after=uac_irq_cal_after;
    sample.irq_cal_passed=uac_irq_cal_passed;
    sample.cal_generation=uac_cal_generation; sample.cal_passed=uac_cal_passed;
    sample.profile_seen=uac_profile_seen;sample.over_seen=uac_profile_over_seen;
#endif
#if CONFIG_RUZINA_DECK_ENGINE
    /* This is the client loop, not uac_iso_done/refill. The watermark belongs
     * to the USB client; the logger's own watermark is reported separately. */
    sample.usb_stack_free=(uint32_t)uxTaskGetStackHighWaterMark(NULL);
    ruzina_legacy_engine_status(sample.engine);ruzina_legacy_engine_counters(sample.counters);
    ruzina_legacy_censor_stats(sample.censor);
#endif
#elif CONFIG_RUZINA_DECK_PLAY
    ruzina_legacy_play_stats(sample.play);
#endif
    if (!uac_log_queue || uxQueueMessagesWaiting(uac_log_queue)) uac_log_drops++;
    sample.log_drops=uac_log_drops;
    if (uac_log_queue) (void)xQueueOverwrite(uac_log_queue,&sample);
}

static bool uac_fb_submit(void)
{
    /* UAC1: 10.14 in 3 bytes; UAC2: 16.16 in 4. */
    const int bytes = uac_kind == 2 ? 4 : 3;
    uac_fb->num_bytes = bytes;
    uac_fb->isoc_packet_desc[0].num_bytes = bytes;
    if (usb_host_transfer_submit(uac_fb) != ESP_OK) { uac_fb_errors++; return false; }
    uac_fb_busy = true;
    return true;
}

/* Each reading goes to Rust, which paces the next packets by it; the next one is queued
 * at once. A lost reading keeps the last pace: the device's clock moves slowly. */
static void uac_fb_done(usb_transfer_t *transfer)
{
    const uac_context_t *context = transfer->context;
    if (!uac_recovery_current(&uac_health, context->generation)) return;
    uac_fb_busy = false;
    if (transfer->status == USB_TRANSFER_STATUS_NO_DEVICE) return;
    if (transfer->status == USB_TRANSFER_STATUS_COMPLETED &&
        transfer->isoc_packet_desc[0].status == USB_TRANSFER_STATUS_COMPLETED) {
        const int bytes = transfer->isoc_packet_desc[0].actual_num_bytes;
        (void)ruzina_legacy_uac_feedback(transfer->data_buffer, bytes > 0 ? (uint32_t)bytes : 0);
    } else if (transfer->status != USB_TRANSFER_STATUS_CANCELED) uac_fb_errors++;
    /* Not while recovering: the OUT endpoint's recovery waits for every transfer to return. */
    if (uac_step == UAC_STREAMING && uac_health.state == UAC_HEALTH_STREAMING && device && !gone)
        (void)uac_fb_submit();
}

/* Allocates the feedback transfer once per stream and keeps one reading in flight. */
static bool uac_fb_start(void)
{
    if (!uac_info[8]) return true;
    if (!uac_fb) {
        if (usb_host_transfer_alloc(64, 1, &uac_fb) != ESP_OK) { uac_fb=NULL; return false; }
        uac_fb->device_handle = device;
        uac_fb->bEndpointAddress = (uint8_t)uac_info[8];
        uac_fb->callback = uac_fb_done;
    }
    uac_fb_context = (uac_context_t){.generation=uac_health.generation};
    uac_fb->context = &uac_fb_context;
    return uac_fb_busy || uac_fb_submit();
}

static void uac_start_stream(enum uac_fill_phase phase)
{
#if CONFIG_RUZINA_DECK_ENGINE
    if (ruzina_legacy_resources_state()!=2) {
        uac_step=UAC_OFF; uac_health.state=UAC_HEALTH_FAULT_HELD;
        return;
    }
#endif
    uint32_t mps = uac_info[3];
    int started = 0;
    /* Allocate the complete pool before publishing any transfer. */
    for (unsigned i = 0; i < UAC_TRANSFERS; ++i) {
        if (!uac_iso[i] && usb_host_transfer_alloc(uac_packets * mps, uac_packets, &uac_iso[i]) != ESP_OK) {
            uac_recovery_fault(&uac_health); return;
        }
        uac_iso[i]->device_handle = device;
        uac_iso[i]->bEndpointAddress = (uint8_t)uac_info[2];
        uac_iso[i]->callback = uac_iso_done;
        uac_context[i] = (uac_context_t){.generation=uac_health.generation, .slot=i};
        uac_iso[i]->context = &uac_context[i];
    }
    if (!uac_fb_start()) { uac_recovery_fault(&uac_health); return; }
    for (unsigned i = 0; i < UAC_TRANSFERS; ++i) {
        if (!uac_refill(uac_iso[i],phase)) { uac_recovery_fault(&uac_health); break; }
        if (usb_host_transfer_submit(uac_iso[i]) != ESP_OK) {
            uac_submit_errors++; uac_recovery_fault(&uac_health); break;
        }
        uac_iso_busy[i] = true; started++;
#if CONFIG_RUZINA_DECK_MIX
        uac_any_iso_submitted=true;
#endif
    }
    if (started == UAC_TRANSFERS) uac_health.state = UAC_HEALTH_STREAMING;
    printf("usb_uac stream=%s transfers=%d packets_per_transfer=%d generation=%" PRIu32 "\n",
           started == UAC_TRANSFERS ? "STARTED" : "RECOVERING", started, uac_packets, uac_health.generation);
}

static bool uac_busy(void)
{
    bool busy=uac_ctrl_busy || uac_fb_busy;
    for (unsigned i=0;i<UAC_TRANSFERS;++i) busy |= uac_iso_busy[i];
    return busy;
}

static void uac_recover_poll(void)
{
    if (!device || gone || uac_interface == 0xff || uac_health.state != UAC_HEALTH_RECOVERING) return;
    if (!uac_health.flushed) {
        /* Pinned esp-usb API: halt -> flush -> retire callbacks -> clear. */
        if (usb_host_endpoint_halt(device, (uint8_t)uac_info[2]) != ESP_OK ||
            usb_host_endpoint_flush(device, (uint8_t)uac_info[2]) != ESP_OK) {
            uac_health.state=UAC_HEALTH_FAULT_HELD;
            printf("usb_uac unavailable=ENDPOINT_RECOVERY_FAILED\n"); return;
        }
        uac_health.flushed=true;
        return; /* callbacks are processed by a subsequent client-loop turn */
    }
    if (uac_recovery_retry(&uac_health, gone, uac_busy())) {
        if (usb_host_endpoint_clear(device, (uint8_t)uac_info[2]) != ESP_OK) {
            uac_health.state=UAC_HEALTH_FAULT_HELD;
        } else uac_start_stream(UAC_FILL_RECOVERY_PREFILL);
    }
    if (uac_health.state==UAC_HEALTH_FAULT_HELD)
        printf("usb_uac unavailable=FAULT_HELD attempts=%u submit_errors=%" PRIu32 "\n", uac_health.attempts, uac_submit_errors);
}

static void uac_send(uint32_t step)
{
    uint32_t len = ruzina_legacy_uac_control(step, uac_ctrl->data_buffer);
    uac_ctrl->num_bytes = (int)len;
    uac_ctrl->device_handle = device;
    uac_ctrl->bEndpointAddress = 0;
    if (len && usb_host_transfer_submit_control(client, uac_ctrl) == ESP_OK) uac_ctrl_busy = true;
    else { uac_ctrl_errors++; uac_step = UAC_OFF; uac_health.state=UAC_HEALTH_FAULT_HELD; }
}

/* Sends the UAC2 clock request Rust built: SETUP (and SET CUR data) plus room for the reply. */
static void uac_clock_send(void)
{
    memcpy(uac_ctrl->data_buffer, uac_clock_setup, uac_clock_len);
    uac_ctrl->num_bytes = (int)(uac_clock_len + uac_clock_reply);
    uac_ctrl->device_handle = device;
    uac_ctrl->bEndpointAddress = 0;
    uac_clock_waiting = false;
    if (usb_host_transfer_submit_control(client, uac_ctrl) == ESP_OK) uac_ctrl_busy = true;
    else { uac_ctrl_errors++; uac_step = UAC_OFF; uac_health.state=UAC_HEALTH_FAULT_HELD; }
}

static void uac_clock_log(void)
{
    static const char *const details[]={"NONE","TRANSFER","RANGE","NO_RATE","READBACK","INVALID"};
    uint32_t status[4];
    ruzina_legacy_uac2_clock_status(status);
    const char *detail=status[3]<sizeof(details)/sizeof(details[0]) ? details[status[3]] : "?";
    printf("usb_uac_clock id=%02" PRIx32 " interface=%" PRIu32 " state=%s rate=%" PRIu32 " retries=%" PRIu32
           " failure=%s\n", uac_info[10], uac_info[11], status[0]==2 ? "READY" : status[0]==3 ? "FAILED" : "NEGOTIATING",
           status[1], status[2], detail);
}

/* Each clock reply goes to Rust, which says what to send next, when, or that it is done.
 * Ready: SET_INTERFACE to the alternate, then the stream as any other. */
static void uac_clock_done(usb_transfer_t *transfer)
{
    const bool ok = transfer->status == USB_TRANSFER_STATUS_COMPLETED;
    const int reply = ok ? transfer->actual_num_bytes - 8 : 0;
    uint32_t wait_ms = 0;
    const int32_t action = ruzina_legacy_uac2_clock_done(ok, transfer->data_buffer + 8, reply > 0 ? (uint32_t)reply : 0,
        (uint32_t)pdTICKS_TO_MS(xTaskGetTickCount()), uac_clock_setup, &uac_clock_len, &uac_clock_reply, &wait_ms);
    if (action == 0) { uac_clock_send(); return; }
    if (action == 1) {
        uac_clock_waiting = true;
        uac_clock_at = xTaskGetTickCount() + pdMS_TO_TICKS(wait_ms);
        return;
    }
    uac_clock_log();
    if (action == 2) {
        uint32_t status[4];
        ruzina_legacy_uac2_clock_status(status);
        uac_info[6] = status[1]; /* the rate the clock runs */
        uac_step = UAC_SET_ALT;
        uac_send(0);
    } else { uac_step = UAC_OFF; uac_health.state = UAC_HEALTH_FAULT_HELD; }
}

/* The client loop's turn: a clock read that waited for the clock to settle goes out. */
static void uac_clock_poll(void)
{
    if (uac_step != UAC_CLOCK || !uac_clock_waiting || uac_ctrl_busy || !device || gone) return;
    if ((TickType_t)(xTaskGetTickCount() - uac_clock_at) > (TickType_t)(~(TickType_t)0 / 2)) return;
    uac_clock_send();
}

/* SET_INTERFACE, then SET_CUR 48 kHz when the endpoint takes it, then stream. */
static void uac_ctrl_done(usb_transfer_t *transfer)
{
    const uac_context_t *context=transfer->context;
    if (!uac_recovery_current(&uac_health,context->generation)) return;
    uac_ctrl_busy = false;
    if (gone || uac_health.state==UAC_HEALTH_STOPPING || uac_health.state==UAC_HEALTH_FAULT_HELD) return;
    if (uac_step == UAC_CLOCK) { uac_clock_done(transfer); return; }
    if (transfer->status != USB_TRANSFER_STATUS_COMPLETED) {
        uac_ctrl_errors++;
        printf("usb_uac_control step=%d status=%d\n", uac_step, transfer->status);
        uac_step = UAC_OFF; uac_health.state=UAC_HEALTH_FAULT_HELD;
        return;
    }
    if (uac_step == UAC_SET_ALT && uac_info[7]) {
        uac_step = UAC_SET_RATE;
        uac_send(1);
        return;
    }
    if (uac_step == UAC_SET_ALT || uac_step == UAC_SET_RATE) {
        uac_step = UAC_STREAMING;
        uac_start_stream(UAC_FILL_INITIAL_PREFILL);
    }
}

#if CONFIG_RUZINA_UAC_PROFILE
#define UAC_LOG_STACK 4096
#else
#define UAC_LOG_STACK 3072
#endif
/* Why Rust chose no format (controller_audio.rs reject_words): descriptor
 * errors carry the byte offset, format reasons the interface and alternate. */
static void uac_log_reject(void)
{
    static const char *const names[]={"NONE","HEADER","MALFORMED","DUPLICATE_ENDPOINT","TOO_MANY_RATES",
        "NO_STREAMING","FORMAT","FEEDBACK","INTERVAL","RATE","PACKET_SIZE","CHANNELS","UAC2","UAC2_UNSUPPORTED"};
    uint32_t reject[3];
    ruzina_legacy_uac_reject(reject);
    const char *name=reject[0]<sizeof(names)/sizeof(names[0]) ? names[reject[0]] : "?";
    if (reject[0]>=2 && reject[0]<=4)
        printf("usb_uac select=NONE reason=%s offset=%" PRIu32 "\n",name,reject[1]);
    else if (reject[0]>=6)
        printf("usb_uac select=NONE reason=%s interface=%" PRIu32 " alt=%" PRIu32 "\n",name,reject[1],reject[2]);
    else printf("usb_uac select=NONE reason=%s\n",name);
}

static void uac_start(const usb_config_desc_t *config, usb_speed_t speed)
{
#if CONFIG_RUZINA_UAC_PROFILE
    printf("uac_profile_resources snapshot_bytes=%u record_bytes=%u stage_words=%u logger_stack=%u irq_coverage=core0_c_dispatch\n",
           (unsigned)sizeof(uac_log_snapshot_t),(unsigned)sizeof(uac_profile_record_t),UAC_PROFILE_WORDS,UAC_LOG_STACK);
#endif
    if (!uac_log_queue) {
        uac_log_queue=xQueueCreate(1,sizeof(uac_log_snapshot_t));
        if (uac_log_queue && xTaskCreatePinnedToCore(uac_log_task,"uac_log",UAC_LOG_STACK,NULL,1,NULL,0)!=pdPASS) {
            vQueueDelete(uac_log_queue); uac_log_queue=NULL;
        }
    }
    uac_kind = ruzina_legacy_uac_select((const uint8_t *)config, config->wTotalLength, speed == USB_SPEED_HIGH, uac_info);
    uac_packets = uac_kind == 2 ? UAC_MAX_PACKETS : 6;
    if (!uac_kind) {
        uac_log_reject();
        return;
    }
#if CONFIG_RUZINA_DECK_ENGINE
    /* Keep only the selected scalar format; never retain config's borrowed pointer. */
    uac_step=UAC_OFF;
    uac_health.state=UAC_HEALTH_STARTING;
    uac_wait_resources=true;
    uac_start_poll();
#else
    uac_begin_selected();
#endif
}

static void uac_begin_selected(void)
{
    uac_generation++; if (!uac_generation) uac_generation=1;
#if CONFIG_RUZINA_PRODUCER_PROFILE
    producer_service=(producer_service_t){.generation=uac_generation};
#endif
#if CONFIG_RUZINA_UAC_PROFILE
    uac_profile_ordinal=0;
#endif
#if CONFIG_RUZINA_DECK_MIX
    uac_timing_connection_begin(&uac_fill_timing); uac_any_iso_submitted=false;
#endif
    uac_recovery_begin(&uac_health,uac_generation);
#if CONFIG_RUZINA_UAC_PROFILE
    /* This is the USB-client task, before this connection's first audio submit.
     * A blocking tick (not taskYIELD with an uncertain peer) exercises hooks.
     * It is outside every measured fill. A failure disables causal inference. */
    bool bound=ruzina_uac_sched_bind(xTaskGetCurrentTaskHandle());
    uac_cal_before=ruzina_uac_sched_stamp();
    uac_irq_cal_before=ruzina_uac_irq_stamp();
    vTaskDelay(1);
    uac_irq_cal_after=ruzina_uac_irq_stamp();
    uac_cal_after=ruzina_uac_sched_stamp();
    uac_cal_generation=uac_generation;
    uac_cal_passed=bound && uac_profile_calibration(uac_cal_before,uac_cal_after);
    uac_irq_cal_passed=uac_irq_cal_before.valid && uac_irq_cal_after.valid
        && uac_irq_cal_after.entries-uac_irq_cal_before.entries>0;
#endif
    uac_interface = (uint8_t)uac_info[0];
    esp_err_t err = usb_host_interface_claim(client, device, uac_interface, (uint8_t)uac_info[1]);
    if (err != ESP_OK) {
        /* The HCD sizes the endpoint here: an MPS over the periodic TX FIFO fails. */
        printf("usb_uac interface=%" PRIu32 " alt=%" PRIu32 " ep=%02" PRIx32 " mps=%" PRIu32
               " claim=%s\n", uac_info[0], uac_info[1], uac_info[2], uac_info[3], esp_err_to_name(err));
        uac_interface=0xff;uac_health.state=UAC_HEALTH_OFF;return;
    }
    /* SETUP plus the largest reply: a UAC2 clock's eight-subrange GET RANGE, 98 bytes. */
    err = usb_host_transfer_alloc(128, 0, &uac_ctrl);
    if (err != ESP_OK) uac_health.state=UAC_HEALTH_FAULT_HELD;
    if (err == ESP_OK) {
        uac_ctrl->callback = uac_ctrl_done;
        uac_control_context=(uac_context_t){.generation=uac_generation};
        uac_ctrl->context=&uac_control_context;
        if (uac_kind == 2) {
            uac_step = UAC_CLOCK;
            uac_clock_len = ruzina_legacy_uac2_clock_begin(uac_clock_setup, &uac_clock_reply);
            if (uac_clock_len) uac_clock_send();
            else { uac_step = UAC_OFF; uac_health.state=UAC_HEALTH_FAULT_HELD; }
        } else {
            uac_step = UAC_SET_ALT;
            uac_send(0);
        }
    }
    printf("usb_uac interface=%" PRIu32 " alt=%" PRIu32 " ep=%02" PRIx32 " mps=%" PRIu32 " channels=%" PRIu32
           " bytes=%" PRIu32 " rate=%" PRIu32 " freq_control=%" PRIu32 " headphones=3/4 claim=%s\n",
           uac_info[0], uac_info[1], uac_info[2], uac_info[3], uac_info[4], uac_info[5], uac_info[6], uac_info[7],
           esp_err_to_name(err));
    if (uac_kind == 1 && uac_info[8])
        printf("usb_uac_feedback ep=%02" PRIx32 " refresh_ms=%u pace=EXPLICIT\n", uac_info[8], 1u << uac_info[9]);
    if (uac_kind == 2)
        printf("usb_uac_clock id=%02" PRIx32 " interface=%" PRIu32 " class=UAC2 feedback_ep=%02" PRIx32
               " feedback_interval=%" PRIu32 " packets_per_transfer=%d state=NEGOTIATING\n",
               uac_info[10], uac_info[11], uac_info[8], uac_info[9], uac_packets);
    fflush(stdout);
}

/* Waits for every audio transfer to leave the host, then frees and releases. */
static bool uac_stop(void)
{
#if CONFIG_RUZINA_DECK_ENGINE
    uac_wait_resources=false;
#endif
    if (uac_interface == 0xff) return true;
    uac_step = UAC_OFF;
    uac_health.state=UAC_HEALTH_STOPPING;
    for (int i = 0; i < 50; ++i) {
        bool busy = uac_ctrl_busy || uac_fb_busy;
        for (int t = 0; t < UAC_TRANSFERS; ++t) busy |= uac_iso_busy[t];
        if (!busy) break;
        usb_host_client_handle_events(client, pdMS_TO_TICKS(10));
    }
    uint32_t stats[3];
    ruzina_legacy_uac_stats(stats);
    bool busy = uac_ctrl_busy || uac_fb_busy;
    for (int t = 0; t < UAC_TRANSFERS; ++t) busy |= uac_iso_busy[t];
    if (busy) {
        uac_health.state=UAC_HEALTH_FAULT_HELD;
        printf("usb_uac unavailable=DRAIN_TIMEOUT resources=HELD\n"); return false;
    }
    if (!busy) {
        for (int t = 0; t < UAC_TRANSFERS; ++t)
            if (uac_iso[t]) {
                if (usb_host_transfer_free(uac_iso[t]) != ESP_OK) {uac_health.state=UAC_HEALTH_FAULT_HELD;return false;}
                uac_iso[t] = NULL;
            }
        if (uac_ctrl) {
            if (usb_host_transfer_free(uac_ctrl) != ESP_OK) {uac_health.state=UAC_HEALTH_FAULT_HELD;return false;}
            uac_ctrl = NULL;
        }
        if (uac_fb) {
            if (usb_host_transfer_free(uac_fb) != ESP_OK) {uac_health.state=UAC_HEALTH_FAULT_HELD;return false;}
            uac_fb = NULL;
        }
    }
    esp_err_t release = usb_host_interface_release(client, device, uac_interface);
    printf("usb_uac_stop transfers=%" PRIu32 " packets=%" PRIu32 " frames=%" PRIu32 " tone_packets=%" PRIu32
           " iso_errors=%" PRIu32 " packet_errors=%" PRIu32 " control_errors=%" PRIu32 " fill_errors=%" PRIu32
           " freed=%s release=%s\n", uac_completed, stats[0], stats[1], stats[2], uac_iso_errors, uac_packet_errors,
           uac_ctrl_errors, uac_fill_errors, busy ? "NO_STILL_BUSY" : "YES", esp_err_to_name(release));
    if (release != ESP_OK) { uac_health.state=UAC_HEALTH_FAULT_HELD; return false; }
    uac_interface = 0xff; uac_health.state=UAC_HEALTH_OFF;
    uac_completed = uac_iso_errors = uac_packet_errors = uac_ctrl_errors = uac_fill_errors = 0;
    uac_submit_errors=0; uac_fb_errors=0; for (unsigned i=0;i<12;++i) uac_info[i]=0;
    uac_kind=0; uac_clock_waiting=false; return true;
}
