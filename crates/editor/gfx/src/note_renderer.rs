pub mod types;

use crate::gpu_resource_tracker::TrackedBuffer;

pub use types::{
    CameraParams, CameraUniform, CullRange, CullUniform, NOTE_BORDER_PX_MASK, NOTE_TRACK_ENC_SHIFT,
    NOTE_VELOCITY_MASK, NOTE_VELOCITY_SHIFT, NoteInstance, PREVIEW_BORDER_SENTINEL, RenderUniform,
    ViewState, border_px, calculate_border_width, encode_border_width, note_velocity,
    pack_key_color, track_enc, unpack_key_color, with_velocity,
};

// 子模块
mod buffer;
mod chunk;
mod draw;
mod events;
mod init;
mod pipeline;
mod point;
mod prepare;

#[cfg(test)]
mod tests;

/// 音符渲染器 - 使用 wgpu 实例化渲染高效绘制大量音符
pub struct NoteRenderer {
    /// GPU 音符缓冲区
    gpu_note_buffer: crate::gpu_note_buffer::GpuNoteBuffer,
    /// 渲染管线（横向）
    pipeline: wgpu::RenderPipeline,
    /// 渲染管线（纵向，复用同缓冲仅转置坐标，瀑布流风格）
    vertical_pipeline: wgpu::RenderPipeline,
    /// 计算管线 (用于裁剪，横向)
    cull_pipeline: wgpu::ComputePipeline,
    /// 计算管线（纵向转置版）
    vertical_cull_pipeline: wgpu::ComputePipeline,
    /// 可见实例缓冲区 (裁剪后)
    visible_instance_buffer: TrackedBuffer,
    /// 间接绘制参数缓冲区
    indirect_buffer: TrackedBuffer,
    /// 间接绘制初始化模板（每帧重置用，init 时预计算，避免每帧堆分配）
    indirect_template: Vec<u8>,
    /// 当前绑定是否为外部权威缓冲（视频导出直绑主缓冲用）。
    ///
    /// 为 true 时 cull/render bind 指向外部源，`upload_instances`/`prepare_notes`
    /// 会将其复位（自有数据覆盖外部绑定）。导出流程据此在直绑与上传回退间互斥。
    external_bound: bool,
    /// 当前缓冲区容量（实例数量）
    capacity: usize,
    /// 最大缓冲区容量（受 GPU max_storage_buffer_binding_size 限制）
    ///
    /// 用户硬约束：不得限制 GPU 内存使用——不再用于截断/封顶，
    /// 保留字段用于诊断/统计（记录硬件限制信息）。
    #[allow(dead_code)]
    max_capacity: usize,
    /// 上次实际上传的实例数量（用于准备 pass 调度 compute）
    last_upload_count: u32,
    /// 视口 uniform 缓冲区
    viewport_buffer: TrackedBuffer,
    /// 视图状态 uniform 缓冲区（当前音轨 + 静音位图，切轨/静音零重传）
    view_state_buffer: TrackedBuffer,
    /// 裁剪 uniform 缓冲区（MAX_CHUNKS × slot_align 槽位，每 chunk 一条）
    cull_uniform_buffer: TrackedBuffer,
    /// cull uniform 缓冲区总字节数（绑定 offset 越界断言用）
    cull_uniform_buffer_size: u64,
    /// cull 范围裁剪 uniform 缓冲区（MAX_RANGE_SLOTS × slot_align；动态 offset 绑定）
    range_uniform_buffer: TrackedBuffer,
    /// 本帧已解析的 cull 扫描区间（`None` = 旧全量 chunk cull；`Some(vec![])` = 跳过整帧）
    ///
    /// 仅由渲染循环每帧通过 [`Self::set_cull_ranges`] 写入；测试/导出直接调用
    /// `prepare_pass` 时保持 `None`。
    cull_ranges: Option<Vec<types::CullRange>>,
    /// 每帧复用 cull dispatch 规划暂存（避免热路径 Vec 反复分配）
    cull_dispatch_scratch: Vec<prepare::cull_dispatch::CullDispatch>,
    /// 渲染 Bind groups（每 chunk 一个，storage binding 2GB 上限分块规避）
    render_bind_groups: Vec<wgpu::BindGroup>,
    /// 计算 Bind groups（每 chunk 一个，storage binding 2GB 上限分块规避）
    cull_bind_groups: Vec<wgpu::BindGroup>,
    /// 渲染 Bind group layout
    render_bind_group_layout: wgpu::BindGroupLayout,
    /// 计算 Bind group layout
    cull_bind_group_layout: wgpu::BindGroupLayout,
    /// storage binding 分块布局（跨硬件自适应）
    chunk_layout: chunk::ChunkLayout,
    /// 点图元直绘管线（亚像素档位，见 `point.rs`）。
    ///
    /// 仅横向洋葱皮渲染器创建（预览层/导出无 depth 变体保持 `None`，
    /// `draw_points` 会回退 quad 路径）。
    point_pipeline: Option<wgpu::RenderPipeline>,
    /// VS cull 直绘管线（PREF-005，见 `shaders/onion_note.wgsl::vs_direct`）。
    ///
    /// 与点管线同样的创建范围（横向洋葱皮 + depth）；`draw_direct` 在缺失时
    /// 回退 cull + 可见索引路径。
    direct_pipeline: Option<wgpu::RenderPipeline>,
    /// 纵向卷帘的 VS 直绘管线（见 `shaders/note_vertical.wgsl::vs_direct`）。
    ///
    /// **只为预览层创建**（`needs_depth && !is_onion`）：预览实例深度恒为 0.0，
    /// 必须靠提交序决定重叠区赢家（后来者居上，§19）；洋葱皮纵向仍走 cull 路径，
    /// 不为它多付一次大 shader 的管线编译（启动时间敏感）。
    vertical_direct_pipeline: Option<wgpu::RenderPipeline>,
}

