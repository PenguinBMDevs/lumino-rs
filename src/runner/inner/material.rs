//! H-D1c：素材扫描 / 导入的请求-注入路由。
//!
//! `Root` 只置请求位（[`lumino_ui::root::MaterialRequests`]），本模块每帧取走
//! 请求、交给 [`MaterialService`](crate::runner::material::MaterialService) 起线程，
//! 完成后把列表 / 导入结果注入主窗。素材 UI 只在主窗，无多窗口路由。

use super::RunnerInner;

impl RunnerInner {
    /// 每帧一步：先收割结果并注入，再取走新请求。
    pub(crate) fn step_material_tasks(&mut self) {
        self.drain_material_results();

        let requests = self
            .window_state
            .window
            .ui_mut()
            .root_mut()
            .take_material_requests();
        if requests.scan {
            self.material
                .start_scan(lumino_ui::right_sidebar::user_materials_dir());
        }
        if requests.import {
            self.material
                .start_import(lumino_ui::right_sidebar::user_materials_dir());
        }

        let file_ops = self
            .window_state
            .window
            .ui_mut()
            .root_mut()
            .take_material_file_ops();
        for op in file_ops {
            self.material.enqueue_file_op(op);
        }
        // 一次只跑一个文件操作，保持用户点击顺序；完成由 try_finish 收割。
        self.material.start_next_file_op();
    }

    /// 收割一轮结果并注入主窗。
    fn drain_material_results(&mut self) {
        let Some(results) = self.material.try_finish() else {
            return;
        };
        let ui = self.window_state.window.ui_mut();
        if let Some(entries) = results.entries {
            ui.apply_material_entries(entries);
        }
        if let Some(outcome) = results.import {
            ui.apply_material_import_outcome(outcome);
        }
        if let Some(outcome) = results.file_op {
            ui.apply_material_file_outcome(outcome);
        }
    }
}
