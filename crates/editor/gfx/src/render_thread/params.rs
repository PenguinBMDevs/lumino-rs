use crate::{CcBarInstance, NoteInstance, RulerTickInstance};

mod arrangement;
mod colors;
mod export;
mod onion;

pub use arrangement::ArrangementParams;
pub use colors::RenderColors;
pub use export::{VideoExportParams, VideoExportStyle};
pub use onion::OnionParams;

/// 渲染参数 - 从 UI 线程传递到 WGPU 线程
#[derive(Debug, Clone)]
pub struct RenderParams {
    /// 物理视口大小
    pub viewport_size: (u32, u32),
    /// 逻辑视口大小
    pub logical_size: (f32, f32),
    /// 缩放因子
    pub scale_factor: f32,
    /// 滚动位置 (x, y)
    pub scroll: (f32, f32),
    /// 缩放 (x, y)
    pub zoom: (f32, f32),
    /// 键盘宽度
    pub keyboard_width: f32,
    /// 标尺高度
    pub ruler_height: f32,
    /// 网格 / 卷帘 / 标尺颜色集合
    pub colors: RenderColors,
    /// 音符实例
    pub note_instances: Vec<NoteInstance>,
    /// 标尺刻度实例
    pub ruler_instances: Vec<RulerTickInstance>,
    /// 每小节 tick 数
    pub ticks_per_measure: u32,
    /// 每拍 tick 数
    pub ticks_per_beat: u32,
    /// 拍号变化列表 (tick, 分子, 分母)
    pub time_signatures: Vec<(u32, u8, u8)>,
    /// Canvas 偏移
    pub canvas_offset: (f32, f32),
    /// Canvas 大小
    pub canvas_size: (f32, f32),
    /// 分辨率 (Pulses Per Quarter note)
    pub ppq: f32,
    /// 最大键索引 (visible_key_count - 1)
    pub max_key_index: f32,
    /// 走带视图渲染参数（覆盖层/泳道映射/uniform）
    pub arrangement: ArrangementParams,
    /// CC 柱状条实例（力度面板所有模式：Velocity/CC/Bend）
    pub cc_bar_instances: Vec<CcBarInstance>,
    /// 力度面板区域 (x, y, width, height) — 屏幕坐标，用于 scissor
    pub velocity_panel_rect: Option<(f32, f32, f32, f32)>,
    /// 视频导出专属参数（预览路径不读取；风格三选一 + 瀑布流/MIDITrail uniforms）
    pub video_export: VideoExportParams,
    /// 跳过钢琴卷帘 3D 场景绘制（仅发布活体音符缓冲），解放 GPU。
    ///
    /// 调用方按「编辑器画布是否可见」置位（`Root::editor_canvas_visible`）：
    /// 全屏瀑布流、渲染器入口、音视频导出面板、卷帘关闭等一切画布不参与合成的
    /// 状态都为 `true`。置位时渲染线程仍上传/发布音符缓冲（`note_data_pub`）供
    /// 瀑布流 / 剪辑预览复用，但不再执行 `render_offscreen_pass`
    /// （网格/音符/洋葱皮的离屏绘制），避免每帧空转绘制整张卷帘。
    pub skip_scene_render: bool,
    /// 纵向卷帘模式：网格与音符使用转置着色器（复用同 MIDI GPU 数据，瀑布流风格纵向流动）
    pub is_vertical_roll: bool,
    /// egui 叠加层接管卷帘骨架（键盘 / 标尺）时，gfx 只画网格线与音符：
    /// 网格绘制的裁剪区去掉键盘列与标尺行，标尺实例也不再提交。
    pub skip_roll_chrome: bool,
    /// 本帧是否携带「必须在 present 前立即可见」的内容变化。
    ///
    /// 语义（2026-10-01 滚动拖拽全程卡顿修复）：
    /// - `true`：音符编辑增量 / 洋葱皮重传 / 预览音符 / 走带覆盖层 / CC 柱 /
    ///   视口尺寸变化（离屏纹理重建）等——UI 线程 present 前必须
    ///   [`crate::WgpuRenderThread::wait_for_frame`]，否则会拷到未含本次内容的
    ///   旧离屏帧，即「音符放置后不立即显示」竞态。
    /// - `false`：纯视口变化帧（拖拽滚动/缩放）——UI 线程跳过 `wait_for_frame`，
    ///   直接 present 最近完成的离屏纹理，画面最多落后一帧，数据正确性不受影响。
    ///
    /// 默认 `true`：未知调用方（视频导出 / 测试）走保守的等待路径。
    pub content_dirty: bool,
    /// 亚像素档位：主音符层改用点图元直绘（PREF-004 P1）。
    ///
    /// 由 UI 侧判定：`zoom_x × 吸附精度 < 1px`（最细可画音符也不足 1 像素）
    /// 时置位——此时 quad 的形状/描边已无视觉意义，而每音符仍要付
    /// 「4 顶点 + 2 三角形」的图元固定成本。置位后渲染线程：
    /// 1. 主音符层走 `PointList` 管线（每实例 1 顶点 1 点）；
    /// 2. 跳过 cull pass（可见性判定移入 `vs_point`），省掉全量读 + 可见索引写。
    ///
    /// 默认 `false`（保守走 quad + cull 路径）；仅横向卷帘生效。
    pub subpixel_note_mode: bool,
    /// VS cull 直绘开关（PREF-005），**严格闸门**：仅当预计可见音符占比
    /// 高于阈值时才启用。
    ///
    /// 为什么必须闸门（真机实测，RTX 2060 / 1920×1080）：
    /// compute cull 是**一趟 compute** 扫全量（≈0.10 ns/实例）后 `draw_indirect`
    /// 只画可见实例；VS cull 直绘则是**顶点着色器为全部实例各跑一遍**
    /// （≈0.65 ns/实例，含退化图元的几何装配）。二者成本不可类比：
    ///
    /// | 档位 | 可见 | cull 路径 | 直绘 | 结果 |
    /// |---|---|---|---|---|
    /// | 全景 | 全部 | 12.37ms | 10.90ms | 直绘快 ~12% |
    /// | 放大 | 1.5 万 / 1600 万 | 1.35ms | 10.89ms | **直绘慢 8 倍** |
    ///
    /// 由 `0.65N < 0.10N + 0.65V` 得直绘占优条件 `V > 0.85N`（可见占比 > 85%）。
    /// 因此 UI 侧按「可见 tick 比例 × 可见 key 比例」估算占比，超过阈值才置位。
    /// 两条路径已由 `direct_tests` 证明**逐位像素等价**，故此处切换无视觉风险。
    ///
    /// 默认 `false`（保守走 cull 路径）；纵向卷帘与导出路径不生效。
    pub vs_cull_mode: bool,
    /// 洋葱皮渲染参数（CPU 叠加帧 / 后端开关 / 全局显隐）
    pub onion: OnionParams,
}

