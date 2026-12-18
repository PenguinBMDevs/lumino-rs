# 技术债务备忘

> 最近复核：2026-12-16（DEBT-12 续作批次）。
> 本文件只记录当前仍存在的债务与人工门禁；已完成切片见
> `docs/2026-12-16-DEBT-12-收尾切片.md`、`docs/2026-12-15-DEBT-12-遗留项续作.md`
> 与 `docs/2026-12-14-DEBT-11-全类别切片批次.md`。

## 当前基线

| 指标 | 数值 |
|---|---:|
| `.rs` 文件 / 总行数 | 2,420 / 440,114 |
| 生产行 / 测试行（测试比） | 288,468 / 151,646（34.46%） |
| 生产文件 `>600` 行 | 2（`ui_sfx.rs` 618、`hash_render.rs` 609） |
| 测试文件 `>800` 行 | 0 |
| 函数 `>200` 行 / `>100` 行 | 0 / 8（全部为 DSP 放行区、导出门控区或生成式 i18n 表） |
| clippy 尺寸告警 | 0（`too_many_lines` warn-only） |
| 重复代码 | Rust 0.20%（预算 0.25%）/ WGSL 7.98%（预算 9.0%） |
| 模块超预算 | 21 个（>4,000 行或 >20 文件） |
| 多版本依赖名 / 外部包总数 | 80 / 932（由 82 / 965 收敛） |
| 测试属性 / `#[ignore]` 标记 | 5,490 / 42（含注释；人工门禁见下） |
| 向上依赖 | 0（由 2 清零） |

## 2026-12-16 已闭环

| 项 | 当前实现 |
|---|---|
| S11 向上依赖 | `lumino-midi-model` 纯数据模型迁入 `crates/core/midi-model`；`MidiInfo` / `ParsedMidi` 迁入模型层并由加载器 `pub use` 保持原路径；`lumino-message` 改依赖模型层，`dep_graph.py` 向上依赖清零 |
| S15 多版本依赖 | `fontdb 0.22`、`libloading 0.8`、`rfd 0.18`（`pollster 1.0` 单版本，移除 `ashpd`/`zbus` 依赖族）、直接消费者 `png 0.18`；外部包 965 → 932、多版本名 82 → 80、额外副本 109 → 107 |
| Miri 全仓手动矩阵 | `.github/workflows/miri.yml` 取消定时，仅 `workflow_dispatch`；`cargo metadata` 动态枚举全部 28 个 crate，一机一 crate 跑 `cargo +nightly miri nextest run -P miri -p <crate> --lib`；`.config/nextest.toml` 新增放宽慢超时的 `miri` profile |

## 2026-12-15 已闭环

| 项 | 当前实现 |
|---|---|
| 诊断模块纯逻辑可测性 | 抽取 `parse_soft_limit_override` / `classify_memory_ratio` / `watchdog_trigger`，覆盖阈值边界、NaN、解析溢出与看门狗优先级 |
| platform 门面测试 | `map_level` / `map_buttons` 映射与 `FileDialog` / `MessageDialog` 构建器、`ClipboardError` 显示契约已有离线单测 |
| ui-runtime 测试 | `probe` 路径补光标坐标、遮挡按下、拖拽状态机、`editor_local` 兜底与渲染参数兜底测试 |
| `message -> note-core` 依赖 | 自动化共享类型上移 `lumino-core::automation`；`note-core` 原路径 `pub use` 保持；`message` 移除 `note-core` 依赖 |
| `zstd` / `pollster` 重复版本 | 统一到 `zstd 0.14.5`、`pollster 1.0`，旧两份版本从 `Cargo.lock` 移除 |
| Miri 窄任务 | 新增 `.github/workflows/miri.yml`：每周/手动运行 `midi-model` compact packed 布局测试（nextest） |
| GpuSynth `RenderBuffers` | 6 个 render buffer 收拢为私有 bundle，字段 77 → 72；四例同块长 bit-exact、块一致性 PASS（人工听感待维护者） |
| 压缩包文案英文登记 | 补齐 `zip 条目名解码失败: {e}`，i18n 覆盖率门禁恢复通过 |

## 2026-12-17 已闭环

| 项 | 当前实现 |
|---|---|
| 压缩包多 MIDI 选择（MIDI-LOADER-001） | 新增 `DialogType::ArchiveMidiSelect` 独立对话框：多文件压缩包不再自动加载第一个，改为默认不选中的单选列表（点击/双击、↑/↓、Enter、Esc）；确认后只解压并加载所选条目，取消/窗口关闭只丢弃挂起请求、零解压零残留；0 个 MIDI 保留现有错误对话框；单 MIDI 压缩包与普通 MIDI/LMPJ 路径不变 |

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

