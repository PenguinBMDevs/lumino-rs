//! MidiConsole GPU 渲染器预览测试
//!
//! 在可用 GPU/软件适配器上渲染一帧复古终端，写入 `target/midiconsole_gpu_preview.png`，
//! 并断言输出包含可见像素（验证 GPU 字形图集 + 全屏着色 + CRT 后处理管线真实工作）。

use super::super::*;
use crate::GpuEpoch;
use crate::render_thread::ExportPipeline;
use std::path::Path;

/// 控制面板标签行（row 2）的 13 个字段标签。
const CONTROL_LABELS: [&str; 13] = [
    "PC", "VOL", "EXP", "PAN", "P.BEND", "P.RANGE", "MOD", "HOLD", "CUT", "RESO", "ATT", "DEC",
    "REL",
];
/// 控制面板 13 个字段的起始列（键盘条右侧，同行横向对齐）。
const FIELD_COLS: [usize; 13] = [71, 76, 81, 86, 91, 99, 107, 112, 117, 122, 127, 132, 137];

fn set(grid: &mut [CellGpu], row: usize, col: usize, ch: char, fg: u32, bg: u32) {
    let idx = row * GRID_COLS + col;
    grid[idx] = CellGpu {
        ch: ch as u32,
        fg,
        bg,
        _pad: 0,
    };
}

/// 从 `(row, col)` 起横向写一串字符。
fn put_str(grid: &mut [CellGpu], row: usize, col: usize, text: &str, fg: u32, bg: u32) {
    for (i, c) in text.chars().enumerate() {
        set(grid, row, col + i, c, fg, bg);
    }
}

/// 预览配色（暗底亮字 + 暖色高亮，与 CPU 预览一致）。
struct PreviewPalette {
    bg_dark: u32,
    fg_light: u32,
    key_black: u32,
    key_white: u32,
    warm: u32,
}

impl PreviewPalette {
    fn new() -> Self {
        Self {
            bg_dark: pack_rgb(12, 12, 14),
            fg_light: pack_rgb(205, 205, 185),
            key_black: pack_rgb(72, 76, 92),
            key_white: pack_rgb(104, 110, 126),
            warm: pack_rgb(90, 200, 255),
        }
    }
}

/// 画一行的键盘条：左侧通道标签 + 64 个半块字符（按 `lit` 点亮）。
fn draw_keyboard_row(
    grid: &mut [CellGpu],
    row: usize,
    label: &str,
    lit: &[usize],
    palette: &PreviewPalette,
) {
    put_str(grid, row, 1, label, palette.fg_light, palette.bg_dark);
    let is_black =
        |k: usize| k % 12 == 1 || k % 12 == 3 || k % 12 == 6 || k % 12 == 8 || k % 12 == 10;
    for i in 0..64usize {
        let k0 = i * 2;
        let k1 = i * 2 + 1;
        let col0 = if lit.contains(&k0) {
            palette.warm
        } else if is_black(k0) {
            palette.key_black
        } else {
            palette.key_white
        };
        let col1 = if lit.contains(&k1) {
            palette.warm
        } else if is_black(k1) {
            palette.key_black
        } else {
            palette.key_white
        };
        set(grid, row, 5 + i, '\u{258C}', col0, col1);
    }
}

/// 控制面板标签行（row 2），位于键盘条右侧（同行横向对齐）。
fn fill_control_labels(grid: &mut [CellGpu], palette: &PreviewPalette) {
    for (label, col) in CONTROL_LABELS.iter().zip(FIELD_COLS) {
        put_str(grid, 2, col, label, palette.fg_light, palette.bg_dark);
    }
}

/// 16 个通道行：右侧控制数据 + 左侧键盘条（同一行横向对齐）。
fn fill_channel_rows(grid: &mut [CellGpu], palette: &PreviewPalette) {
    for ch in 0..16usize {
        let kb_row = 3 + ch * 2;
        // 数据（与键盘同行，右侧 col 71+）
        let vals = [
            format!("{:>3}", ch + 1),
            format!("{:>3}", 100usize.wrapping_sub(ch)),
            format!("{:>3}", 64 + ch % 20),
            format!("{:>3}", (ch * 7) % 128),
            format!("{:>4}", (ch as i32) * 100 - 200),
            format!("{:>3}", 24),
            format!("{:>3}", ch * 5),
            format!("{:>3}", (ch % 2) * 64),
            format!("{:>3}", 40 + ch),
            format!("{:>3}", 60usize.wrapping_sub(ch)),
            format!("{:>3}", 10),
            format!("{:>3}", 20 + ch),
            format!("{:>3}", 30),
        ];
        for (val, col) in vals.iter().zip(FIELD_COLS) {
            put_str(grid, kb_row, col, val, palette.fg_light, palette.bg_dark);
        }
        // 键盘
        let lit_keys: Vec<usize> = (0..128usize)
            .filter(|k| (k % 12 == ch % 12) || (k % 13 == (ch + 3) % 13))
            .collect();
        let label = format!("CH{:02}", ch + 1);
        draw_keyboard_row(grid, kb_row, &label, &lit_keys, palette);
    }
}

