//! 瀑布流几何：键列布局、音符/键盘像素矩形、坐标换算。
//!
//! 全部规则对齐 `ui` 的 `KeyboardRenderer` 着色器（外观事实源）：
//! - 键盘高 `kb_h = clamp(width * 0.0675, 36, 140)`，落点线 `keyboard_y = height - kb_h`；
//! - 音列宽度：白键 `white_w = width / white_count`，黑键 `0.58 * white_w`，
//!   黑键中心落在左侧白键数 × 白键宽的边界上；
//! - 音符竖向：`y_top = keyboard_y - ((start+len)*zoom_x - scroll_x)`，
//!   `y_bot = keyboard_y - (start*zoom_x - scroll_x)`；
//! - 像素覆盖：像素中心落在 `[edge, edge)` 半开区间内（与 GPU 三角形光栅一致），
//!   即 `fill_start(edge) = ceil(edge - 0.5)` 作为左/上界与右/下界。

/// 键盘高度 / 画布宽度比例（与 `keyboard_renderer.rs` 一致）。
pub(crate) const KEY_HEIGHT_RATIO: f32 = 0.0675;
/// 键盘最小高度（像素）。
pub(crate) const MIN_KEY_HEIGHT: f32 = 36.0;
/// 键盘最大高度（像素）。
pub(crate) const MAX_KEY_HEIGHT: f32 = 140.0;
/// 黑键 / 白键宽度比（与 `NOTE_SHADER` 一致）。
pub(crate) const BLACK_KEY_WIDTH_RATIO: f32 = 0.58;
/// 黑键 / 键盘条高度比（与 `key_layout.rs` 一致）。
pub(crate) const BLACK_KEY_HEIGHT_RATIO: f32 = 0.62;
/// 音符 key 的上限（u8 全范围）。
pub(crate) const MAX_NOTE_KEYS: usize = 256;
/// 空 key 槽（`white_at_x` / `black_at_x` 使用）。
pub(crate) const NO_KEY: u16 = u16::MAX;

/// 首个像素中心 ≥ `edge` 的像素下标（左/上界；也用作半开右/下界）。
#[inline]
pub(crate) fn fill_start(edge: f32) -> i32 {
    (edge - 0.5).ceil() as i32
}

/// 是否黑键（C#/D#/F#/G#/A#），与 `NOTE_SHADER::is_black_key` 同式。
#[inline]
pub(crate) fn is_black_key(key: i32) -> bool {
    matches!(key.rem_euclid(12), 1 | 3 | 6 | 8 | 10)
}

/// `[0, k)` 范围内的白键数量（与着色器 `whites_before` 完全一致）。
///
/// 阈值 `{1,3,5,6,8,10}` 为黑键音级：跨过一个黑键音级，白键序号 +1；
/// **B(rem=11) 是白键**，不能计入阈值。
#[inline]
pub(crate) fn whites_before(k: i32) -> i32 {
    let oct = k.div_euclid(12);
    let rem = k.rem_euclid(12);
    let mut wb = 0i32;
    for threshold in [1, 3, 5, 6, 8, 10] {
        if rem >= threshold {
            wb += 1;
        }
    }
    oct * 7 + wb
}

/// 一个 MIDI key 的列几何与键盘像素矩形。
#[derive(Debug, Clone, Copy)]
pub(crate) struct KeyColumn {
    /// 音符列像素范围 `[x0, x1)`（已按像素中心规则取整，未裁到画布）。
    pub(crate) px0: i32,
    pub(crate) px1: i32,
    /// 键盘条内像素矩形（已裁到画布；越界时为空）。
    pub(crate) kb_y0: i32,
    pub(crate) kb_y1: i32,
    /// 是否黑键。
    pub(crate) is_black: bool,
}

/// 黑键列的一段像素及其底层白键（覆盖光栅预计算用，黑键列可能跨两个白键）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlackOverlaySpan {
    pub(crate) x0: i32,
    pub(crate) x1: i32,
    /// 底层白键（`NO_KEY` = 该段没有白键列）。
    pub(crate) white_key: u16,
}

