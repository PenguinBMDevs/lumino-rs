//! Mask 测试共用夹具 — 仅供 `#[cfg(test)]` 使用
//!
//! 从 `masks/tests.rs` 与 `masks/apply/tests.rs` 抽出，消除重复定义。

use lumino_core::shape::{MaskParams, ShapeGeometry, ShapeKind, ShapeModel, ShapeOp};
use lumino_editor_state::ShapeNote;

use crate::Editor;
use crate::tests::test_helpers::seed_notes;

/// 构造含 3 条种子音符的 Editor（与两处测试模块原有函数逐字一致）。
pub(crate) fn test_editor() -> Editor {
    let mut editor = Editor::new();
    seed_notes(&mut editor, 3, 1, &[]);
    editor
}

/// 构造一个 own=false 的矩形遮罩模型。
pub(crate) fn mask_model() -> ShapeModel {
    let mut geometry =
        ShapeGeometry::from_points([(0.0, 60.0), (480.0, 60.0), (480.0, 64.0), (0.0, 64.0)]);
    geometry.closed = true;
    let mut model = ShapeModel::new(0, 1, ShapeKind::Custom, 0.25);
    model.geometry = geometry;
    model.push_op(ShapeOp::Mask(MaskParams {
        size_keys: 0.0,
        own: false,
        ..MaskParams::default()
    }));
    model
}

/// 构造一个作为被遮对象的线段模型。
pub(crate) fn subject_model() -> ShapeModel {
    ShapeModel::new(0, 1, ShapeKind::Line, 0.25)
}

/// 构造指定轨道上的一条测试音符。
///
/// # 参数
/// * `track` — 音符所属轨道 id
pub(crate) fn note(track: usize) -> ShapeNote {
    ShapeNote {
        track,
        tick: 0.0,
        key: 61,
        length: 480.0,
        velocity: 100,
        channel: 0,
    }
}
