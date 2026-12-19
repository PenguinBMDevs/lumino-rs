//! WgpuRenderThread 集成测试

use lumino_ui::{ControlCommand, RenderColors, RenderParams, WgpuRenderStats};

/// 测试 RenderParams 默认值
#[test]
fn test_render_params_default() {
    let params = RenderParams::default();

    assert_eq!(params.viewport.size, (800, 600));
    assert_eq!(params.viewport.scroll, (0.0, 0.0));
    assert_eq!(params.viewport.zoom, (0.1, 20.0));
    assert_eq!(params.viewport.keyboard_width, 60.0);
    assert_eq!(params.viewport.ruler_height, 30.0);
    assert_eq!(params.colors.background, [0.1, 0.1, 0.1, 1.0]);
    assert!(params.instances.ruler_ticks.is_empty());
    assert_eq!(params.time_base.ticks_per_measure, 7680);
    assert_eq!(params.time_base.ticks_per_beat, 1920);
    assert_eq!(params.viewport.canvas_offset, (0.0, 0.0));
    assert_eq!(params.viewport.canvas_size, (800.0, 600.0));
    assert_eq!(params.time_base.ppq, 1920.0);
    assert_eq!(params.viewport.max_key_index, 127.0);
}

/// 测试 RenderParams 克隆
#[test]
fn test_render_params_clone() {
    let params = RenderParams {
        viewport: lumino_gfx::ViewportParams {
            size: (1920, 1080),
            logical_size: (1920.0, 1080.0),
            scale_factor: 1.0,
            scroll: (100.0, 200.0),
            zoom: (0.05, 15.0),
            keyboard_width: 80.0,
            ruler_height: 40.0,
            canvas_offset: (10.0, 20.0),
            canvas_size: (1000.0, 800.0),
            max_key_index: 127.0,
        },
        colors: RenderColors {
            background: [0.0, 0.0, 0.0, 1.0],
            bg: [0.1, 0.1, 0.1, 1.0],
            bg_black_key: [0.07, 0.07, 0.07, 1.0],
            bar_line: [0.3, 0.3, 0.3, 1.0],
            beat_line: [0.2, 0.2, 0.2, 1.0],
            half_beat_line: [0.15, 0.15, 0.15, 1.0],
            grid_line: [0.15, 0.15, 0.15, 1.0],
            key_line: [0.15, 0.15, 0.15, 1.0],
        },
        time_base: lumino_gfx::TimeBaseParams {
            ppq: 960.0,
            ticks_per_measure: 960,
            ticks_per_beat: 240,
            ..Default::default()
        },
        arrangement: lumino_gfx::ArrangementParams {
            overlay_instances: Vec::new(),
            overlay_back_len: 0,
            uniform: lumino_gfx::ArrangementUniform::default(),
            ..Default::default()
        },
        velocity_panel_rect: None,
        ..Default::default()
    };

    let cloned = params.clone();

    assert_eq!(cloned.viewport.size, params.viewport.size);
    assert_eq!(cloned.viewport.scroll, params.viewport.scroll);
    assert_eq!(cloned.viewport.zoom, params.viewport.zoom);
    assert_eq!(
        cloned.viewport.keyboard_width,
        params.viewport.keyboard_width
    );
    assert_eq!(cloned.viewport.ruler_height, params.viewport.ruler_height);
    assert_eq!(cloned.viewport.canvas_offset, params.viewport.canvas_offset);
    assert_eq!(cloned.viewport.canvas_size, params.viewport.canvas_size);
}

/// 测试 WgpuRenderStats 默认值
#[test]
fn test_render_stats_default() {
    let stats = WgpuRenderStats::default();

    assert_eq!(stats.frame_count, 0);
    assert_eq!(stats.last_frame_time_ms, 0.0);
    assert_eq!(stats.average_fps, 0.0);
    assert_eq!(stats.dropped_frames, 0);
    assert_eq!(stats.note_count, 0);
    assert_eq!(stats.key_count, 0);
    assert_eq!(stats.ruler_tick_count, 0);
}

/// 测试 WgpuRenderStats 克隆
#[test]
fn test_render_stats_clone() {
    let stats = WgpuRenderStats {
        frame_count: 1000,
        last_frame_time_ms: 16.67,
        average_fps: 60.0,
        dropped_frames: 5,
        note_count: 10000,
        key_count: 128,
        ruler_tick_count: 50,
    };

    let cloned = stats.clone();

    assert_eq!(cloned.frame_count, stats.frame_count);
    assert_eq!(cloned.last_frame_time_ms, stats.last_frame_time_ms);
    assert_eq!(cloned.average_fps, stats.average_fps);
    assert_eq!(cloned.dropped_frames, stats.dropped_frames);
    assert_eq!(cloned.note_count, stats.note_count);
    assert_eq!(cloned.key_count, stats.key_count);
    assert_eq!(cloned.ruler_tick_count, stats.ruler_tick_count);
}

/// 测试 ControlCommand 创建
#[test]
fn test_control_command_resize() {
    let cmd = ControlCommand::Resize {
        width: 1920,
        height: 1080,
    };

    match cmd {
        ControlCommand::Resize { width, height } => {
            assert_eq!(width, 1920);
            assert_eq!(height, 1080);
        }
        _ => panic!("Expected Resize command"),
    }
}

#[test]
fn test_control_command_shutdown() {
    let cmd = ControlCommand::Shutdown;

    match cmd {
        ControlCommand::Shutdown => {
            // 成功
        }
        _ => panic!("Expected Shutdown command"),
    }
}

/// 测试大量 RenderParams 创建性能
///
/// 该断言是墙钟阈值（10ms），在并行 nextest 负载下会被调度抖动顶破：
/// 单独运行约 8.7ms，并行全量时观测到 10.8–12.9ms，串行全量可稳定通过。
/// 因此默认忽略，需要基线时用 `--run-ignored only` 显式运行。
#[ignore = "墙钟阈值对并行负载敏感，默认忽略；需要时用 --run-ignored only 运行"]
#[test]
fn test_render_params_creation_performance() {
    use std::time::Instant;

    let start = Instant::now();

    for _ in 0..10000 {
        let _params = RenderParams::default();
    }

    let elapsed = start.elapsed();
    println!("Created 10000 RenderParams in {:?}", elapsed);

    // 性能要求：创建 10000 个 RenderParams 应该在 10ms 以内
    assert!(
        elapsed.as_millis() < 10,
        "RenderParams creation too slow: {:?}",
        elapsed
    );
}

/// 测试 RenderParams 内存大小
#[test]
fn test_render_params_memory_size() {
    let size = std::mem::size_of::<RenderParams>();
    println!("RenderParams size: {} bytes", size);

    // RenderParams 应该相对较小，因为它包含 Vec 而不是大量数据
    assert!(size < 1000, "RenderParams too large: {} bytes", size);
}
