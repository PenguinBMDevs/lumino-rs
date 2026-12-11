//! 视频导出预览帧辅助函数。

/// 最近邻缩放 + BGRA→RGBA 交换（零拷贝预览路径）。
///
/// 输入为 BGRA 格式，输出为 RGBA 格式。
/// 等价于先 `downscale_rgba` 再 `swap(0,2)`，但只需一次内存分配
/// 且避免全帧 clone（约 8MB@1080p）。
pub(crate) fn downscale_bgra_to_rgba(
    src: &[u8],
    sw: u32,
    sh: u32,
    tw: u32,
    th: u32,
) -> (Vec<u8>, u32, u32) {
    if tw >= sw || th >= sh || tw == 0 || th == 0 {
        // 不需缩小：直接 clone 并在 clone 中交换
        let mut dst = src.to_vec();
        for pixel in dst.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        return (dst, sw, sh);
    }
    let mut dst = vec![0u8; (tw * th * 4) as usize];
    for dy in 0..th {
        let sy = (dy as f64 * sh as f64 / th as f64) as u32;
        let src_row = (sy * sw * 4) as usize;
        let dst_row = (dy * tw * 4) as usize;
        for dx in 0..tw {
            let sx = (dx as f64 * sw as f64 / tw as f64) as u32;
            let si = src_row + (sx * 4) as usize;
            let di = dst_row + (dx * 4) as usize;
            // BGRA → RGBA: 读取 B,G,R,A → 写入 R,G,B,A
            dst[di] = src[si + 2]; // R
            dst[di + 1] = src[si + 1]; // G
            dst[di + 2] = src[si]; // B
            dst[di + 3] = src[si + 3]; // A
        }
    }
    (dst, tw, th)
}
