# `too_many_lines` 清理记录（2026-12-04）

> 目标：把 `cargo clippy --workspace --all-targets -- -W clippy::too_many_lines`
> 的 37 条告警清到 0（DSP 只读区除外）。
> 原则：**不加 `#[allow]` / `#[expect]`、不改 lint 级别、不做行为变更**；
> 只按阶段提取 helper，保持测试名、断言、阈值、sleep/轮询参数、ignored 状态不变。

## 结果

```text
清理前：37 条 too_many_lines
清理后： 1 条（gpu-synth trim_voice_pool_for_block，level A，未动）
已清理：36 条
```

**没有新增任何 `#[allow(clippy::too_many_lines)]`。**
唯一剩余项是 AGENTS.md §1 的 DSP 只读文件，见文末 `[DSP read-only request]`。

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
# 仅 1 条：trim_voice_pool_for_block (120/100) @ gpu-synth/synth/engine/trim.rs:37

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
```

**未运行的测试**：根目录协作集成测试（`tests/collaboration_*`、`tests/collab_id_sync_local.rs`）
默认 `#[ignore]` 且需要本地 `lumino-server-rs`；`cpu-onion` 的性能基准是
`#[ignore]` / release 专用。它们已由 `cargo clippy --workspace --all-targets` 编译通过，
行为等价性由 helper 提取的逐段搬移保证，但未在本机跑网络/性能断言。

## 剩余 1 条：DSP 只读区

```text
[DSP read-only request]
Goal: 拆分 trim_voice_pool_for_block（120/100），消除最后一条 too_many_lines
Files to change: crates/audio/gpu-synth/src/synth/engine/trim.rs:37（level A）
Why it cannot be avoided: clippy 告警；函数是实时裁剪逻辑，属于 AGENTS §1 只读区
Alternatives: 保持现状（当前选择）；不使用 #[allow] 掩盖
Impact: 结构拆分本身不改数学，但需要证明 blocked 行为等价
Verification: hash_render golden hash + lgs_ab.py + 512/2048 块一致性 + 人工听感
Awaiting approval: yes
```

在审批前不动该文件；因此 `too_many_lines` 最终为 **1 条剩余告警**，不是 0。
