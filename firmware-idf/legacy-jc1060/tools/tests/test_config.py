from pathlib import Path
import subprocess
import sys
import unittest


class ConfigTests(unittest.TestCase):
    def test_mp3_core_override_is_explicit_and_build_only(self):
        import importlib.util
        builder = Path(__file__).resolve().parents[1]/'build_legacy.py'
        spec = importlib.util.spec_from_file_location('budget_builder', builder)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        for operation in ('build', 'clippy', 'fmt', '--version'):
            default = module.rust_command([operation, '--release'])
            self.assertEqual(default, ['cargo', '+1.95.0', operation, '--release'])
            explicit = module.rust_command([operation, '--release'], True)
            self.assertEqual('--config' in explicit, operation in ('build', 'clippy'))
            if operation in ('build', 'clippy'):
                self.assertEqual(explicit[2:4], ['--config', 'profile.release.package.nanomp3-core.opt-level=3'])
        result = subprocess.run([sys.executable, str(builder), '--idf', 'missing-idf', '--output',
                                 'missing-output', '--variant', 'deck-engine', '--mp3-core-opt3'],
                                capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('requires explicit producer profiling', result.stderr)

    def test_producer_profile_cli_rejects_wrong_or_combined_mode_before_idf(self):
        import sys
        builder=Path(__file__).resolve().parents[1]/'build_legacy.py'
        for extra in (['--variant','deck-engine','--uac-profile'],
                      ['--variant','deck-engine','--uac-profile','--uac-pack-iram']):
            result=subprocess.run([sys.executable,str(builder),'--idf','unused-idf','--output','unused-output',
                                   '--producer-profile',*extra],capture_output=True,text=True)
            self.assertNotEqual(result.returncode,0)
            self.assertIn('Producer profiling excludes UAC/IRAM profiling',result.stderr)

    def test_guards(self):
        baseline=dict(IDF_TARGET='esp32p4',CONFIG_ESP32P4_SELECTS_REV_LESS_V3='ON',
            CONFIG_ESP32P4_REV_MIN_FULL='100',CONFIG_ESP32P4_REV_MAX_FULL='199',
            CONFIG_ESP_DEFAULT_CPU_FREQ_MHZ='360',IDF_VERSION='6.1.1',
            CONFIG_SPIRAM='ON',CONFIG_SPIRAM_SPEED='200',CONFIG_SPIRAM_USE_CAPS_ALLOC='ON')
        guard=Path(__file__).resolve().parents[1]/'check_config.cmake'
        cases=[({},None),({'IDF_TARGET':'esp32s3'},'ESP32-P4 only'),
               ({'CONFIG_ESP32P4_REV_MIN_FULL':'302'},'v1.x memory/ROM'),
               ({'CONFIG_ESP_DEFAULT_CPU_FREQ_MHZ':'400'},'360 MHz'),
               ({'IDF_VERSION':'5.5.4'},'IDF 6.1.1'),({'IDF_VERSION':'6.1.0'},'IDF 6.1.1'),
               ({'CONFIG_SPIRAM_SPEED':'80'},None),
               ({'CONFIG_SPIRAM':'OFF'},'caps-only PSRAM'),({'CONFIG_SPIRAM_SPEED':'250'},'caps-only PSRAM'),
               ({'CONFIG_SPIRAM_USE_CAPS_ALLOC':'OFF'},'caps-only PSRAM'),
               ({'CONFIG_SPIRAM_XIP_FROM_PSRAM':'ON'},'caps-only PSRAM'),
               ({'CONFIG_APP_BUILD_TYPE_PURE_RAM_APP':'ON'},'caps-only PSRAM'),
               ({'CONFIG_RUZINA_UAC_PROFILE':'ON'},None),({'CONFIG_RUZINA_PRODUCER_PROFILE':'ON'},None),
               ({'CONFIG_RUZINA_UAC_PROFILE':'ON','CONFIG_RUZINA_PRODUCER_PROFILE':'ON'},'excludes render/IRQ'),
               ({'CONFIG_RUZINA_UAC_PROFILE':'ON','CONFIG_FREERTOS_SMP':'ON'},'non-SMP'),
               ({'CONFIG_RUZINA_UAC_PROFILE':'ON','CONFIG_ESP_TRACE_ENABLE':'ON'},'non-SMP'),
               ({'CONFIG_RUZINA_UAC_PROFILE':'ON','CONFIG_SECURE_ENABLE_TEE':'ON'},'non-SMP')]
        for override,expected in cases:
            config=baseline|override
            result=subprocess.run(['cmake',*[f'-D{k}={v}' for k,v in config.items()],'-P',str(guard)],
                                  capture_output=True,text=True)
            with self.subTest(override=override):
                if expected:
                    self.assertNotEqual(result.returncode,0)
                    self.assertIn(expected,' '.join(result.stderr.split()))
                else:
                    self.assertEqual(result.returncode,0,result.stderr)
