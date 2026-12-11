# 2026-12-11 视频导出结构治理实施记录

> 范围：`crates/editor/gfx` 的视频渲染导出 + 主 crate 的导出编排。
> 目标：把「视频导出」从渲染线程的深层嵌套中提出来，按风格拆文件，
> 并把 MidiConsole GPU 的独立 device/同步读回收进统一管线。
> 不在范围：音频导出、DSP 只读区、项目文件格式。

## 一、最终结构

```text
crates/editor/gfx/src/
├── video_export.rs                      门面：模块声明 + 稳定 re-export
└── video_export/
    ├── command.rs                       启动 / inflight / 帧分发 / MidiConsole 帧命令
    ├── common.rs                        共用 copy+drain、瀑布流分桶索引
    ├── context.rs                       ExportState / ExportFrameState / 命令上下文
    ├── readback.rs                      ExportPipeline
    ├── readback/staging.rs              StagingRing 四重缓冲
    ├── styles.rs                        风格模块表 + 渲染器库边界
    └── styles/
        ├── piano_roll.rs                钢琴卷帘
        ├── waterfall.rs                 瀑布流
        ├── miditrail.rs                 MIDITrail 3D
        └── midi_console.rs              MidiConsole 终端（GPU 渲染器）
            ├── font.rs                  等宽字体 + 字形图集烘焙
            ├── gpu.rs                   独立预览上下文（非生产路径）
            ├── render.rs                渲染 / render_submit / 旧同步读回
            ├── types.rs
            └── tests/                   preview + 逐字节 parity 测试

src/                                     主 crate
├── video_export.rs                      帧合成 / 参数构建 / CPU 渲染辅助
├── video_export/                        34 文件（counter / data_curve / midi_console / keyboard / render_params）
├── video_export_handler.rs              后台任务编排 / 编码 / 进度
└── video_export_handler/                14 文件（memory_task / encoder_thread / pipeline / composite）
```

- gfx 侧 17 文件 / 2,911 行；`styles/` 11 文件，满足 DEBT-10 模块目录上限
  （20 文件 / 4,000 行）。
- 主 crate 的 `src/runner/menu/window/video_export*` 已整体迁到 crate 根，
  `window.rs` 不再声明这两个模块；`downscale_bgra_to_rgba` 也随预览逻辑
  移入 `src/video_export/preview.rs`。
- `lumino_gfx::midiconsole_renderer` 保留为兼容别名；
  `render_thread::ExportPipeline` 与 `render_thread::export_pipeline` 同样保留。

## 二、六种 RenderMode 的帧来源

| RenderMode | 后端 | 帧生产位置 | GPU 设备 | 读回 |
|---|---|---|---|---|
| Waterfall | GPU | 渲染线程 | 共享 | `ExportPipeline` 异步 |
| NoteRectangle | GPU | 渲染线程 | 共享 | `ExportPipeline` 异步 |
| MIDITrail | GPU | 渲染线程 | 共享 | `ExportPipeline` 异步 |
| MidiConsole | GPU | 网格在导出线程，着色/读回在渲染线程 | 共享 | `ExportPipeline` 异步 |
| MidiConsole | CPU | 导出线程 | — | — |
| NoteCounter | CPU | 导出线程 | — | — |
| DataCurve | CPU | 导出线程 | — | — |

## 三、关键改动

### 3.1 导出状态从预览路径剥离

- `RenderFrameState` 移除 `export_pipeline` / `export_frame_tx` / 两种风格渲染器。
- `PreviewPassContext` / `PreviewUploadContext` 不再携带导出字段；
  预览不再需要 `waterfall_renderer: &mut None` 这类假状态。
- `LoopState` 与 `DeferredCommandContext` 各只保留一个
  `export: ExportState`。

### 3.2 按风格拆分

- 入口 `video_export.rs` 445 行拆成 `command.rs`（入口/分发）+ `styles/piano_roll.rs`
  + 已有的 waterfall / miditrail。
- 三种风格共用 `common::copy_texture_and_drain`，删除钢琴卷帘内联副本。
- `VideoExportStyle`（PianoRoll / Waterfall / Miditrail）替代
  `is_waterfall_mode` + `miditrail_enabled` 双布尔，排除同时为真的歧义。

### 3.3 RenderParams 收缩

- 11 个视频导出专属字段迁入 `VideoExportParams`：
  waterfall speed/tick、miditrail 全部 uniform、fps。
- `RenderParams` 字段数 54 → **44**；预览路径不读取 `video_export` 子结构。
- 默认值保持原行为：style=PianoRoll、fps=60、miditrail_z_far=7.5。

### 3.4 MidiConsole GPU 接入统一管线

改造前：

```text
导出线程 → MidiconsoleGpuContext::new（第二个 Instance/adapter/device）
        → render_to_bgra_into（同步 map/poll）
        → frame_tx_waterfall（绕过 ExportPipeline）
```

改造后：

```text
导出线程 → CPU 状态机构建 148×40 CellGpu
        → ControlCommand::RenderMidiConsoleFrame
渲染线程 → MidiconsoleRenderer::render_submit（共享 device）
        → ExportPipeline 四槽异步读回
        → VideoFrameMessage
```

