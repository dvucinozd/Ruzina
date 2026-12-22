#include <inttypes.h>
#include <stdio.h>
#include <string.h>
#include "sdkconfig.h"
#include "esp_bit_defs.h"
#include "esp_err.h"
#include "esp_intr_alloc.h"
#include "esp_log.h"
#if CONFIG_RUZINA_USB_FS_HOST
#include "driver/gpio.h"
#include "hal/usb_wrap_ll.h"
#endif
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "freertos/queue.h"
#include "freertos/semphr.h"
#include "usb/usb_host.h"
#include "soc/usb_dwc_struct.h"
#include "usb_fifo.h"
#include "uac_recovery.h"

/* Isolated USB host diagnostic on the HS (UTMI) port. It logs the device,
 * configuration, interface and endpoint descriptors of each attached device
 * and its detach. Without CONFIG_RUZINA_USB_HOST_MIDI it claims nothing; with
 * it, it claims the USB-MIDI streaming interface and lends each Bulk-IN
 * payload to the Rust semantic controller session. VBUS on this board is
 * hard-wired to USB5V_IN (see docs/boards/JC1060_USB_TOPOLOGY.md); the
 * stack's root-port power control does not switch it. */

static usb_host_client_handle_t client;
static usb_device_handle_t device;
/* New devices not yet looked at; a stick and the controller may attach together. */
/* New devices waiting to be opened: a hub, the controller and two sticks, with room to
 * spare. */
static volatile uint8_t pending_addresses[8];
static volatile unsigned pending_count;
static volatile bool gone;
static uint32_t attaches, detaches;

#if CONFIG_RUZINA_MEDIA_USB_STICK
#include "usb_msc.inc"
#endif

/* Rust (controller_midi.rs); every call runs on the client task. */
extern int32_t ruzina_legacy_midi_bind(uint16_t vid, uint16_t pid);
extern void ruzina_legacy_midi_unbind(void);
extern int32_t ruzina_legacy_midi_ingest(const uint8_t *bytes, uint32_t len);
extern void ruzina_legacy_midi_totals(uint32_t *out);
extern void ruzina_legacy_midi_lamp(int32_t on);
extern uint32_t ruzina_legacy_midi_take_out(uint8_t *out, uint32_t capacity);
extern uint32_t ruzina_legacy_midi_out_overflow(void);
/* Rust (controller_midi.rs): Play LEDs follow the deck engine's playback. */
extern void ruzina_legacy_midi_refresh(void);

static usb_transfer_t *midi_in, *midi_out;
static uint8_t midi_interface = 0xff;
static bool midi_in_busy, midi_out_busy;
static TickType_t midi_retry_at; /* 0: none; else tick to resubmit after an error */
static uint32_t midi_backoff_ms; /* the wait after the last refused submit; 0 after a good one */
static TickType_t lamp_off_at;   /* 0: none; else tick to clear the lamp test */
static TickType_t out_hold_until; /* 0: none; else no Bulk-OUT before this tick */
static uint32_t midi_transfers, midi_events, midi_errors, out_transfers, out_bytes, out_errors;

/* Sends the next queued USB-MIDI packets when no Bulk-OUT is in flight. */
static void midi_flush(void)
{
    if (!midi_out || midi_out_busy || !device || gone) return;
    if (out_hold_until) {
        if ((int32_t)(xTaskGetTickCount() - out_hold_until) < 0) return;
        out_hold_until = 0;
    }
    uint32_t bytes = ruzina_legacy_midi_take_out(midi_out->data_buffer, (uint32_t)midi_out->data_buffer_size);
    if (!bytes) return;
    midi_out->num_bytes = (int)bytes;
    if (usb_host_transfer_submit(midi_out) == ESP_OK) midi_out_busy = true;
    else out_errors++;
}

