//! MidiConsole 网格构建：CPU 状态机 → GPU `CellGpu` 数组。
//!
//! 渲染本身由 `lumino_gfx` 的 MidiConsole 渲染器在渲染线程完成；
//! 本模块只负责把逐帧状态写成 148×40 字符网格并转成 GPU 布局。

use lumino_gfx::midiconsole_renderer::{CellGpu, pack_rgb};
use lumino_midi_loader::MidiDocument;

use super::*;

/// 构建当前 tick 的 GPU 字符网格（148×40，row-major）。
pub fn build_midi_console_cells(
    renderer: &mut MidiConsoleRenderer,
    document: &MidiDocument,
    tick: u32,
    ppq: u32,
    fps: u32,
) -> Box<[CellGpu]> {
    let gw = COLS as usize;
    let gh = ROWS as usize;
    let mut grid = vec![Cell::blank(); gw * gh];
    renderer.render(&mut grid, document, tick, ppq, fps);
    grid.into_iter()
        .map(|c| CellGpu {
            ch: c.ch as u32,
            fg: pack_rgb(c.fg[0], c.fg[1], c.fg[2]),
            bg: pack_rgb(c.bg[0], c.bg[1], c.bg[2]),
            _pad: 0,
        })
        .collect()
}
