# `too_many_lines` 清理记录（2026-12-04）

> 目标：把 `cargo clippy --workspace --all-targets -- -W clippy::too_many_lines`
> 的 37 条告警清到 0。
> 原则：**不加 `#[allow]` / `#[expect]`、不改 lint 级别、不做行为变更**；
> 只按阶段提取 helper，保持测试名、断言、阈值、sleep/轮询参数、ignored 状态不变。
> DSP 只读区（`trim_voice_pool_for_block`）在用户明确批准后单独拆分，见文末。

## 结果

```text
清理前：37 条 too_many_lines
清理后： 0 条
已清理：37 条（36 条普通拆分 + 1 条 level A 经批准拆分）
```

**没有新增任何 `#[allow(clippy::too_many_lines)]`。**
最后一条是 AGENTS.md §1 的 DSP 只读文件，按 §4 流程批准后完成，见文末
“最后一条：DSP 只读区（已批准并完成）”。

## 按 crate 的清理清单

### `ui`（7 条）

| 函数 | 前 | 拆分方式 |
|---|---:|---|
| `tool_panel_actions_map_to_production_messages` | 105 | item / drag / close / extra / text 五段 helper |
| `counter_and_data_curve_actions_map_to_messages` | 106 | counter / data-curve / invalid 三段 helper |
| `file_menu_recent_submenu_tracks_recent_files` | 108 | `recent_files_config()` + 测试主体 |
| `test_loop_wrapping_full_pipeline_position_verification` | 109 | 三种 auto-scroll 模式各一个 helper |
| `ui_page_reflects_settings_and_maps_actions` | 138 | `assert_ui_page_fields()` + action 段 |
| `audio_page_reflects_backend_and_maps_actions` | 142 | xsynth / lgs / maestro / system / actions 五段 helper |
| `run_manual_test` | 143 | `monitor_messages()` + `print_and_verify_report()` |

### `ui-egui`（4 条）

| 函数 | 前 | 拆分方式 |
|---|---:|---|
| `editing_palette_about_rows_dispatch` | 103 | `editing_palette_page()` fixture |
| `rich_model` | 114 | `cell()` + `counter_section()` + `data_curve_section()` |
| `model`（shape drawer） | 120 | `buttons()` 统一四个动作向量 |
| `bands_match_legacy_geometry` | 171 | chrome / sidebar / canvas 三段断言 helper |

### `core`（4 条）

| 函数 | 前 | 拆分方式 |
|---|---:|---|
| `lookup_legacy_1` | 151 | 拆 `lookup_legacy_1a/1b`，dispatcher 保序 |
| `lookup_legacy_2` | 131 | 同上 |
| `lookup_legacy_3` | 134 | 同上 |
| `test_op_stage_classification` | 132 | 前半 / 后半两段断言 helper |

### `project` / `export`（4 条）

| 函数 | 前 | 拆分方式 |
|---|---:|---|
| `test_blank_track_preserved_roundtrip` | 101 | `blank_track_document()` fixture |
| `render_test::main` | 153 | `analyze_midi()` + `render_config()` |
| `build_full_coverage_midi` | 120 | `ev` / `midi` / `meta` + track0/track1 builder |
| `build_export_data` | 146 | `build_track()`（PC/CC/PB 收集保持在主函数） |

### `gfx`（10 条）

| 函数 | 前 | 拆分方式 |
|---|---:|---|
| `test_driven_from_compact_matches_upload_path` | 110 | `CompactPath` 两阶段 + readback/compare |
| `test_active_kernel_matches_cpu_loop` | 110 | scene / pipeline / readback |
| `test_render_from_instances_matches_manual_convert` | 118 | uniform / instances / manual convert / render |
| `test_wgpu_basic_red_triangle` | 119 | target / pipeline / render / count |
| `test_export_preview_png` | 126 | uniform / notes / render / write |
| `measure_frame_paths` | 129 | slot / encode helper |
| `measure` | 130 | 共享 `BenchTargets`（新增 `perf/helpers.rs`）|
| `test_gpu_renders_preview_png` | 154 | palette / keyboard / channel rows / grid / write |
| `test_preview_keyboard_legacy_vs_driven` | 198 | `PreviewSession` + `ExportPreview` + diff |
| `test_miditrail_instances_bench` | 221 | inputs / warm-up / packed entries / iterations |

### 根协作测试 + `cpu-onion`（7 条）