static void midi_out_done(usb_transfer_t *transfer)
{
    midi_out_busy = false;
    if (transfer->status == USB_TRANSFER_STATUS_COMPLETED) {
        out_transfers++;
        out_bytes += (uint32_t)transfer->actual_num_bytes;
    } else if (transfer->status != USB_TRANSFER_STATUS_NO_DEVICE
            && transfer->status != USB_TRANSFER_STATUS_CANCELED) {
        /* As for IN: an unplug fails the OUT before the gone event, so hold
         * further sends for a grace period instead of resubmitting at once. */
        out_errors++;
        printf("midi_out status=%d hold_ms=100\n", transfer->status);
        out_hold_until = xTaskGetTickCount() + pdMS_TO_TICKS(100);
        if (!out_hold_until) out_hold_until = 1;
        return;
    }
    midi_flush();
}

#if !CONFIG_RUZINA_SLINT_UI
extern void ruzina_load_display_browse(int32_t delta);
extern void ruzina_load_display_choose(void);
extern void ruzina_load_display_load(uint32_t deck);
#endif

/* Library UI actions from Rust: 1 browse by `value`, 2 choose, 3 load on
 * `deck`. With the status screen they drive its selection; otherwise they
 * are only logged. */
void ruzina_bridge_midi_ui(uint32_t action, uint32_t deck, int32_t value)
{
    printf("midi_ui action=%" PRIu32 " deck=%" PRIu32 " value=%" PRId32 "\n", action, deck, value);
#if !CONFIG_RUZINA_SLINT_UI
    if (action == 1) ruzina_load_display_browse(value);
    else if (action == 2) ruzina_load_display_choose();
    else if (action == 3) ruzina_load_display_load(deck);
#endif
}

void ruzina_bridge_midi_event(uint32_t deck, uint32_t control, uint32_t kind, int32_t value, uint32_t max,
                              const uint8_t *name, uint32_t name_len)
{
    midi_events++;
#if CONFIG_RUZINA_MIDI_EVENT_LOG
    printf("midi_event deck=%" PRIu32 " control=%.*s(%" PRIu32 ") kind=%" PRIu32 " value=%" PRId32 " max=%" PRIu32 "\n",
           deck, (int)name_len, (const char *)name, control, kind, value, max);
#else
    (void)deck, (void)control, (void)kind, (void)value, (void)max, (void)name, (void)name_len;
#endif
}

/* Tries the client task again after `ms`. */
static void midi_retry_in(uint32_t ms)
{
    midi_retry_at = xTaskGetTickCount() + pdMS_TO_TICKS(ms);
    if (!midi_retry_at) midi_retry_at = 1;
}

/* Puts the one Bulk-IN up. A refused submit leaves nothing in flight, so no callback
 * would ever come to try again: the client task tries again instead, after a wait that
 * doubles from 100 ms up to 2 s, for as long as the device stays. */
static void midi_in_submit(void)
{
    const esp_err_t err = usb_host_transfer_submit(midi_in);
    if (err == ESP_OK) {
        midi_in_busy = true;
        midi_backoff_ms = 0;
        return;
    }
    midi_errors++;
    midi_backoff_ms = !midi_backoff_ms ? 100 : midi_backoff_ms >= 1000 ? 2000 : midi_backoff_ms * 2;
    midi_retry_in(midi_backoff_ms);
    printf("midi_in submit=%s retry_ms=%" PRIu32 "\n", esp_err_to_name(err), midi_backoff_ms);
}

