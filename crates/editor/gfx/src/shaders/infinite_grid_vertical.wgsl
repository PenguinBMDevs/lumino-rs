// 纵向无限网格片元：Y 轴按 tick 画线（头部对齐键盘顶部）、X 轴按 key 分隔，
// 并在 C 音（key % 12 == 0）处加粗八度分割线。
//
// 相机布局、拍号查询、距离函数与 LOD 淡出在 `common/infinite_grid_common.wgsl`；
// 编译期由 `crate::shader::GRID_SHADER_VERTICAL_WGSL` 拼成完整模块，本文件不单独编译。
//
// 坐标系转置：
//   横向：X = tick * zoom_x + keyboard_width, Y = (max_key - key) * zoom_y + ruler_height
//   纵向：X = key * zoom_y,                Y = tick * zoom_x + ruler_height
//   键盘位于底部（高度 = keyboard_width），标尺位于顶部（高度 = ruler_height）
//
// Key 范围明显分割：
//   - 黑白键背景仍按 is_black_key 区分
//   - 在此之上，所有键边界绘制 1px key_line
//   - 额外在 C 音处绘制加粗/高不透明度的八度分割线（阈值 1.2px，alpha 0.95），
//     使 12 键一组的八度范围肉眼可辨；128/256 边界外同样保持一致

fn is_c_key(key: i32) -> bool {
    // C 音：key % 12 == 0 （0=C, 12=C1 ...），八度边界
    let k = key % 12;
    if k < 0 {
        return (12 + k) % 12 == 0;
    }
    return k == 0;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let screen_x = input.uv.x * camera.viewport_size.x;
    let screen_y = input.uv.y * camera.viewport_size.y;

    let keyboard_h = camera.margins.x;
    // 纵向隐藏横向标尺：网格占满至画布顶部（无顶部标尺留白），仅保留底部键盘
    let grid_bottom = camera.canvas_offset.y + camera.canvas_size.y - keyboard_h;
    if screen_y > grid_bottom || screen_y < camera.canvas_offset.y {
        discard;
    }
    // X 轴无左侧键盘，铺满全宽，不做左侧 discard；但需保证在 canvas 水平范围内
    // 若 canvas 未铺满视口，左右可保留绘制（与横向保持一致的容错）

    // === X 轴：Key 坐标（横向键）===
    let local_x = screen_x - camera.canvas_offset.x + camera.camera_pos.y;
    let world_key_f = local_x / camera.zoom.y;
    // key 索引用于黑键判断与八度线：key = floor(world_key)
    let key_int = i32(floor(world_key_f));
    let in_valid_key_range = world_key_f >= 0.0 && world_key_f <= camera.max_key_index;

    var bg_color = camera.color_bg;
    if in_valid_key_range && is_black_key(key_int) {
        bg_color = camera.color_bg_black_key;
    }

    // === Y 轴可见小节数（LOD）===
    // 可用高度 = 画布高 - 底部键盘（纵向隐藏横向标尺，头部对齐键盘顶部，时间向上远离键盘）
    let pixel_height = camera.canvas_size.y - keyboard_h;
    let first_ts = get_time_signature(0.0);
    let first_tpm = ticks_per_measure(first_ts);
    let tick_height = max(pixel_height, 1.0) / camera.zoom.x;
    let visible_measures = tick_height / max(first_tpm, 1.0);

    let measure_alpha = smooth_fade_range(visible_measures, MEASURE_FADE_START, MEASURE_FADE_END);
    let beat_alpha = smooth_fade(visible_measures, BEAT_MAX_MEASURES);
    let halfbeat_alpha = smooth_fade(visible_measures, HALF_BEAT_MAX_MEASURES);

    // === Y 轴：Tick 坐标（纵向时间，头部对齐键盘顶部，向远离键盘方向递增）===
    let world_tick = (grid_bottom - screen_y + camera.camera_pos.x) / camera.zoom.x;
    let base_width = 1.0;
    let before_tick_zero = world_tick < 0.0;
    let current_ts = get_time_signature(world_tick);

    if !before_tick_zero {
        // 小节线：水平线
        if measure_alpha > 0.0 {
            let dist = nearest_measure_distance(world_tick, current_ts) * camera.zoom.x;
            if dist < 2.0 {
                return mix(bg_color, camera.color_bar, measure_alpha);
            }
        }
        // 拍线
        if beat_alpha > 0.0 {
            let dist = nearest_beat_distance(world_tick, current_ts) * camera.zoom.x;
            if dist < base_width * 1.5 {
                return mix(bg_color, camera.color_beat, 0.8 * beat_alpha);
            }
        }
        // 半拍线
        if halfbeat_alpha > 0.0 {
            let dist = nearest_half_beat_distance(world_tick, current_ts) * camera.zoom.x;
            if dist < base_width {
                return mix(bg_color, camera.color_half_beat, 0.7 * halfbeat_alpha);
            }
        }
        // 细分网格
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

    // === X 轴：键分割线（垂直线）— Key 范围明显分割 ===
    if in_valid_key_range {
        let key_frac = fract(world_key_f);
        let dist_key = min(key_frac, 1.0 - key_frac);
        // 八度边界（C 音）更醒目：阈值更大 + 更高 alpha + 略厚（通过更大阈值近似）
        let is_octave = is_c_key(key_int) || is_c_key(key_int + 1);
        if is_octave {
            if dist_key * camera.zoom.y < 1.2 {
                // 八度线使用 key_line 的更亮混合，alpha 0.95
                return mix(bg_color, camera.color_key_line, 0.95);
            }
        } else {
            if dist_key * camera.zoom.y < base_width {
                return mix(bg_color, camera.color_key_line, 0.8);
            }
        }
        // 可选：每 12 键的背景微差已由黑键实现，此处保留 C 线即可清晰分辨八度
    }

    return bg_color;
}