| 函数 | 前 | 拆分方式 |
|---|---:|---|
| `test_collab_id_sync_local` | 184 | endpoint / host / join / sync / batch / identity checks |
| `test_mouse_cursor_sync_internal` | 253 | session / wait / a→b / b→a checks |
| `test_note_batch_sync_internal` | 138 | session / batch / check |
| `test_mouse_movement_sync_internal` | 136 | session / movement / check |
| `test_collaboration_full` | 169 | header / host / join / mouse step / note step |
| `zoom_bench_real_midi` | 174 | fixture / render loop / reports |
| `perf_1080p_cpu_onion` | 144 | fixture / full-hot-region groups / reports / index curve |

## 验证证据

```bash
cargo fmt --all -- --check
# 通过

cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines
# 通过（其余 lint 严格；只有两条既有 Cargo unused-dependency 提示）

cargo clippy --workspace --all-targets -- -W clippy::too_many_lines
# 0 条

cargo nextest run -p lumino-core --no-fail-fast
# 306 passed

cargo nextest run -p lumino-project test_blank_track_preserved_roundtrip
# 1 passed

cargo nextest run -p lumino-ui --no-fail-fast
# 915 passed / 3 skipped

cargo nextest run -p lumino-ui-egui --no-fail-fast
# 435 passed

cargo nextest run -p lumino-export --no-fail-fast
# 109 passed / 4 skipped

cargo nextest run -p lumino-gfx --no-fail-fast
# 311 passed / 5 skipped（含 GPU baseline / cpu-gpu parity）

cargo nextest run -p lumino-cpu-onion --no-fail-fast
# 85 passed / 2 skipped

cargo nextest run -p lumino-gpu-synth --no-fail-fast
# 122 passed

cargo nextest run -p lumino-midi-io --no-fail-fast
# 103 passed / 1 skipped
```

**未运行的测试**：根目录协作集成测试（`tests/collaboration_*`、`tests/collab_id_sync_local.rs`）
默认 `#[ignore]` 且需要本地 `lumino-server-rs`；`cpu-onion` 的性能基准是
`#[ignore]` / release 专用。它们已由 `cargo clippy --workspace --all-targets` 编译通过，
行为等价性由 helper 提取的逐段搬移保证，但未在本机跑网络/性能断言。

## 最后一条：DSP 只读区（已批准并完成）

### 审批与独立评审

- 2026-12-04 用户明确指示：“先开一个 rust-code-engineer 评估一下这个部分的更改是否合理，
  然后根据评估修改这个部分。”
- 独立评审代理（只读，不运行 cargo / git）结论 **ADJUST**：逐语句搬移技术等价，
  但要求先固定 guard 归属、命名、注释位置与验证缺口。实际采纳的 6 项调整：
  1. `fade_len` 保留父函数原位置无条件计算；helper 3/4 各自保留
     `if self.config.max_voices != 0`；父函数不再包条件。
  2. `trim_per_key_voices` 改名 `trim_keys_over_threshold`，避开与
     `trim_key_voices` / `trim_port_key_voices` 的层级混淆。
  3. 全局上限与上传兜底的 rationale 注释随代码搬进 helper。
  4. 禁止顺手优化：`HashMap` 顺序、`freed` / `fade_count` 口径、
     `sort_by_key` 稳定性、cap 内不 `retain`、`alive` 与 `voices.len()` 的区别、
     `damper_pending`、病态分支 `idx` 构建位置全部原样保留。
  5. 审批与文档更新落档。
  6. 补每键裁剪的自动 oracle，不能拿 `max_voices_per_key = 0` 的旧 golden
     冒充覆盖。

### 拆分结构

| 方法 | 职责 | clippy 行数（估） |
|---|---|---:|
| `trim_voice_pool_for_block` | 块级骨架：预算清零、独占互斥、顺序调用四个阶段 | ~12 |
| `trim_keys_over_threshold` | 每 `(port, key)` 分桶、阈值筛选、委托 `trim_port_key_voices` | ~25 |
| `rebuild_active_note_counts` | 精确重建 `active_notes` | ~9 |
| `apply_global_voice_cap` | 全局 `max_voices` 上限裁剪（含硬杀逃生） | ~49 |
| `enforce_upload_capacity` | 物理池上传容量兜底（含病态分支） | ~42 |

文件 381 → 416 行，仍远低于 600 硬限。`trim.rs` **仍然是 AGENTS §1 的 level A
只读区**，本次是单次书面批准，不构成后续改动的通用授权。

### 结构等价证据

- 从 `git show HEAD:.../trim.rs` 提取原函数 37–249 行，与新父函数 + 四个 helper
  去掉空行/纯注释行后比较**代码行多重集**：
  - `only_old`：空；
  - `only_new`：恰好 4 个阶段调用、4 个 `fn` 签名、4 个收尾 `}`。