/// 构建预览网格：表头 + 状态行 + 控制标签 + 16 通道行 + ALL 行 + 底部亮条。
fn build_preview_grid(palette: &PreviewPalette) -> Vec<CellGpu> {
    let mut grid = vec![
        CellGpu {
            ch: 32,
            fg: 0,
            bg: palette.bg_dark,
            _pad: 0
        };
        GRID_COLS * GRID_ROWS
    ];
    let (fg_light, bg_dark, warm) = (palette.fg_light, palette.bg_dark, palette.warm);

    // 表头
    let header = "LUMINO MIDICONSOLE";
    put_str(&mut grid, 0, 1, header, fg_light, bg_dark);
    put_str(&mut grid, 0, GRID_COLS - 10, "> PLAYING", warm, bg_dark);
    // 状态行
    let stats = "SPD 1.00x  BPM 120.0  4/4  TPQ 480  TICK 0  NOTES 128  EVENTS 64";
    put_str(&mut grid, 1, 1, stats, fg_light, bg_dark);

    // 控制面板标签行（row 2），位于键盘条右侧（同行横向对齐）
    fill_control_labels(&mut grid, palette);

    // 每通道：键盘条（左，cols 5..68）+ 控制数据（右，col 71+）在同一行，横向对齐；
    // 与 CPU 端 render() 的「数据在键盘右侧、同行横向对齐」布局一致
    fill_channel_rows(&mut grid, palette);
    // ALL 合并键盘条（row 35，仅键盘）
    draw_keyboard_row(
        &mut grid,
        3 + 16 * 2,
        "ALL",
        &[0, 12, 24, 36, 48, 60, 72, 84, 96, 108, 120],
        palette,
    );

    // 保证可见性：底部整行用亮色背景填充（即便字体缺失也不会全黑）
    let bg_bright: u32 = pack_rgb(30, 40, 60);
    for c in 0..GRID_COLS {
        set(&mut grid, GRID_ROWS - 1, c, ' ', fg_light, bg_bright);
    }
    grid
}

/// 统计非黑像素 / 明亮字形像素 / 底部亮条背景像素。
fn count_preview_pixels(rgba: &[u8]) -> (usize, usize, usize) {
    let mut non_black = 0usize;
    let mut bright = 0usize;
    let mut bar_color = 0usize;
    for px in rgba.as_chunks::<4>().0 {
        if px[0] > 4 || px[1] > 4 || px[2] > 4 {
            non_black += 1;
        }
        if px[0] > 150 || px[1] > 150 || px[2] > 150 {
            bright += 1;
        }
        if (px[0] as i32 - 30).abs() < 8
            && (px[1] as i32 - 40).abs() < 8
            && (px[2] as i32 - 60).abs() < 8
        {
            bar_color += 1;
        }
    }
    (non_black, bright, bar_color)
}

/// 写 8bit RGBA PNG。
fn write_preview_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("创建预览 PNG 失败");
    let mut enc = png::Encoder::new(file, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("写 PNG 头失败");
    writer.write_image_data(rgba).expect("写 PNG 像素失败");
}

#[test]
fn test_gpu_renders_preview_png() {
    let (device, queue) = crate::test_gpu::shared_device();

    // 输出帧 1480×800，单元 10×20（与 CPU 预览一致）
    let cell_w = 10u32;
    let cell_h = 20u32;
    let width = (GRID_COLS as u32) * cell_w;
    let height = (GRID_ROWS as u32) * cell_h;
    let mut renderer = MidiconsoleRenderer::new(&device, &queue, width, height);

    let palette = PreviewPalette::new();
    let grid = build_preview_grid(&palette);

    let rgba = renderer
        .render_to_rgba(&device, &queue, &grid, 40)
        .expect("GPU 读回应成功");

    // 统计非黑像素 / 明亮字形像素 / 底部亮条背景像素
    let (non_black, bright, bar_color) = count_preview_pixels(&rgba);
    assert!(
        non_black > 1000,
        "GPU 渲染应包含大量可见像素，但仅 {non_black} 个非黑像素"
    );
    assert!(
        bright > 500,
        "应渲染出明亮字形（文本/琴键），但仅 {bright} 个亮像素"
    );
    assert!(
        bar_color > 1000,
        "底部亮条背景应被渲染，但仅 {bar_color} 个匹配像素"
    );

    // 写 PNG
    let out_dir = Path::new("target");
    std::fs::create_dir_all(out_dir).expect("创建 target 目录失败");
    let path = out_dir.join("midiconsole_gpu_preview.png");
    write_preview_png(&path, width, height, &rgba);
    eprintln!(
        "已写入 GPU 渲染预览: {}（{}×{}，非黑像素 {non_black}）",
        path.display(),
        width,
        height
    );
}