impl NoteRenderer {
    /// 初始缓冲区容量
    const INITIAL_CAPACITY: usize = crate::constants::rendering::INITIAL_INSTANCE_CAPACITY;
    /// 顶点着色器代码 (WGSL)：契约 + 共享入口 + 横向几何（见 `crate::shader::NOTE_SHADER_WGSL`）。
    const VERTEX_SHADER: &'static str = crate::shader::NOTE_SHADER_WGSL;
    /// 纵向卷帘顶点着色器代码（转置几何，复用 MIDI GPU 数据改变绘制方式）。
    const VERTEX_SHADER_VERTICAL: &'static str = crate::shader::NOTE_SHADER_VERTICAL_WGSL;
    /// 洋葱皮顶点着色器代码 (WGSL)：契约 + 共享裁决 + 横向入口。
    const ONION_SHADER: &'static str = crate::shader::ONION_NOTE_SHADER_WGSL;
    /// 洋葱皮纵向顶点着色器代码（转置几何，主轨蓝/静音裁剪完移植）。
    const ONION_SHADER_VERTICAL: &'static str = crate::shader::ONION_NOTE_SHADER_VERTICAL_WGSL;
    /// 计算着色器代码 (WGSL)：共享前导 + 横向变体入口，见 `crate::shader::CULL_SHADER_WGSL`。
    const CULL_SHADER: &'static str = crate::shader::CULL_SHADER_WGSL;
    /// 纵向卷帘裁剪着色器代码（转置版）：共享前导 + 纵向变体入口。
    const CULL_SHADER_VERTICAL: &'static str = crate::shader::CULL_SHADER_VERTICAL_WGSL;

    /// 获取上次上传的实例数量（用于诊断）
    pub fn last_upload_count(&self) -> u32 {
        self.last_upload_count
    }

    /// 是否具备 VS 直绘管线（决定绘制前的准备入口，见 `render_pass` 分支）。
    ///
    /// - `true`：`prepare_direct`（只写相机 uniform，**不跑 cull**）+ `draw_direct`；
    /// - `false`：**必须**走 `prepare_pass`（compute cull 写入 indirect 参数）+ `draw`，
    ///   否则 `draw_indirect` 的参数永不写入，一个音符都不画
    ///   （取证见 `note_renderer/export_path_tests`）。
    ///
    /// 视频导出变体按 `needs_depth=false` 创建，无直绘管线 → 走 cull 路径。
    pub fn has_direct_pipeline(&self) -> bool {
        self.direct_pipeline.is_some()
    }

    /// 是否具备纵向 VS 直绘管线（洋葱皮/预览纵向有序绘制判定用）。
    pub fn has_vertical_direct_pipeline(&self) -> bool {
        self.vertical_direct_pipeline.is_some()
    }

    /// 获取可见索引缓冲区的 GPU 字节占用（用于诊断）
    pub fn visible_buffer_size(&self) -> u64 {
        self.visible_instance_buffer.size()
    }

    /// 获取实例缓冲区的 GPU 字节占用（用于诊断）
    pub fn instance_buffer_size(&self) -> u64 {
        self.gpu_note_buffer.gpu_memory_usage() as u64
    }

    /// 暴露活体音符实例缓冲与实例数，供侧边瀑布流面板复用（禁止第二份拷贝）。
    ///
    /// 返回 `(buffer 克隆, 实例数)`；buffer 为只读 `storage`，与渲染线程同源同缓冲，
    /// 面板 offscreen 管线直接 bind 该缓冲即可，无需重新上传音符数据。
    pub fn gpu_note_buffer_for_sharing(&self) -> (wgpu::Buffer, u32) {
        (
            self.gpu_note_buffer.buffer().clone(),
            self.gpu_instance_count() as u32,
        )
    }

