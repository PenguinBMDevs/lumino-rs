//! 音符渲染器类型定义
//!
//! `NoteInstance` 的 16 字节布局契约已下沉到 `lumino-note-core::instance`：
//! 编辑器侧构造实例不再需要反向依赖 `lumino-gfx`。这里重新导出，保持
//! `crate::NoteInstance` 等旧路径可用，且与 note-core 是同一个类型。

pub use lumino_note_core::{
    NOTE_BORDER_PX_MASK, NOTE_TRACK_ENC_SHIFT, NOTE_VELOCITY_MASK, NOTE_VELOCITY_SHIFT,
    NoteInstance, PREVIEW_BORDER_SENTINEL, border_px, encode_border_width, note_velocity,
    pack_key_color, track_enc, unpack_key_color, with_velocity,
};

/// 计算音符边框像素宽度（复刻 wasabi `utils::calculate_border_width`）
///
/// 参考：`wasabi/src/utils.rs:13-15`
/// ```ignore
/// pub fn calculate_border_width(width_pixels: f32, keys_len: f32) -> f32 {
///     ((width_pixels / keys_len) / 12.0).clamp(1.0, 5.0).round() * 2.0
/// }
/// ```
///
/// 主音轨所有音符共享同一 `zoom.y`，因此 CPU 端只算一次填所有音符（D2=C 决策）。
#[must_use]
pub fn calculate_border_width(width_pixels: f32, keys_len: f32) -> u32 {
    if keys_len <= 0.0 {
        return 0;
    }
    let raw = ((width_pixels / keys_len) / 12.0).clamp(1.0, 5.0).round() * 2.0;
    raw as u32
}

/// 摄像机/视口 uniform 数据
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CameraUniform {
    /// 滚动偏移 [scroll_x, scroll_y]
    pub scroll: [f32; 2],
    /// 缩放 [zoom_x, zoom_y]
    pub zoom: [f32; 2],
    /// 视口尺寸 [width, height]
    pub viewport_size: [f32; 2],
    /// 画布偏移 [x, y]
    pub canvas_offset: [f32; 2],
    /// 画布尺寸 [width, height]（纵向头部对齐键盘顶部需用）
    pub canvas_size: [f32; 2],
    /// 键盘分区宽度（像素）
    pub keyboard_width: f32,
    /// 顶标尺高度（像素）
    pub ruler_height: f32,
    /// 最大琴键索引
    pub max_key_index: f32,
    /// 力度颜色显示开关：0 = 关闭（保持基础色），非 0 = 按力度调整亮度
    ///
    /// 占原 12 字节 padding 的第一字（offset 52）；后 8 字节仍为对齐填充，
    /// 总大小保持 64 字节，WGSL `CameraUniform` 布局逐字对齐。
    pub velocity_color_enabled: u32,
    /// 对齐填充（保持 16 字节对齐，64 字节）
    pub _padding: [f32; 2],
}

/// 相机/视口参数（摄像头 uniform 的友好输入类型）
pub struct CameraParams {
    /// 滚动偏移 [scroll_x, scroll_y]
    pub scroll: [f32; 2],
    /// 缩放 [zoom_x, zoom_y]
    pub zoom: [f32; 2],
    /// 视口尺寸 [width, height]
    pub viewport: [f32; 2],
    /// 画布偏移 [x, y]
    pub offset: [f32; 2],
    /// 画布尺寸 [width, height]（纵向头部对齐键盘顶部）
    pub canvas_size: [f32; 2],
    /// 键盘分区宽度（像素）
    pub keyboard_width: f32,
    /// 顶标尺高度（像素）
    pub ruler_height: f32,
    /// 最大琴键索引
    pub max_key_index: f32,
    /// 力度颜色显示开关（钢琴卷帘文档音符层按力度调整亮度）
    pub velocity_color_enabled: bool,
}