- 没有任何语句被重写、重排或“顺手修复”。

### 新增 oracle（level C，非只读区）

- `crates/audio/gpu-synth/examples/hash_render.rs` 新增
  `--max-voices-per-key N`（默认 0，保持历史口径），用于覆盖每键裁剪阶段。
- 单 `(port, key)` 风暴夹具在临时目录生成（64 个重叠 note-on / key 60），
  `HashMap` 只有一个桶，跨进程可复现；夹具不入库。
- 多键 + `max_voices_per_key` 的 golden **本来就不可复现**：`HashMap` 的
  `RandomState` 使桶顺序跨进程随机，进而改变 `trim_fade_budget` 的分配。
  实测同一二进制连续两次哈希不同（after：`8676ae0a33f9c132` /
  `628385be7fd244b6`；base：`3227b0b0b0839718` / `83d9b9447d476768`）。
  因此多键 mpk 只用于听感，不作 bit-exact 声明。

### Golden 对拍（base = HEAD trim.rs，after = 拆分版；同一 example 工具）

| 用例 | 配置 | fnv1a64（base = after） | voices_peak | voice_frames |
|---|---|---|---:|---:|
| A_default@512 | `Song for 2026`，mpk=0，无 cap | `a1d8ee8236ea62e4` | 34 | 3531776 |
| A_cap16@512 | 同上 + `--max-voices 16` | `9a7f7dc4f0fc5bef` | 24 | 3391488 |
| B_cap16@512 | `Mittens 1.7M` + `--max-voices 16` | `ba9bc49df3886a17` | 24 | 10496000 |
| B_cap16@2048 | 同上，block 2048 | `b6f01f5c0332b6af` | 24 | 11051008 |
| SK_mpk4@512 | 单键风暴 + `--max-voices-per-key 4` | `65e0d30ab5efc17b` | 30 | 3045376 |
| SK_mpk4@2048 | 同上，block 2048 | `4e3bd4a17efbe1c7` | 82 | 3256320 |
| SK_mpk2@512 | 单键风暴 + `--max-voices-per-key 2` | `6a35ba2c8aa1ac6b` | 26 | 1122304 |

- 7/7 `fnv1a64` 相同，`peak` / `rms` / `samples` / `voices_peak` / `voice_frames`
  逐例相同。
- 3 个 `--raw` 输出（A_cap16 / B_cap16 / SK_mpk4）**逐字节相同**。

### `lgs_ab.py` 与单元测试

- 第一轮全量 6 对（稳定，绝对时间 0.6–1.1s）：7 例全部 `bit_exact = True`；
  中位 delta 为 `+1.27 / +1.78 / +1.20 / -1.28 / +9.13 / -0.65 / +2.40%`
  （正 = after 更快）。按 2% 回归门限衡量，**没有任何一例变慢超过 1.28%**。
- 聚焦复跑 8 对（`--gate-pct 2`）：`A_default@512` `+1.16%`、
  `B_cap16@2048` `+2.92%`，均 `bit_exact = True`，VERDICT improvement（无回归）。
- 第二轮全量 `--gate-pct 2` 被机器争用污染（同用例绝对时间 5–10 倍、
  逐对 delta ±30%），**该轮数据作废**，不作为证据。
- `cargo nextest run -p lumino-gpu-synth`：**122 passed / 0 skipped**；
  `-p lumino-export`：109 passed / 4 skipped；`-p lumino-midi-io`：103 passed /
  1 skipped；`cargo fmt --all -- --check` 通过；
  `cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines`
  通过；`-W clippy::too_many_lines` **0 条**。

### 人工听感（未由 agent 代听）

AGENTS §7 要求“bit-exact + 听感正确 + 块长无关”三条同时成立；agent 只能完成
前两条的自动部分。以下 WAV 已生成，供人工试听：

- `C:\Users\Administrator\AppData\Local\Temp\lgs_ab\listen_B_cap64_after.wav`
  （`Mittens 1.7M`，30s，`--max-voices 64 --max-voices-per-key 4`，block 512）
- `C:\Users\Administrator\AppData\Local\Temp\lgs_ab\listen_SK_mpk4_after.wav`
  （单键风暴，10s，`--max-voices-per-key 4`）
- 对应的 `*_base.wav` 同目录。

重点听：密集段落的 click / 切音、5 ms 淡出是否仍有“电锯/噼啪”、
释放尾巴是否被硬切。`listen_SK_mpk4_*` 两侧逐位一致，可直接 A/B；
`listen_B_cap64_*` 因多键 `HashMap` 顺序属既有不可复现行为，只用于各自听感判断，
不声明样本级一致。
