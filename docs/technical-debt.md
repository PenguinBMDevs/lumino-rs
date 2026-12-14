# 技术债务备忘

> 最近复核：2026-12-14（DEBT-11 批次）。
> 本文件只记录当前仍存在的债务与人工门禁；已完成的切片见
> `docs/2026-12-14-DEBT-11-全类别切片批次.md`。

## 当前基线

| 指标 | 数值 |
|---|---:|
| `.rs` 文件 / 总行数 | 2,418 / 439,502 |
| 生产行 / 测试行（测试比） | 288,285 / 151,217（34.4%） |
| 生产文件 `>600` 行 | 2（`ui_sfx.rs` 618、`hash_render.rs` 609） |
| 测试文件 `>800` 行 | 0 |
| 函数 `>200` 行 / `>100` 行 | 0 / 8（全部为 DSP 放行区、导出门控区或生成式 i18n 表） |
| clippy 尺寸告警 | 0（`too_many_lines` warn-only） |
| 重复代码 | Rust 0.20%（预算 0.25%）/ WGSL 7.98%（预算 9.0%） |
| 模块超预算 | 21 个（>4,000 行或 >20 文件） |
| 测试属性 / `#[ignore]` 标记 | 5,462 / 42（含注释；人工门禁见下） |

## 2026-12-14 已闭环

| 项 | 当前实现 |
|---|---|
| 生产 unsafe 块缺少 SAFETY | `kdmapi.rs` / `dialog/platform/windows.rs` / `midi-model/compact.rs` / `gfx/video_export/readback/staging.rs` / `export/audio/render_loops.rs` 已补真实不变量注释 |
| 唯一剩余尺寸告警 | `MidiDocEventStream::new` 拆为 4 个私有 helper；`too_many_lines` 告警归零 |
| ui-egui / gfx 测试夹具重复 | settings / sidebar / piano-roll / bands 与 note_renderer 测试共用 `tests/common.rs` / `tests/support.rs` |
| 根协作测试夹具重复 | `tests/common.rs` 收敛 `client_config` / `wait_authenticated` / `wait_mouse` / `wait_note` / `add_note_operation` |
| 协作协议无服务器测试 | `ClientMessage` / `ServerMessage` / `NoteBatchOperation` / `RoomInfo` 等 wire 契约已有 CI 可运行单测 |
| 陈旧 `dead_code` 豁免 | 删除 `Icon::bytes`、`logging::{update_retention,retention_count}`；`rebind_gpu` 与 `StrokeRecord` 的陈旧豁免已清理 |
| 供应链审计 | 新增每周 `cargo audit` 定时工作流；不阻塞 PR 门禁 |
| 命令注释 | 测试与协作文档中的 `cargo test ... -- --ignored` 统一改为 `cargo nextest ... --run-ignored only` |

## 仍待处理

### 多 MIDI 压缩包仍自动选择第一个

`src/runner/menu/file/load.rs` 会列出压缩包内的 MIDI 文件，但仍自动加载第一个。
临时目录已由加载任务持有并可自动清理；剩余问题是**选择交互**：需要新的列表选择对话框、
UI 状态、事件与 i18n，不是文件生命周期问题。保留为独立功能任务。

### 结构债：god object 与模块集中

- `Editor` 371 方法、`Root` 334、`RunnerInner` 194、`Host` 163；`GpuSynth` 77 字段（level A）。
- 21 个模块超过 4,000 行 / 20 文件预算：`ui/root` 41,855 行 / 278 文件、
  `editor_state` 33,147 / 168、`ui-editor/interaction` 30,334 / 123、`src/runner` 22,436 / 126 等。
- 处理原则：只按**状态归属红线**触发有界切片，不追方法数、不按行数硬拆。
  `GpuSynth` 字段 bundle 必须先走 AGENTS §4 独立评审，未获 `APPROVE` 前不得改代码。

### 分层与依赖方向

- 3 条向上依赖仍在：`lumino-message → lumino-midi-loader` / `lumino-note-core`，
  `lumino-project → lumino-midi-model`。方向是用 DTO 收敛，不合并 crate。
- `lumino-ui` 仍有 18 条内部依赖；应用层逻辑分布在 `crates/editor/ui` 与 `src/runner`。
- `workspace.dependencies` 中 46 条是单消费者条目。该表承担版本/路径/feature 统一职责，
  **不把单消费者条目搬回各 crate**；真正需要治理的是 84 个多版本依赖名（额外 111 份副本），
  按依赖族单独升级回归。

### 重复代码

- Rust 已降到 0.20%；剩余重复主要在测试夹具与少量 gfx 测试 helper。
- WGSL 7.98%，剩余为 `cull` / `arrangement_cull` / `miditrail` 的横竖轴映射与
  `mix.wgsl` / `mix_reduce.wgsl` 归约契约。后者禁止统一；前者需 GPU 基线、逐像素对拍
  与性能基准后再动，不作为机械清理。

### 测试保护与平台门禁

- 测试比偏低：`lumino-platform` 0%（薄 rfd/arboard 包装）、`diagnostics` 9.5%、
  `collaboration` 13.6%、`message` 14.7%、`ui-runtime` 17.8%、`gpu-synth` 18.0%。
- 这些 crate 多为薄 FFI / 窗口包装或硬件依赖；补测前需要先把副作用抽象成可测接口，
  不为凑覆盖率写无意义断言。

### Miri 与 Android

- Miri 不在 CI：`memtrace` 走 mimalloc/jemalloc FFI、`clipboard/sys` 是 Win32 FFI，
  当前实现无法在 Miri 下执行。如后续缩到 `midi-model` 的 packed / `read_unaligned`
  用例，可另立窄任务。
- Android 构建与供应链审计的维护成本独立核算，不能视为已由 `ci.yml` 覆盖。

## 人工门禁

以下测试不会在普通 CI 中运行，需显式执行：

- `tests/collab_id_sync_local.rs`：需要本地 `lumino-server-rs`（端口 3000）；
- `tests/collaboration_full_test.rs`、`tests/collaboration_ui_test.rs`：需要外部协作服务器；
- GPU/性能基准、真实 MIDI 硬件、外部 SF2/MIDI 素材：按各测试的 `#[ignore]` 说明运行。

## 历史已闭环（保留索引）

SFTP 主机密钥校验、音频启动线程守卫、CPAL 回调回收、GPU 回读分配复用、
`SwappableBuffer` 删除、压缩包临时目录生命周期、FFmpeg stderr 上限与超时、
Runner 同步文件对话框、profiler 仅监听 `127.0.0.1`、形状大文件测试拆分等，
实现位置与验证记录见对应 DEBT/REF 文档与 git 历史。
