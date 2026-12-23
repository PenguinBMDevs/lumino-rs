//! 钢琴瀑布流面板离屏渲染器（键盘底条 + 下落式音符）
//!
//! 将「下落式音符 + 底部钢琴键盘」绘制到一张离屏 `Rgba8Unorm` 纹理（`self.tex`），
//! 其纹理视图由 上一代 的 `shader` 图元在自身渲染通道内**直接采样合成**（GPU→GPU），
//! 不经过 CPU 读回、不经 `image::Handle`、不进 上一代 图集——因此与钢琴卷帘洋葱皮同样不闪烁。
//!
//! 关键约束（来自需求）：
//! - **音符数据禁止第二份拷贝**——直接 bind 渲染线程已持有的活体 GPU 音符实例缓冲
//!   （只读 `storage`），在面板 offscreen pass 中复用，不重新上传。
//! - **PFA 显示顺序**：可见索引按轨升序分段，分白键层/黑键层两趟绘制，层内深度取
//!   `start_tick`（同起点由轨升序后画覆盖）——与 PFA 画家序一致。
//! - **PFA 活跃键优先级**：同键取 `(start_tick, 轨下标)` 最大的正在发声音符颜色。
//! - **背景透明**：整张纹理以 alpha=0 清屏（不填白），瀑布流区域透出面板自身背景；
//!   仅音符与键盘键位为不透明像素。

use std::sync::Arc;

use lumino_gfx::GpuEpoch;
use wgpu;

// 子模块
mod compute;
mod ensure;
mod instances;
mod pipelines;
mod renderer;
mod scene;
mod shaders;

/// 键盘渲染配色（0..1 线性）
pub struct KeyboardColors {
    /// 白键填充色
    pub white: [f32; 4],
    /// 黑键填充色
    pub black: [f32; 4],
}