static void midi_in_done(usb_transfer_t *transfer)
{
    midi_in_busy = false;
    if (transfer->status == USB_TRANSFER_STATUS_COMPLETED) {
        midi_transfers++;
        if (transfer->actual_num_bytes > 0
                && ruzina_legacy_midi_ingest(transfer->data_buffer, (uint32_t)transfer->actual_num_bytes) < 0)
            midi_errors++;
        midi_flush(); /* LED echo for the events just delivered */
    } else if (transfer->status != USB_TRANSFER_STATUS_NO_DEVICE
            && transfer->status != USB_TRANSFER_STATUS_CANCELED) {
        /* An unplug completes the pending IN with an error before the gone
         * event; retry from the client task after a grace period instead. */
        midi_errors++;
        printf("midi_in status=%d retry_ms=100\n", transfer->status);
        midi_retry_in(100);
        fflush(stdout);
        return;
    }
    /* Keep exactly one Bulk-IN outstanding while the device stays open. */
    if (device && !gone && transfer->status == USB_TRANSFER_STATUS_COMPLETED) midi_in_submit();
    fflush(stdout);
}

/* Resubmits the IN transfer once an error's grace period has passed, unless
 * the device went away meanwhile. Runs on the client task. */
static void midi_retry(void)
{
    if (lamp_off_at && (int32_t)(xTaskGetTickCount() - lamp_off_at) >= 0) {
        lamp_off_at = 0;
        ruzina_legacy_midi_lamp(0);
        printf("midi_lamp on=0\n");
    }
    ruzina_legacy_midi_refresh(); /* a track that played out turns its Play LED off */
    midi_flush();
    if (!midi_retry_at || (int32_t)(xTaskGetTickCount() - midi_retry_at) < 0) return;
    midi_retry_at = 0;
    if (device && !gone && midi_in && !midi_in_busy) midi_in_submit();
}

/* Claims the first MIDI streaming interface (class 01/03) that has a Bulk-IN
 * endpoint and starts its single outstanding IN transfer. */
static void midi_start(const usb_device_desc_t *dev, const usb_config_desc_t *config)
{
    const uint8_t *p = (const uint8_t *)config, *end = p + config->wTotalLength;
    uint8_t current = 0xff, in = 0, out = 0;
    uint16_t mps = 0;
    for (p += config->bLength; p + 2 <= end && p[0] >= 2 && p + p[0] <= end; p += p[0]) {
        if (p[1] == 0x04 && p[0] >= 9) {
            if (midi_interface != 0xff) break;
            current = p[3] == 0 && p[5] == 0x01 && p[6] == 0x03 ? p[2] : 0xff;
        } else if (p[1] == 0x05 && p[0] >= 7 && current != 0xff && (p[3] & 3) == 2) {
            if (p[2] & 0x80) { in = p[2]; mps = p[4] | p[5] << 8; midi_interface = current; }
            else out = p[2];
        }
    }
    int32_t bound = ruzina_legacy_midi_bind(dev->idVendor, dev->idProduct);
    esp_err_t err = midi_interface == 0xff ? ESP_ERR_NOT_FOUND
        : usb_host_interface_claim(client, device, midi_interface, 0);
    if (err == ESP_OK) err = usb_host_transfer_alloc(mps, 0, &midi_in);
    if (err == ESP_OK) {
        midi_in->device_handle = device;
        midi_in->bEndpointAddress = in;
        midi_in->callback = midi_in_done;
        midi_in->num_bytes = mps;
        midi_in_submit(); /* a refusal is tried again from the client task */
    }
    /* Bulk-OUT on the same interface carries the LED echo and lamp test. */
    esp_err_t out_err = ESP_ERR_NOT_FOUND;
    if (err == ESP_OK && out) out_err = usb_host_transfer_alloc(mps, 0, &midi_out);
    if (out_err == ESP_OK) {
        midi_out->device_handle = device;
        midi_out->bEndpointAddress = out;
        midi_out->callback = midi_out_done;
        ruzina_legacy_midi_lamp(1);
        lamp_off_at = xTaskGetTickCount() + pdMS_TO_TICKS(1500);
        if (!lamp_off_at) lamp_off_at = 1;
        midi_flush();
    }
    printf("usb_midi profile=%" PRId32 " interface=%u in=%02x out=%02x mps=%u claim=%s out=%s lamp_ms=1500\n",
           bound, midi_interface, in, out, mps, esp_err_to_name(err), esp_err_to_name(out_err));
    fflush(stdout);
}

