use super::*;

// ───────────────────────── 预览图导出（手动运行） ─────────────────────────
//
// 用法：cargo test -p lumino-gfx --lib preview_keyboard -- --ignored --nocapture
// 产物：%TEMP%\lumino_miditrail_preview\ 下 legacy/driven 全帧 + 键盘条带 + 差异图。

/// 键盘预览场景：128 键全覆盖 + 近键盘音符（最大限度暴露琴键与音符的遮挡关系）。
fn keyboard_preview_scene(tick: u32) -> Vec<NoteInstance> {
    let mut notes = dense_scene();
    // 每键一枚从键盘平面附近开始的音符（active：按下高亮 + 立方体压住键盘区上沿）。
    for k in 0..128u32 {
        notes.push(NoteInstance::new(
            (tick + 20 * (k % 4)) as f32,
            k as u8,
            140.0 + (k % 5) as f32 * 60.0,
            [0.9, 0.25, 0.2, 1.0],
            0,
        ));
    }
    notes
}

/// 写 RGBA8 PNG（预览诊断用）。
fn write_rgba_png(path: &std::path::Path, px: &[u8], w: u32, h: u32) {
    let file = std::fs::File::create(path).expect("创建 PNG 文件应成功");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("写 PNG 头应成功");
    writer.write_image_data(px).expect("写 PNG 数据应成功");
}

/// 取行区间 [y0, y1) 的 RGBA 子图。
fn crop_rows(px: &[u8], w: u32, y0: u32, y1: u32) -> Vec<u8> {
    let stride = (w * 4) as usize;
    let mut out = Vec::with_capacity(stride * (y1 - y0) as usize);
    out.extend_from_slice(&px[stride * y0 as usize..stride * y1 as usize]);
    out
}

/// 两图逐通道绝对差（×4 增益，肉眼可辨）+ 差异统计；alpha 恒 255（差异图不透明）。
fn diff_amplified(a: &[u8], b: &[u8]) -> (Vec<u8>, usize, u8) {
    let mut out = Vec::with_capacity(a.len());
    let mut over8 = 0usize;
    let mut max = 0u8;
    for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()) {
        for c in 0..3 {
            let d = pa[c].abs_diff(pb[c]);
            max = max.max(d);
            if d > 8 {
                over8 += 1;
            }
            out.push((d as u32 * 4).min(255) as u8);
        }
        out.push(255);
    }
    (out, over8, max)
}

/// 预览渲染会话：固定设备/画布/输入，按路径各渲一帧并回读。
struct PreviewSession<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    uniform: &'a MiditrailUniformGpu,
    paint_notes: &'a [NoteInstance],
    width: u32,
    height: u32,
}

impl PreviewSession<'_> {
    /// legacy 路径（`render_from_instances`）渲一帧并回读。
    fn render_legacy(
        &self,
        renderer: &mut MiditrailRenderer,
        labels: FrameLabels,
        missing: &'static str,
    ) -> Vec<u8> {
        let (render_label, readback_label) = labels;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some(render_label),
            });
        renderer.render_from_instances(
            self.device,
            self.queue,
            &mut encoder,
            self.uniform,
            self.paint_notes,
        );
        self.queue.submit(std::iter::once(encoder.finish()));
        self.readback_frame(renderer, readback_label, missing)
    }

    /// driven 路径（`render_gpu_driven`）渲一帧并回读。
    fn render_driven(
        &self,
        renderer: &mut MiditrailRenderer,
        labels: FrameLabels,
        missing: &'static str,
    ) -> Vec<u8> {
        let (render_label, readback_label) = labels;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some(render_label),
            });
        renderer.render_gpu_driven(
            self.device,
            self.queue,
            &mut encoder,
            self.uniform,
            self.paint_notes,
        );
        self.queue.submit(std::iter::once(encoder.finish()));
        self.readback_frame(renderer, readback_label, missing)
    }

    /// 从渲染器输出纹理回读一帧像素。
    fn readback_frame(
        &self,
        renderer: &MiditrailRenderer,
        readback_label: &'static str,
        missing: &'static str,
    ) -> Vec<u8> {
        let texture = renderer.output_texture().expect(missing);
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some(readback_label),
            });
        readback_pixels(
            self.device,
            self.queue,
            encoder,
            texture,
            self.width,
            self.height,
        )
    }
}

/// 导出路径（cull compact 直绑 + GPU 活跃聚合）的一次准备与渲染。
struct ExportPreview<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    uniform: &'a MiditrailUniformGpu,
    renderer: MiditrailRenderer,
    compact: wgpu::Buffer,
    total: usize,
    active: [u32; crate::KEY_BUCKETS],
}

