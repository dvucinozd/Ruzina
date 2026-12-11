"""full_screens.py draws Rust's parts where slint_ui.rs draws them."""
import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import full_screens as fs  # noqa: E402


def black_page(path):
    path.write_bytes(f"P6\n{fs.W} {fs.H}\n255\n".encode() + bytes(fs.W * fs.H * 3))


class FullScreensTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.decks = fs.demo_decks()

    def test_overview_has_lanes_phase_meters_and_overviews(self):
        with tempfile.TemporaryDirectory() as folder:
            page = Path(folder) / "overview.ppm"
            black_page(page)
            frame = fs.Frame.read_ppm(page)
        fs.compose(frame, "overview", self.decks)
        for x0, y0 in fs.LANES:
            self.assertEqual(frame.get(x0 + fs.PX, y0 + 100), fs.PLAYHEAD)
        self.assertEqual(frame.get(fs.PHASE[0] + fs.PX, fs.PHASE[1] + 5), fs.PHASE_PLAYHEAD)
        # Deck 1's meter has eight segments lit: the bottom one is green, the top one off.
        x, y, _, height = fs.METERS[0]
        self.assertEqual(frame.get(x, y + height - 4), fs.METER_GREEN)
        self.assertEqual(frame.get(x, y + 2), fs.METER_OFF)
        # The overview's playhead column, at 83 s of 379 s.
        x, y, width, _ = fs.MINIS[0]
        column = 83_000 * (width - 1) // 379_000
        self.assertEqual(frame.get(x + column, y + 40), fs.PLAYHEAD)
        # Deck 1 plays in its loop: the lane is shaded or drawn left of the playhead.
        self.assertNotEqual(frame.get(fs.LANES[0][0] + fs.PX - 20, fs.LANES[0][1] + 2), fs.BACKGROUND)

    def test_other_pages_get_only_the_covered_overviews(self):
        frame = fs.Frame(bytes(fs.W * fs.H * 3))
        fs.compose(frame, "library", self.decks)
        x, y, width, _ = fs.MINIS_COVERED[1]
        column = 185_000 * (width - 1) // 346_000
        self.assertEqual(frame.get(x + column, y + 20), fs.PLAYHEAD)
        self.assertEqual(frame.get(fs.LANES[0][0] + fs.PX, fs.LANES[0][1] + 100), fs.BACKGROUND)

    def test_colours_go_through_rgb565(self):
        self.assertEqual(fs.c565(0x39FF14), (0x39, 0xFF, 0x10))
        self.assertEqual(fs.c565(0xFFFFFF), (0xFF, 0xFF, 0xFF))

    def test_ppm_output_without_pillow(self):
        with tempfile.TemporaryDirectory() as folder:
            pages, out = Path(folder) / "pages", Path(folder) / "out"
            pages.mkdir()
            for page in fs.PAGES:
                black_page(pages / f"{page}.ppm")
            with contextlib.redirect_stdout(io.StringIO()):
                fs.main([str(pages), str(out), "--ppm"])
            self.assertEqual(sorted(p.name for p in out.iterdir()),
                             sorted(f"{name}.ppm" for name in fs.PAGES.values()))


if __name__ == "__main__":
    unittest.main()