/// 按 `white_at_x` 的连续段把黑键列 `[x0, x1)` 切成若干 `BlackOverlaySpan`。
fn push_black_overlays(
    overlays: &mut Vec<BlackOverlaySpan>,
    white_at_x: &[u16],
    x0: usize,
    x1: usize,
) {
    if x1 <= x0 || x0 >= white_at_x.len() {
        return;
    }
    let x1 = x1.min(white_at_x.len());
    let mut start = x0;
    let mut current = white_at_x[x0];
    for (x, &white) in white_at_x.iter().enumerate().take(x1).skip(x0 + 1) {
        if white != current {
            overlays.push(BlackOverlaySpan {
                x0: start as i32,
                x1: x as i32,
                white_key: current,
            });
            start = x;
            current = white;
        }
    }
    overlays.push(BlackOverlaySpan {
        x0: start as i32,
        x1: x1 as i32,
        white_key: current,
    });
}

/// 键列 / 键盘 / 像素采样布局缓存（尺寸或键数变化时重建）。
#[derive(Debug)]
pub(crate) struct KeyLayout {
    width: u32,
    height: u32,
    key_count: u16,
    keyboard_y: f32,
    note_rows: u32,
    columns: Vec<KeyColumn>,
    /// 每个黑键列按底层白键切分后的像素段（按 key 索引；白键为空）。
    black_overlays: Vec<Vec<BlackOverlaySpan>>,
}

impl KeyLayout {
    /// 构建布局缓存。
    pub(crate) fn new(width: u32, height: u32, key_count: u16) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        let key_count = key_count.clamp(1, MAX_NOTE_KEYS as u16);
        let width_f = width as f32;
        let height_f = height as f32;
        let kb_h = (width_f * KEY_HEIGHT_RATIO).clamp(MIN_KEY_HEIGHT, MAX_KEY_HEIGHT);
        let keyboard_y = height_f - kb_h;
        let note_rows = fill_start(keyboard_y).clamp(0, height as i32) as u32;
        let white_count = whites_before(i32::from(key_count)).max(1) as f32;
        let white_w = width_f / white_count;
        let black_w = white_w * BLACK_KEY_WIDTH_RATIO;

        let mut columns = Vec::with_capacity(MAX_NOTE_KEYS);
        for key in 0..MAX_NOTE_KEYS {
            let key_i = key as i32;
            let is_black = is_black_key(key_i);
            let whites = whites_before(key_i) as f32;
            let (x, w) = if is_black {
                (whites * white_w - black_w * 0.5, black_w)
            } else {
                (whites * white_w, white_w)
            };
            let px0 = fill_start(x);
            let px1 = fill_start(x + w);
            let kb_height = if is_black {
                kb_h * BLACK_KEY_HEIGHT_RATIO
            } else {
                kb_h
            };
            let kb_y0 = fill_start(keyboard_y).clamp(0, height as i32);
            let kb_y1 = fill_start(keyboard_y + kb_height).clamp(0, height as i32);
            columns.push(KeyColumn {
                px0,
                px1,
                kb_y0,
                kb_y1,
                is_black,
            });
        }

        let mut white_at_x = vec![NO_KEY; width as usize];
        let keys = key_count as usize;
        for (key, column) in columns.iter().enumerate().take(keys) {
            if column.is_black {
                continue;
            }
            let x0 = column.px0.clamp(0, width as i32) as usize;
            let x1 = column.px1.clamp(0, width as i32) as usize;
            for slot in white_at_x.iter_mut().take(x1).skip(x0) {
                *slot = key as u16;
            }
        }
        // 黑键列可能跨两个白键：按 white_at_x 的连续相同白键切段，供覆盖光栅整段 SIMD 填充。
        let mut black_overlays: Vec<Vec<BlackOverlaySpan>> =
            (0..MAX_NOTE_KEYS).map(|_| Vec::new()).collect();
        for (key, column) in columns.iter().enumerate().take(keys) {
            if !column.is_black {
                continue;
            }
            let x0 = column.px0.clamp(0, width as i32) as usize;
            let x1 = column.px1.clamp(0, width as i32) as usize;
            push_black_overlays(&mut black_overlays[key], &white_at_x, x0, x1);
        }