impl Default for RenderParams {
    fn default() -> Self {
        Self {
            viewport_size: (800, 600),
            logical_size: (800.0, 600.0),
            scale_factor: 1.0,
            scroll: (0.0, 0.0),
            zoom: (0.1, 20.0),
            keyboard_width: 60.0,
            ruler_height: 30.0,
            colors: RenderColors::default(),
            note_instances: Vec::new(),
            ruler_instances: Vec::new(),
            ticks_per_measure: 7680,
            ticks_per_beat: 1920,
            canvas_offset: (0.0, 0.0),
            canvas_size: (800.0, 600.0),
            ppq: 1920.0,
            max_key_index: 127.0,
            arrangement: ArrangementParams::default(),
            cc_bar_instances: Vec::new(),
            velocity_panel_rect: None,
            time_signatures: vec![(0, 4, 4)],
            video_export: VideoExportParams::default(),
            skip_scene_render: false,
            is_vertical_roll: false,
            skip_roll_chrome: false,
            content_dirty: true,
            subpixel_note_mode: false,
            vs_cull_mode: false,
            onion: OnionParams::default(),
        }
    }
}

impl RenderParams {
    /// 从首个拍号推导 `(每小节 tick 数, 每拍 tick 数)`（背景 shader 用）。
    ///
    /// 变化拍号由 CPU 标尺实例处理，这里只给背景网格一个恒定刻度。
    pub fn ticks_from_first_time_signature(
        ppq: f32,
        time_signatures: &[(u32, u8, u8)],
    ) -> (u32, u32) {
        let (_, numerator, denominator) = time_signatures.first().copied().unwrap_or((0, 4, 4));
        let beat_ticks = ppq * 4.0 / denominator.max(1) as f32;
        let measure_ticks = beat_ticks * numerator.max(1) as f32;
        (measure_ticks as u32, beat_ticks as u32)
    }
}
