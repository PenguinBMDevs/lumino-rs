//! 形状抽屉的 Root 侧行为（独立窗口的本地状态与「插入工程」）
//!
//! 抽屉窗口持有独立 `Root`：形状库、插入参数草稿、状态栏文案都在这里；
//! 真正写入工程仍走 `Editor::insert_shape_pending`（DEBT-14 / DEC-001）。

use lumino_core::shape::{ShapeDrawing, ShapeLibrary, ShapeRect};

use crate::host::ShapeInsertOptions;
use crate::root::Root;
use crate::shape_drawer::fit::{arc_k_for_rect, fit_contain_rect};

/// 浮点参数回填成输入框文本（4.0 → "4"，12.5 → "12.5"）
fn format_number(value: f32) -> String {
    if value.fract().abs() < f32::EPSILON {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

impl Root {
    /// 注入形状库目录（Runner 在抽屉 UI 就绪后调用）
    pub fn set_shape_drawer_dir(&mut self, dir: std::path::PathBuf) {
        let (library, warnings) = ShapeLibrary::load_dir(&dir);
        let state = &mut self.state.shape_drawer;
        state.shapes_dir = dir;
        state.library = library;
        state.warnings = warnings;
        state.status = None;
    }

    /// 注入区域色号上限（DRAW-032）：抽屉是独立窗口，必须由主窗口主动推送
    pub fn set_shape_drawer_use10(&mut self, use10: bool) {
        let max = lumino_core::shape::most_colours(use10);
        self.state.shape_drawer.max_colour = max;
        self.state.shape_drawer.doc.borrow_mut().set_max_colour(max);
    }

    /// 把「退回抽屉」的原图与插入参数回填到抽屉（DEBT-14）
    ///
    /// 只在抽屉窗口自己的 Host 上调用：Runner 从主窗口取走 payload 后推过来。
    pub fn set_shape_drawer_returned(&mut self, payload: lumino_core::shape::DrawerInsert) {
        let state = &mut self.state.shape_drawer;
        state.doc.borrow_mut().load_drawing(&payload.drawing);
        state.selected = Some(payload.drawing.id.clone());
        state.name_input = payload.drawing.name.clone();
        state.insert_beats_text = format_number(payload.spec.beats);
        state.insert_keys_text = format_number(payload.spec.keys);
        state.insert_fit_contain = payload.spec.fit_contain;
        state.status = Some(lumino_core::tr!("已退回抽屉：可调整后重新 Insert").to_string());
    }

    /// 把抽屉当前图形插入主工程（当前轨道 + 播放头；尺寸/比例来自抽屉插入参数）。
    pub fn insert_shape_drawing(
        &mut self,
        drawing: &ShapeDrawing,
        options: ShapeInsertOptions,
    ) -> Result<(), String> {
        let track = self.editor.editor_state.data.current_track;
        if track == 0 {
            return Err("指挥轨不能插入形状，请先选择普通音轨".to_string());
        }
        if !options.beats.is_finite() || options.beats <= 0.0 {
            return Err("插入宽度需为正数（拍）".to_string());
        }
        if !options.keys.is_finite() || !(1.0..=128.0).contains(&options.keys) {
            return Err("插入高度需在 1–128 key".to_string());
        }
        let ppq = f32::from(self.editor.editor_state.view.ppq);
        let tick = self.editor.playback_position.max(0.0);
        let key_lo = 60.0;
        let target = ShapeRect::normalized(
            tick,
            key_lo,
            tick + options.beats * ppq,
            key_lo + options.keys,
        );
        let rect = if options.fit_contain {
            let source = drawing.bounds().unwrap_or(target);
            fit_contain_rect(source, target, ppq)
        } else {
            target
        };
        let model = drawing
            .to_model(track as u16, arc_k_for_rect(rect, ppq), rect)
            .map_err(|error| error.to_string())?;
        // DEBT-14 / DEC-001：Insert 只是提案 —— 生成待确认形状 + 预览音符，
        // document 在 ✓ 之前一个音符都不变，也不产生文档历史。
        let drawer = lumino_core::shape::DrawerInsert::new(
            drawing.clone(),
            lumino_core::shape::ShapeInsertSpec::new(
                options.beats,
                options.keys,
                options.fit_contain,
                rect,
            ),
        );
        if !self.editor.insert_shape_pending(model, drawer) {
            return Err("形状插入失败（请检查当前音轨）".to_string());
        }
        // 已切到形状选择（`insert_shape_pending` 内部完成），pending 可右键。
        self.state.shape_drawer.status = Some(format!(
            "已插入为待确认（{} 拍 x {} key{}）——确认后才写入工程",
            options.beats,
            options.keys,
            if options.fit_contain {
                "，保持比例"
            } else {
                ""
            }
        ));
        Ok(())
    }
}
