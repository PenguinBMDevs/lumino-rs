use super::{ArrangementRenderer, CULL_WORKGROUP_SIZE, MAX_DISPATCH_X};

impl ArrangementRenderer {
    /// 运行音符 GPU 裁剪计算 pass（在渲染 pass 之前调用，需 `encoder`）
    ///
    /// 按 `prepare` 规划的区间逐次 dispatch（无计划/兜底 = 整份缓冲各一次）：
    /// cull 着色器按泳道映射 + 视口范围判定可见性，输出可见实例的全局源索引到
    /// `note_visible_buffer`，并以原子方式累加 `note_indirect_buffer` 的
    /// `instance_count`。绘制阶段据此 `draw_indirect` 一次性提交，CPU 零参与
    /// （消除此前每帧 ~67ms 的 CPU 逐音符重建）。
    pub fn run_cull(&self, encoder: &mut wgpu::CommandEncoder) {
        puffin::profile_scope!("arrangement::cull");
        crate::profiling::tracy_span!("gfx.arrangement.cull_encode");
        let Some(cull_bg) = self.note_cull_bind_group.as_ref() else {
            return;
        };
        if self.cull_dispatches.is_empty() {
            return;
        }

        let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("arrangement_note_cull_pass"),
            timestamp_writes: None,
        });
        compute_pass.set_pipeline(&self.note_cull_pipeline);
        for dispatch in &self.cull_dispatches {
            let slot_offset = (dispatch.slot as u64 * self.range_slot_align) as u32;
            compute_pass.set_bind_group(0, cull_bg, &[slot_offset]);
            let workgroup_count = dispatch.len.div_ceil(CULL_WORKGROUP_SIZE);
            let dispatch_y = workgroup_count.div_ceil(MAX_DISPATCH_X);
            compute_pass.dispatch_workgroups(dispatch.dispatch_cols, dispatch_y, 1);
        }
    }

    /// 绘制走带视图
    ///
    /// 绘制顺序：覆盖层背景（背景/lane/网格）→ 音符（GPU 裁剪结果 + `draw_indirect`）→
    /// 覆盖层前景（框选/ghost/指示线），保证音符位于 lane 之上、指示线位于音符之上。
    pub fn draw<'r>(&'r self, render_pass: &mut wgpu::RenderPass<'r>) {
        puffin::profile_scope!("arrangement::draw");
        crate::profiling::tracy_span!("gfx.arrangement.draw_encode");
        if self.overlay_count == 0 && !self.lod.active && self.note_draw_bind_group.is_none() {
            return;
        }

        // ── 覆盖层背景（背景/lane/网格）──
        if self.overlay_back_len > 0 {
            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &self.bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.overlay_buffer.inner().slice(..));
            render_pass.draw(0..6, 0..self.overlay_back_len);
        }

        // ── 音符：LOD 激活画 cell 网格，否则精确路径（cull 结果 draw_indirect）──
        if self.lod.active {
            if let Some(lod_bg) = self.lod.render_bind_group.as_ref() {
                crate::profiling::tracy_span!("gfx.arrangement.lod_draw_encode");
                render_pass.set_pipeline(&self.lod.render_pipeline);
                render_pass.set_bind_group(0, lod_bg, &[]);
                render_pass.draw(0..4, 0..self.lod.active_cells);
            }
        } else if let Some(draw_bg) = self.note_draw_bind_group.as_ref() {
            render_pass.set_pipeline(&self.note_pipeline);
            render_pass.set_bind_group(0, draw_bg, &[]);
            render_pass.set_vertex_buffer(0, self.note_visible_buffer.inner().slice(..));
            render_pass.draw_indirect(self.note_indirect_buffer.inner(), 0);
        }

        // ── 覆盖层前景（框选/ghost/指示线）──
        let front_start = self.overlay_back_len;
        let front_end = self.overlay_count;
        if front_end > front_start {
            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &self.bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.overlay_buffer.inner().slice(..));
            render_pass.draw(0..6, front_start..front_end);
        }
    }
}
