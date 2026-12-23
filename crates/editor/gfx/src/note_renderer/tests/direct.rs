//! VS cull 直绘路径的正确性（PREF-005）
//!
//! 本卡把 UI 路径的 **compute cull** 换成「`vs_direct` 内自判可见 + 按
//! `instance_index` 升序直绘」。这同时改了两件事：
//!
//! 1. **绘制顺序**：cull 路径的可见索引由 workgroup 间抢占式 `atomicAdd` 写入
//!    （帧间不稳定）；直绘路径按源索引升序发 draw（`cull_ranges` 只裁剪候选
//!    区间），PFA 同起点由后画覆盖决胜，跨起点由反向 start_tick 深度决胜；
//! 2. **混合状态**：洋葱皮管线由 alpha 混合改为替换写入（FS 恒不透明）。
//!
//! 跨起点重叠的 PFA 深度裁决与绘制顺序无关；用例使用不同起点构造重叠，
//! 使直绘与 cull 路径逐位像素等价（同起点顺序由有序直绘保证，见 depth 测试）。
//!
//! 第二条契约是 `vs_direct` 的自判可见必须与 `cull.wgsl` 同口径：视口外 /
//! 长度 ≤ 0 / 静音轨一律不得产生片元。

use crate::NoteInstance;
use crate::note_renderer::NoteRenderer;
use crate::note_renderer::types::CameraUniform;

use super::support::{
    NOTE_COLOR, color_attachment, covered_pixels, depth_attachment, encode, make_textures,
    read_pixels,
};

/// 预览层必须创建 VS 直绘管线（z-order 闪烁修复，2026-10）
///
/// 契约：预览实例深度恒为 0.0（`note.wgsl` 哨兵分支，恒覆盖文档音符），
/// 重叠矩形的赢家只能由**绘制顺序**决定 —— 「后画者胜」。若预览层退回
/// cull 路径，可见槽位由抢占式 `atomicAdd` 分配、顺序逐帧随机，赢家就逐帧
/// 翻转（闪烁）。所以「预览层存在直绘管线」（`instance_index` 升序 = 提交序）
/// 是**后来者居上**的必要条件，本测试把它钉死，防止后续为省启动编译时间
/// 再次收窄创建范围而静默回退（原 `is_onion && needs_depth` 门控即此坑）。
#[test]
fn test_preview_layer_has_direct_pipeline() {
    let (device, queue) = crate::test_gpu::shared_device();
    let preview = NoteRenderer::new(&device, &queue, FORMAT, crate::GpuEpoch::INITIAL);
    assert!(
        preview.direct_pipeline.is_some(),
        "预览层必须创建 VS 直绘管线：否则预览实例走 cull 随机序，重叠区 z-order 闪烁"
    );
    // 导出无 depth 变体不建（`draw_direct` 内部自动回退 cull 路径）
    let export = NoteRenderer::new_without_depth(&device, &queue, FORMAT, crate::GpuEpoch::INITIAL);
    assert!(
        export.direct_pipeline.is_none(),
        "无 depth 变体（导出）不应创建直绘管线"
    );
    assert!(
        preview.vertical_direct_pipeline.is_some(),
        "预览层必须创建纵向直绘管线：否则纵向卷帘下重叠预览矩形仍按 cull 随机序闪烁"
    );
    // 洋葱皮横向/纵向都必须有直绘管线：PFA 同起点顺序依赖有序源索引绘制，
    // 纵向不再走 cull 随机槽位路径。
    let onion = NoteRenderer::new_onion_skin(&device, &queue, FORMAT, crate::GpuEpoch::INITIAL);
    assert!(
        onion.direct_pipeline.is_some() && onion.vertical_direct_pipeline.is_some(),
        "洋葱皮必须同时创建横向与纵向直绘管线（PFA 有序源索引绘制）"
    );
    assert!(
        export.vertical_direct_pipeline.is_none(),
        "无 depth 变体（导出）不应创建纵向直绘管线"
    );
}

