"""Pack the website for upload, with the firmware of a public GitHub release.

    python tools/pack_site.py v0.1.0-beta.3

Downloads the release's first-install zip with `gh`, checks it against SHA256SUMS and its own
release.json, fills site/firmware/ (not in Git) and writes ruzina.top.zip. Uploads nothing.
"""
import hashlib, json, re, shutil, subprocess, sys, tempfile, zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SITE, OUT = ROOT / "site", ROOT / "ruzina.top.zip"
ADDRESSES = {"bootloader.bin": 0x2000, "partition-table.bin": 0x8000,
             "ota_data_initial.bin": 0xD14000, "ruzina_legacy_probe.bin": 0x10000}
# The bootloader goes last: an interrupted installation then has no new one to start.
ORDER = ["ruzina_legacy_probe.bin", "ota_data_initial.bin", "partition-table.bin", "bootloader.bin"]


def check(ok, message):
    if not ok:
        sys.exit(f"pack_site: {message}")


def gh(*args):
    return subprocess.run(["gh", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def main(tag):
    version = tag.removeprefix("v")
    published = json.loads(gh("release", "view", tag, "--json", "publishedAt"))["publishedAt"][:10]
    with tempfile.TemporaryDirectory() as tmp:
        name = f"ruzina-{version}-first-install.zip"
        gh("release", "download", tag, "-D", tmp, "-p", name, "-p", "SHA256SUMS")
        data = (Path(tmp) / name).read_bytes()
        sums = dict(reversed(line.split()) for line in (Path(tmp) / "SHA256SUMS").read_text().splitlines())
        check(hashlib.sha256(data).hexdigest() == sums.get(name), f"{name} does not match SHA256SUMS")
        with zipfile.ZipFile(Path(tmp) / name) as archive:
            files = {n.split("/", 1)[1]: archive.read(n) for n in archive.namelist() if not n.endswith("/")}

    about = json.loads(files["release.json"])
    check(about["version"] == version, "release.json is of another version")
    for path, digest in about["files"].items():
        check(hashlib.sha256(files[path]).hexdigest() == digest, f"{path} does not match release.json")
    lines = files["flash_args"].decode().split("\n")
    check(lines[0] == "--flash-mode dio --flash-freq 80m --flash-size 16MB", "flash_args has other flash settings")
    listed = {n: int(a, 16) for a, n in (line.split() for line in lines[1:] if line.strip())}
    check(listed == ADDRESSES, "flash_args has other files or addresses")
    boot = files["bootloader.bin"]
    # ESP image header: ESP32-P4 is chip 18; revisions 1.0 to 1.99.
    check(boot[0] == 0xE9 and boot[12] == 18 and boot[15:19] == bytes([100, 0, 199, 0]), "not a bootloader for this chip")
    check(boot[2] == 2 and boot[3] == 0x4F, "the bootloader's header is not DIO, 80 MHz, 16 MB")
    check(all(len(files[n]) % 4 == 0 for n in ORDER), "a file is not whole words")
    for page in ("index.html",):
        check((SITE / page).read_text(encoding="utf-8").count(version) >= 2, f"site/{page} does not name {version}")

    firmware = SITE / "firmware"
    shutil.rmtree(firmware, ignore_errors=True)
    (firmware / version).mkdir(parents=True)
    (firmware / "licenses").mkdir()
    for n in ORDER:
        (firmware / version / n).write_bytes(files[n])
    (firmware / "licenses/LICENSE.txt").write_bytes(files["LICENSE"])
    for path, content in files.items():
        if path.startswith("licenses/"):
            (firmware / path).write_bytes(content)
    manifest = {"version": version, "date": published, "commit": about["source_commit"],
                "chip": {"name": "ESP32-P4", "revision": 103},
                "files": [{"path": n, "address": ADDRESSES[n], "size": len(files[n]),
                           "sha256": about["files"][n]} for n in ORDER]}
    (firmware / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", newline="\n")

    with zipfile.ZipFile(OUT, "w", zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(SITE.rglob("*")):
            if path.is_file() and SITE / "tests" not in path.parents:
                archive.write(path, path.relative_to(SITE).as_posix())
        count = len(archive.namelist())
    print(f"{OUT.name}: {count} files, {OUT.stat().st_size} bytes, firmware {version} ({published})")


if __name__ == "__main__":
    check(len(sys.argv) == 2 and re.fullmatch(r"v\d+\.\d+\.\d+[-.\w]*", sys.argv[1]), "usage: pack_site.py vX.Y.Z")
    main(sys.argv[1])