/* Releases the interface and frees the transfer once it is no longer in
 * flight (a gone device completes it with NO_DEVICE first). */
static bool midi_stop(void)
{
    if (midi_interface == 0xff) {
        ruzina_legacy_midi_unbind();
        return true;
    }
    for (int i = 0; (midi_in_busy || midi_out_busy) && i < 50; ++i) {
        usb_host_client_handle_events(client, pdMS_TO_TICKS(10));
    }
    if (midi_in_busy || midi_out_busy) { printf("usb_midi drain=HELD\n"); return false; }
    midi_retry_at = lamp_off_at = out_hold_until = 0;
    midi_backoff_ms = 0;
    uint32_t totals[8];
    ruzina_legacy_midi_totals(totals);
    uint32_t overflow = ruzina_legacy_midi_out_overflow();
    ruzina_legacy_midi_unbind();
    esp_err_t release = usb_host_interface_release(client, device, midi_interface);
    esp_err_t freed = midi_in_busy ? ESP_ERR_INVALID_STATE : usb_host_transfer_free(midi_in);
    esp_err_t out_freed = !midi_out ? ESP_OK : midi_out_busy ? ESP_ERR_INVALID_STATE : usb_host_transfer_free(midi_out);
    printf("usb_midi_stop transfers=%" PRIu32 " events=%" PRIu32 " errors=%" PRIu32 " packets=%" PRIu32
           " decoded=%" PRIu32 " scheduled=%" PRIu32 " dropped=%" PRIu32 " unmapped=%" PRIu32
           " non_voice=%" PRIu32 " other_cable=%" PRIu32 " semantic_errors=%" PRIu32
           " out_transfers=%" PRIu32 " out_bytes=%" PRIu32 " out_errors=%" PRIu32 " out_overflow=%" PRIu32
           " release=%s free=%s out_free=%s\n",
           midi_transfers, midi_events, midi_errors, totals[0], totals[1], totals[2], totals[3], totals[4],
           totals[5], totals[6], totals[7], out_transfers, out_bytes, out_errors, overflow,
           esp_err_to_name(release), esp_err_to_name(freed), esp_err_to_name(out_freed));
    if (freed == ESP_OK) midi_in = NULL;
    if (out_freed == ESP_OK) midi_out = NULL;
    midi_interface = 0xff;
    midi_transfers = midi_events = midi_errors = out_transfers = out_bytes = out_errors = 0;
    return true;
}

#include "uac_driver.inc"

static void lib_task(void *unused)
{
    (void)unused;
    for (;;) {
        uint32_t flags = 0;
        usb_host_lib_handle_events(portMAX_DELAY, &flags);
        if (flags & USB_HOST_LIB_EVENT_FLAGS_ALL_FREE) printf("usb_host all_free=1\n");
    }
}

static void on_event(const usb_host_client_event_msg_t *msg, void *arg)
{
    (void)arg;
    if (msg->event == USB_HOST_CLIENT_EVENT_NEW_DEV) {
        if (pending_count < sizeof pending_addresses) pending_addresses[pending_count++] = msg->new_dev.address;
    } else if (msg->event == USB_HOST_CLIENT_EVENT_DEV_GONE) {
#if CONFIG_RUZINA_MEDIA_USB_STICK
        msc_slot_t *stick = msc_slot_of(msg->dev_gone.dev_hdl);
        if (stick) {
            /* No new command takes the handle now; it closes once none uses it. */
            msc_gone(stick);
            return;
        }
#endif
        /* Only the controller's own: any other device was closed after its report. */
        if (msg->dev_gone.dev_hdl == device) gone = true;
    }
}

