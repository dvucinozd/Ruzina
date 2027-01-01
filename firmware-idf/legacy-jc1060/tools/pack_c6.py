"""Packs the Wi-Fi chip's firmware (ESP32-C6, ESP-Hosted slave) for the deck's own image.

    python tools/pack_c6.py esp32c6-v2.12.11.bin --sha256 <the published file's>

writes `c6/esp32c6.bin.zz` (zlib) and `main/c6_firmware.h` (its version, size and
SHA-256), which `main/c6_update.h` checks the unpacked image against. The version must be
the vendored ESP-Hosted host's: the two are made for each other.

    python tools/pack_c6.py --check

checks that the two files and the host still belong together (tools/tests/test_c6_update.py).
"""
import argparse
import hashlib
import re
import struct
import zlib
from pathlib import Path

APP = Path(__file__).resolve().parents[1]
PACKED = APP / 'c6/esp32c6.bin.zz'
HEADER = APP / 'main/c6_firmware.h'
HOST = APP / 'third_party/esp-hosted-2.12.11/esp_hosted/idf_component.yml'
CHIP_C6 = 13
# The smaller slot of the C6's older partition tables (ESP-Hosted 2.0.17: 1536K); newer
# ones have 1920K.
SLOT = 1536 * 1024


def describe(image):
    """The version of an ESP-Hosted slave image for the ESP32-C6, or ValueError."""
    if len(image) < 288 or image[0] != 0xE9:
        raise ValueError('Not an ESP application image')
    if struct.unpack_from('<H', image, 12)[0] != CHIP_C6:
        raise ValueError('Not for the ESP32-C6')
    if struct.unpack_from('<I', image, 32)[0] != 0xABCD5432:
        raise ValueError('No application description')
    version = image[48:80].split(b'\0')[0].decode('ascii')
    project = image[80:112].split(b'\0')[0].decode('ascii')
    if project != 'network_adapter':
        raise ValueError(f'Not the ESP-Hosted slave: {project}')
    # The image ends with the SHA-256 of all before it, which the C6 checks.
    if image[23] != 1 or hashlib.sha256(image[:-32]).digest() != image[-32:]:
        raise ValueError('The image does not match its own checksum')
    if len(image) > SLOT:
        raise ValueError("Larger than the C6's smaller slot")
    if not re.fullmatch(r'\d+\.\d+\.\d+', version):
        raise ValueError(f'Not a release: {version}')
    return version


def host_version():
    return re.search(r'(?m)^version: *"?([\d.]+)', HOST.read_text(encoding='utf-8')).group(1)


def header(image, version):
    major, minor, patch = version.split('.')
    digest = hashlib.sha256(image).digest()
    rows = ['    ' + ' '.join(f'0x{b:02x},' for b in digest[i:i + 8]) for i in range(0, 32, 8)]
    return '\n'.join([
        "/* The Wi-Fi chip's firmware inside the deck's: Espressif's ESP-Hosted slave for the",
        ' * ESP32-C6, unchanged (c6/NOTICE.md). Written by tools/pack_c6.py with the packed file:',
        ' * do not edit. */',
        '#pragma once',
        '#include <stdint.h>',
        '',
        f'#define C6_FIRMWARE_MAJOR {major}',
        f'#define C6_FIRMWARE_MINOR {minor}',
        f'#define C6_FIRMWARE_PATCH {patch}',
        f'#define C6_FIRMWARE_BYTES {len(image)}u',
        'static const uint8_t c6_firmware_sha256[32] = {',
        *rows,
        '};',
        '',
    ])


def check():
    image = zlib.decompress(PACKED.read_bytes())
    version = describe(image)
    if version != host_version():
        raise ValueError(f'The C6 has {version}, the host {host_version()}')
    if HEADER.read_text(encoding='utf-8') != header(image, version):
        raise ValueError('main/c6_firmware.h is not of the packed image')
    return version, image


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('image', nargs='?', type=Path)
    parser.add_argument('--sha256', help="The published image's SHA-256")
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    if not args.check:
        if not args.image or not args.sha256:
            parser.error('The image and its --sha256 are required')
        image = args.image.read_bytes()
        if hashlib.sha256(image).hexdigest() != args.sha256.lower():
            raise ValueError('The image does not have that SHA-256')
        version = describe(image)
        if version != host_version():
            raise ValueError(f'The image is {version}, the host {host_version()}')
        PACKED.parent.mkdir(exist_ok=True)
        PACKED.write_bytes(zlib.compress(image, 9))
        HEADER.write_text(header(image, version), encoding='utf-8', newline='\n')
    version, image = check()
    print(f'C6 firmware {version}: {len(image)} bytes, packed {PACKED.stat().st_size}, '
          f'sha256 {hashlib.sha256(image).hexdigest()}')


if __name__ == '__main__':
    main()