impl KeyboardColors {
    /// 纯黑白配色（白键纯白，黑键纯黑），无边框/缝隙
    pub fn pure() -> Self {
        Self {
            white: [1.0, 1.0, 1.0, 1.0],
            black: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

/// 键盘高度相对宽度的比例（面板宽度变化时高度联动）
///
/// 与视频导出渲染的瀑布流钢琴键盘保持一致：导出默认 1920×1080，
/// 键盘高 = 帧高 × 12% = 129.6px，键盘宽 = 帧宽 = 1920px，
/// → 高宽比 = 0.12 × (1080/1920) = 0.0675。
pub(crate) const KEY_HEIGHT_RATIO: f32 = 0.0675;
/// 键盘最小高度（像素）
pub(crate) const MIN_KEY_HEIGHT: f32 = 36.0;
/// 键盘最大高度（像素）
pub(crate) const MAX_KEY_HEIGHT: f32 = 140.0;
/// compute 工作组大小
const WORKGROUP_SIZE: u32 = 64;
/// 活跃键颜色缓冲支持的最大键数（覆盖 128 与 256 键两种模式）
const KEY_COUNT_MAX: u32 = 256;
/// 轨计数桶数（`track_enc = track_idx + 1`，高 16 位全范围）。
const TRACK_BUCKETS: u32 = 65536;
/// 每帧清零活跃键状态用的零缓冲（KEY_COUNT_MAX × u32）
const ZERO_KEYCOLORS: [u8; (KEY_COUNT_MAX as usize) * 4] = [0u8; (KEY_COUNT_MAX as usize) * 4];
/// 每帧清零轨计数用的零缓冲（TRACK_BUCKETS × u32）
static ZERO_TRACK_COUNTS: [u8; (TRACK_BUCKETS as usize) * 4] = [0u8; (TRACK_BUCKETS as usize) * 4];

/// 单个实例数据：clip 空间矩形（xy=min, zw=size）+ 填充色 + 键号（索引活跃键颜色）
#[repr(C)]
struct Instance {
    rect: [f32; 4],
    color: [f32; 4],
    key: u32,
}

/// 音符 uniform（std140：vec2 对齐 8，其余顺排，总 32 字节）
#[repr(C)]
pub(super) struct NoteUniforms {
    resolution: [f32; 2],
    zoom_x: f32,
    scroll_x: f32,
    current_track: u32,
    key_count: u32,
    keyboard_y: f32,
    /// 当前绘制层：0 = 白键层，1 = 黑键层。
    layer: u32,
}

/// 键盘 / 音符渲染管线及其 bind group layout。
pub(super) struct NoteRenderPipelines {
    /// 键盘底条管线
    pub(super) keyboard: wgpu::RenderPipeline,
    /// 下落式音符管线（间接绘制）
    pub(super) note: wgpu::RenderPipeline,
    /// 键盘着色器 bind group layout（key_colors storage read，仅顶点阶段）
    pub(super) keyboard_bgl: wgpu::BindGroupLayout,
    /// 音符 bind group layout（只读 storage 实例 + uniform + 可见索引）
    pub(super) note_bgl: wgpu::BindGroupLayout,
}

/// 单个 compute 阶段：管线 + bind group layout。
pub(super) struct ComputeStage {
    pub(super) pipeline: wgpu::ComputePipeline,
    pub(super) bgl: wgpu::BindGroupLayout,
}

/// 剔除 / 活跃键 compute 流水线（count → prefix → fill → keycolor）。
pub(super) struct KeyComputePipelines {
    pub(super) count: ComputeStage,
    pub(super) prefix: ComputeStage,
    pub(super) fill: ComputeStage,
    pub(super) keycolor: ComputeStage,
}

/// 跨帧复用的固定尺寸共享缓冲。
pub(super) struct SharedBuffers {
    /// 单位四边形顶点缓冲
    pub(super) quad: wgpu::Buffer,
    /// 白键层音符 uniform
    pub(super) uniform_white: wgpu::Buffer,
    /// 黑键层音符 uniform
    pub(super) uniform_black: wgpu::Buffer,
    /// 可见音符索引缓冲（storage，容量随音符数增长）
    pub(super) visible_indices: wgpu::Buffer,
    /// 间接绘制参数缓冲 [vertex_count, instance_count, first_vertex, first_instance]
    pub(super) draw_args: wgpu::Buffer,
    /// 活跃键颜色缓冲（storage，KEY_COUNT_MAX × u32，packed 0xRRGGBBAA）
    pub(super) key_colors: wgpu::Buffer,
    /// 每键活跃最大起点（f32 正位模式，atomicMax 聚合）
    pub(super) key_max_start: wgpu::Buffer,
    /// 每键活跃最大轨（atomicMax 聚合）
    pub(super) key_max_track: wgpu::Buffer,
    /// 每轨可见音符计数 / 前缀槽位（TRACK_BUCKETS × u32）
    pub(super) track_counts: wgpu::Buffer,
    /// 键色 compute 间接调度参数 + 可见总数（[groups,1,1,total]）
    pub(super) keycolor_args: wgpu::Buffer,
}

/// 钢琴瀑布流离屏渲染器（持有管线与共享缓冲，跨帧复用纹理/实例缓冲）
pub struct KeyboardRenderer {
    /// 键盘 / 音符渲染管线
    render: NoteRenderPipelines,
    /// 剔除 / 键色 compute 流水线
    compute: KeyComputePipelines,
    /// 跨帧复用缓冲
    buffers: SharedBuffers,
    /// 离屏目标纹理（跨帧复用，尺寸变化才重建）；其视图交给 上一代 shader 图元直接采样合成
    tex: Option<wgpu::Texture>,
    /// `tex` 的视图（跨帧复用）；上一代 shader 图元持有其 `Arc` 克隆，在自身渲染通道内采样。
    /// 用 `Arc` 包裹以便跨帧/跨图元共享，且纹理重建时旧视图仍可被在途图元安全引用。
    tex_view: Option<Arc<wgpu::TextureView>>,
    /// 离屏深度纹理（与 `tex` 同尺寸；即按键层重清，深度 = start_tick / 2^33）
    depth_tex: Option<wgpu::Texture>,
    /// `depth_tex` 的视图（每趟清 1.0，音符写入，键盘只读恒通过）
    depth_view: Option<wgpu::TextureView>,
    /// 已分配的纹理尺寸与可见索引容量（用于判定是否需要重建）
    last_w: u32,
    last_h: u32,
    last_count: u32,
    /// 键盘实例缓冲（持久化复用）
    ///
    /// 键盘几何仅依赖 `width/height/key_count`，与滚动/缩放无关；旧实现每帧
    /// `create_buffer_init` 新建并立即 drop，触发驱动延迟释放，在播放自动滚动
    /// （scroll_x 每帧变化→签名变化→每帧 render_scene）时造成突发性 GPU 尖刺。
    /// 现跨帧复用，三者任一变化时才重建。
    instance_buffer: Option<wgpu::Buffer>,
    /// 实例缓冲对应的尺寸/键数（用于判定是否需要重建）
    inst_w: u32,
    inst_h: u32,
    inst_keys: u32,
    /// 创建时所属 GPU 代次（REND-019 PR-B：跨代次判废——调用方在 ensure
    /// 路径比对 `gpu_epoch()`，失配即丢弃重建，走既有懒创建路径）
    epoch: GpuEpoch,
}

impl KeyboardRenderer {
    /// 创建时所属 GPU 代次（REND-019 PR-B）。
    pub(crate) fn gpu_epoch(&self) -> GpuEpoch {
        self.epoch
    }
}
