import copy
import json
import sys
from pathlib import Path
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from validate_unit import validate

REPO = Path(__file__).resolve().parents[4]


class Tests(unittest.TestCase):
    def test_stack_frames(self):
        from stack_frames import frame_sizes, oversized_rust_frames
        text = '\n'.join([
            '400427f0 <ruzina_legacy_load_run>:',
            '400427f0:\taddi\tsp,sp,-256',
            '4004280c:\tlui\ta0,0x15',
            '4004280e:\taddi\ta0,a0,-928 # 14c60 <x>',
            '40042812:\tsub\tsp,sp,a0',
            '40042816:\taddi\tsp,sp,-4096',
            '40050000 <_ZN5small4poll17h0E>:',
            '40050000:\taddi\tsp,sp,-48',
            '40050002:\tret',
            '40050004:\taddi\tsp,sp,-99999',
            '40060000 <soc_regions>:',
            '40060000:\tlui\ta1,0xfffff',
            '40060004:\tsub\tsp,sp,a1',
            '40070000 <_ZN3big7inlined17h1E>:',
            '40070000:\tlui\tt0,0x8',
            '40070004:\tsub\tsp,sp,t0',
        ])
        self.assertEqual(frame_sizes(text), {'ruzina_legacy_load_run': 85344,
                                             '_ZN5small4poll17h0E': 48,
                                             '_ZN3big7inlined17h1E': 32768})
        self.assertEqual(oversized_rust_frames(text), {'ruzina_legacy_load_run': 85344,
                                                       '_ZN3big7inlined17h1E': 32768})

    def test_deepest_stack(self):
        from stack_frames import deepest_stack
        text = '\n'.join([
            '40000000 <root>:',
            '40000000:\taddi\tsp,sp,-100',
            '40000004:\tjal\t40000100 <small>',
            '40000008:\tauipc\tra,0x0',
            '4000000c:\tjalr\tra # 40000200 <deep>',
            '40000100 <small>:',
            '40000100:\taddi\tsp,sp,-10',
            '40000104:\tret',
            '40000200 <deep>:',
            '40000200:\taddi\tsp,sp,-1000',
            '40000204:\tjal\t40000200 <deep>',
            '40000208:\tj\t40000300 <leaf>',
            '40000300 <leaf>:',
            '40000300:\taddi\tsp,sp,-20',
            '40000304:\tret',
        ])
        self.assertEqual(deepest_stack(text, 'root'), (1120, ['root', 'deep', 'leaf']))
        self.assertEqual(deepest_stack(text, 'small'), (10, ['small']))

    def test_review_0d5e_resolved_long_tail_jump_reaches_the_media_task(self):
        from stack_frames import deepest_stack
        # The product ELF uses auipc + jr for the Rust entry wrapper.
        text = '\n'.join([
            '400640e2 <ruzina_legacy_load_run>:',
            '400640e2:\tauipc\tt1,0xfffe9',
            '400640e6:\tjr\t838(t1) # 4004d428 <sticks_run>',
            '4004d428 <sticks_run>:',
            '4004d428:\taddi\tsp,sp,-256',
            '4004d42a:\tret',
        ])
        self.assertEqual(deepest_stack(text, 'ruzina_legacy_load_run'),
                         (256, ['ruzina_legacy_load_run', 'sticks_run']))

    def test_unmeasured_stack_is_not_a_pass(self):
        from stack_frames import deepest_stack
        for jump in ('jr\tt1', 'jr\tra # 40000010 <unrelated>', 'ret'):
            text = f'40000000 <root>:\n40000000:\t{jump}\n40000010 <unrelated>:\n40000010:\taddi\tsp,sp,-32'
            with self.assertRaises(ValueError):
                deepest_stack(text, 'root')
        with self.assertRaises(ValueError):
            deepest_stack('', 'missing')

    def test_unit_record(self):
        path = REPO / 'docs/boards/readiness/jc1060-20261030-com3.json'
        unit = validate(path)
        for field, value in [('display', 'DISPLAY_ACCEPTANCE_OPEN'), ('link', '../missing.log')]:
            changed = copy.deepcopy(unit)
            if field == 'display':
                changed['recovery']['normal_factory_boot'] = value
            else:
                changed['missing'] = value
            # Patch only primary JSON read; evidence reads still access original files.
            original = Path.read_text
            with patch.object(Path, 'read_text', lambda p, *a, **k:
                              json.dumps(changed) if p == path else original(p, *a, **k)):
                with self.assertRaises(ValueError):
                    validate(path)


if __name__ == '__main__':
    unittest.main()
