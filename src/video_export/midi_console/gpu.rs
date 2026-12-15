//! MidiConsole 网格构建：CPU 状态机 → GPU `CellGpu` 数组。
//!
//! 渲染本身由 `lumino_gfx` 的 MidiConsole 渲染器在渲染线程完成；
//! 本模块只负责把逐帧状态写成 148×40 字符网格并转成 GPU 布局。
//! EXP-008 #160：网格与 GPU 单元缓冲跨帧复用——`cells` 随渲染命令移交渲染线程，
//! 用毕经归还通道送回本状态，下一帧取回同一分配继续写入。

use std::sync::mpsc::{Receiver, Sender, channel};

use lumino_gfx::midiconsole_renderer::{CellGpu, pack_rgb};
use lumino_midi_loader::MidiDocument;

use super::*;

/// 回收的 cells 缓冲最多保留数量（与流水线在途命令数同量级，防异常堆积）。
const MAX_RECYCLED_CELLS: usize = 8;

/// 导出线程独占的 MidiConsole GPU 网格 / 单元缓冲复用状态。
pub struct MidiConsoleGpuScratch {
    /// 逻辑字符网格（148×40，跨帧复用容量；每帧由 `renderer.render` 覆盖全部单元）。
    grid: Vec<Cell>,
    /// 已由渲染线程归还、等待复用的 cells 缓冲。
    recycled_cells: Vec<Vec<CellGpu>>,
    /// cells 归还发送端（克隆进 `RenderMidiConsoleFrame` 命令）。
    recycle_tx: Sender<Vec<CellGpu>>,
    /// 导出线程侧的归还接收端（每帧取用前排空到 `recycled_cells`）。
    recycle_rx: Receiver<Vec<CellGpu>>,
}

impl MidiConsoleGpuScratch {
    /// 创建复用状态：预分配 148×40 网格并建立 cells 归还通道。
    pub fn new() -> Self {
        let (recycle_tx, recycle_rx) = channel();
        Self {
            grid: vec![Cell::blank(); COLS as usize * ROWS as usize],
            recycled_cells: Vec::new(),
            recycle_tx,
            recycle_rx,
        }
    }

    /// 取一份 cells 归还发送端，随渲染命令交给渲染线程；用毕原样归还。
    pub fn recycle_sender(&self) -> Sender<Vec<CellGpu>> {
        self.recycle_tx.clone()
    }

    /// 渲染当前 tick 并产出 GPU 单元缓冲，优先复用渲染线程归还的 cells 分配。
    pub fn build_cells(
        &mut self,
        renderer: &mut MidiConsoleRenderer,
        document: &MidiDocument,
        tick: u32,
        ppq: u32,
        fps: u32,
    ) -> Vec<CellGpu> {
        for buffer in self.recycle_rx.try_iter() {
            if self.recycled_cells.len() < MAX_RECYCLED_CELLS {
                self.recycled_cells.push(buffer);
            }
        }
        let mut cells = self
            .recycled_cells
            .pop()
            .unwrap_or_else(|| Vec::with_capacity(COLS as usize * ROWS as usize));
        fill_cells_into(
            renderer,
            document,
            tick,
            ppq,
            fps,
            &mut self.grid,
            &mut cells,
        );
        cells
    }

    /// 测试探针：网格缓冲起始地址（验证跨帧未重新分配）。
    #[cfg(test)]
    pub(super) fn grid_ptr(&self) -> *const Cell {
        self.grid.as_ptr()
    }
}

impl Default for MidiConsoleGpuScratch {
    fn default() -> Self {
        Self::new()
    }
}

/// 将当前 tick 的字符状态写入复用网格，并展开为 GPU 单元数组（清空并复用 `cells` 容量）。
fn fill_cells_into(
    renderer: &mut MidiConsoleRenderer,
    document: &MidiDocument,
    tick: u32,
    ppq: u32,
    fps: u32,
    grid: &mut Vec<Cell>,
    cells: &mut Vec<CellGpu>,
) {
    let gw = COLS as usize;
    let gh = ROWS as usize;
    if grid.len() != gw * gh {
        grid.clear();
        grid.resize(gw * gh, Cell::blank());
    }
    renderer.render(grid, document, tick, ppq, fps);
    cells.clear();
    cells.reserve(gw * gh);
    cells.extend(grid.iter().map(|c| CellGpu {
        ch: c.ch as u32,
        fg: pack_rgb(c.fg[0], c.fg[1], c.fg[2]),
        bg: pack_rgb(c.bg[0], c.bg[1], c.bg[2]),
        _pad: 0,
    }));
}

/// 构建当前 tick 的 GPU 字符网格（单帧便捷入口，仅测试用；
/// 生产导出走 [`MidiConsoleGpuScratch::build_cells`] 复用缓冲）。
#[cfg(test)]
pub fn build_midi_console_cells(
    renderer: &mut MidiConsoleRenderer,
    document: &MidiDocument,
    tick: u32,
    ppq: u32,
    fps: u32,
) -> Vec<CellGpu> {
    let mut grid = vec![Cell::blank(); COLS as usize * ROWS as usize];
    let mut cells = Vec::with_capacity(COLS as usize * ROWS as usize);
    fill_cells_into(renderer, document, tick, ppq, fps, &mut grid, &mut cells);
    cells
}
