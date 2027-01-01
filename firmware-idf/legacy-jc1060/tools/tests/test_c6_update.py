import hashlib
import importlib.util
import pathlib
import shutil
import struct
import subprocess
import tempfile
import unittest

APP = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('pack_c6', APP / 'tools/pack_c6.py')
pack_c6 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pack_c6)

# As Espressif publishes it (c6/NOTICE.md).
PUBLISHED = '5b05e1530e122881ffeeea3ce2e930963cef6fcc79f930cf0994bf9cb9d709cb'


class C6UpdateTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which('cc'), 'Host C compiler required (run on Linux/WSL)')
    def test_the_update_runs_only_when_it_may_and_never_ends_half_an_image(self):
        with tempfile.TemporaryDirectory() as directory:
            exe = pathlib.Path(directory) / 'c6-update-test'
            subprocess.run(['cc', '-std=c11', '-Wall', '-Wextra', '-Werror', '-Wno-unused-const-variable',
                            '-I', str(APP / 'main'), str(APP / 'tools/tests/c6_update_test.c'), '-o', str(exe)],
                           check=True)
            subprocess.run([str(exe)], check=True)

    def test_the_packed_firmware_is_the_published_one_and_matches_the_host(self):
        version, image = pack_c6.check()
        self.assertEqual(version, '2.12.11')
        self.assertEqual(hashlib.sha256(image).hexdigest(), PUBLISHED)
        self.assertIn(PUBLISHED, (APP / 'c6/NOTICE.md').read_text(encoding='utf-8'))

    def test_other_images_are_refused(self):
        _, image = pack_c6.check()

        def resealed(at, new):
            body = bytearray(image[:-32])
            body[at:at + len(new)] = new
            return bytes(body) + hashlib.sha256(body).digest()

        self.assertEqual(pack_c6.describe(resealed(48, b'2.12.12\0')), '2.12.12')
        for broken in (b'', image[:-1], image[:1000] + b'\0' + image[1001:],
                       resealed(0, b'\0'), resealed(12, struct.pack('<H', 18)),
                       resealed(48, b'2.12-dirty\0'), resealed(80, b'other\0'),
                       image + bytes(pack_c6.SLOT)):
            with self.assertRaises(ValueError):
                pack_c6.describe(broken)


if __name__ == '__main__':
    unittest.main()
