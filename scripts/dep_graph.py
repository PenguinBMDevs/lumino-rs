#!/usr/bin/env python3
"""crate 间依赖图审计：复现 docs/2026-11-29-crate依赖审计.md 中的基线指标。

用法：
    python scripts/dep_graph.py            # 打印文本报告
    python scripts/dep_graph.py --json     # 输出 JSON（供 CI 或后续脚本消费）

只读取 `cargo metadata` 的结果，不修改任何文件；需要 `cargo` 在 PATH 中。
无用依赖检查仍由 `cargo machete` 负责（本脚本不重复实现引用扫描）。
"""

import collections
import json
import os
import re
import subprocess
import sys

# 分组按 manifest 路径推断，避免把 crate 名单写死在脚本里。
# 新增目录分组时只需在这里补一条前缀映射。
# 顺序敏感：更具体的前缀必须排在更宽的前缀之前（waterfall 属于 editor，但层不同）。
GROUP_PREFIXES = [
    ("crates/core", "core"),
    ("crates/audio", "audio"),
    # 贴图瀑布流渲染库：被 editor/gfx 与 tools/export 共用。
    # 它属于渲染基础设施，不是 editor 的 UI 层——否则 tools(1) → render(2)
    # 会被误报成"向上依赖"，而这是两个消费者对同一个库的平视关系。
    ("crates/editor/waterfall", "render"),
    ("crates/editor", "editor"),
    ("crates/network", "network"),
    ("crates/tools", "tools"),
    ("examples", "example"),
]

# 分组层次：数值越小越底层。用于报告"向上依赖"（反向边）。
GROUP_ORDER = {"core": 0, "audio": 1, "render": 1, "editor": 2, "network": 1, "tools": 1, "root": 3, "example": 3}


def run_metadata(with_deps: bool) -> dict:
    cmd = ["cargo", "metadata", "--format-version", "1"]
    if not with_deps:
        cmd.append("--no-deps")
    out = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", check=True)
    return json.loads(out.stdout)


def group_of(manifest_path: str, root: str) -> str:
    rel = os.path.relpath(manifest_path, root).replace(os.sep, "/")
    for prefix, name in GROUP_PREFIXES:
        if rel.startswith(prefix + "/"):
            return name
    return "root"


def classify(dep: dict) -> str:
    return dep.get("kind") or "normal"


def build_graph(meta: dict):
    root = meta["workspace_root"].replace(os.sep, "/")
    members = set(meta["workspace_members"])
    pkgs = {p["id"]: p for p in meta["packages"] if p["id"] in members}
    names = {p["name"] for p in pkgs.values()}

    graphs = {"normal": collections.defaultdict(set),
              "dev": collections.defaultdict(set),
              "build": collections.defaultdict(set),
              "optional": collections.defaultdict(set)}
    for p in pkgs.values():
        for dep in p["dependencies"]:
            if dep["name"] not in names:
                continue
            # 可选依赖默认不激活，单独统计；prod 图只算默认生效的边，
            # 否则 feature 门控的解耦在指标上等于没做。
            if dep.get("optional"):
                graphs["optional"][p["name"]].add(dep["name"])
            else:
                graphs[classify(dep)][p["name"]].add(dep["name"])

    return root, pkgs, names, graphs


def strongly_connected(nodes, graph):
    """Tarjan SCC（节点数很少，递归实现足够）。返回所有大小 > 1 的环。"""
    index, low, on_stack, stack, result = {}, {}, set(), [], []
    counter = [0]
    sys.setrecursionlimit(max(1000, len(nodes) * 4))

    def visit(v):
        index[v] = low[v] = counter[0]
        counter[0] += 1
        stack.append(v)
        on_stack.add(v)
        for w in graph.get(v, ()):
            if w not in index:
                visit(w)
                low[v] = min(low[v], low[w])
            elif w in on_stack:
                low[v] = min(low[v], index[w])
        if low[v] == index[v]:
            comp = []
            while True:
                w = stack.pop()
                on_stack.discard(w)
                comp.append(w)
                if w == v:
                    break
            if len(comp) > 1:
                result.append(sorted(comp))

    for v in nodes:
        if v not in index:
            visit(v)
    return result


def longest_chain(names, prod):
    memo = {}

    def depth(n, seen):
        if n in memo:
            return memo[n]
        if n in seen or not prod[n]:
            return (0, [n])
        best = max((depth(t, seen | {n}) for t in prod[n]), key=lambda x: x[0])
        memo[n] = (best[0] + 1, [n] + best[1])
        return memo[n]

    return max((depth(n, frozenset()) for n in names), key=lambda x: x[0])