        Self {
            width,
            height,
            key_count,
            keyboard_y,
            note_rows,
            columns,
            black_overlays,
        }
    }

    pub(crate) fn width(&self) -> u32 {
        self.width
    }

    pub(crate) fn height(&self) -> u32 {
        self.height
    }

    pub(crate) fn key_count(&self) -> u16 {
        self.key_count
    }

    pub(crate) fn keyboard_y(&self) -> f32 {
        self.keyboard_y
    }

    /// 键盘条首行（音符区行数 = `0..note_rows`）。
    pub(crate) fn note_rows(&self) -> u32 {
        self.note_rows
    }

    #[cfg(test)]
    pub(crate) fn column(&self, key: usize) -> Option<&KeyColumn> {
        self.columns.get(key)
    }

    /// 所有键列（长度固定 256；调用方按 `key_count` 截取）。
    pub(crate) fn columns(&self) -> &[KeyColumn] {
        &self.columns
    }

    /// 黑键列的预计算像素段（按底层白键切分；白键 key 返回空切片）。
    pub(crate) fn black_overlays(&self, key: usize) -> &[BlackOverlaySpan] {
        self.black_overlays
            .get(key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// 音符像素矩形 `(x0, x1, y0, y1)`（未裁剪；无面积返回 `None`）。
    pub(crate) fn note_rect(
        &self,
        key: u8,
        start_tick: u32,
        end_tick: u32,
        zoom_x: f32,
        scroll_x: f32,
    ) -> Option<(i32, i32, i32, i32)> {
        if !zoom_x.is_finite() || zoom_x <= 0.0 || !scroll_x.is_finite() {
            return None;
        }
        if end_tick <= start_tick {
            return None;
        }
        let column = self.columns.get(usize::from(key))?;
        let start_f = start_tick as f32;
        let len_f = (end_tick - start_tick) as f32;
        let y_top = self.keyboard_y - ((start_f + len_f) * zoom_x - scroll_x);
        let y_bot = self.keyboard_y - (start_f * zoom_x - scroll_x);
        let y0 = fill_start(y_top);
        let y1 = fill_start(y_bot);
        if column.px1 <= column.px0 || y1 <= y0 {
            return None;
        }
        Some((column.px0, column.px1, y0, y1))
    }

    /// 像素行区间 `[row_min, row_max)` 对应的保守可见 tick 区间（用于候选查询）。
    pub(crate) fn tick_range_for_rows(
        &self,
        row_min: u32,
        row_max: u32,
        zoom_x: f32,
        scroll_x: f32,
    ) -> (u32, u32) {
        if !zoom_x.is_finite() || zoom_x <= 0.0 || !scroll_x.is_finite() || row_max <= row_min {
            return (0, 0);
        }
        // 行中心 y+0.5 对应 tick = (scroll + keyboard_y - y) / zoom；
        // 用行带上下边界（y=row_min 顶边、y=row_max 底边）取整数外扩；
        // 像素中心覆盖下边缘可能差半像素，这里取 ±1 像素余量保证不漏音符。
        let y_top = row_min as f32 - 1.0;
        let y_bottom = row_max as f32 + 1.0;
        let mut tick_lo = ((scroll_x + self.keyboard_y - y_bottom) / zoom_x).floor();
        if !tick_lo.is_finite() || tick_lo < 0.0 {
            tick_lo = 0.0;
        }
        let mut tick_hi = ((scroll_x + self.keyboard_y - y_top) / zoom_x).ceil();
        if !tick_hi.is_finite() {
            tick_hi = tick_lo;
        }
        let lo = tick_lo.clamp(0.0, u32::MAX as f32) as u32;
        let hi = tick_hi.max(lo as f32 + 1.0).clamp(0.0, u32::MAX as f32) as u32;
        (lo, hi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whites_before_matches_keyboard_layout() {
        assert_eq!(whites_before(0), 0);
        assert_eq!(whites_before(1), 1);
        assert_eq!(whites_before(12), 7);
        assert_eq!(whites_before(128), 75, "128 键 = 75 白键");
        assert_eq!(whites_before(256), 149, "256 键 = 149 白键");
    }

    #[test]
    fn black_key_predicate_matches_shader() {
        let black: Vec<i32> = (0..12).filter(|&k| is_black_key(k)).collect();
        assert_eq!(black, vec![1, 3, 6, 8, 10]);
    }

    #[test]
    fn fill_start_is_pixel_center_rule() {
        assert_eq!(fill_start(0.0), 0);
        assert_eq!(fill_start(0.5), 0);
        assert_eq!(fill_start(0.51), 1);
        assert_eq!(fill_start(10.5), 10);
        assert_eq!(fill_start(10.75), 11);
        assert_eq!(fill_start(10.0), 10);
    }

    #[test]
    fn layout_keyboard_rows_and_height() {
        let layout = KeyLayout::new(1672, 1002, 128);
        let kb_h = 1672.0 * KEY_HEIGHT_RATIO;
        let keyboard_y = 1002.0 - kb_h;
        assert!((layout.keyboard_y() - keyboard_y).abs() < 1e-3);
        assert_eq!(layout.note_rows(), fill_start(keyboard_y) as u32);
        let white = layout.column(0).expect("key 0");
        assert!(!white.is_black);
        assert_eq!(white.px0, 0);
        assert_eq!(white.px1, fill_start(1672.0 / 75.0));
        let black = layout.column(1).expect("key 1");
        assert!(black.is_black);
        assert_eq!(
            black.px0,
            fill_start(1672.0 / 75.0 - (1672.0 / 75.0 * 0.58) * 0.5)
        );
    }

    #[test]
    fn note_rect_lands_on_keyboard_y() {
        let layout = KeyLayout::new(1000, 500, 128);
        let zoom_x = 0.5;
        let scroll_x = 1000.0 * zoom_x; // 落点 tick = 1000
        let (_, _, y0, y1) = layout
            .note_rect(60, 1000, 1200, zoom_x, scroll_x)
            .expect("note rect");
        let expected_bottom = layout.keyboard_y();
        assert_eq!(y1, fill_start(expected_bottom));
        assert_eq!(y0, fill_start(expected_bottom - 200.0 * zoom_x));
    }

    #[test]
    fn white_key_table_covers_white_columns_and_black_columns_overlap() {
        let layout = KeyLayout::new(1000, 400, 128);
        assert_eq!(layout.black_overlays(0).len(), 0, "白键无覆盖段");
        let white = layout.column(0).expect("key 0");
        let black = layout.column(1).expect("key 1");
        assert!(black.is_black);
        assert!(
            black.px0 < white.px1 && black.px1 > white.px0,
            "黑键列必须与相邻白键列重叠"
        );
        // 重叠像素的底层白键归属仍是左侧白键（key 0），覆盖层据此比较轨道先后。
        let overlap_x = black.px0.max(white.px0);
        let spans = layout.black_overlays(1);
        let span = spans
            .iter()
            .find(|span| span.x0 <= overlap_x && overlap_x < span.x1)
            .expect("黑键左段必须覆盖重叠像素");
        assert_eq!(span.white_key, 0, "重叠像素底层白键必须是 key 0");
    }

    #[test]
    fn key_count_is_clamped_to_256_keys() {
        let layout = KeyLayout::new(1000, 400, 999);
        assert_eq!(layout.key_count(), 256);
        assert_eq!(layout.columns().len(), 256);
    }

    #[test]
    fn black_overlays_cover_black_columns_with_underlying_white() {
        for &(width, height, key_count) in &[
            (1000u32, 400u32, 128u16),
            (1672, 1002, 256),
            (7, 120, 168),
            (37, 300, 61),
        ] {
            let layout = KeyLayout::new(width, height, key_count);
            for (key, column) in layout.columns().iter().enumerate().take(key_count as usize) {
                let spans = layout.black_overlays(key);
                if !column.is_black {
                    assert!(spans.is_empty(), "白键 key={key} 不应有黑键覆盖段");
                    continue;
                }
                let x0 = column.px0.clamp(0, width as i32);
                let x1 = column.px1.clamp(0, width as i32);
                if x1 <= x0 {
                    assert!(spans.is_empty());
                    continue;
                }
                let mut cursor = x0;
                for span in spans {
                    assert_eq!(span.x0, cursor, "黑键段必须连续覆盖");
                    assert!(span.x1 > span.x0);
                    assert!(span.x1 <= x1, "段不得越出黑键列");
                    cursor = span.x1;
                }
                assert_eq!(cursor, x1, "黑键段必须覆盖整个黑键列");
            }
        }
    }
}
