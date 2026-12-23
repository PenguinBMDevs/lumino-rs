use super::chunk::MAX_CHUNKS;
use crate::note_renderer::NoteRenderer;

impl NoteRenderer {
    /// 绘制音符列表（带裁剪）
    ///
    /// 每 chunk 一次 `draw_indirect`：cull shader 已将各 chunk 的可见实例数
    /// 写入独立槽位（`indirect_buffer` offset = idx × slot_align），
    /// 同时绑定对应 chunk 的可见实例切片（first_instance = 0，偏移由顶点缓冲切片提供）。
    pub fn draw<'r>(
        &'r self,
        render_pass: &mut wgpu::RenderPass<'r>,
        has_instances: bool,
        scissor_rect: Option<(u32, u32, u32, u32)>,
    ) {
        self.draw_with_pipeline(render_pass, has_instances, scissor_rect, false);
    }

    /// 纵向卷帘绘制（复用同缓冲，转置坐标，瀑布流风格的纵向流动）
    pub fn draw_vertical<'r>(
        &'r self,
        render_pass: &mut wgpu::RenderPass<'r>,
        has_instances: bool,
        scissor_rect: Option<(u32, u32, u32, u32)>,
    ) {
        self.draw_with_pipeline(render_pass, has_instances, scissor_rect, true);
    }

    /// VS cull 直绘（PREF-005）：每 chunk 一次普通 `draw(4 顶点 × chunk_len 实例)`。
    ///
    /// 与 [`NoteRenderer::draw`] 的差异：
    /// - 不读可见索引顶点缓冲（源索引来自 `@builtin(instance_index)`）；
    /// - 不读 indirect 参数（实例数由 CPU 按 chunk/区间给出）；
    /// - 可见性在 `vs_direct` 内判定 ⇒ **不需要 compute cull pass**。
    ///
    /// 关键性质：实例按源索引升序发出（`cull_ranges` 存在时只画候选区间，
    /// 否则整 chunk），同起点音符的「后画覆盖」因此确定；跨起点由 PFA 反向深度
    /// 决定，不依赖 cull workgroup 的随机槽位顺序。
    pub fn draw_direct<'r>(
        &'r self,
        render_pass: &mut wgpu::RenderPass<'r>,
        has_instances: bool,
        scissor_rect: Option<(u32, u32, u32, u32)>,
    ) {
        let Some(pipeline) = self.direct_pipeline.as_ref() else {
            // 该渲染器没有直绘管线：回退 cull + 可见索引路径，绝不静默不画
            self.draw_with_pipeline(render_pass, has_instances, scissor_rect, false);
            return;
        };
        puffin::profile_function!();
        if !has_instances || self.last_upload_count == 0 {
            return;
        }
        if let Some((x, y, width, height)) = scissor_rect {
            render_pass.set_scissor_rect(x, y, width, height);
        }
        render_pass.set_pipeline(pipeline);

        let count = self.last_upload_count as usize;
        let chunk_count = self
            .chunk_layout
            .chunk_count(count)
            .min(MAX_CHUNKS)
            .min(self.render_bind_groups.len());
        self.for_each_draw_range(count, chunk_count, |idx, start, end| {
            render_pass.set_bind_group(0, &self.render_bind_groups[idx], &[]);
            // 4 顶点（quad）× 区间实例；instance_index 含 first_instance 偏移，
            // 与 `chunk_info.chunk_start` 拼出同一源索引。
            render_pass.draw(0..4, start..end);
        });
    }

    /// 纵向卷帘的 VS 直绘（与 [`NoteRenderer::draw_direct`] 同义，改用转置管线）。
    ///
    /// 纵向复用同一实例缓冲、只换转置坐标入口（`onion_note_vertical.wgsl::vs_direct`
    /// / `note_vertical.wgsl::vs_direct`），因此「实例序 = 提交序 = 后来者居上」的
    /// z-order 保证与横向完全一致（§19.4）。
    ///
    /// 性能口径与横向相同：**无 compute cull pass、无每帧分配**；有 `cull_ranges`
    /// 时按候选区间与 chunk 交集逐段 `draw(4 × len)`，区间外实例不进入 VS。
    pub fn draw_direct_vertical<'r>(
        &'r self,
        render_pass: &mut wgpu::RenderPass<'r>,
        has_instances: bool,
        scissor_rect: Option<(u32, u32, u32, u32)>,
    ) {
        let Some(pipeline) = self.vertical_direct_pipeline.as_ref() else {
            // 无纵向直绘管线（导出无 depth 变体）：回退 cull 路径，绝不静默不画
            self.draw_with_pipeline(render_pass, has_instances, scissor_rect, true);
            return;
        };
        puffin::profile_function!();
        if !has_instances || self.last_upload_count == 0 {
            return;
        }
        if let Some((x, y, width, height)) = scissor_rect {
            render_pass.set_scissor_rect(x, y, width, height);
        }
        render_pass.set_pipeline(pipeline);

        let count = self.last_upload_count as usize;
        let chunk_count = self
            .chunk_layout
            .chunk_count(count)
            .min(MAX_CHUNKS)
            .min(self.render_bind_groups.len());
        self.for_each_draw_range(count, chunk_count, |idx, start, end| {
            render_pass.set_bind_group(0, &self.render_bind_groups[idx], &[]);
            render_pass.draw(0..4, start..end);
        });
    }

    /// 一次 VS 直绘的区间分发：`cull_ranges` 为 `None` 时整 chunk 绘制；有区间
    /// 计划时只绘制与 chunk 相交的子区间，按 chunk → 区间升序（即源索引升序）
    /// 发出 draw，保证同起点音符的 PFA 轨/事件序由后画覆盖决胜。
    pub(super) fn for_each_draw_range(
        &self,
        count: usize,
        chunk_count: usize,
        mut draw_range: impl FnMut(usize, u32, u32),
    ) {
        let chunk_count = chunk_count.min(MAX_CHUNKS);
        if let Some(ranges) = self.cull_ranges.as_deref() {
            for idx in 0..chunk_count {
                let (chunk_start, chunk_len) = self.chunk_layout.chunk_range(count, idx);
                if chunk_len == 0 {
                    continue;
                }
                let chunk_end = chunk_start.saturating_add(chunk_len);
                for range in ranges {
                    let start = (range.start as usize).max(chunk_start);
                    let end = (range.end as usize).min(chunk_end);
                    if end <= start {
                        continue;
                    }
                    let Ok(local_start) = u32::try_from(start - chunk_start) else {
                        continue;
                    };
                    let Ok(local_end) = u32::try_from(end - chunk_start) else {
                        continue;
                    };
                    draw_range(idx, local_start, local_end);
                }
            }
            return;
        }
        for idx in 0..chunk_count {
            let (_, chunk_len) = self.chunk_layout.chunk_range(count, idx);
            let len = chunk_len.min(u32::MAX as usize) as u32;
            if len > 0 {
                draw_range(idx, 0, len);
            }
        }
    }

    pub(super) fn draw_with_pipeline<'r>(
        &'r self,
        render_pass: &mut wgpu::RenderPass<'r>,
        has_instances: bool,
        scissor_rect: Option<(u32, u32, u32, u32)>,
        is_vertical: bool,
    ) {
        puffin::profile_function!();
        if !has_instances || self.last_upload_count == 0 {
            return;
        }

        if let Some((x, y, width, height)) = scissor_rect {
            render_pass.set_scissor_rect(x, y, width, height);
        }

        let pipeline = if is_vertical {
            &self.vertical_pipeline
        } else {
            &self.pipeline
        };
        render_pass.set_pipeline(pipeline);

        let count = self.last_upload_count as usize;
        let chunk_count = self.chunk_layout.chunk_count(count).min(MAX_CHUNKS);
        let bind_group_count = self
            .cull_bind_groups
            .len()
            .min(self.render_bind_groups.len());
        // 可见索引缓冲每个元素 4 bytes（u32），与 visible_index_buffer_layout 一致
        let index_size = std::mem::size_of::<u32>() as u64;
        for idx in 0..chunk_count.min(bind_group_count) {
            let (chunk_start, chunk_len) = self.chunk_layout.chunk_range(count, idx);
            let chunk_offset = (chunk_start as u64) * index_size;
            let chunk_bytes = (chunk_len as u64) * index_size;
            render_pass.set_bind_group(0, &self.render_bind_groups[idx], &[]);
            render_pass.set_vertex_buffer(
                0,
                self.visible_instance_buffer
                    .inner()
                    .slice(chunk_offset..chunk_offset + chunk_bytes),
            );
            let offset = self.chunk_layout.chunk_offset_bytes(idx);
            render_pass.draw_indirect(self.indirect_buffer.inner(), offset);
        }
    }
}
