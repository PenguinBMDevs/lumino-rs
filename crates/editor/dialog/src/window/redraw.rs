//! 对话框窗口 - 重绘

use super::DialogWindow;

impl DialogWindow {
    /// 请求重绘
    pub fn redraw(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }

        // 输入桥与 Host 同时创建；任一缺失说明初始化尚未完成。
        let (Some(egui_input), Some(gfx), Some(ui)) = (
            self.egui_input.as_mut(),
            self.gfx.as_mut(),
            self.ui.as_mut(),
        ) else {
            return;
        };
        let input = egui_input.take_input(&self.window);
        let result = gfx.with_frame(|frame, view| ui.redraw_requested(frame, view, gfx, input));
        match result {
            Ok(Some(output)) => {
                // 光标 / IME / 剪贴板 / OpenUrl 统一由官方桥落地。
                egui_input.handle_platform_output(&self.window, output);
            }
            Ok(None) => {}
            Err(e) => {
                // REND-019（PR-A §1.6）：统一帧错误处置——Outdated 已重配 /
                // Timeout 下帧重试可重绘；Lost/OOM 置停帧标志（禁止盲重绘）
                if gfx.handle_frame_error(&e).should_redraw() {
                    self.window.request_redraw();
                }
            }
        }
    }

    /// 强制重绘：先标记 UI 脏确保 `view()` 重新构建，再执行正常 `redraw`。
    ///
    /// 用于内存监控等需要每帧重新捕获快照的对话框，避免 `render_ui`
    /// 因 `ui_dirty == false` 进入「仅 present 缓存」的早退路径而跳过
    /// `UserInterface::build`（从而跳过 `view()` 中重新捕获 Snapshot）。
    pub fn redraw_force(&mut self) {
        if let Some(ui) = self.ui.as_mut() {
            ui.mark_dirty();
        }
        self.redraw();
    }
}
