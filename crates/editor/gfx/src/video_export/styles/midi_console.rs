//! MidiConsole 复古终端 GPU 渲染器
//!
//! 将 MidiConsole 风格的字符网格（由 CPU 廉价构建）在 GPU 上栅格化：
//! - 字形图集（r8 覆盖率）在初始化时由 ab_glyph 烘焙一次并上传；
//! - 每帧仅上传网格单元（148×40 个 `CellGpu`，约 71KB）到只读存储缓冲；
//! - 全屏片元着色器完成字形采样、前/背景混合与 CRT 扫描线 + 移动高亮带；
//! - 输出 `Bgra8Unorm` 离屏纹理，由调用方同步读回 BGRA 字节后交给编码器。
//!
//! # 在导出架构中的位置
//!
//! 本渲染器目前**不在** gfx 渲染线程的 `RenderVideoFrame` / `ExportPipeline`
//! 链路上：主 crate 的导出线程（`MidiConsoleBackend::Gpu`）通过
//! [`MidiconsoleGpuContext`] 自建 `wgpu::Instance` + adapter + device，渲染后
//! 用 `map_async` 同步读回。它与钢琴卷帘/瀑布流/MIDITrail 的异步四槽读回
//! 是两套独立管线，属于已知结构债（见 `video_export/styles.rs` 的说明）。
//!
//! 迁移方向：让本渲染器在共享 `RenderContext` 上创建，输出纹理交给
//! `ExportPipeline` 统一读回；`CellGpu` 网格通过新的控制命令从导出线程送入
//! 渲染线程。完成前保留“失败回退 CPU”的既有行为。

mod font;
mod gpu;
mod render;
mod types;

pub use font::load_monospace_font;
pub use types::pack_rgb;

/// 网格列数（与 CPU 风格一致）
pub const GRID_COLS: usize = 148;
/// 网格行数（与 CPU 风格一致）
pub const GRID_ROWS: usize = 40;

/// 字形图集列数（覆盖 96 个 ASCII 可打印 + 1 个半块 ▌ + 余量）
const ATLAS_COLS: u32 = 16;
/// 字形图集行数
const ATLAS_ROWS: u32 = 7;
/// 图集单槽像素宽（输出 cell 的 2 倍，保证清晰）
const ATLAS_CELL_W: u32 = 20;
/// 图集单槽像素高
const ATLAS_CELL_H: u32 = 40;

/// CRT 后处理参数：CPU 栅格化与 GPU 着色器共用的单一来源。
///
/// CPU 侧在 `midi_console/cpu.rs::apply_crt_effect` 直接读这些常量；
/// GPU 侧通过 `Uniforms` 上传到着色器（着色器不再写死数值），
/// 避免两端各改一份导致视觉漂移。
pub mod crt {
    /// 每隔多少行出现一条扫描暗线
    pub const SCAN_PERIOD: u32 = 3;
    /// 扫描暗线压暗系数
    pub const SCAN_DARK: f32 = 0.82;
    /// 高亮扫描带每 tick 下移像素数
    pub const BAND_SPEED: f32 = 6.0;
    /// 高亮扫描带半宽（高斯）
    pub const BAND_WIDTH: f32 = 26.0;
    /// 高亮扫描带增益
    pub const BAND_STRENGTH: f32 = 0.28;
}

/// 单网格单元在 GPU 侧的数据布局（16 字节，storage 数组无填充歧义）
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CellGpu {
    /// 字符码点（空格 32 表示空单元）
    pub ch: u32,
    /// 前景色，打包为 0xRRGGBB
    pub fg: u32,
    /// 背景色，打包为 0xRRGGBB
    pub bg: u32,
    /// 填充对齐
    pub _pad: u32,
}

/// 片元着色器 uniform（64 字节，16 字节对齐）
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    grid_cols: u32,
    grid_rows: u32,
    cell_w: f32,
    cell_h: f32,
    atlas_cols: u32,
    atlas_rows: u32,
    atlas_cw: f32,
    atlas_ch: f32,
    frame_w: f32,
    frame_h: f32,
    band_center: f32,
    /// CRT：扫描线周期（行）
    scan_period: f32,
    /// CRT：扫描暗线压暗系数
    scan_dark: f32,
    /// CRT：高亮扫描带半宽（像素）
    band_width: f32,
    /// CRT：高亮扫描带增益
    band_strength: f32,
    _pad4: f32,
}

/// MidiConsole GPU 终端渲染器
pub struct MidiconsoleRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform_buffer: wgpu::Buffer,
    cells_buffer: wgpu::Buffer,
    output_texture: wgpu::Texture,
    output_texture_view: wgpu::TextureView,
    cell_w: f32,
    cell_h: f32,
    frame_w: u32,
    frame_h: u32,
    /// GPU→CPU 读回 staging（按需创建、跨帧复用，未映射时可直接再次 COPY_DST）。
    ///
    /// 旧实现每帧 `create_buffer_init(&vec![0; 8MB])`：既分配 8MB 又把 8MB 零值
    /// 上传到 GPU，随后立刻被 `copy_texture_to_buffer` 覆盖——纯浪费。
    staging: Option<wgpu::Buffer>,
}

/// GPU 渲染上下文（封装 wgpu 设备/队列与渲染器），供导出路径在多次帧之间复用。
///
/// 所有 wgpu 类型均封闭在 `lumino_gfx` 内部，调用方（如导出 handler）无需直接依赖 wgpu。
pub struct MidiconsoleGpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: MidiconsoleRenderer,
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod contract {
    use super::*;

    /// 着色器必须消费共享的 CRT uniform，而不是写死数值。
    #[test]
    fn shader_uses_shared_crt_uniforms() {
        const SHADER: &str = include_str!("../../shaders/midiconsole.wgsl");
        for name in ["scan_period", "scan_dark", "band_width", "band_strength"] {
            assert!(
                SHADER.contains(name),
                "midiconsole.wgsl 必须消费 U.{name}（CPU/GPU 共用 CRT 常量）"
            );
        }
    }

    /// uniform 布局必须保持 64 字节（16 字节对齐），新增字段不得改变契约。
    #[test]
    fn uniform_layout_is_64_bytes() {
        assert_eq!(std::mem::size_of::<Uniforms>(), 64);
    }

    /// CPU 与 GPU 的 CRT 常量值锁定（改值即视觉变更，必须同步验收）。
    #[test]
    fn crt_constants_are_locked() {
        assert_eq!(crt::SCAN_PERIOD, 3);
        assert_eq!(crt::SCAN_DARK, 0.82);
        assert_eq!(crt::BAND_SPEED, 6.0);
        assert_eq!(crt::BAND_WIDTH, 26.0);
        assert_eq!(crt::BAND_STRENGTH, 0.28);
    }
}
