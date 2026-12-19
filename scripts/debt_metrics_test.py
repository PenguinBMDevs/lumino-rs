#!/usr/bin/env python3
"""`scripts/debt_metrics.py` 度量口径的单元测试，仅依赖标准库 unittest。"""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

try:
    from scripts.debt_metrics import aggregate_module_budget, count_lines, is_test_file
except ModuleNotFoundError:  # 直接 `python scripts/debt_metrics_test.py` 时补上仓库根路径
    sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
    from scripts.debt_metrics import aggregate_module_budget, count_lines, is_test_file


class IsTestFileTest(unittest.TestCase):
    """验证测试文件判定：宽口径 `"test" in name` 已废弃。"""

    def test_hit_test_rs_is_production(self):
        # `hit_test.rs` 是生产命中测试；`test_mode.rs` 是生产运行时测试模式
        self.assertFalse(is_test_file(Path("hit_test.rs"), ""))
        self.assertFalse(is_test_file(Path("test_mode.rs"), ""))

    def test_tests_rs_is_test(self):
        self.assertTrue(is_test_file(Path("tests.rs"), ""))

    def test_foo_tests_rs_is_test(self):
        self.assertTrue(is_test_file(Path("foo_tests.rs"), ""))

    def test_tests_foo_rs_is_test(self):
        self.assertTrue(is_test_file(Path("tests_foo.rs"), ""))

    def test_tests_dir_foo_rs_is_test(self):
        self.assertTrue(is_test_file(Path("tests/foo.rs"), ""))

    def test_test_harness_rs_is_test(self):
        self.assertTrue(is_test_file(Path("test_harness.rs"), ""))

    def test_ops_tests_gpu_rs_is_test(self):
        # `#[cfg(test)] #[path = "ops_tests_gpu.rs"]` 形式的内联测试模块
        self.assertTrue(is_test_file(Path("ops_tests_gpu.rs"), ""))


class ModuleBudgetTest(unittest.TestCase):
    """验证按 `src` 一级子目录的递归聚合。"""

    def test_two_level_path_aggregates_to_first_level_module(self):
        with tempfile.TemporaryDirectory() as temp_dir:
            root = Path(temp_dir)
            nested = root / "src" / "a"
            nested.mkdir(parents=True)
            target = nested / "b.rs"
            target.write_text("fn main() {}\n", encoding="utf-8")
            file_info = {
                "path": target.relative_to(root).as_posix(),
                "lines": count_lines(target),
            }
            modules = aggregate_module_budget([file_info])

        self.assertEqual(len(modules), 1)
        self.assertEqual(modules[0]["module"], "src/a")
        self.assertEqual(modules[0]["lines"], file_info["lines"])
        self.assertEqual(modules[0]["files"], 1)


if __name__ == "__main__":
    unittest.main()
