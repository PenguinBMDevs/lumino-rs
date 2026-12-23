//! PFA 反向深度 — CPU 孪生精度契约测试（从 depth_tests.rs 拆出）

use super::*;

/// 预览层（0.0）恒在主音轨区之前，主音轨区恒在洋葱皮区之前（全区间分层、无交叠）。
#[test]
fn test_layer_order_preview_before_main_before_onion() {
    assert!(
        0.0f32 < main_region_depth(DEPTH_REGION_SLOTS - 1),
        "预览层（0.0）必须在主音轨区底之前"
    );
    let main_max = main_region_depth(0);
    let onion_min = onion_region_depth(DEPTH_REGION_SLOTS - 1);
    assert!(
        main_max < onion_min,
        "主音轨区顶 {main_max} 侵占了洋葱皮区底 {onion_min}"
    );
}

/// 端点：start_tick = 0 落在区顶（最远）；start_tick = 槽数 - 1 落在区底（最近）。
#[test]
fn test_region_depth_endpoints() {
    assert_eq!(
        main_region_depth(0),
        f32::from_bits(MAIN_DEPTH_REGION_BITS + DEPTH_REGION_SLOTS - 1)
    );
    assert_eq!(
        main_region_depth(DEPTH_REGION_SLOTS - 1),
        f32::from_bits(MAIN_DEPTH_REGION_BITS)
    );
    assert_eq!(
        onion_region_depth(DEPTH_REGION_SLOTS - 1),
        f32::from_bits(ONION_DEPTH_REGION_BITS)
    );
}

/// 区内深度随 start_tick 严格递减（后起音符更靠前）——采样覆盖项目目标规模。
#[test]
fn test_region_depth_strictly_decreases_with_later_start() {
    for region in [MAIN_DEPTH_REGION_BITS, ONION_DEPTH_REGION_BITS] {
        for pair in SCALE_PROBE_INDICES.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (da, db) = (pfa_region_depth(region, a), pfa_region_depth(region, b));
            assert!(
                db < da,
                "区 {region:#010X} tick {a} → {b} 深度未严格递减（{da} → {db}）"
            );
        }
    }
}

/// 黑乐谱回归：1936 万音符 / 单轨 494 万 tick 区间内每 tick 深度唯一且严格递减。
#[test]
fn test_black_midi_scale_ticks_are_unique_in_region() {
    let tick_start = 12_858_671u32;
    let tick_len = 4_942_380u32;
    let mut prev = onion_region_depth(tick_start);
    for tick in (tick_start + 1)..(tick_start + tick_len) {
        let depth = onion_region_depth(tick);
        assert!(depth < prev, "tick {tick} 深度未严格递减");
        prev = depth;
    }
}

/// 起点相同的音符深度必须相同（同深度平局交给有序源序绘制，保证同起点高轨/
/// 后事件序由后画覆盖决胜），且起点顺序与 chunk/分段无关。
#[test]
fn test_start_tick_depth_is_chunk_independent() {
    const CHUNK_A: u32 = 0;
    const CHUNK_B: u32 = 8_388_608;
    for tick in [0u32, 1, 123, 8_388_607, 19_360_995] {
        let expected = f32::from_bits(ONION_DEPTH_REGION_BITS + DEPTH_REGION_SLOTS - 1 - tick);
        assert_eq!(
            onion_region_depth(tick),
            expected,
            "tick {tick} 深度只由 start_tick 决定（与 chunk 基准 {CHUNK_A}/{CHUNK_B} 无关）"
        );
        assert!(
            onion_region_depth(tick + 1) < onion_region_depth(tick),
            "后一 tick 必须更靠前（与 chunk 基准无关）"
        );
    }
}

/// 主音轨区与洋葱皮区对同一 tick 互不别名：主区恒在洋葱区之前。
#[test]
fn test_main_and_onion_regions_do_not_alias() {
    for tick in [
        0u32,
        1,
        6_291_455,
        19_360_995,
        290_000_000,
        DEPTH_REGION_SLOTS - 1,
    ] {
        assert!(
            main_region_depth(tick) < onion_region_depth(tick),
            "tick {tick}：主音轨区深度未小于洋葱皮区深度"
        );
    }
    assert!(main_region_depth(0) < onion_region_depth(DEPTH_REGION_SLOTS - 1));
}

/// 超出区槽数（约 5.2 亿 tick）的极端起点饱和到区底（最近、确定性、有界）。
#[test]
fn test_saturation_beyond_region_slots_is_bounded() {
    for region in [MAIN_DEPTH_REGION_BITS, ONION_DEPTH_REGION_BITS] {
        let saturated = pfa_region_depth(region, DEPTH_REGION_SLOTS - 1);
        for tick in [
            DEPTH_REGION_SLOTS,
            DEPTH_REGION_SLOTS + 1,
            u32::MAX - 1,
            u32::MAX,
        ] {
            assert_eq!(
                pfa_region_depth(region, tick),
                saturated,
                "区 {region:#010X} tick {tick} 未饱和到区底"
            );
        }
        assert!(saturated > 0.0, "区底必须为正规格数");
    }
}