/* Prints a string descriptor's UTF-16LE code units as ASCII ('?' otherwise). */
static void print_string(const char *name, const usb_str_desc_t *desc)
{
    printf(" %s=\"", name);
    if (desc)
        for (int i = 0; i < (desc->bLength - 2) / 2; ++i) {
            uint16_t c = desc->wData[i];
            putchar(c >= 0x20 && c < 0x7f && c != '"' ? (int)c : '?');
        }
    putchar('"');
}

static void report(uint8_t address)
{
    const usb_device_desc_t *dev;
    const usb_config_desc_t *config;
    usb_device_info_t info;
    usb_device_handle_t opened = NULL;
    esp_err_t err = usb_host_device_open(client, address, &opened);
    device = err == ESP_OK ? opened : NULL;
#if CONFIG_USB_HOST_HUBS_SUPPORTED
    /* A hub belongs to the host library's hub driver: neither the controller nor the stick. */
    if (err == ESP_OK && usb_host_get_device_descriptor(device, &dev) == ESP_OK && dev->bDeviceClass == USB_CLASS_HUB) {
        printf("usb_hub address=%u vid=%04x pid=%04x usb=%04x\n", address, dev->idVendor, dev->idProduct, dev->bcdUSB);
        fflush(stdout);
        usb_host_device_close(client, device);
        device = NULL;
        return;
    }
#endif
#if CONFIG_RUZINA_MEDIA_USB_STICK
    /* A mass-storage device is a stick, never the controller: one that finds no free slot
     * is closed. */
    if (err == ESP_OK && usb_host_get_active_config_descriptor(device, &config) == ESP_OK &&
        msc_is_stick(config)) {
        if (!msc_bind(device, config)) {
            printf("usb_msc unused address=%u slots=%d\n", address, MSC_SLOTS);
            usb_host_device_close(client, device);
        }
        device = NULL;
        return;
    }
#endif
    if (err == ESP_OK) err = usb_host_device_info(device, &info);
    if (err == ESP_OK) err = usb_host_get_device_descriptor(device, &dev);
    if (err == ESP_OK) err = usb_host_get_active_config_descriptor(device, &config);
    if (err != ESP_OK) {
        printf("usb_attach_error address=%u error=%s\n", address, esp_err_to_name(err));
        fflush(stdout);
        /* Not kept: a controller that comes later still gets the slot. */
        if (device) usb_host_device_close(client, device);
        device = NULL;
        return;
    }
    static const char *const speeds[] = {"LOW", "FULL", "HIGH"};
    printf("usb_attach n=%" PRIu32 " address=%u speed=%s usb=%04x vid=%04x pid=%04x class=%02x/%02x/%02x "
           "mps0=%u configs=%u config=%u total=%u interfaces=%u max_power_ma=%u",
           ++attaches, info.dev_addr, info.speed <= USB_SPEED_HIGH ? speeds[info.speed] : "?", dev->bcdUSB,
           dev->idVendor, dev->idProduct, dev->bDeviceClass, dev->bDeviceSubClass, dev->bDeviceProtocol,
           dev->bMaxPacketSize0, dev->bNumConfigurations, config->bConfigurationValue, config->wTotalLength,
           config->bNumInterfaces, config->bMaxPower * 2u);
    print_string("manufacturer", info.str_desc_manufacturer);
    print_string("product", info.str_desc_product);
    printf("\n");
    /* Walk the whole configuration: interfaces, endpoints and class-specific
     * descriptors (type 0x24 audio/MIDI interface, 0x25 endpoint). */
    const uint8_t *p = (const uint8_t *)config, *end = p + config->wTotalLength;
    unsigned interfaces = 0, endpoints = 0, class_specific = 0;
    for (p += config->bLength; p + 2 <= end && p[0] >= 2 && p + p[0] <= end; p += p[0]) {
        if (p[1] == 0x04 && p[0] >= 9) {
            interfaces++;
            printf("usb_iface number=%u alt=%u endpoints=%u class=%02x/%02x/%02x\n", p[2], p[3], p[4], p[5], p[6], p[7]);
        } else if (p[1] == 0x05 && p[0] >= 7) {
            endpoints++;
            printf("usb_ep address=%02x attributes=%02x mps=%u interval=%u\n", p[2], p[3], p[4] | p[5] << 8, p[6]);
        } else if (p[1] == 0x0b && p[0] >= 8) {
            printf("usb_iad first=%u count=%u class=%02x/%02x/%02x\n", p[2], p[3], p[4], p[5], p[6]);
        } else if (p[1] == 0x24 || p[1] == 0x25) {
            class_specific++;
        }
    }
    printf("usb_config_walk interfaces=%u endpoints=%u class_specific=%u complete=%u\n",
           interfaces, endpoints, class_specific, p == end);
    fflush(stdout);
    midi_start(dev, config);
    uac_start(config, info.speed);
    /* Neither MIDI nor audio (a hub's billboard, a phone, a keyboard): closed, so the
     * controller that comes next is not taken for a stick. */
    if (midi_interface == 0xff && !uac_kind) {
        (void)uac_stop();
        (void)midi_stop();
        usb_host_device_close(client, device);
        device = NULL;
        printf("usb_attach unused address=%u\n", address);
        fflush(stdout);
    }
}