/// 同步读回路径 `render_to_bgra_into` 与兼容路径 `render_to_rgba` 必须逐像素通道对应。
///
/// 背景色特意选 (10,20,30)：通道错位（R/B 互换）会被立即抓出；这是 MidiConsole
/// GPU 输出格式从 Rgba8Unorm 改为 Bgra8Unorm（编码器直消费）后的等价性护栏。
#[test]
fn test_bgra_into_matches_rgba_channels() {
    let (device, queue) = crate::test_gpu::shared_device();
    let width = (GRID_COLS as u32) * 10;
    let height = (GRID_ROWS as u32) * 20;
    let mut renderer = MidiconsoleRenderer::new(&device, &queue, width, height);

    let bg = pack_rgb(10, 20, 30);
    let fg = pack_rgb(200, 100, 50);
    let mut grid = vec![
        CellGpu {
            ch: ' ' as u32,
            fg,
            bg,
            _pad: 0,
        };
        GRID_COLS * GRID_ROWS
    ];
    set(&mut grid, 0, 0, 'X', fg, bg);

    let rgba = renderer
        .render_to_rgba(&device, &queue, &grid, 0)
        .expect("RGBA 读回应成功");
    let mut bgra = vec![0u8; (width * height * 4) as usize];
    assert!(
        renderer.render_to_bgra_into(&device, &queue, &grid, 0, &mut bgra),
        "BGRA 读回应成功"
    );

    for i in (0..rgba.len()).step_by(4) {
        assert_eq!(bgra[i], rgba[i + 2], "B 通道不匹配 @{i}");
        assert_eq!(bgra[i + 1], rgba[i + 1], "G 通道不匹配 @{i}");
        assert_eq!(bgra[i + 2], rgba[i], "R 通道不匹配 @{i}");
        assert_eq!(bgra[i + 3], 255, "alpha 必须不透明 @{i}");
    }

    // 背景语义抽查：底部像素远离高亮带，应保持 (10,20,30)
    let last = rgba.as_chunks::<4>().0.last().expect("帧非空");
    assert_eq!(&last[..3], &[10, 20, 30], "背景 RGB 语义被改变");
}

/// 新路径（`render_submit` + `ExportPipeline`）必须与旧路径
/// （`render_to_bgra_into` 自带 staging）逐字节一致。
///
/// 这是 MidiConsole GPU 接入统一读回后的验收护栏：同一 device/queue、
/// 同一 `Bgra8Unorm` 输出、同一网格与 tick，唯一差异是读回管线。
#[test]
fn test_export_pipeline_path_matches_legacy_readback() {
    let (device, queue) = crate::test_gpu::shared_device();
    let width = (GRID_COLS as u32) * 10;
    let height = (GRID_ROWS as u32) * 20;
    let mut renderer = MidiconsoleRenderer::new(&device, &queue, width, height);
    let palette = PreviewPalette::new();
    let grid = build_preview_grid(&palette);
    const TICK: u32 = 7;

    // 旧路径：内部 staging + 同步 map/poll。
    let mut legacy = vec![0u8; (width * height * 4) as usize];
    assert!(
        renderer.render_to_bgra_into(&device, &queue, &grid, TICK, &mut legacy),
        "旧读回路径应成功"
    );

    // 新路径：render_submit → ExportPipeline 四槽异步读回。
    let mut pipeline = ExportPipeline::new(&device, width, height, GpuEpoch::INITIAL);
    assert!(
        renderer
            .render_submit(&device, &queue, &grid, TICK)
            .is_some(),
        "render_submit 应成功"
    );
    let encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("midi_console_parity"),
    });
    pipeline.copy_and_submit(encoder, renderer.output_texture(), &queue, None);
    let (pipelined, _) = pipeline.wait_read();

    assert_eq!(
        pipelined.len(),
        legacy.len(),
        "ExportPipeline 读回尺寸必须与旧路径一致"
    );
    assert_eq!(
        pipelined, legacy,
        "render_submit + ExportPipeline 必须与旧读回逐字节一致"
    );
}
