#!/usr/bin/env python3
"""DEBT-10 债务度量：文件 / 函数尺寸、god object、功能分散度。

口径与 `docs/2026-11-26-DEBT-10-结构减法与尺寸治理.md` 一致：

- 行数按 `\\n` 计数 + 1，排除 `docs/`、`target/`、`.git/`、`.ai-context/`；
- 函数按 `fn ` 起始、花括号配平结束，剔除 `#[cfg(test)]` 之外的误报；
- 输出 Markdown 或 JSON，供评审 / CI 直接引用。

用法：
    python scripts/debt_metrics.py                 # Markdown 摘要
    python scripts/debt_metrics.py --json          # JSON（供 diff）
    python scripts/debt_metrics.py --baseline FILE # 与上次 JSON 对比
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

SKIP_DIRS = {"docs", "target", ".git", ".ai-context", "node_modules"}
FILE_LIMIT = 600
TEST_FILE_LIMIT = 800
FUNCTION_LIMIT = 100
MODULE_LINE_LIMIT = 4_000
MODULE_FILE_LIMIT = 20
TEST_SUPPORT_MODULES = {"test_harness.rs", "test_support.rs", "test_utils.rs"}

GOD_OBJECT_RE = re.compile(
    r"^\s*impl(?:<[^>]*>)?\s+([A-Z][A-Za-z0-9_]*)(?:<[^>]*>)?\b.*\{", re.MULTILINE
)
FN_METHOD_RE = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:default\s+)?(?:const\s+)?(?:async\s+)?"
    r"(?:unsafe\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+[A-Za-z0-9_]+\s*[(<]"
)
STRUCT_RE = re.compile(r"^pub(?:\([^)]*\))?\s+struct\s+([A-Z][A-Za-z0-9_]*)\s*\{", re.MULTILINE)
FN_RE = re.compile(
    r"^(?P<indent>\s*)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?P<name>[A-Za-z0-9_]+)"
)


def rust_files(root: Path):
    for path in root.rglob("*.rs"):
        if any(part in SKIP_DIRS for part in path.parts):
            continue
        yield path


def count_lines(path: Path) -> int:
    data = path.read_bytes()
    return data.count(b"\n") + 1


def is_test_file(path: Path, text: str) -> bool:
    """按路径与文件名判定测试文件，废弃宽口径的 `"test" in name`。

    判定规则：

    1. 路径任一段为 `tests`（同时覆盖 `tests/foo.rs` 与
       `crates/x/tests/foo.rs`）；
    2. basename 为 `tests.rs`，或以 `tests_` 开头、以 `_tests.rs` 结尾，
       或包含 `_tests_`（覆盖 `ops_tests_gpu.rs` 这类 `#[path]` 测试模块）；
    3. basename 为测试支撑模块 `test_harness.rs` / `test_support.rs` /
       `test_utils.rs`。

    其余一律按生产代码处理。特别注意 `hit_test.rs`（生产命中测试）与
    `test_mode.rs`（生产运行时测试模式）不是测试文件——旧口径会把它们
    错判成测试，导致生产行数被低估。

    不用 `#[cfg(test)]` 判定整文件：大量生产文件底部挂着
    `#[cfg(test)] mod tests;`。内联测试模块由 `inline_test_line_set`
    按行剔除，与整文件判定互不干扰。
    """
    del text  # 保留参数，调用方语义不变
    name = path.name
    posix = path.as_posix()
    if "tests" in path.parts or "/tests/" in posix:
        return True
    if (
        name == "tests.rs"
        or name.startswith("tests_")
        or name.endswith("_tests.rs")
        or "_tests_" in name
    ):
        return True
    return name in TEST_SUPPORT_MODULES


def strip_rust_noise(text: str) -> str:
    """把注释、字符串与字符字面量替换成空格，保留换行与代码花括号。

    目的：后面对花括号配平时，字符串里的 `{{` / `}}`（`format!`、`write!`、
    WGSL 片段）和注释里的花括号不能参与计数，否则会一路配到文件尾。
    换行原样保留，因此替换后的行号与原文件一一对应。
    """
    out = []
    i = 0
    n = len(text)
    while i < n:
        # 行注释
        if text.startswith("//", i):
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
            continue
        # 块注释（Rust 允许嵌套）
        if text.startswith("/*", i):
            depth = 1
            out.append("  ")
            i += 2
            while i < n and depth > 0:
                if text.startswith("/*", i):
                    depth += 1
                    out.append("  ")
                    i += 2
                elif text.startswith("*/", i):
                    depth -= 1
                    out.append("  ")
                    i += 2
                else:
                    out.append("\n" if text[i] == "\n" else " ")
                    i += 1
            continue
        # 原始字符串 r"…" / r#"…"# / br#"…"#
        raw = re.match(r'(?:br|rb|r)(#*)"', text[i:])
        if raw and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            closer = '"' + raw.group(1)
            end = text.find(closer, i + raw.end())
            end = n if end == -1 else end + len(closer)
            for k in range(i, end):
                out.append("\n" if text[k] == "\n" else " ")
            i = end
            continue
        # 普通字符串
        if text[i] == '"':
            out.append(" ")
            i += 1
            while i < n:
                if text[i] == "\\" and i + 1 < n:
                    out.append("\n" if text[i] == "\n" else " ")
                    out.append("\n" if text[i + 1] == "\n" else " ")
                    i += 2
                    continue
                if text[i] == '"':
                    out.append(" ")
                    i += 1
                    break
                out.append("\n" if text[i] == "\n" else " ")
                i += 1
            continue
        # 字符字面量（`'{'`）与生命周期（`'a`）区分：前者三段闭合
        if text[i] == "'" and i + 2 < n and text[i + 2] == "'":
            out.append("   ")
            i += 3
            continue
        # 转义字符字面量 `'\n'`
        if text[i] == "'" and i + 1 < n and text[i + 1] == "\\":
            end = i + 2
            while end < n and text[end] != "'":
                end += 1
            if end < n:
                out.extend(" " * (end - i + 1))
                i = end + 1
                continue
        out.append(text[i])
        i += 1
    return "".join(out)


def inline_test_line_set(text: str) -> set:
    """返回被内联 `#[cfg(test)]` 模块覆盖的 1-based 行号集合。

    `is_test_file` 只按路径判定整文件；本函数补上「生产文件底部挂着
    `#[cfg(test)] mod tests { … }`」这一半——否则测试行会被算进生产行数。
    """
    lines = strip_rust_noise(text).split("\n")
    covered = set()
    i = 0
    while i < len(lines):
        if not re.match(r"^\s*#\[cfg\(\s*test\s*\)\]", lines[i]):
            i += 1
            continue
        # 跳过紧跟在属性后面的其它属性，定位真正的声明行。
        decl = i + 1
        while decl < len(lines) and lines[decl].lstrip().startswith("#["):
            decl += 1
        # `#[cfg(test)] mod tests;` 是**外部测试文件声明**（无块），
        # 交给 `is_test_file` 按路径判定即可；若不在这里短路，配平会一路
        # 找到后面第一个生产函数的花括号，把生产代码误判成测试。
        if decl < len(lines) and re.match(
            r"^\s*(pub\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*;", lines[decl]
        ):
            i = decl + 1
            continue
        depth = 0
        started = False
        j = i
        while j < len(lines):
            if "{" in lines[j]:
                started = True
            depth += lines[j].count("{") - lines[j].count("}")
            if started and depth <= 0:
                break
            j += 1
        if started and j < len(lines):
            covered.update(range(i + 1, j + 2))
            i = j + 1
        else:
            i += 1
    return covered


def production_line_count(path: Path, text: str) -> int:
    """生产行数 = 总行数 − 内联测试模块行数。整文件测试返回 0。"""
    if is_test_file(path, text):
        return 0
    return count_lines(path) - len(inline_test_line_set(text))



def scan_functions(text: str):
    """返回 (函数名, 起始行, 行数)。花括号配平，跳过字符串。"""
    lines = text.split("\n")
    results = []
    i = 0
    while i < len(lines):
        m = FN_RE.match(lines[i])
        if not m:
            i += 1
            continue
        start = i
        depth = 0
        started = False
        in_str = False
        j = i
        while j < len(lines):
            k = 0
            line = lines[j]
            while k < len(line):
                ch = line[k]
                if in_str:
                    if ch == "\\":
                        k += 2
                        continue
                    if ch == '"':
                        in_str = False
                else:
                    if ch == '"':
                        in_str = True
                    elif ch == "{":
                        depth += 1
                        started = True
                    elif ch == "}":
                        depth -= 1
                k += 1
            if started and depth <= 0:
                break
            j += 1
        if started and j < len(lines):
            results.append((m.group("name"), start + 1, j - start + 1))
            i = j + 1
        else:
            i += 1
    return results


def impl_method_counts(text: str):
    """统计 `impl Type {` 块内的方法数：按花括号配平切块。

    `FN_METHOD_RE` 覆盖 `pub(super)` / `pub(in …)` / `async` / `const` / `unsafe` /
    `extern "C"` 等修饰——只认 `fn ` / `pub fn ` / `pub(crate) fn ` 会漏掉
    `Editor` 约 100 个方法，按类型名聚合会误报「方法数下降」。
    """
    counts = {}
    lines = text.split("\n")
    i = 0
    while i < len(lines):
        m = GOD_OBJECT_RE.match(lines[i])
        if not m:
            i += 1
            continue
        name = m.group(1)
        depth = lines[i].count("{") - lines[i].count("}")
        j = i + 1
        methods = 0
        while j < len(lines) and depth > 0:
            if FN_METHOD_RE.match(lines[j]):
                methods += 1
            depth += lines[j].count("{") - lines[j].count("}")
            j += 1
        counts[name] = counts.get(name, 0) + methods
        i = j
    return counts


def struct_field_counts(text: str):
    counts = {}
    for m in STRUCT_RE.finditer(text):
        name = m.group(1)
        tail = text[m.end() :]
        depth = 1
        fields = 0
        for line in tail.split("\n"):
            stripped = line.strip()
            if depth == 1 and stripped and not stripped.startswith(("//", "#", "}")):
                if re.match(r"^(pub(?:\([^)]*\))?\s+)?[A-Za-z_][A-Za-z0-9_]*\s*:", stripped):
                    fields += 1
            depth += line.count("{") - line.count("}")
            if depth <= 0:
                break
        counts[name] = max(counts.get(name, 0), fields)
    return counts


def collect(root: Path, feature_keywords):
    files = []
    funcs = []
    impl_methods = {}
    struct_fields = {}
    feature_files = {key: 0 for key in feature_keywords}
    feature_lines = {key: 0 for key in feature_keywords}

    for path in rust_files(root):
        rel = path.relative_to(root).as_posix()
        text = path.read_text(encoding="utf-8", errors="replace")
        lines = count_lines(path)
        test = is_test_file(path, text)
        covered = inline_test_line_set(text)
        prod_lines = 0 if test else lines - len(covered)
        files.append(
            {
                "path": rel,
                "lines": lines,
                "production_lines": prod_lines,
                "test": test,
            }
        )

        funcs.extend(
            {
                "path": rel,
                "name": name,
                "line": line,
                "lines": size,
                "test": test or line in covered,
            }
            for name, line, size in scan_functions(text)
        )

        for name, n in impl_method_counts(text).items():
            impl_methods[name] = impl_methods.get(name, 0) + n
        for name, n in struct_field_counts(text).items():
            struct_fields[name] = max(struct_fields.get(name, 0), n)

        for key in feature_keywords:
            if key in text:
                feature_files[key] += 1
                feature_lines[key] += lines

    return {
        "files": files,
        "functions": funcs,
        "impl_methods": impl_methods,
        "struct_fields": struct_fields,
        "feature_files": feature_files,
        "feature_lines": feature_lines,
    }


def aggregate_module_budget(files):
    """按 `src` 的一级子目录递归聚合行数与文件数，返回全部模块。

    模块名形如 `crates/editor/ui/src/root` 或 `src/runner`。嵌套更深的文件
    归并到其所在的一级子目录，因此天然实现递归聚合。`src` 后紧跟文件名
    的说明该文件直接位于 src 根下（如 `src/lib.rs`），不构成模块聚合单元。
    """
    aggregated = {}
    for file_info in files:
        parts = file_info["path"].split("/")
        src_positions = [index for index, part in enumerate(parts) if part == "src"]
        if not src_positions:
            continue
        src_index = src_positions[-1]
        if src_index + 1 >= len(parts) - 1:
            continue
        module = "/".join(parts[: src_index + 2])
        entry = aggregated.setdefault(module, {"module": module, "lines": 0, "files": 0})
        entry["lines"] += file_info["lines"]
        entry["files"] += 1
    return sorted(aggregated.values(), key=lambda item: (-item["lines"], item["module"]))


def over_budget_modules(modules):
    """筛出行数超过 4,000 或文件数超过 20 的模块，供重构 diff 使用。"""
    return [
        item
        for item in modules
        if item["lines"] > MODULE_LINE_LIMIT or item["files"] > MODULE_FILE_LIMIT
    ]


def summary(data):
    files = data["files"]
    funcs = data["functions"]
    prod = [f for f in files if not f["test"]]
    tests = [f for f in files if f["test"]]
    lines_total = sum(f["lines"] for f in files)
    production_lines_total = sum(f["production_lines"] for f in files)
    # 测试行数含整文件测试与生产文件底部的内联 `#[cfg(test)]` 模块，
    # 保证 production_lines_total + test_lines_total == lines_total。
    test_lines_total = lines_total - production_lines_total
    return {
        "files_total": len(files),
        "lines_total": lines_total,
        "production_lines_total": production_lines_total,
        "test_lines_total": test_lines_total,
        "test_ratio": round(test_lines_total / lines_total, 4) if lines_total else 0.0,
        "module_budget": over_budget_modules(aggregate_module_budget(files)),
        "feature_files": data["feature_files"],
        "feature_lines": data["feature_lines"],
        "files_over_600": sorted(
            [f for f in files if f["lines"] > FILE_LIMIT], key=lambda f: -f["lines"]
        ),
        "test_files_over_800": sorted(
            [f for f in tests if f["lines"] > TEST_FILE_LIMIT], key=lambda f: -f["lines"]
        ),
        "production_files_over_600": len(
            [f for f in prod if f["production_lines"] > FILE_LIMIT]
        ),
        "production_files_over_600_list": sorted(
            [f for f in prod if f["production_lines"] > FILE_LIMIT],
            key=lambda f: -f["production_lines"],
        ),
        "functions_over_100": sorted(
            [f for f in funcs if f["lines"] > FUNCTION_LIMIT and not f["test"]],
            key=lambda f: -f["lines"],
        ),
        "functions_over_200": sorted(
            [f for f in funcs if f["lines"] > 200 and not f["test"]],
            key=lambda f: -f["lines"],
        ),
        "test_functions_over_100": len(
            [f for f in funcs if f["lines"] > FUNCTION_LIMIT and f["test"]]
        ),
        "god_objects": sorted(data["impl_methods"].items(), key=lambda kv: -kv[1])[:20],
        "wide_structs": sorted(data["struct_fields"].items(), key=lambda kv: -kv[1])[:20],
    }


def render_markdown(s):
    out = []
    out.append("# DEBT-10 债务度量\n")
    out.append(f"- `.rs` 文件：{s['files_total']}，总行数：{s['lines_total']:,}")
    out.append(f"- 生产 `>{FILE_LIMIT}` 行文件：{s['production_files_over_600']}")
    out.append(f"- `>200` 行函数：{len(s['functions_over_200'])}；`>100` 行函数：{len(s['functions_over_100'])}")
    out.append("\n## 生产 `>600` 行文件\n")
    for f in s["production_files_over_600_list"]:
        note = (
            f"（总 {f['lines']}，含内联测试 {f['lines'] - f['production_lines']} 行）"
            if f["lines"] != f["production_lines"]
            else ""
        )
        out.append(f"- {f['production_lines']:>5}  `{f['path']}`{note}")
    out.append("\n## 测试 `>800` 行文件\n")
    for f in s["test_files_over_800"]:
        out.append(f"- {f['lines']:>5}  `{f['path']}`")
    out.append("\n## `>200` 行函数\n")
    for f in s["functions_over_200"]:
        out.append(f"- {f['lines']:>5}  `{f['name']}` @ `{f['path']}:{f['line']}`")
    out.append("\n## God object（impl 方法数 Top 20）\n")
    for name, n in s["god_objects"]:
        out.append(f"- `{name}`：{n} 个方法")
    out.append("\n## 宽 struct（字段数 Top 20）\n")
    for name, n in s["wide_structs"]:
        out.append(f"- `{name}`：{n} 个字段")
    return "\n".join(out)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default=".")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--baseline", help="上次 JSON 输出，用于差值")
    args = parser.parse_args()

    root = Path(args.root).resolve()
    data = collect(
        root,
        [
            "video_export",
            "chrome",
            "settings",
            "shape_ops",
            "toolbar",
            "collaboration",
            "right_sidebar",
            "shape_drawer",
        ],
    )
    s = summary(data)

    if args.json:
        print(json.dumps(s, ensure_ascii=False, indent=2))
        return 0

    text = render_markdown(s)
    if args.baseline:
        prev = json.loads(Path(args.baseline).read_text(encoding="utf-8"))
        text += "\n\n## 与基线差值\n"
        text += f"- 文件数：{s['files_total'] - prev['files_total']:+d}\n"
        text += f"- 总行数：{s['lines_total'] - prev['lines_total']:+d}\n"
        text += (
            f"- 生产 `>600` 文件："
            f"{s['production_files_over_600'] - prev['production_files_over_600']:+d}\n"
        )
        text += (
            f"- `>200` 行函数："
            f"{len(s['functions_over_200']) - len(prev['functions_over_200']):+d}\n"
        )
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