const W: u32 = 256;
const H: u32 = 144;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn camera(zoom: [f32; 2], max_key_index: f32) -> CameraUniform {
    CameraUniform {
        scroll: [0.0, 0.0],
        zoom,
        viewport_size: [W as f32, H as f32],
        canvas_offset: [0.0, 0.0],
        canvas_size: [W as f32, H as f32],
        keyboard_width: 0.0,
        ruler_height: 0.0,
        max_key_index,
        velocity_color_enabled: 0,
        _padding: [0.0; 2],
    }
}

/// 重叠加叠场景：主音轨三音同色、起点递增互相重叠（PFA 后起覆盖，与绘制
/// 顺序无关）+ 两条洋葱皮轨道（其中一条静音）。
fn overlap_scene() -> Vec<NoteInstance> {
    vec![
        // 主音轨（track_enc 1 = current_track）：不同起点保证 PFA 反向深度唯一裁决
        NoteInstance::new(0.0, 120, 60.0, NOTE_COLOR, encode(1, 2)),
        NoteInstance::new(10.0, 120, 30.0, NOTE_COLOR, encode(1, 2)),
        NoteInstance::new(20.0, 120, 40.0, NOTE_COLOR, encode(1, 2)),
        // 洋葱皮轨道（不同调色板色，同样后起覆盖）
        NoteInstance::new(0.0, 118, 60.0, [0.2, 1.0, 0.2, 1.0], encode(2, 2)),
        NoteInstance::new(10.0, 118, 40.0, [0.2, 0.2, 1.0, 1.0], encode(2, 2)),
        // 静音轨（track_idx 2 → track_enc 3）：两条路径都必须剔除
        NoteInstance::new(0.0, 116, 60.0, [1.0, 1.0, 1.0, 1.0], encode(3, 2)),
    ]
}

/// 用指定路径渲染一帧并回读像素。
///
/// `direct = true` 走 `prepare_direct` + `draw_direct`（VS cull）；
/// `false` 走 `prepare_pass` + `draw`（compute cull + 可见索引）。
fn render(
    notes: &[NoteInstance],
    camera: CameraUniform,
    direct: bool,
    onion_visible: bool,
) -> Vec<u8> {
    let (device, queue) = crate::test_gpu::shared_device();

    let mut renderer =
        NoteRenderer::new_onion_skin(&device, &queue, FORMAT, crate::GpuEpoch::INITIAL);
    // current_track = 1（track_enc 1）；track_idx 2（track_enc 3）静音
    renderer.set_view_state(&queue, 1, &[2], onion_visible, (1, u32::MAX));
    renderer.upload_instances(notes, &device, &queue);

    let (color, _depth, color_view, depth_view) = make_textures(
        &device,
        "direct_test_color",
        "direct_test_depth",
        W,
        H,
        FORMAT,
    );

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("direct_test_encoder"),
    });
    if direct {
        renderer.prepare_direct(camera, &queue);
    } else {
        renderer.prepare_pass(&mut encoder, camera, &queue);
    }
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("direct_test_pass"),
            color_attachments: &[Some(color_attachment(&color_view))],
            depth_stencil_attachment: Some(depth_attachment(&depth_view)),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if direct {
            renderer.draw_direct(&mut pass, true, None);
        } else {
            renderer.draw(&mut pass, true, None);
        }
    }
    queue.submit(Some(encoder.finish()));
    read_pixels(&device, &queue, &color, W, H, "direct_test")
}