### 结构债：god object 与模块集中

- `Editor` 371 方法、`Root` 334、`RunnerInner` 194、`Host` 163；`GpuSynth` 72 字段（level A）。
- `GpuSynth` 已完成 `RenderBuffers` 第一阶段（77 → 72），四例同块长 bit-exact 与
  `lgs_ab.py` 2% 门控通过；人工听感抽检待维护者。后续 bundle 涉及 A/B 文件需另走 AGENTS §4 评审。
- 21 个模块超过 4,000 行 / 20 文件预算：`ui/root` 41,855 行 / 278 文件、
  `editor_state` 33,147 / 168、`ui-editor/interaction` 30,334 / 123、`src/runner` 22,436 / 126 等。
- 处理原则：只按**状态归属红线**触发有界切片，不追方法数、不按行数硬拆。

### 分层与依赖方向

- 向上依赖已清零（2 → 0）：`lumino-midi-model` 纯数据模型归入 `crates/core` 层，
  `MidiInfo` / `ParsedMidi` 随之上移；`lumino-message` 只依赖模型层，
  `lumino-project → lumino-midi-model` 成为 core 组内依赖；未新增 DTO、未合并 crate。
- `lumino-ui` 仍有 18 条内部依赖；应用层逻辑分布在 `crates/editor/ui` 与 `src/runner`。
- `workspace.dependencies` 中 56 条是单消费者条目。该表承担版本/路径/feature 统一职责，
  **不把单消费者条目搬回各 crate**；其余 80 个多版本依赖名按依赖族单独升级回归，
  当前以传递依赖为主（详见 `docs/2026-12-16-DEBT-12-收尾切片.md` §3）。

### 重复代码

- Rust 已降到 0.20%；剩余重复主要在测试夹具与少量 gfx 测试 helper。
- WGSL 7.98%，剩余为 `cull` / `arrangement_cull` / `miditrail` 的横竖轴映射与
  `mix.wgsl` / `mix_reduce.wgsl` 归约契约。后者禁止统一；前者虽已有本机 GPU 与
  note/grid/ruler 基线，但仍缺 vertical/arrangement/miditrail 逐像素基线与性能基准，
  不作为机械清理（DEBT-12 §4.2）。

### 测试保护与平台门禁

- 本轮已补 `diagnostics` / `platform` / `ui-runtime` 的纯逻辑测试；仍偏低：`collaboration`
  13.6%、`message` 14.7%、`gpu-synth` 18.0% 等。
- 这些 crate 多为协议连接、薄 FFI / 窗口包装或硬件依赖；补测前需要先把副作用抽象成可测接口，
  不为凑覆盖率写无意义断言。

### Miri 与 Android

- Miri 已改为**手动全仓按 crate 矩阵**（`.github/workflows/miri.yml`）：
  取消每周定时，仅 `workflow_dispatch`；动态枚举全部 28 个 workspace crate，
  一机一 crate 跑 `--lib` 单测；`.config/nextest.toml` 提供放宽慢超时的 `miri` profile。
- 已知 FFI / 全局分配器 crate（`lumino-rs` 的 `TaggedAlloc` 走 mimalloc、
  `lumino-platform` 的 Win32/portal FFI 等）在 Miri 下会如实失败，
  手动扫描用于暴露边界，不作为 PR 定时门禁。
- Android 构建与供应链审计的维护成本独立核算，不能视为已由 `ci.yml` 覆盖。

## 人工门禁

以下测试不会在普通 CI 中运行，需显式执行：

- `tests/collab_id_sync_local.rs`：需要本地 `lumino-server-rs`（端口 3000）；
- `tests/collaboration_full_test.rs`、`tests/collaboration_ui_test.rs`：需要外部协作服务器；
- GpuSynth `RenderBuffers` 人工听感抽检：需维护者在真实素材上确认；
- GPU/性能基准、真实 MIDI 硬件、外部 SF2/MIDI 素材：按各测试的 `#[ignore]` 说明运行。

## 历史已闭环（保留索引）

SFTP 主机密钥校验、音频启动线程守卫、CPAL 回调回收、GPU 回读分配复用、
`SwappableBuffer` 删除、压缩包临时目录生命周期、FFmpeg stderr 上限与超时、
Runner 同步文件对话框、profiler 仅监听 `127.0.0.1`、形状大文件测试拆分等，
实现位置与验证记录见对应 DEBT/REF 文档与 git 历史。
