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
  `resolve_style_runtime` 成为唯一分类来源。
- 加一个风格现在只需要：`RenderMode` 变体 + `resolve_style_runtime` 的 match
  + 一个帧生产函数；不再同步三个布尔和像素格式。

### 3.7 Style runtime（配置 + 渲染器收敛）

- `RenderConfigs`（事件层三份配置）改名为 `EventRenderConfigs`，只作为入口原始
  输入；`resolve_style_runtime` 在打开对话框、拿到表面格式后一次解析为
  `StyleRuntimeConfig { mode, spec, kind }`。
- `StyleKind` 只保留当前风格实际需要的配置：
  `VideoFrame` / `Counter` / `DataCurve` / `MidiConsole`；其余配置不再进入
  后台线程。
- `FrameRenderers` 改为 `StyleRenderers` 枚举：
  `None` / `Counter { stats, renderer, csv_writer }` /
  `DataCurve { stats, renderer }` / `MidiConsole(Box<MidiConsoleRenderer>)`。
  构造与降级逻辑集中在该文件，`FrameLoop` 收尾只调 `flush_csv()`。
- `MemoryEnqueueCtx` 不再携带 3 份配置、3 个可选渲染器、统计状态与 CSV 写入器，
  只持有 `&StyleRuntimeConfig` + `&mut StyleRenderers`；CPU/GPU 分支按
  `StyleKind` / `StyleRenderers` 成对匹配，状态不一致时优雅终止。
- MidiConsole 渲染器装箱：它含 17×128 亮度/控制状态（约 14KB），不装箱会把
  `StyleRenderers` 的每个变体都撑到同一大小。
- 加一个 CPU 风格现在只改三处：`StyleKind` 变体、`StyleRuntimeConfig` 解析、
  `StyleRenderers` 构造与该风格帧函数；不再同步 `MemoryEnqueueCtx` 字段。

## 四、验证

| 命令 | 结果 |
|---|---|
| `cargo check --workspace` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines` | 0 warning |
| `cargo fmt --all -- --check` | exit 0 |
| `cargo nextest run -p lumino-gfx -p lumino-ui -p lumino-ui-egui -p lumino-ui-runtime -p lumino-rs --no-fail-fast` | 2021 passed, 13 skipped |
| `cargo nextest run -p lumino-rs --no-fail-fast`（补冒烟后） | 318 passed, 4 skipped |

MidiConsole 专项 6 测试：preview PNG、BGRA 通道一致、ExportPipeline 逐字节 parity、
CRT uniform 契约、Uniforms 64 字节、常量锁定。

## 五、遗留与下一阶段

1. **RenderParams 拆分完成**：44 → 11。已收敛 `ArrangementParams`（走带）、
   `RenderColors`（颜色）、`OnionParams`（洋葱皮）、`TimeBaseParams`（时间基）、
   `RenderInstances`（实例列表）、`ViewportParams`（视口/几何/键范围）、
   `RollLayout`（纵向/骨架）与 `RenderToggles`（场景/亚像素/VS cull）。
   剩余 `content_dirty`（帧状态）与 `velocity_panel_rect`（面板矩形）保持平铺，
   不再为了数字继续拆。
2. **CPU/GPU 视觉契约**：CRT 参数已统一；两者不是逐像素等价（CPU 按
   `cell_h` 现场栅格化，GPU 用 20×40 预烘焙图集线性采样）。已补
   `test_cpu_gpu_visual_tolerance`：同一网格、同一 tick 下锁
   `mean_abs < 8`、`over64 < 5%`、亮像素比 `0.9..=1.1`；
   实测基线 `mean_abs=5.05` / `over64=2.64%` / `lit_ratio=1.000`
   （2026-12-12）。若将来要求严格等价，再统一图集分辨率/采样策略。
3. **端到端导出**：已补无头 CPU 导出冒烟测试
   `cpu_midi_console_export_writes_mp4`（真实导出任务 → ffmpeg → mp4，
   5 帧完成、进度 1.0、文件非空）；GUI 交互与 GPU 风格导出仍为人工验收项。

## 六、改动索引

- `crates/editor/gfx/src/video_export*`：新增/迁移。
- `crates/editor/gfx/src/render_thread/params/export.rs`：`VideoExportParams` /
  `VideoExportStyle`。
- `crates/editor/gfx/src/render_thread/params/arrangement.rs`：
  `ArrangementParams`（走带视图 8 字段收敛）。
- `crates/editor/gfx/src/render_thread/params/colors.rs`：
  `RenderColors`（颜色 8 字段收敛）。
- `crates/editor/gfx/src/render_thread/params/onion.rs`：
  `OnionParams`（洋葱皮 3 字段收敛）。
- `crates/editor/gfx/src/render_thread/params/time_base.rs`：
  `TimeBaseParams`（时间基 4 字段收敛）。
- `crates/editor/gfx/src/render_thread/params/instances.rs`：
  `RenderInstances`（实例列表 3 字段收敛）。
- `crates/editor/gfx/src/render_thread/params/viewport.rs`：
  `ViewportParams`（视口/几何/键范围 10 字段收敛）。
- `crates/editor/gfx/src/render_thread/params/layout.rs`：
  `RollLayout`（纵向卷帘 / 骨架跳过）。
- `crates/editor/gfx/src/render_thread/params/toggles.rs`：
  `RenderToggles`（场景跳过 / 亚像素 / VS cull）。
- `crates/editor/gfx/src/render_thread/commands.rs`：
  `ControlCommand::RenderMidiConsoleFrame`。
- `crates/editor/gfx/src/video_export/styles/midi_console*`：MidiConsole 渲染器；
  `MidiconsoleGpuContext`（独立 device + 同步读回）已删除，生产与测试统一
  使用共享 device + `ExportPipeline`。
- `src/video_export*`：主 crate 视频导出（原 `runner/menu/window/video_export*`）。
- `src/video_export_handler*`：主 crate 后台编排（原
  `runner/menu/window/video_export_handler*`）。
- `src/video_export_handler/memory_task/style_renderers.rs`：
  `StyleRenderers`（按风格持有渲染器与统计状态）。
- `src/runner/menu/window.rs`：移除 `video_export*` 模块声明；
  `downscale_bgra_to_rgba` 迁入 `src/video_export/preview.rs`。
- `src/runner.rs`：`pub(crate) use dialog_manager::DialogType`，供 crate 根
  的导出 handler 使用。
- `src/runner/menu/window/video_export/render_params*`：`video_export` 子结构
  （已随目录迁移）。