impl<'a> ExportPreview<'a> {
    /// `seed_resident` → `cull_prepare` → 取走 FILL 后的 compact 缓冲。
    fn prepare(
        device: &'a wgpu::Device,
        queue: &'a wgpu::Queue,
        uniform: &'a MiditrailUniformGpu,
        notes: &[NoteInstance],
        tick_end: u32,
    ) -> Self {
        let mut renderer = MiditrailRenderer::new(device);
        renderer.seed_resident(device, queue, notes);
        let prepared = renderer
            .cull_prepare(
                device,
                queue,
                CullWindow {
                    tick_start: uniform.tick,
                    tick_end,
                    key_count: uniform.key_count as usize,
                },
                crate::CullActiveParams {
                    ticks_per_second: uniform.ticks_per_second,
                    fps: uniform.fps,
                },
            )
            .expect("cull_prepare 应成功");
        let compact = renderer
            .cull_compact_buffer()
            .cloned()
            .expect("FILL 后 compact 应就绪");
        Self {
            device,
            queue,
            uniform,
            renderer,
            compact,
            total: prepared.total,
            active: prepared.active,
        }
    }

    /// 渲一帧并回读像素。
    fn render_pixels(&mut self, labels: FrameLabels, missing: &'static str) -> Vec<u8> {
        let (render_label, readback_label) = labels;
        let device = self.device;
        let queue = self.queue;
        let uniform = self.uniform;
        let compact = &self.compact;
        let total = self.total;
        let active = &self.active;
        let renderer = &mut self.renderer;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some(render_label),
        });
        renderer.render_gpu_driven_from_compact(
            device,
            queue,
            &mut encoder,
            uniform,
            compact,
            total,
            active,
        );
        queue.submit(std::iter::once(encoder.finish()));
        let texture = renderer.output_texture().expect(missing);
        let encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some(readback_label),
        });
        readback_pixels(
            device,
            queue,
            encoder,
            texture,
            uniform.frame_width,
            uniform.frame_height,
        )
    }
}

/// 本次预览的全部回读帧（RGBA8，无行 padding）。
struct PreviewFrames {
    legacy: Vec<u8>,
    driven: Vec<u8>,
    legacy_flat: Vec<u8>,
    driven_flat: Vec<u8>,
    export: Vec<u8>,
    export_flat: Vec<u8>,
}

/// 写出全帧 / 键盘条带 / 放大差异图，打印 flat 统计，返回（全帧超8通道数, 最大差）。
fn write_preview_outputs(
    dir: &std::path::Path,
    frames: &PreviewFrames,
    width: u32,
    height: u32,
) -> (usize, u8) {
    // 键盘条带 = 底部 30%（琴键 + 其上方近场音符）。
    let kb_y0 = height * 70 / 100;
    std::fs::create_dir_all(dir).expect("创建预览目录应成功");
    write_rgba_png(&dir.join("legacy_full.png"), &frames.legacy, width, height);
    write_rgba_png(&dir.join("driven_full.png"), &frames.driven, width, height);
    write_rgba_png(
        &dir.join("legacy_keyboard.png"),
        &crop_rows(&frames.legacy, width, kb_y0, height),
        width,
        height - kb_y0,
    );
    write_rgba_png(
        &dir.join("driven_keyboard.png"),
        &crop_rows(&frames.driven, width, kb_y0, height),
        width,
        height - kb_y0,
    );
    write_rgba_png(&dir.join("export_full.png"), &frames.export, width, height);
    write_rgba_png(
        &dir.join("export_keyboard.png"),
        &crop_rows(&frames.export, width, kb_y0, height),
        width,
        height - kb_y0,
    );
    write_rgba_png(
        &dir.join("export_flat_full.png"),
        &frames.export_flat,
        width,
        height,
    );
    write_rgba_png(
        &dir.join("export_flat_keyboard.png"),
        &crop_rows(&frames.export_flat, width, kb_y0, height),
        width,
        height - kb_y0,
    );
    let (diff_full, over8, max_diff) = diff_amplified(&frames.legacy, &frames.driven);
    write_rgba_png(&dir.join("diff_full.png"), &diff_full, width, height);
    // 生产默认（flat）：同画家序输入下应逐位一致（0 = 完全一致）。
    let (flat_diff, flat_over8, flat_max) =
        diff_amplified(&frames.legacy_flat, &frames.driven_flat);
    write_rgba_png(&dir.join("diff_flat.png"), &flat_diff, width, height);
    println!("PREVIEW_FLAT over8={flat_over8} max={flat_max}");
    (over8, max_diff)
}