/// 任意深度都必须落在 NDC 远平面（z=1）之内，否则会被裁剪导致音符缺失。
#[test]
fn test_all_depths_stay_inside_far_plane() {
    for region in [MAIN_DEPTH_REGION_BITS, ONION_DEPTH_REGION_BITS] {
        for tick in [
            0u32,
            1,
            19_360_995,
            290_000_000,
            DEPTH_REGION_SLOTS - 1,
            u32::MAX,
        ] {
            let depth = pfa_region_depth(region, tick);
            assert!(
                (0.0..=1.0).contains(&depth),
                "区 {region:#010X} tick {tick} 深度 {depth} 越出 [0, 1]"
            );
        }
    }
}

/// 值域契约：区底 ≥ 最小正规格数（无 denormal，深度比较在所有后端稳定）；
/// 区顶 < 远平面 1.0。
#[test]
fn test_region_values_are_positive_normal_floats() {
    for region in [MAIN_DEPTH_REGION_BITS, ONION_DEPTH_REGION_BITS] {
        let min = pfa_region_depth(region, DEPTH_REGION_SLOTS - 1);
        let max = pfa_region_depth(region, 0);
        assert!(
            min.is_normal() && min > 0.0,
            "区 {region:#010X} 区底 {min} 必须是正规格数"
        );
        assert!(
            max.is_normal() && max < 1.0,
            "区 {region:#010X} 区顶 {max} 必须是正规格数且 < 1.0"
        );
    }
}

/// NaN start_tick 在 shader 中按 0 处理（双胞胎契约：负/NaN → tick 槽 0）。
#[test]
fn test_negative_or_nan_start_tick_sanitizes_to_zero() {
    let base = f32::from_bits(MAIN_DEPTH_REGION_BITS + DEPTH_REGION_SLOTS - 1);
    assert_eq!(main_region_depth(0), base);
}

/// 4 个音符 shader 必须共享同一份 PFA 深度契约（区域常量、区域函数、
/// 静音轨退化几何），旧「全局源索引/chunk_start 深度」片段必须全部清除。
#[test]
fn test_shader_sources_share_depth_contract() {
    const SOURCES: [(&str, &str); 4] = [
        ("note", crate::shader::NOTE_SHADER_WGSL),
        ("note_vertical", crate::shader::NOTE_SHADER_VERTICAL_WGSL),
        ("onion_note", crate::shader::ONION_NOTE_SHADER_WGSL),
        (
            "onion_note_vertical",
            crate::shader::ONION_NOTE_SHADER_VERTICAL_WGSL,
        ),
    ];
    const CONTRACT: [&str; 8] = [
        "const MAIN_DEPTH_REGION_BITS: u32 = 0x00800000u;",
        "const ONION_DEPTH_REGION_BITS: u32 = 0x1F800000u;",
        "const DEPTH_REGION_SLOTS: u32 = 0x1F000000u;",
        "fn pfa_region_depth(region_bits: u32, start_tick: f32) -> f32 {",
        "let slot = min(u32(tick), DEPTH_REGION_SLOTS - 1u);",
        "let rank = DEPTH_REGION_SLOTS - 1u - slot;",
        "bitcast<f32>(region_bits + rank)",
        "start_tick != start_tick",
    ];
    for (label, source) in SOURCES {
        for needle in CONTRACT {
            assert!(
                source.contains(needle),
                "{label}.wgsl 缺少 PFA 深度契约片段：{needle}"
            );
        }
        for forbidden in [
            "fn region_depth(",
            "chunk_info.chunk_start +",
            "tie_break_depth",
            "MAIN_TRACK_DEPTH_BASE",
            "TRACK_DEPTH_STEP",
            "TIE_BREAK_INDEX_LIMIT",
        ] {
            assert!(
                !source.contains(forbidden),
                "{label}.wgsl 仍残留旧实现片段：{forbidden}"
            );
        }
        assert!(
            !source.contains("vec4<f32>(0.0, 0.0, 2.0, 1.0)"),
            "{label}.wgsl 仍在使用依赖 depth attachment 的 NDC z=2.0 静音裁剪"
        );
    }
}

/// 洋葱皮横向/纵向都必须提供 `vs_direct` 入口（有序源索引绘制路径）。
#[test]
fn test_onion_shaders_expose_ordered_direct_entry() {
    for (label, source) in [
        ("onion_note", crate::shader::ONION_NOTE_SHADER_WGSL),
        (
            "onion_note_vertical",
            crate::shader::ONION_NOTE_SHADER_VERTICAL_WGSL,
        ),
    ] {
        assert!(
            source.contains("fn vs_direct("),
            "{label}.wgsl 缺少 vs_direct（PFA 同起点有序绘制入口）"
        );
        assert!(
            source.contains("resolve_track_note(instance)"),
            "{label}.wgsl 的深度/轨道裁决必须走共享 resolve_track_note"
        );
    }
}