def workspace_dep_usage(root: str, pkgs) -> tuple:
    """统计 [workspace.dependencies] 条目被多少个成员以 workspace = true 引用。"""
    root_toml = os.path.join(root, "Cargo.toml")
    text = open(root_toml, encoding="utf-8").read()
    block = re.search(r"^\s*\[workspace\.dependencies\](.*?)(?=^\s*\[|\Z)", text, re.S | re.M)
    if not block:
        return 0, []
    entries = []
    for line in block.group(1).splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        entries.append(line.split("=")[0].strip())

    usage = collections.Counter()
    for p in pkgs.values():
        manifest = open(p["manifest_path"], encoding="utf-8").read()
        for name in entries:
            pattern = rf"^\s*{re.escape(name)}\s*=\s*\{{[^}}]*workspace\s*=\s*true"
            if re.search(pattern, manifest, re.M):
                usage[name] += 1
    single = sorted(n for n in entries if usage[n] <= 1)
    return len(entries), single


def duplicate_versions(full: dict) -> tuple:
    versions = collections.defaultdict(set)
    for p in full["packages"]:
        versions[p["name"]].add(p["version"])
    dup = {k: sorted(v) for k, v in versions.items() if len(v) > 1}
    extra = sum(len(v) - 1 for v in dup.values())
    return len(full["packages"]), dup, extra


def main() -> int:
    as_json = "--json" in sys.argv
    meta = run_metadata(with_deps=False)
    full = run_metadata(with_deps=True)

    root, pkgs, names, graphs = build_graph(meta)
    prod = graphs["normal"]
    edges = sum(len(v) for v in prod.values())
    chain_len, chain = longest_chain(names, prod)

    fan_in = collections.Counter()
    for src, targets in prod.items():
        for t in targets:
            fan_in[t] += 1

    # 环检测覆盖全部边（含可选/开发/构建）：可选边一旦被同时开启同样成环。
    all_edges = collections.defaultdict(set)
    for g in graphs.values():
        for src, targets in g.items():
            all_edges[src] |= targets
    cycles = strongly_connected(names, all_edges)
    optional_edges = sum(len(v) for v in graphs["optional"].values())
    ws_total, ws_single = workspace_dep_usage(root, pkgs)
    pkg_total, dups, extra_copies = duplicate_versions(full)

    upward = []
    for src in names:
        for dst in prod[src]:
            if GROUP_ORDER[group_of(pkgs_name(pkgs, src), root)] < GROUP_ORDER[group_of(pkgs_name(pkgs, dst), root)]:
                upward.append((src, dst))

    if as_json:
        print(json.dumps({
            "members": len(names),
            "internal_edges": edges,
            "optional_edges": optional_edges,
            "avg_fan_out": round(edges / max(len(names), 1), 2),
            "longest_chain": {"length": chain_len + 1, "path": chain},
            "cycles": cycles,
            "upward_edges": upward,
            "workspace_dependencies": {"total": ws_total, "single_use": len(ws_single), "list": ws_single},
            "packages": pkg_total,
            "duplicate_names": len(dups),
            "extra_copies": extra_copies,
        }, ensure_ascii=True, indent=2))
        return 0

    print("== crate 依赖图审计 ==")
    print(f"成员 crate          : {len(names)}")
    print(f"内部 prod 依赖边    : {edges}（平均 fan-out {edges / max(len(names), 1):.2f}）")
    print(f"可选（feature 门控）: {optional_edges} 条，默认不计入 prod 图")
    print(f"最长依赖链          : {chain_len + 1} 个 crate")
    print(f"                      {' -> '.join(chain)}")

    print("\n== 环检测（Tarjan SCC，含可选/开发/构建边） ==")
    print(f"  {'、'.join('、'.join(c) for c in cycles) if cycles else '无'}")

    print("\n== 向上依赖（分组层次 core < audio < editor < app） ==")
    if upward:
        for src, dst in sorted(upward):
            print(f"  {src:28} -> {dst}")
    else:
        print("  无")

    print("\n== 依赖分布（fan-in / fan-out） ==")
    print(f"  {'crate':30}{'out':>5}{'in':>5}")
    for n in sorted(names, key=lambda x: (-len(prod[x]), -fan_in[x])):
        print(f"  {n:30}{len(prod[n]):>5}{fan_in[n]:>5}")

    print("\n== workspace.dependencies ==")
    print(f"  条目总数          : {ws_total}")
    print(f"  仅 1 个 crate 使用: {len(ws_single)}")
    if ws_single:
        print(f"  {'、'.join(ws_single)}")

    print("\n== 外部多版本 crate ==")
    print(f"  包总数            : {pkg_total}")
    print(f"  多版本名字        : {len(dups)}（额外副本 {extra_copies} 份）")
    print("  提示：无用依赖交给 `cargo machete`，本脚本不重复实现。")
    return 0


def pkgs_name(pkgs: dict, name: str) -> str:
    for p in pkgs.values():
        if p["name"] == name:
            return p["manifest_path"]
    raise KeyError(name)


if __name__ == "__main__":
    raise SystemExit(main())