static void client_task(void *unused)
{
    (void)unused;
    usb_host_client_config_t config = {
        .is_synchronous = false,
        .max_num_event_msg = 4,
        .async = {.client_event_callback = on_event, .callback_arg = NULL},
    };
    ESP_ERROR_CHECK(usb_host_client_register(&config, &client));
    for (;;) {
#if CONFIG_RUZINA_PRODUCER_PROFILE
        uint32_t service_generation=uac_generation;
        bool service_active=uac_health.state==UAC_HEALTH_STREAMING;
        uint64_t service_start=(uint64_t)esp_timer_get_time();
#endif
        /* Bounded wait so an error retry, or the stick's deferred close, can run without a
         * new event. */
        usb_host_client_handle_events(client, pdMS_TO_TICKS(50));
#if CONFIG_RUZINA_PRODUCER_PROFILE
        uint64_t service_handled=(uint64_t)esp_timer_get_time();
#endif
#if CONFIG_RUZINA_MEDIA_USB_STICK
        /* The media owner may be inside a command with the handle: close once it is out.
         * Before the new devices, so a stick put back quickly binds once the last is closed;
         * until then they wait. */
        for (int i = 0; i < MSC_SLOTS; i++)
            if (msc[i].gone && msc_idle(&msc[i])) msc_unbind(&msc[i]);
#endif
        /* The controller that went away closes before any new device is looked at: until
         * then `device` is still its handle, and a new controller would be taken for a
         * stick and closed. While its audio or MIDI still drains, the new devices wait. */
        if (gone && device) {
            if (!uac_stop()) continue;
            if (!midi_stop()) continue;
            gone = false;
            usb_host_device_close(client, device);
            device = NULL;
            printf("usb_detach n=%" PRIu32 "\n", ++detaches);
            fflush(stdout);
        }
#if CONFIG_RUZINA_MEDIA_USB_STICK
        while (pending_count && !msc_closing()) {
#else
        while (pending_count) {
#endif
            /* In the order the devices came: of two sticks the hub brings in one round (at
             * boot), the first is USB 1 (usb_msc.inc). */
            const uint8_t address = pending_addresses[0];
            --pending_count;
            for (unsigned i = 0; i < pending_count; i++) pending_addresses[i] = pending_addresses[i + 1];
#if CONFIG_RUZINA_MEDIA_USB_STICK
            /* With the controller attached, only a stick can still bind. */
            if (device) {
                usb_device_handle_t other;
                const usb_config_desc_t *config;
                if (usb_host_device_open(client, address, &other) != ESP_OK) continue;
                if (usb_host_get_active_config_descriptor(other, &config) != ESP_OK || !msc_bind(other, config))
                    usb_host_device_close(client, other);
                continue;
            }
#endif
            if (!device) report(address);
        }
        uac_start_poll();
        uac_clock_poll();
        uac_recover_poll();
        uac_report();
        midi_retry();
#if CONFIG_RUZINA_PRODUCER_PROFILE
        producer_service_loop(&producer_service,service_generation,service_active,service_start,
                              service_handled,(uint64_t)esp_timer_get_time());
#endif
    }
}

#if CONFIG_RUZINA_USB_FS_HOST
/* Each root port's FIFO split, as the hook below chose it at install: [0] HS, [1] FS. */
static uint32_t port_fifo_total[2];
static usb_fifo_plan_t port_fifo[2];
static bool port_fifo_split[2];

/* esp-usb (third_party/esp-usb-NOTICE.md): each root port's split, since it ignores
 * fifo_settings_custom on two ports. Port 0 is the HS controller, 1 the FS one. */
bool ruzina_usb_port_fifo(int port_number, uint32_t total_lines,
                          uint32_t *rx_lines, uint32_t *nptx_lines, uint32_t *ptx_lines)
{
    if (port_number < 0 || port_number > 1) return false;
    usb_fifo_plan_t plan = {0};
    const bool split = port_number == 0 ? usb_fifo_plan(total_lines, &plan) : usb_fifo_plan_fs(total_lines, &plan);
    port_fifo_total[port_number] = total_lines;
    port_fifo[port_number] = plan;
    port_fifo_split[port_number] = split;
    if (!split) return false;
    *rx_lines = plan.rx; *nptx_lines = plan.nptx; *ptx_lines = plan.ptx;
    return true;
}

/* The board's FS connector is on the P4's FS PHY 0, GPIO24 (D-) and GPIO25 (D+), where USB
 * Serial/JTAG sits by default. The FS OTG controller sits on PHY 1 then, GPIO26/27, which
 * here is UART1's connector, and neither IDF nor esp-usb moves it: the two are swapped
 * before the host starts. The choice is in LP_SYS and may outlast a software reset. */
static void fs_host_on_connector(void)
{
    usb_wrap_ll_phy_select(&USB_WRAP, 0);
    /* As usb_new_phy() does for GPIO26/27: a USB pad needs the full drive. */
    gpio_set_drive_capability(GPIO_NUM_24, GPIO_DRIVE_CAP_3);
    gpio_set_drive_capability(GPIO_NUM_25, GPIO_DRIVE_CAP_3);
}

/* Both controllers as hosts: the hub with the sticks on HS, the controller on FS. The
 * FS PHY leaves USB Serial/JTAG (sdkconfig.fs-host.defaults). */
static esp_err_t install_host(const usb_host_config_t *base)
{
    fs_host_on_connector();
    usb_host_config_t host = *base;
    host.peripheral_map = BIT0 | BIT1;
    host.root_port_unpowered = false;
    const esp_err_t err = usb_host_install(&host);
    for (unsigned port = 0; port < 2; ++port) {
        const usb_fifo_plan_t *fifo = &port_fifo[port];
        printf("S6_USB_FIFO port=%s total_lines=%" PRIu32 " split=%s rx=%" PRIu32 " nptx=%" PRIu32 " ptx=%" PRIu32
               " install=%s\n", port ? "FS" : "HS", port_fifo_total[port], port_fifo_split[port] ? "DECK" : "DEFAULT",
               fifo->rx, fifo->nptx, fifo->ptx, esp_err_to_name(err));
    }
    return err;
}
#else
/* The HS controller alone: the stick and the controller share it behind a hub, so USB
 * Serial/JTAG keeps the FS PHY. */
static esp_err_t install_host(const usb_host_config_t *base)
{
    /* peripheral_map 0 selects the default, high-speed (UTMI) peripheral. */
    usb_host_config_t host = *base;
    host.root_port_unpowered = true;
    /* esp-usb splits the FIFO only at install, and its total is in the controller's hardware
     * configuration, readable once installed. A first install leaves the root port unpowered,
     * so no device is seen, and reads it; the second gives the deck's split (usb_fifo.h). */
    esp_err_t err = usb_host_install(&host);
    if (err != ESP_OK) return err;
    const uint32_t fifo_lines = USB_DWC_HS.ghwcfg3_reg.dfifodepth;
    usb_fifo_plan_t fifo = {0};
    bool split = usb_fifo_plan(fifo_lines, &fifo);
    if (split && usb_host_uninstall() == ESP_OK) {
        host.root_port_unpowered = false;
        host.fifo_settings_custom.rx_fifo_lines = fifo.rx;
        host.fifo_settings_custom.nptx_fifo_lines = fifo.nptx;
        host.fifo_settings_custom.ptx_fifo_lines = fifo.ptx;
        err = usb_host_install(&host);
    } else {
        /* Keep the first install, with esp-usb's own split, and power its root port. */
        split = false;
        fifo = (usb_fifo_plan_t){0};
        err = usb_host_lib_set_root_port_power(true);
    }
    printf("S6_USB_FIFO total_lines=%" PRIu32 " split=%s rx=%" PRIu32 " nptx=%" PRIu32 " ptx=%" PRIu32
           " install=%s\n", fifo_lines, split ? "DECK" : "DEFAULT", fifo.rx, fifo.nptx, fifo.ptx,
           esp_err_to_name(err));
    return err;
}
#endif

esp_err_t ruzina_usb_host_enum_start(void)
{
    const usb_host_config_t host = {.skip_phy_setup = false, .intr_flags = ESP_INTR_FLAG_LEVEL1};
#if CONFIG_LOG_MAXIMUM_LEVEL >= 4
    /* --usb-debug: how the hub brings its ports up and the devices behind them. */
    static const char *const tags[] = {"EXT_PORT", "EXT_HUB", "HUB", "ENUM", "USB HOST"};
    for (unsigned i = 0; i < sizeof tags / sizeof tags[0]; ++i) esp_log_level_set(tags[i], ESP_LOG_DEBUG);
#endif
    const esp_err_t err = install_host(&host);
    if (err != ESP_OK) return err;
#if CONFIG_RUZINA_MEDIA_USB_STICK
    msc_init(); /* before the client task can bind a stick */
#endif
    if (xTaskCreatePinnedToCore(lib_task, "usb_lib", 4096, NULL, 5, NULL, 0) != pdPASS ||
        xTaskCreatePinnedToCore(client_task, "usb_client", 8192, NULL, 4, NULL, 0) != pdPASS)
        return ESP_ERR_NO_MEM;
#if CONFIG_RUZINA_USB_FS_HOST && CONFIG_RUZINA_MEDIA_USB_STICK
    printf("S6_USB_HOST port=HS+FS phy=UTMI+FSLS0(GPIO24/25) hub=YES claim=MIDI_STREAMING+MSC vbus=HARDWIRED_USB5V_IN client_stack=8192\n");
#elif CONFIG_RUZINA_USB_FS_HOST
    printf("S6_USB_HOST port=HS+FS phy=UTMI+FSLS0(GPIO24/25) hub=YES claim=MIDI_STREAMING vbus=HARDWIRED_USB5V_IN client_stack=8192\n");
#elif CONFIG_RUZINA_MEDIA_USB_STICK
    printf("S6_USB_HOST port=HS phy=UTMI hub=YES claim=MIDI_STREAMING+MSC vbus=HARDWIRED_USB5V_IN client_stack=8192\n");
#else
    printf("S6_USB_HOST port=HS phy=UTMI claim=MIDI_STREAMING vbus=HARDWIRED_USB5V_IN client_stack=8192\n");
#endif
    fflush(stdout);
    return ESP_OK;
}