impl CameraUniform {
    /// 从 [`CameraParams`] 构建摄像头 uniform。
    ///
    /// # 参数
    /// * `params` — 相机/视口参数集合
    #[must_use]
    pub const fn new(params: CameraParams) -> Self {
        Self {
            scroll: params.scroll,
            zoom: params.zoom,
            viewport_size: params.viewport,
            canvas_offset: params.offset,
            canvas_size: params.canvas_size,
            keyboard_width: params.keyboard_width,
            ruler_height: params.ruler_height,
            max_key_index: params.max_key_index,
            velocity_color_enabled: if params.velocity_color_enabled { 1 } else { 0 },
            _padding: [0.0; 2],
        }
    }
}

impl Default for CameraUniform {
    fn default() -> Self {
        Self {
            scroll: [0.0, 0.0],
            zoom: [1.0, 1.0],
            viewport_size: [0.0, 0.0],
            canvas_offset: [0.0, 0.0],
            canvas_size: [0.0, 0.0],
            keyboard_width: 0.0,
            ruler_height: 0.0,
            max_key_index: 0.0,
            velocity_color_enabled: 0,
            _padding: [0.0; 2],
        }
    }
}

/// 解析后的 cull 扫描区间：全局实例索引半开区间 `[start, end)`。
///
/// 由渲染循环按当前音轨段表把 UI 的轨道内候选区间映射而来；`prepare_pass`
/// 按 chunk 切分后逐区间分发 compute cull（空列表 = 本帧不扫描任何实例）。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CullRange {
    /// 全局实例索引起点（含）
    pub start: u32,
    /// 全局实例索引终点（不含）
    pub end: u32,
}

/// 裁剪 uniform 数据（每 chunk 一份，16 bytes）
///
/// storage binding 有 `max_storage_buffer_binding_size`（2GB-1）硬限制，
/// 超大数据按 chunk 切片绑定；`chunk_start`/`chunk_count` 描述本 chunk
/// 在全局实例数组中的范围，`instance_count` 为全局实例数（冗余诊断）。
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CullUniform {
    /// 全局实例总数（冗余诊断用）
    pub instance_count: u32,
    /// 本 chunk 在全局实例数组中的起始索引
    pub chunk_start: u32,
    /// 本 chunk 包含的实例数量
    pub chunk_count: u32,
    /// 对齐填充（保持 16 字节对齐）
    pub _padding: u32,
}

/// 合并的渲染 uniform 数据（Camera + Cull）
/// 用于单次上传，减少 CPU-GPU 往返
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct RenderUniform {
    /// 相机/视口 uniform
    pub camera: CameraUniform,
    /// 裁剪 uniform（chunk 范围描述）
    pub cull: CullUniform,
}

/// 视图状态 uniform：当前音轨 + 洋葱皮显示开关 + 静音位图
///
/// 统一全量渲染（2026-08-06）：洋葱皮 buffer 持有所有轨全部音符，
/// 「哪个轨是主音轨 / 哪些轨静音 / 是否显示洋葱皮」由本 uniform 低频更新
/// （切轨/静音/工具栏开关），GPU 数据零重传——shader 据 `current_track` 把主音轨
/// 染成主轨色、深度压到主音轨区（`MAIN_DEPTH_REGION_BITS`，覆盖全部洋葱皮轨道）；
/// 洋葱皮区按 PFA 反向 start_tick 深度排序，同起点由有序源索引直绘覆盖决胜。
///
/// 洋葱皮开关（2026-11-04）：`onion_visible = 0` 时**只有主音轨**实例落到视口内，
/// 其余轨实例退化为零面积几何（与静音轨同一技巧）——GPU 常驻数据不卸载、不失效，
/// 重新打开时只是把该字写回 1，**零重传、即时生效**（用户硬约束：GPU 模式下关闭
/// 洋葱皮不卸载数据，只不显示）。
///
/// 布局：`current_track`（track_idx+1，0=无）、`onion_visible`、2 个 u32 填充，
/// 之后是 2048 u32 静音位图（65536 轨上限，支持未来大编制工程）。
/// 字节布局与 shader `ViewState`（vec4 数组）严格一致：
/// 2048 u32 == 512 组 vec4。
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ViewState {
    /// 当前音轨编码：track_idx + 1（0 = 无主音轨）
    pub current_track: u32,
    /// 洋葱皮（非主音轨实例）是否可见：0 = 隐藏，非 0 = 显示
    ///
    /// 默认 0（工具栏开关默认关闭）：renderer 首帧 uniform 即隐藏洋葱皮，
    /// 与产品默认一致；打开时由 UI 线程发 `SetViewState` 写回 1。
    pub onion_visible: u32,
    /// 洋葱皮显示范围的 track_enc 下界（含）；`first > last` = 空区间
    ///
    /// 由工具栏「洋葱皮选项」下拉决定（全部 / 上一个 / 下一个 / 指定），
    /// 在 UI 侧解析成闭区间后写入——shader 只做区间比较，不懂业务模式。
    pub onion_first_track: u32,
    /// 洋葱皮显示范围的 track_enc 上界（含）
    pub onion_last_track: u32,
    /// 静音音轨位图：`muted_bits[t / 32]` 的 bit `t % 32` = 音轨 t 静音
    pub muted_bits: [u32; ViewState::MUTED_WORDS],
}

