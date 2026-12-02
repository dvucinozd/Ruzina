/* The board's real-time clock: an Epson RX8025T at 0x32 on I2C0, the touch panel's bus
 * (display_touch.c opens it and calls ruzina_rtc_start).
 *
 * The clock keeps time while the board has power. Without its backup battery it loses the
 * time when the board is switched off, and says so with VLF (the flag register's bit 1),
 * which stays set until the time is written again. At start the deck reads the clock once:
 * a valid time sets the system clock, taken as UTC. The Web Remote's page sends its own
 * clock when the deck's is unset or off (ruzina_rtc_set, from the web task): it is written
 * to the RTC, VLF cleared, and the system clock set. */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/time.h>
#include <time.h>

#include "driver/i2c_master.h"
#include "esp_err.h"

#define RTC_ADDRESS 0x32
/* Seconds to year, then the extension, flag and control registers (0x0D to 0x0F). */
#define REG_SECONDS 0x00
#define REG_FLAG 0x0e
#define FLAG_VLF 0x02
#define FLAG_VDET 0x01

static i2c_master_dev_handle_t rtc;
/* The system clock holds a real time: from a valid RTC at start, or set from the page. */
static volatile bool clock_set;

static uint8_t to_bcd(int value)
{
    return (uint8_t)((value / 10) << 4 | value % 10);
}

/* A BCD field under `mask`, or -1 when it is not a number from `min` to `max`. */
static int bcd(uint8_t value, uint8_t mask, int min, int max)
{
    value &= mask;
    const int low = value & 15, high = value >> 4;
    if (low > 9 || high > 9) return -1;
    const int number = high * 10 + low;
    return number < min || number > max ? -1 : number;
}

void ruzina_rtc_start(i2c_master_bus_handle_t bus)
{
    if (i2c_master_probe(bus, RTC_ADDRESS, 100) != ESP_OK) {
        printf("rtc found=0\n");
        return;
    }
    const i2c_device_config_t device = {.dev_addr_length = I2C_ADDR_BIT_LEN_7,
                                        .device_address = RTC_ADDRESS,
                                        .scl_speed_hz = 100000};
    esp_err_t err = i2c_master_bus_add_device(bus, &device, &rtc);
    uint8_t regs[16] = {0};
    const uint8_t first = REG_SECONDS;
    if (err == ESP_OK) err = i2c_master_transmit_receive(rtc, &first, 1, regs, sizeof regs, 100);
    if (err != ESP_OK) {
        printf("rtc found=1 read=%s\n", esp_err_to_name(err));
        return;
    }
    const int seconds = bcd(regs[0], 0x7f, 0, 59), minutes = bcd(regs[1], 0x7f, 0, 59),
              hours = bcd(regs[2], 0x3f, 0, 23), day = bcd(regs[4], 0x3f, 1, 31),
              month = bcd(regs[5], 0x1f, 1, 12), year = bcd(regs[6], 0xff, 0, 99);
    const bool lost = regs[REG_FLAG] & FLAG_VLF;
    const bool fields = seconds >= 0 && minutes >= 0 && hours >= 0 && day >= 0 && month >= 0 && year >= 0;
    const bool valid = !lost && fields;
    printf("rtc found=1 vlf=%d vdet=%d valid=%d", lost, (regs[REG_FLAG] & FLAG_VDET) != 0, valid);
    /* After the clock lost its power the fields hold no date (s248: month 0, hour 39). */
    if (fields)
        printf(" time=20%02d-%02d-%02dT%02d:%02d:%02d\n", year, month, day, hours, minutes, seconds);
    else
        printf(" time=none\n");
    if (!valid) return;
    /* No TZ is set, so mktime reads the fields as UTC. */
    struct tm fields_tm = {.tm_sec = seconds, .tm_min = minutes, .tm_hour = hours,
                           .tm_mday = day, .tm_mon = month - 1, .tm_year = 100 + year};
    const struct timeval now = {.tv_sec = mktime(&fields_tm)};
    settimeofday(&now, NULL);
    clock_set = true;
}

/* The system clock in seconds since 1970 (UTC), once it holds a real time. */
bool ruzina_rtc_clock(uint32_t *unix)
{
    if (!clock_set) return false;
    *unix = (uint32_t)time(NULL);
    return true;
}

/* Sets the system clock to `unix` (UTC, 2000 to 2099) and writes it to the RTC, clearing
 * VLF. True once the system clock is set; the RTC's answer is logged. */
bool ruzina_rtc_set(uint32_t unix)
{
    const time_t seconds = unix;
    struct tm utc;
    if (!gmtime_r(&seconds, &utc) || utc.tm_year < 100 || utc.tm_year > 199) return false;
    const struct timeval now = {.tv_sec = seconds};
    settimeofday(&now, NULL);
    clock_set = true;
    esp_err_t err = ESP_ERR_NOT_FOUND;
    if (rtc) {
        const uint8_t time_regs[8] = {REG_SECONDS, to_bcd(utc.tm_sec), to_bcd(utc.tm_min),
                                      to_bcd(utc.tm_hour), (uint8_t)(1 << utc.tm_wday),
                                      to_bcd(utc.tm_mday), to_bcd(utc.tm_mon + 1),
                                      to_bcd(utc.tm_year - 100)};
        err = i2c_master_transmit(rtc, time_regs, sizeof time_regs, 100);
        /* Writing 0 to the flag register clears VLF and VDET. */
        const uint8_t flags[2] = {REG_FLAG, 0};
        if (err == ESP_OK) err = i2c_master_transmit(rtc, flags, sizeof flags, 100);
    }
    printf("rtc set time=%04d-%02d-%02dT%02d:%02d:%02d result=%s\n", utc.tm_year + 1900,
           utc.tm_mon + 1, utc.tm_mday, utc.tm_hour, utc.tm_min, utc.tm_sec, esp_err_to_name(err));
    return true;
}