- `FinishVideoExport` 一并释放 `ExportState.midi_console`。
- `render_midi_console_frame` 与 `RenderVideoFrame` 使用同一条 TDR 快速放弃路径。
- CPU 后端保持不变；`MidiconsoleGpuContext` 仅保留给测试/独立预览。
- 验收：`test_export_pipeline_path_matches_legacy_readback` 逐字节比较
  `render_submit + ExportPipeline` 与旧 `render_to_bgra_into`，结果一致。

### 3.5 CRT 参数单一来源

- gfx 新增 `midi_console::crt` 常量（SCAN_PERIOD / SCAN_DARK / BAND_SPEED /
  BAND_WIDTH / BAND_STRENGTH）。
- GPU `Uniforms` 用命名字段替代 `_pad0.._pad3`，着色器从 `U.*` 读取；
  CPU `apply_crt_effect` 直接引用同一组常量。
- contract 测试锁定：着色器必须消费 4 个 uniform、`Uniforms` 保持 64 字节、
  常量值不变。

### 3.6 主 crate 归属收敛与风格 specs

- `src/runner/menu/window/video_export*` 整体迁到 crate 根：
  `src/video_export*`（帧合成/参数/辅助）与 `src/video_export_handler*`
  （后台编排/编码/进度）。
- `window.rs` 移除两个模块声明；`downscale_bgra_to_rgba` 迁入
  `src/video_export/preview.rs`。
- 新增 `FrameProducer`（RenderThreadVideoFrame / RenderThreadMidiConsole /
  ExportThreadCpu）与 `StyleSpec`（producer + input_pix_fmt + skip_chrome）；
  `resolve_render_params` 成为唯一分类来源，`MemoryEnqueueCtx` /
  `RenderStyle` / 编码器只携带 `spec`。
- 加一个风格现在只需要：`RenderMode` 变体 + `resolve_render_params` 的 match
  + 一个帧生产函数；不再同步三个布尔和像素格式。

## 四、验证

| 命令 | 结果 |
|---|---|
| `cargo check --workspace` | 通过 |
| `cargo check -p lumino-rs --all-targets` | 通过 |
| `cargo clippy -p lumino-gfx --all-targets -- -D warnings -A clippy::too_many_lines` | 0 warning |
| `cargo clippy -p lumino-rs --all-targets -- -D warnings -A clippy::too_many_lines` | 0 warning |
| `cargo fmt --all -- --check` | exit 0 |
| `cargo nextest run -p lumino-gfx --no-fail-fast` | 316 passed, 5 skipped |
| `cargo nextest run -p lumino-rs --no-fail-fast` | 310 passed, 4 skipped |

MidiConsole 专项 6 测试：preview PNG、BGRA 通道一致、ExportPipeline 逐字节 parity、
CRT uniform 契约、Uniforms 64 字节、常量锁定。

## 五、遗留与下一阶段

1. **风格注册表（Phase 3 剩余）**：
   `FrameProducer` / `StyleSpec` 已收敛线程归属、像素格式与合成开关；
   剩余是把 `RenderConfigs`（三份配置）与 `MemoryEnqueueCtx` 的可选渲染器
   也收进单一 style runtime，目标 DEBT-10「video_export 加一个选项改动文件数 ≤3」。
2. **RenderParams 继续收缩**：44 字段中 arrangement / 颜色 / 预览开关仍平铺；
   下一步按状态归属拆子结构，优先 arrangement。
3. **CPU/GPU 视觉差异**：CRT 参数已统一，但 GPU 字形图集是 20×40 预烘焙后
   线性采样，CPU 按 `cell_h` 现场栅格化，两者不是逐像素等价。
   当前契约是「GPU 加速近似」；若需要严格等价，需统一图集分辨率/采样策略
   并补视觉容差测试。
4. **MidiconsoleGpuContext**：生产路径已不用；若外部消费方确认无依赖，
   可删除独立 device/同步读回代码，进一步减少 TDR 双份实现。

## 六、改动索引

- `crates/editor/gfx/src/video_export*`：新增/迁移。
- `crates/editor/gfx/src/render_thread/params/export.rs`：`VideoExportParams` /
  `VideoExportStyle`。
- `crates/editor/gfx/src/render_thread/commands.rs`：
  `ControlCommand::RenderMidiConsoleFrame`。
- `crates/editor/gfx/src/video_export/styles/midi_console*`：MidiConsole 渲染器。
- `src/video_export*`：主 crate 视频导出（原 `runner/menu/window/video_export*`）。
- `src/video_export_handler*`：主 crate 后台编排（原
  `runner/menu/window/video_export_handler*`）。
- `src/runner/menu/window.rs`：移除 `video_export*` 模块声明；
  `downscale_bgra_to_rgba` 迁入 `src/video_export/preview.rs`。
- `src/runner.rs`：`pub(crate) use dialog_manager::DialogType`，供 crate 根
  的导出 handler 使用。
- `src/runner/menu/window/video_export/render_params*`：`video_export` 子结构
  （已随目录迁移）。