impl ViewState {
    /// 静音位图字数量（65536 轨上限，为超大编制工程预留）
    pub const MUTED_WORDS: usize = 2048;

    /// 空视图状态（无主音轨、洋葱皮**隐藏**、无静音）
    ///
    /// 洋葱皮默认隐藏 = 产品默认（工具栏开关默认关闭）：renderer 初始 uniform
    /// 即不显示洋葱皮，无需等待 UI 线程第一条消息。
    #[must_use]
    pub fn new() -> Self {
        Self {
            current_track: 0,
            onion_visible: 0,
            onion_first_track: 0,
            onion_last_track: 0,
            muted_bits: [0; Self::MUTED_WORDS],
        }
    }

    /// 设置洋葱皮（非主音轨实例）是否可见
    ///
    /// 只改 uniform 一个字，GPU 常驻实例数据不动（关闭不卸载、打开零重传）。
    pub fn set_onion_visible(&mut self, visible: bool) {
        self.onion_visible = u32::from(visible);
    }

    /// 设置洋葱皮显示范围（track_enc 闭区间；`first > last` = 空区间恒不命中）
    pub fn set_onion_range(&mut self, first: u32, last: u32) {
        self.onion_first_track = first;
        self.onion_last_track = last;
    }

    /// 设置音轨静音状态（越界防御：超出位图容量静默忽略）
    pub fn set_muted(&mut self, track: usize, muted: bool) {
        let word = track / 32;
        let bit = track % 32;
        if let Some(w) = self.muted_bits.get_mut(word) {
            if muted {
                *w |= 1 << bit;
            } else {
                *w &= !(1 << bit);
            }
        }
    }

    /// 查询音轨静音状态（越界返回 false）
    #[must_use]
    pub fn is_muted(&self, track: usize) -> bool {
        self.muted_bits
            .get(track / 32)
            .is_some_and(|w| (w >> (track % 32)) & 1 != 0)
    }
}

impl Default for ViewState {
    fn default() -> Self {
        Self::new()
    }
}

/// 间接绘制参数
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DrawIndirectArgs {
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_instance: u32,
    pub _padding: [u32; 4],
}

impl Default for DrawIndirectArgs {
    fn default() -> Self {
        Self {
            vertex_count: 4,
            instance_count: 0,
            first_vertex: 0,
            first_instance: 0,
            _padding: [0; 4],
        }
    }
}

/// 可见索引顶点属性布局 — 4 bytes u32 源实例索引
/// render pass 用该索引从 all_instances storage buffer 读取完整 NoteInstance。
pub const VISIBLE_INDEX_ATTRIBUTES: [wgpu::VertexAttribute; 1] = [wgpu::VertexAttribute {
    offset: 0,
    shader_location: 0,
    format: wgpu::VertexFormat::Uint32,
}];
