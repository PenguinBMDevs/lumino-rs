//! 帧内像素矩形（单位：像素，左上角 + 尺寸）。
//!
//! 纯数据 + 纯几何，不依赖 GPU 与具体渲染后端，因此可以脱离设备单测。
//!
//! # 坐标口径
//!
//! 本类型描述的是**纹理/帧内部的像素区域**（帧内坐标，左上角 + 尺寸），与
//! 「四边形画到屏幕上的物理位置」完全无关：后者决定画到屏幕哪儿，前者决定
//! 重写纹理哪块像素。二者绝不能互相换算，否则脏区会随窗口位置漂移。
//!
//! CPU 区域重绘与 GPU 局部上传通过别名引用本类型（[`crate::PixelRect`]），
//! 保证两端的脏区几何只有这一份实现。

/// 帧内像素矩形（左上角 + 尺寸，单位：像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PixelRect {
    /// 左上角 X（含）
    pub x: u32,
    /// 左上角 Y（含）
    pub y: u32,
    /// 宽（像素，> 0 才有意义）
    pub width: u32,
    /// 高（像素，> 0 才有意义）
    pub height: u32,
}

impl PixelRect {
    /// 构造矩形。
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// 是否为空矩形（宽或高为 0）。
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// 面积（像素数）；超大矩形用 `u64` 承载，不溢出。
    #[inline]
    #[must_use]
    pub const fn area(&self) -> u64 {
        (self.width as u64) * (self.height as u64)
    }

    /// 夹到 `[0, max_width] × [0, max_height]`；完全越界（或为空）返回 `None`。
    ///
    /// 越界部分被**裁剪**而不是平移：区域重绘与局部上传只应影响它覆盖得到的像素。
    #[must_use]
    pub fn clamp_to(self, max_width: u32, max_height: u32) -> Option<Self> {
        let x0 = self.x.min(max_width);
        let y0 = self.y.min(max_height);
        let x1 = self.x.saturating_add(self.width).min(max_width);
        let y1 = self.y.saturating_add(self.height).min(max_height);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(Self {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }

    /// 两个矩形的外接矩形（脏区 union；空矩形不参与扩张）。
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self
            .x
            .saturating_add(self.width)
            .max(other.x.saturating_add(other.width));
        let y1 = self
            .y
            .saturating_add(self.height)
            .max(other.y.saturating_add(other.height));
        Self {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
    }

    /// 是否**非空且完整**落在 `(width, height)` 帧内（局部上传的准入条件）。
    ///
    /// 部分越界的矩形一律判否：脏区是帧生产者给出的**完整**变更范围，
    /// 越界说明生产者与帧尺寸自相矛盾，此时保守回退全量上传而不是猜。
    #[must_use]
    pub fn is_within(self, width: u32, height: u32) -> bool {
        !self.is_empty() && self.clamp_to(width, height) == Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pixel_rect_is_within_is_strict() {
        assert!(PixelRect::new(0, 0, 4, 4).is_within(4, 4));
        assert!(PixelRect::new(1, 1, 2, 2).is_within(4, 4));
        // 部分越界 → 否（脏区必须完整落在帧内，越界说明生产者自相矛盾）
        assert!(!PixelRect::new(2, 2, 4, 4).is_within(4, 4));
        assert!(!PixelRect::new(4, 0, 1, 1).is_within(4, 4));
        // 空矩形 → 否
        assert!(!PixelRect::new(0, 0, 0, 2).is_within(4, 4));
        // 尺寸为 0 的帧 → 否
        assert!(!PixelRect::new(0, 0, 1, 1).is_within(0, 0));
    }

    #[test]
    fn test_pixel_rect_empty_and_area() {
        assert!(PixelRect::new(1, 2, 0, 5).is_empty());
        assert!(PixelRect::new(1, 2, 5, 0).is_empty());
        assert!(!PixelRect::new(1, 2, 3, 4).is_empty());
        assert_eq!(PixelRect::new(1, 2, 3, 4).area(), 12);
        assert_eq!(PixelRect::default().area(), 0);
        assert_eq!(
            PixelRect::new(0, 0, u32::MAX, 2).area(),
            u64::from(u32::MAX) * 2,
            "面积必须用 u64 承载，不能溢出 u32"
        );
    }

    #[test]
    fn test_pixel_rect_clamp_clips_overflow() {
        // 右侧/下侧越界：裁剪而不是平移
        let clamped = PixelRect::new(2, 2, 4, 4)
            .clamp_to(4, 4)
            .expect("部分越界应可裁剪");
        assert_eq!(clamped, PixelRect::new(2, 2, 2, 2));

        // 完全在帧内：原样返回
        let inner = PixelRect::new(1, 1, 2, 2);
        assert_eq!(inner.clamp_to(4, 4), Some(inner));

        // 起点越界 / 空矩形 / 饱和溢出：一律 None
        assert_eq!(PixelRect::new(4, 0, 1, 1).clamp_to(4, 4), None);
        assert_eq!(PixelRect::new(0, 4, 1, 1).clamp_to(4, 4), None);
        assert_eq!(PixelRect::new(0, 0, 0, 0).clamp_to(4, 4), None);
        assert_eq!(
            PixelRect::new(u32::MAX, 0, u32::MAX, 1).clamp_to(4, 4),
            None
        );
    }

    #[test]
    fn test_pixel_rect_union_covers_both() {
        let a = PixelRect::new(10, 20, 5, 5);
        let b = PixelRect::new(16, 10, 4, 4);
        assert_eq!(a.union(b), PixelRect::new(10, 10, 10, 15));
        let empty = PixelRect::new(3, 3, 0, 0);
        assert_eq!(a.union(empty), a, "空矩形不得扩张并集");
        assert_eq!(empty.union(a), a);
    }
}
