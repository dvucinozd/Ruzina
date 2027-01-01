# PSRAM must be in the requirement graph before Kconfig expansion, even when
# disabled: CONFIG-dependent REQUIRES would hide its configuration symbols.
set(probe_requires esp_system esp_hw_support esp_timer esp_psram heap esp_mm esp_lcd esp_driver_gpio esp_driver_ledc esp_driver_i2c sdmmc esp_driver_sdmmc mbedtls usb
    spi_flash esp_partition esp_driver_ppa esp_driver_dma esp_driver_i2s esp_hal_usb)
set(probe_sources probe.c reset_note.c)
# An environment variable, not a CONFIG: the components must be in the graph for their
# Kconfig, and the requirement scan sees the environment but no -D variables.
if("$ENV{RUZINA_WIFI}" STREQUAL "1")
    list(APPEND probe_requires esp_hosted esp_wifi esp_netif esp_event lwip nvs_flash app_update)
    list(APPEND probe_sources wifi_remote.c ota_slot.c)
    # The Wi-Fi chip's own firmware (c6/NOTICE.md), for its update at start (c6_update.h).
    set(probe_files "${CMAKE_CURRENT_LIST_DIR}/../c6/esp32c6.bin.zz")
endif()
if(CONFIG_RUZINA_UAC_PROFILE)
    list(APPEND probe_sources uac_profile_sched.c uac_profile_irq.c)
endif()
# The deck's owners: the screen and touch, the USB host (MIDI, audio and the sticks) and the
# media bridge that feeds the Rust load task.
list(APPEND probe_sources display_touch.c rtc.c load_display.c usb_host_enum.c sd_bridge.c)
# The external MAIN DAC, chosen on the Settings page: only builds with the deck screen. The
# I2S driver does not fit the 1 MiB factory slot of the profile builds.
if(CONFIG_RUZINA_SLINT_UI)
    list(APPEND probe_sources main_dac.c)
endif()
set(probe_includes ".")
idf_component_register(SRCS ${probe_sources} INCLUDE_DIRS ${probe_includes} REQUIRES ${probe_requires}
    EMBED_FILES ${probe_files})

# reset_note.c keeps where a crash was, then runs IDF's own panic handler.
target_link_libraries(${COMPONENT_LIB} INTERFACE "-Wl,--wrap=esp_panic_handler")

if(CONFIG_RUZINA_UAC_PROFILE)
    target_link_libraries(${COMPONENT_LIB} INTERFACE "-Wl,--wrap=_global_interrupt_handler")
    idf_component_get_property(profile_freertos freertos COMPONENT_LIB)
    target_compile_options(${profile_freertos} PRIVATE
        "$<$<COMPILE_LANGUAGE:C>:-include>"
        "$<$<COMPILE_LANGUAGE:C>:${CMAKE_CURRENT_LIST_DIR}/uac_profile_hooks.h>")
endif()

if(NOT DEFINED RUZINA_RUST_ARCHIVE OR NOT EXISTS "${RUZINA_RUST_ARCHIVE}")
    message(FATAL_ERROR "Build rust-core first and set RUZINA_RUST_ARCHIVE to its exact archive")
endif()
add_prebuilt_library(ruzina_legacy_rust "${RUZINA_RUST_ARCHIVE}" REQUIRES esp_libc)
# IDF's matching GCC runtime supplies integer helper symbols before the Rust
# archive is searched. Use a distinct imported target: CMake deduplicates the
# plain 'gcc' name against IDF's later -lgcc, which otherwise leaves Rust first.
execute_process(COMMAND "${CMAKE_C_COMPILER}" -march=rv32imafc -mabi=ilp32f
    -print-libgcc-file-name OUTPUT_VARIABLE idf_gcc_runtime
    OUTPUT_STRIP_TRAILING_WHITESPACE RESULT_VARIABLE gcc_query_result)
if(NOT gcc_query_result EQUAL 0 OR NOT IS_ABSOLUTE "${idf_gcc_runtime}"
        OR NOT EXISTS "${idf_gcc_runtime}")
    message(FATAL_ERROR "Cannot identify IDF's single-float GCC runtime")
endif()
message(STATUS "Legacy Rust ABI runtime: ${idf_gcc_runtime}")
add_prebuilt_library(ruzina_idf_gcc_runtime "${idf_gcc_runtime}")
# Keep the linker's ABI checks enabled; no mismatch suppression.
target_link_libraries(${COMPONENT_LIB} PUBLIC ruzina_idf_gcc_runtime ruzina_legacy_rust)
