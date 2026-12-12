// 横向无限网格片元：X 轴按 tick 画线、Y 轴按 key 分隔（键盘在左、标尺在上）。
//
// 相机布局、拍号查询、距离函数与 LOD 淡出在 `common/infinite_grid_common.wgsl`；
// 编译期由 `crate::shader::GRID_SHADER_WGSL` 拼成完整模块，本文件不单独编译。
// 纵向转置版见 `infinite_grid_vertical.wgsl`（额外有 C 音八度加粗）。

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // 屏幕像素坐标 (左上为 0,0)
    let screen_x = input.uv.x * camera.viewport_size.x;
    let screen_y = input.uv.y * camera.viewport_size.y;

    // 排除键盘和标尺区域（使用 canvas 局部坐标，考虑 offset）
    let margin_test_x = screen_x - camera.canvas_offset.x;
    let margin_test_y = screen_y - camera.canvas_offset.y;
    if margin_test_x < camera.margins.x || margin_test_y < camera.margins.y {
        discard;
    }

    // === Y轴坐标计算 - 与 note.wgsl 完全对齐 ===
    let local_y = screen_y - camera.margins.y - camera.canvas_offset.y + camera.camera_pos.y;
    let world_y = local_y / camera.zoom.y;
    let key_f32 = camera.max_key_index - world_y;
    let key_int = i32(ceil(key_f32));

    // 检查是否在有效 key 范围内 [0, max_key_index]
    let in_valid_key_range = key_f32 >= 0.0 && key_f32 <= camera.max_key_index;

    // 计算背景色 (黑白键)
    var bg_color = camera.color_bg;
    if in_valid_key_range && is_black_key(key_int) {
        bg_color = camera.color_bg_black_key;
    }

    // === 计算视口内可见小节数（LOD 核心指标，使用首个拍号近似）===
    let pixel_width = camera.viewport_size.x - camera.margins.x;
    let first_ts = get_time_signature(0.0);
    let first_ticks_per_measure = ticks_per_measure(first_ts);
    let tick_width = pixel_width / camera.zoom.x;
    let visible_measures = tick_width / first_ticks_per_measure;

    // === 各层级 alpha ===
    let measure_alpha = smooth_fade_range(visible_measures, MEASURE_FADE_START, MEASURE_FADE_END);
    let beat_alpha = smooth_fade(visible_measures, BEAT_MAX_MEASURES);
    let halfbeat_alpha = smooth_fade(visible_measures, HALF_BEAT_MAX_MEASURES);

    // === X轴坐标计算 ===
    let world_tick = (screen_x - camera.margins.x - camera.canvas_offset.x + camera.camera_pos.x) / camera.zoom.x;

    let base_width = 1.0;
    let before_tick_zero = world_tick < 0.0;

    // 优化：每个 fragment 的 world_tick 对应唯一拍号段，预先查询一次复用，
    // 避免 nearest_*_distance 内部各自调用 get_time_signature（每像素最坏 ~10 次
    // O(time_signature_count) 线性扫描）。降到 1 次查询，显著降低 GPU 着色器负担。
    let current_ts = get_time_signature(world_tick);

    // X轴网格线（从粗到细检查，粗线优先绘制）
    if !before_tick_zero {
        // 小节线
        if measure_alpha > 0.0 {
            let measure_dist = nearest_measure_distance(world_tick, current_ts) * camera.zoom.x;
            if measure_dist < 2.0 {
                return mix(bg_color, camera.color_bar, measure_alpha);
            }
        }

        // 拍线（4分音符）
        if beat_alpha > 0.0 {
            let beat_dist = nearest_beat_distance(world_tick, current_ts) * camera.zoom.x;
            if beat_dist < base_width * 1.5 {
                return mix(bg_color, camera.color_beat, 0.8 * beat_alpha);
            }
        }

        // 半拍线（8分音符）
        if halfbeat_alpha > 0.0 {
            let half_dist = nearest_half_beat_distance(world_tick, current_ts) * camera.zoom.x;
            if half_dist < base_width {
                return mix(bg_color, camera.color_half_beat, 0.7 * halfbeat_alpha);
            }
        }

        // 细分网格（16分 → 512分，粗网格优先）
        for (var tier: i32 = 0; tier < GRID_TIER_COUNT; tier = tier + 1) {
            let tier_alpha = smooth_fade(visible_measures, grid_tier_max_measures(tier));
            if tier_alpha <= 0.0 {
                continue;
            }
            let interval = ticks_per_beat(current_ts) / grid_tier_divisor(tier);
            if interval <= 0.0 {
                continue;
            }
            let dist = nearest_grid_distance(world_tick, interval, current_ts) * camera.zoom.x;
            if dist < grid_threshold_px(tier) {
                return mix(bg_color, camera.color_grid, 0.5 * tier_alpha);
            }
        }
    }

    // Y轴网格线（后检查）：横向琴键分隔线
    if in_valid_key_range {
        let key_frac = fract(key_f32);
        let dist_key = min(key_frac, 1.0 - key_frac);
        if dist_key * camera.zoom.y < base_width {
            return mix(bg_color, camera.color_key_line, 0.8);
        }
    }

    return bg_color;
}
