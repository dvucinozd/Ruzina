# Pure configure guard shared with the project and offline negative tests. Every image
# is the deck engine's: Rust media load from the sticks (or the SD card), the screen,
# the USB host with MIDI and audio, both decks through the render graph.
if(NOT IDF_TARGET STREQUAL "esp32p4")
    message(FATAL_ERROR "This experiment is ESP32-P4 only")
endif()
if(NOT CONFIG_ESP32P4_SELECTS_REV_LESS_V3 OR NOT CONFIG_ESP32P4_REV_MIN_FULL EQUAL 100
        OR NOT CONFIG_ESP32P4_REV_MAX_FULL EQUAL 199)
    message(FATAL_ERROR "Legacy probe requires the separate v1.x memory/ROM profile")
endif()
if(NOT CONFIG_ESP_DEFAULT_CPU_FREQ_MHZ EQUAL 360)
    message(FATAL_ERROR "The deck runs at 360 MHz")
endif()
# The Rust allocator takes every allocation from caps-allocated PSRAM, at the qualified
# 80 MHz or the vendor demo's 200 MHz, without XiP.
if(NOT CONFIG_SPIRAM OR NOT (CONFIG_SPIRAM_SPEED EQUAL 80 OR CONFIG_SPIRAM_SPEED EQUAL 200)
        OR CONFIG_APP_BUILD_TYPE_PURE_RAM_APP OR CONFIG_SPIRAM_XIP_FROM_PSRAM
        OR CONFIG_SPIRAM_FETCH_INSTRUCTIONS OR CONFIG_SPIRAM_RODATA OR NOT CONFIG_SPIRAM_USE_CAPS_ALLOC)
    message(FATAL_ERROR "The deck needs flash-backed 80 or 200 MHz caps-only PSRAM without XiP")
endif()
if(CONFIG_RUZINA_PRODUCER_PROFILE AND CONFIG_RUZINA_UAC_PROFILE)
    message(FATAL_ERROR "Producer profiling excludes render/IRQ profiling")
endif()
if(CONFIG_RUZINA_UAC_PROFILE AND (CONFIG_FREERTOS_SMP OR CONFIG_ESP_TRACE_ENABLE OR CONFIG_SECURE_ENABLE_TEE))
    message(FATAL_ERROR "UAC profiling requires exclusive pinned non-SMP trace hooks")
endif()
if(NOT IDF_VERSION STREQUAL "6.1.0")
    message(FATAL_ERROR "Legacy probe requires IDF 6.1.0")
endif()