/// 统计 `a` 与 `b` 的差异像素数（任一通道差 >8 记一像素），按键盘区/其余区拆分。
fn count_diff_pixels(a: &[u8], b: &[u8], width: u32, height: u32, kb_y0: u32) -> (usize, usize) {
    let mut kb_diff = 0usize;
    let mut other_diff = 0usize;
    for row in 0..height {
        for col in 0..width {
            let idx = (row as usize * (width * 4) as usize) + (col * 4) as usize;
            let row_diff = (0..4).any(|c| a[idx + c].abs_diff(b[idx + c]) > 8);
            if row_diff {
                if row >= kb_y0 {
                    kb_diff += 1;
                } else {
                    other_diff += 1;
                }
            }
        }
    }
    (kb_diff, other_diff)
}

/// 预览四联图：legacy / driven 全帧 + 键盘条带 + 放大差异图，另打键盘区差异统计。
#[test]
#[ignore = "预览图导出，手动运行"]
fn test_preview_keyboard_legacy_vs_driven() {
    let (_instance, device, queue) = test_device();
    let mut uniform = test_uniform();
    uniform.frame_width = 960;
    uniform.frame_height = 540;
    uniform.kb_height = 65;
    let notes = keyboard_preview_scene(uniform.tick);
    let (width, height) = (uniform.frame_width, uniform.frame_height);
    let tick_end = uniform.tick.saturating_add(miditrail_viewport_span(
        uniform.ppq,
        uniform.speed,
        uniform.z_far_distance,
    ));
    // 上传路径须按画家序传实例（顺序即 winner；未排序输入会与 legacy 分叉）。
    let paint_notes =
        paint_order_window(&notes, uniform.tick, tick_end, uniform.key_count as usize);
    let session = PreviewSession {
        device: &device,
        queue: &queue,
        uniform: &uniform,
        paint_notes: &paint_notes,
        width,
        height,
    };

    let mut legacy_renderer = MiditrailRenderer::new(&device);
    let legacy = session.render_legacy(
        &mut legacy_renderer,
        ("preview_legacy", "preview_rb_legacy"),
        "legacy 应有输出",
    );
    let mut driven_renderer = MiditrailRenderer::new(&device);
    let driven = session.render_driven(
        &mut driven_renderer,
        ("preview_driven", "preview_rb_driven"),
        "driven 应有输出",
    );

    // 生产默认（flat）：box 侧棱面差异不应带入生产路径——单独量测 flat 对照。
    legacy_renderer.flat_notes = true;
    let legacy_flat = session.render_legacy(
        &mut legacy_renderer,
        ("preview_legacy_flat", "preview_rb_legacy_flat"),
        "legacy flat 应有输出",
    );
    driven_renderer.flat_notes = true;
    let driven_flat = session.render_driven(
        &mut driven_renderer,
        ("preview_driven_flat", "preview_rb_driven_flat"),
        "driven flat 应有输出",
    );

    // 导出路径（cull compact 直绑 + GPU 活跃聚合）：真机导出实际走的路径。
    let mut export = ExportPreview::prepare(&device, &queue, &uniform, &notes, tick_end);
    let export_labels = ("preview_export", "preview_rb_export");
    let export_px = export.render_pixels(export_labels, "导出路径应有输出");
    // 生产默认平面（`3D音符` 关）：同法再渲一帧，单独出图（用户默认观感）。
    export.renderer.flat_notes = true;
    let export_flat_labels = ("preview_export_flat", "preview_rb_export_flat");
    let export_flat_px = export.render_pixels(export_flat_labels, "导出台面路径应有输出");

    let frames = PreviewFrames {
        legacy,
        driven,
        legacy_flat,
        driven_flat,
        export: export_px,
        export_flat: export_flat_px,
    };

    let kb_y0 = height * 70 / 100;
    let dir = std::env::temp_dir().join("lumino_miditrail_preview");
    let (over8, max_diff) = write_preview_outputs(&dir, &frames, width, height);

    // 导出路径 vs legacy（键盘验收是重点）：仅统计键盘条带差异像素。
    let (export_kb_diff, export_other_diff) =
        count_diff_pixels(&frames.legacy, &frames.export, width, height, kb_y0);
    // 键盘区差异统计。
    let (kb_diff_px, other_diff_px) =
        count_diff_pixels(&frames.legacy, &frames.driven, width, height, kb_y0);
    println!(
        "PREVIEW_STATS over8={over8} max={max_diff} kb_diff_px={kb_diff_px} other_diff_px={other_diff_px} export_kb_diff={export_kb_diff} export_other_diff={export_other_diff} dir={}",
        dir.display()
    );
}