/// **契约 1（本卡核心）**：VS cull 直绘与 compute cull 路径**逐位像素一致**。
///
/// 覆盖两种缩放档位：常规缩放（quad 有面积）与亚像素全景（quad 亚像素宽）。
/// 亚像素档位下两者都可能只覆盖很少像素——因此额外断言常规档位必须有覆盖，
/// 防止「两边都画空」这种假绿。
///
/// 2026-11-04：洋葱皮总开关关闭时 cull 会在**裁剪阶段**丢弃非主音轨实例
///（`cull*.wgsl::track_visible`），可见集合因此改变——两条路径必须仍然逐位
/// 一致，故开关两种状态各验一遍。
#[test]
fn test_direct_path_pixels_match_cull_path() {
    let notes = overlap_scene();
    let cases = [
        ("常规缩放", camera([2.0, 10.0], 127.0)),
        (
            "亚像素全景",
            camera([W as f32 / 1_000_000.0, H as f32 / 128.0], 127.0),
        ),
    ];

    for onion_visible in [true, false] {
        let onion_label = if onion_visible {
            "洋葱皮开"
        } else {
            "洋葱皮关"
        };
        for (label, cam) in &cases {
            let cull = render(&notes, *cam, false, onion_visible);
            let direct = render(&notes, *cam, true, onion_visible);
            assert_eq!(
                covered_pixels(&cull),
                covered_pixels(&direct),
                "{label}（{onion_label}）：两条路径覆盖像素数不一致"
            );
            assert_eq!(
                cull, direct,
                "{label}（{onion_label}）：VS cull 直绘与 compute cull 路径像素不一致——\
                 说明改绘制序/改混合/改轨道闸门产生了视觉差异（REND-001 前提被破坏）"
            );
        }
    }

    // 反假绿守卫：常规档位必须真的画出东西（开关两种状态各一次）
    for onion_visible in [true, false] {
        let normal = render(&notes, camera([2.0, 10.0], 127.0), true, onion_visible);
        assert!(
            covered_pixels(&normal) > 0,
            "直绘路径在常规缩放下必须产生片元（否则上面的相等断言是空对空，洋葱皮={onion_visible}）"
        );
    }
}

/// **契约 3（PFA 同起点）**：有序直绘按源索引升序发出 draw，同起点同轨
/// 由后事件序（数组靠后）覆盖 —— 不依赖 cull 槽位随机序。
#[test]
fn test_direct_ordered_same_start_uses_source_order() {
    let notes = vec![
        NoteInstance::new(0.0, 118, 60.0, [1.0, 0.0, 0.0, 1.0], encode(2, 2)),
        NoteInstance::new(0.0, 118, 60.0, [0.0, 0.0, 1.0, 1.0], encode(2, 2)),
    ];
    let pixels = render(&notes, camera([2.0, 10.0], 127.0), true, true);
    // key 118 → y ∈ [90, 100)，取中心行 95；tick 25 → x=50 在填充区。
    let offset = ((95 * W + 50) * 4) as usize;
    let pixel = [
        pixels[offset],
        pixels[offset + 1],
        pixels[offset + 2],
        pixels[offset + 3],
    ];
    assert!(
        pixel[2] > pixel[0],
        "同起点后源索引（蓝）必须覆盖先源索引（红），实际像素 {pixel:?}"
    );
}

/// **契约 2**：`vs_direct` 自判可见与 `cull.wgsl` 同口径——视口外、长度 ≤ 0、
/// 静音轨一律不产生片元。
#[test]
fn test_direct_path_self_culls_invisible_notes() {
    let notes = vec![
        // key 越界（常规相机可见 key 约 113..127）
        NoteInstance::new(0.0, 5, 100.0, NOTE_COLOR, encode(1, 2)),
        // tick 远越界
        NoteInstance::new(1.0e7, 120, 100.0, NOTE_COLOR, encode(1, 2)),
        // 非法长度
        NoteInstance::new(0.0, 120, 0.0, NOTE_COLOR, encode(1, 2)),
        // 静音轨（track_idx 2）
        NoteInstance::new(0.0, 120, 100.0, NOTE_COLOR, encode(3, 2)),
    ];

    let pixels = render(&notes, camera([2.0, 10.0], 127.0), true, true);
    assert_eq!(
        covered_pixels(&pixels),
        0,
        "视口外 / 长度 ≤ 0 / 静音轨的音符在直绘路径下不得产生任何片元"
    );
}