    /// 设置本帧候选扫描/绘制区间（渲染循环每帧调用）：
    /// - `None`：旧全量 chunk 路径（有序直绘整 chunk / cull 全量）；
    /// - `Some(ranges)`：只处理这些全局实例区间（空列表 = 本帧不处理任何实例）。
    ///
    /// 有序直绘据此只对候选区间发 draw（保持源索引升序，不丢同起点 PFA 顺序），
    /// compute cull 据此只 dispatch 候选区间；可见性/深度/轨道闸门仍由 shader 判定。
    pub fn set_cull_ranges(&mut self, ranges: Option<Vec<CullRange>>) {
        self.cull_ranges = ranges;
    }

    /// 当前是否存在候选区间计划（有序直绘/裁剪均可据此跳过区间外实例）。
    #[must_use]
    pub fn has_cull_ranges(&self) -> bool {
        self.cull_ranges.is_some()
    }

    /// 更新视图状态（当前音轨 + 洋葱皮开关 + 静音位图）
    ///
    /// 统一全量渲染（2026-08-06）：主音轨 = 洋葱皮 buffer 中 `current_track`
    /// 编码（track_idx+1）对应的段。切轨/静音/洋葱皮开关变化只更新本 uniform，
    /// **GPU 音符数据零重传**（颜色/深度/可见性由 shader 动态判定）。
    ///
    /// `current_track` 为 track_idx+1 编码（0 = 无主音轨），
    /// `muted_tracks` 为静音音轨索引列表（shader 中静音轨仅主轨身份时显示），
    /// `onion_visible` 为洋葱皮全局开关（`false` → 只有主音轨落到视口内，
    /// 其余轨实例退化零面积几何，数据仍常驻显存）。
    /// `onion_range` 为洋葱皮显示范围的 track_enc 闭区间
    /// （`(first, last)`，`first > last` = 空区间），由 UI 按工具栏下拉模式解析。
    pub fn set_view_state(
        &self,
        queue: &wgpu::Queue,
        current_track: u32,
        muted_tracks: &[usize],
        onion_visible: bool,
        onion_range: (u32, u32),
    ) {
        let mut state = crate::note_renderer::types::ViewState::new();
        state.current_track = current_track;
        state.set_onion_visible(onion_visible);
        state.set_onion_range(onion_range.0, onion_range.1);
        for &track in muted_tracks {
            state.set_muted(track, true);
        }
        queue.write_buffer(
            self.view_state_buffer.inner(),
            0,
            bytemuck::cast_slice(std::slice::from_ref(&state)),
        );
    }
}

#[cfg(test)]
mod inline_tests {
    use super::*;
    use crate::note_renderer::types::DrawIndirectArgs;

    /// 测试 NoteInstance 创建和属性访问
    #[test]
    fn test_note_instance_creation() {
        // border_width = 4（wasabi 风格）
        let instance = NoteInstance::new(100.0, 60u8, 200.0, [1.0, 0.5, 0.0, 0.8], 4);

        assert_eq!(instance.start_length, [100.0, 200.0]);
        assert_eq!(instance.border_width, 4);
        // key_color 解包验证：低 8 位 = key, 高 24 位 = RGB
        let (key, unpacked) = crate::note_renderer::types::unpack_key_color(instance.key_color);
        assert_eq!(key, 60);
        assert!((unpacked[0] - 1.0).abs() < 0.01);
        assert!((unpacked[1] - 0.5).abs() < 0.01);
        assert!(unpacked[2].abs() < 0.01);
        // alpha 在 key_color 编码中不存（与 wasabi 一致），恒为 1.0
        assert!((unpacked[3] - 1.0).abs() < 0.01);
    }

    /// 测试 NoteInstance 字节大小 = 16（与 wasabi NoteVertex 一致）
    #[test]
    fn test_note_instance_size_16_bytes() {
        assert_eq!(std::mem::size_of::<NoteInstance>(), 16);
    }

    /// 测试预览音符哨兵值
    #[test]
    fn test_preview_sentinel() {
        let preview = NoteInstance::new_preview(0.0, 0u8, 100.0, [1.0; 4]);
        assert_eq!(preview.border_width, PREVIEW_BORDER_SENTINEL);
    }

    /// 测试 CameraUniform 默认值
    #[test]
    fn test_camera_uniform_default() {
        let camera = CameraUniform {
            scroll: [0.0, 0.0],
            zoom: [1.0, 20.0],
            viewport_size: [800.0, 600.0],
            canvas_offset: [0.0, 0.0],
            canvas_size: [800.0, 600.0],
            keyboard_width: 60.0,
            ruler_height: 30.0,
            max_key_index: 127.0,
            velocity_color_enabled: 0,
            _padding: [0.0; 2],
        };

        assert_eq!(camera.scroll, [0.0, 0.0]);
        assert_eq!(camera.zoom, [1.0, 20.0]);
        assert_eq!(camera.viewport_size, [800.0, 600.0]);
    }

