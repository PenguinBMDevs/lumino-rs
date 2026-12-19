#!/usr/bin/env python3
"""重复代码预算检查（CI 防复发）。

口径：把连续 k 行的归一化内容哈希成窗口，同一窗口在**不同位置**出现 ≥2 次即视为
重复；再向前后扩展成最大重复块。计分方式是 `块长 × (副本数 - 1)`——只统计"额外
副本"的行数，主副本不计，与人工 review 的直觉一致。归一化只做去空白、去行注释、
去行尾逗号，不改变语义。

预算只允许下调（ratchet）：当前值是基线，任何新增重复都会让 CI 变红。
- Rust：0.20% 基线 → 预算 0.25%
- WGSL：7.98% 基线 → 预算 9.0%（note / onion_note / infinite_grid 三对横竖
  变体已按「共享声明 + 变体入口」合并；剩余是 cull 主入口、arrangement_cull、
  miditrail 与 DSP 归约契约，不是本次目标）

用法：
    python scripts/dup_budget.py            # 检查，超预算退出码 1
    python scripts/dup_budget.py --verbose  # 额外打印重复最多的文件对
    python scripts/dup_budget.py --json     # 机器可读输出
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
from collections import defaultdict

# 只统计手写源码；不扫 target / .git / 生成物 / 会话缓存。
RUST_ROOTS = ("crates", "src", "tests", "examples")
WGSL_ROOTS = ("crates", "src")

# 预算（百分比）。只允许下调；上调必须在 PR 里写明理由。
# 基线（2026-12-14）：Rust 0.20% / WGSL 7.98%。
# WGSL 剩余重复是 cull 主入口、arrangement_cull、miditrail 与 DSP 契约
# （`mix.wgsl` / `mix_reduce.wgsl` 的归约顺序，禁止统一），不是音符横竖变体。
BUDGETS = {
    "rust": 0.25,
    "wgsl": 9.0,
}

# (窗口行数, 最小块行数, 同文件内视为重复的最小间隔)
PARAMS = {
    "rust": (8, 20, 150),
    "wgsl": (6, 10, 100),
}

SKIP_DIRS = {"target", ".git", ".codegraph", "node_modules", ".ai-context"}

TRIVIAL = {"", "{", "}", "};", ")", "(", "],", "[", ");", "];", "|"}


def normalize(line: str) -> str:
    """去掉行注释、空白与行尾逗号，得到用于比较的归一化行。"""
    code = line.split("//", 1)[0]
    code = re.sub(r"\s+", "", code)
    return code.rstrip(",")


def is_trivial(norm: str) -> bool:
    return norm in TRIVIAL or norm.startswith("#[")


def collect(root: str, extension: str, roots: tuple[str, ...]) -> dict[str, list[str]]:
    """返回 {相对路径: [归一化非平凡行]}。"""
    found: dict[str, list[str]] = {}
    for top_name in roots:
        top = os.path.join(root, top_name)
        if not os.path.isdir(top):
            continue
        for dirpath, dirnames, filenames in os.walk(top):
            dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
            for name in filenames:
                if not name.endswith(extension):
                    continue
                path = os.path.join(dirpath, name)
                rows: list[str] = []
                try:
                    with open(path, encoding="utf-8", errors="replace") as handle:
                        for line in handle:
                            norm = normalize(line)
                            if not is_trivial(norm):
                                rows.append(norm)
                except OSError:
                    continue
                if rows:
                    found[os.path.relpath(path, root).replace("\\", "/")] = rows
    return found


def window_hash(rows: list[str], start: int, window: int) -> str | None:
    if start < 0 or start + window > len(rows):
        return None
    chunk = "\n".join(rows[start : start + window])
    return hashlib.blake2b(chunk.encode(), digest_size=8).hexdigest()


def distinct_positions(positions: list[tuple[str, int]], min_gap: int):
    """同一文件内距离过近的窗口只算一次（避免滑动窗口自身重叠）。"""
    kept: list[tuple[str, int]] = []
    for path, start in positions:
        if any(
            path == other_path and abs(start - other_start) < min_gap
            for other_path, other_start in kept
        ):
            continue
        kept.append((path, start))
    return kept


def find_blocks(files: dict[str, list[str]], window: int, min_gap: int, min_block: int):
    """返回 (重复块列表, 额外副本行数)。块 = (块长, 副本位置)。"""
    buckets: dict[str, list[tuple[str, int]]] = defaultdict(list)
    for path, rows in files.items():
        for start in range(len(rows) - window + 1):
            digest = window_hash(rows, start, window)
            buckets[digest].append((path, start))

    seeds = []
    for digest, positions in buckets.items():
        if len(positions) < 2:
            continue
        kept = distinct_positions(positions, min_gap)
        if len(kept) < 2:
            continue
        seeds.append((digest, tuple(kept)))

    used: set[str] = set()
    blocks = []
    for digest, positions in seeds:
        if digest in used:
            continue
        length = window
        # 向后扩展：所有副本的下一个窗口哈希必须一致
        while True:
            probes = [
                window_hash(files[path], start + length - window + 1, window)
                for path, start in positions
            ]
            if probes[0] is None or any(probe != probes[0] for probe in probes):
                break
            length += 1
        # 向前扩展
        back = 0
        while True:
            probes = [window_hash(files[path], start - back - 1, window) for path, start in positions]
            if probes[0] is None or any(probe != probes[0] for probe in probes):
                break
            back += 1
            length += 1
        for path, start in positions:
            for offset in range(length - window + 1):
                used.add(window_hash(files[path], start - back + offset, window))
        if length >= min_block:
            blocks.append((length, len(positions), positions))

    extra_lines = sum(length * (count - 1) for length, count, _ in blocks)
    return blocks, extra_lines


def top_pairs(blocks) -> list[tuple[int, str, str]]:
    """把重复块折叠成 (累计块长, 文件A, 文件B)，供 --verbose 使用。"""
    pairs: dict[tuple[str, str], int] = defaultdict(int)
    for length, _, positions in blocks:
        paths = sorted({path for path, _ in positions})
        for i in range(len(paths)):
            for j in range(i + 1, len(paths)):
                pairs[(paths[i], paths[j])] += length
    return [
        (weight, left, right)
        for (left, right), weight in sorted(pairs.items(), key=lambda kv: -kv[1])[:10]
    ]


def run(root: str) -> dict:
    results = {}
    for language, (extension, roots) in {
        "rust": (".rs", RUST_ROOTS),
        "wgsl": (".wgsl", WGSL_ROOTS),
    }.items():
        window, min_block, min_gap = PARAMS[language]
        files = collect(root, extension, roots)
        blocks, extra_lines = find_blocks(files, window, min_gap, min_block)
        total = sum(len(rows) for rows in files.values())
        ratio = 100.0 * extra_lines / max(1, total)
        results[language] = {
            "files": len(files),
            "lines": total,
            "duplicated_lines": extra_lines,
            "ratio": round(ratio, 2),
            "budget": BUDGETS[language],
            "ok": ratio <= BUDGETS[language],
            "pairs": top_pairs(blocks),
        }
    return results


def main() -> int:
    parser = argparse.ArgumentParser(description="重复代码预算检查")
    parser.add_argument("--verbose", action="store_true", help="打印重复最多的文件对")
    parser.add_argument("--json", action="store_true", help="输出 JSON")
    parser.add_argument("--root", default=".", help="仓库根目录")
    args = parser.parse_args()

    results = run(args.root)
    if args.json:
        print(json.dumps(results, ensure_ascii=False, indent=2))
    else:
        print("重复代码预算")
        print("-" * 52)
        for language, item in results.items():
            flag = "OK" if item["ok"] else "OVER"
            print(
                f"{language:5} {item['duplicated_lines']:6d}/{item['lines']:7d} 行"
                f"  {item['ratio']:5.2f}%  ≤ {item['budget']:5.2f}%  {flag}"
            )
        if args.verbose:
            for language, item in results.items():
                if not item["pairs"]:
                    continue
                print(f"\n{language} 重复最多的文件对：")
                for weight, left, right in item["pairs"]:
                    print(f"  {weight:3d}  {left}  <->  {right}")

    return 0 if all(item["ok"] for item in results.values()) else 1


if __name__ == "__main__":
    sys.exit(main())