    /// 测试 CullUniform 创建
    #[test]
    fn test_cull_uniform_creation() {
        let cull = CullUniform {
            instance_count: 1000,
            chunk_start: 0,
            chunk_count: 1000,
            _padding: 0,
        };

        assert_eq!(cull.instance_count, 1000);
        assert_eq!(cull.chunk_start, 0);
        assert_eq!(cull.chunk_count, 1000);
    }

    /// 测试常量配置
    #[test]
    fn test_constants() {
        use crate::constants::rendering;

        const { assert!(rendering::INITIAL_INSTANCE_CAPACITY >= 65536) };
        const { assert!(rendering::BUFFER_GROWTH_FACTOR == 2) };
    }

    /// 测试 DrawIndirectArgs 默认值
    #[test]
    fn test_draw_indirect_args_default() {
        let args = DrawIndirectArgs::default();

        assert_eq!(args.vertex_count, 4);
        assert_eq!(args.instance_count, 0);
        assert_eq!(args.first_vertex, 0);
        assert_eq!(args.first_instance, 0);
    }

    /// 测试 ViewState 与 WGSL 结构体内存布局一致：
    /// 4 bytes current_track + 4 bytes onion_visible + 8 bytes padding
    /// + 2048 u32 静音位图 = 8208 bytes。
    #[test]
    fn test_view_state_byte_layout() {
        assert_eq!(std::mem::size_of::<ViewState>(), 8208);
        assert_eq!(std::mem::offset_of!(ViewState, current_track), 0);
        assert_eq!(std::mem::offset_of!(ViewState, onion_visible), 4);
        assert_eq!(std::mem::offset_of!(ViewState, muted_bits), 16);
    }

    /// 洋葱皮开关是 uniform 里的独立字：默认隐藏（产品默认），
    /// 置位后 `!= 0`（shader 侧 `onion_visible != 0u` 判定）。
    #[test]
    fn test_view_state_onion_visible_flag() {
        let mut state = ViewState::new();
        assert_eq!(state.onion_visible, 0, "ViewState 默认必须隐藏洋葱皮");
        state.set_onion_visible(true);
        assert_eq!(state.onion_visible, 1);
        state.set_onion_visible(false);
        assert_eq!(state.onion_visible, 0);
    }

    /// 测试 ViewState 静音位图与 shader 位索引一致（覆盖跨 vec4 边界）。
    #[test]
    fn test_view_state_muted_bit_layout_matches_shader() {
        let mut state = ViewState::new();
        // 设置若干边界轨道：0, 31, 32, 127, 128, 4095, 65535
        for &track in &[0usize, 31, 32, 127, 128, 4095, 65535] {
            state.set_muted(track, true);
            assert!(state.is_muted(track), "轨道 {track} 应被标记为静音");
        }
        // 未设置的轨道保持非静音
        assert!(!state.is_muted(1));
        assert!(!state.is_muted(30));
        assert!(!state.is_muted(33));
        assert!(!state.is_muted(126));
        assert!(!state.is_muted(129));
        assert!(!state.is_muted(4094));
        assert!(!state.is_muted(65534));
        // 越界轨道应被静默忽略（超过 65536）
        state.set_muted(65536, true);
        assert!(!state.is_muted(65536));
    }

    /// 测试 calculate_border_width 复刻 wasabi `utils::calculate_border_width`
    /// 公式：`((width_pixels / keys_len) / 12.0).clamp(1.0, 5.0).round() * 2.0`
    #[test]
    fn test_calculate_border_width_wasabi_parity() {
        use crate::calculate_border_width;
        // keys_len <= 0 → 0（防御）
        assert_eq!(calculate_border_width(800.0, 0.0), 0);
        assert_eq!(calculate_border_width(800.0, -1.0), 0);

        // 典型钢琴卷帘：800px / 88 键 → pixels_per_key ≈ 9.09 → /12 ≈ 0.76 → clamp 1.0 → *2 = 2
        assert_eq!(calculate_border_width(800.0, 88.0), 2);

        // zoom_y = 24 px/key（用户提到的 4 像素场景）：24/12 = 2.0 → round 2 → *2 = 4
        assert_eq!(calculate_border_width(24.0 * 12.0, 12.0), 4);

        // 极度放大：pixels_per_key = 66.7 → /12 ≈ 5.56 → clamp 5.0 → *2 = 10
        assert_eq!(calculate_border_width(800.0, 12.0), 10);

        // 边界：pixels_per_key/12 恰好 = 5.0 → clamp 不触发 → round 5 → *2 = 10
        assert_eq!(calculate_border_width(60.0 * 12.0, 12.0), 10);
    }
}
