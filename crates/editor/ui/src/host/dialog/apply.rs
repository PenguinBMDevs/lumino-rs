//! Host 对话框应用子模块 — apply_* 数据回写与应用

use crate::host::Host;
use crate::window;

mod onion;

impl Host {
    /// 应用设置面板配置到主窗口
    pub fn apply_settings(&mut self, mut settings: crate::settings::SettingsPanel, theme: String) {
        // 同步主题：与设置面板预览、View 菜单共用同一条主题事务，避免
        // "清缓存/置脏/请求重绘"三处各写一半导致网格与 UI 不同步。
        if self.root.window.theme.to_string() != theme {
            self.apply_theme_change(window::Event::theme(theme));
        }

        // 洋葱皮渲染后端：锁定/模式不兼容时拒绝并把值回写成运行时真值，
        // 必须早于 `root.apply_settings`（否则主 Root 会记下一个没生效的后端）。
        self.apply_onion_backend_switch(&mut settings);

        self.root.apply_settings(settings);
        // UI-001（egui 版）：字体改动立即生效——登记新字体后代数变化，
        // 各 egui Context 在下一帧 `fonts::install` 时重建字体表，无需重启。
        crate::font::apply(
            &self.root.settings.editing.program_font_name,
            &self.root.settings.editing.program_font_path,
        );
        self.ui_dirty = true;
        self.window_ctx.window.request_redraw();
    }

    /// 更新主题（对外入口，供 Runner / 对话框广播调用）
    pub fn update_theme(&mut self, theme: String) {
        self.apply_theme_change(window::Event::theme(theme));
    }

    /// 主题变更的**唯一事务入口**（主窗口 / 对话框 / 设置面板预览 / View 菜单共用）。
    ///
    /// 一次完成四件事，少任何一步都会出现"UI 已换主题、网格还是上一主题"：
    /// 1. 路由 `Theme` 事件 → `Root::window.theme` 换新（egui 外壳立即生效）；
    /// 2. 失效 UI 侧绘制缓存（`grid_cache` / `keyboard_cache` / `ruler_cache`）；
    /// 3. **标记离屏内容脏**：主题色是离屏帧的 uniform 输入，属于内容变化。
    ///    不置脏 ⇒ `redraw_separate_thread` 走「允许 present 落后一帧」分支，且
    ///    视口未变不会登记 `pending_present_flush` ⇒ 屏幕长期停在上一主题的
    ///    离屏帧，直到下一次无关重绘才被替换（2026-10-28 网格背景慢一步的根因）；
    /// 4. 置 `ui_dirty` 并请求重绘，确保新帧一定会被生产出来。
    ///
    /// 四件事必须原子完成：拆到各入口各写一半，就是"抽屉换了、网格没换"的来源。
    pub(crate) fn apply_theme_change(&mut self, message: crate::message::Message) {
        let old = self.root.window.theme.to_string();
        self.route_message(message);
        invalidate_theme_caches(self);
        tracing::info!(
            old_theme = %old,
            new_theme = %self.root.window.theme,
            "主题已切换：离屏内容标记为脏（有渲染线程的窗口本帧同步呈现新主题）"
        );
    }
}

/// 主题相关的缓存失效 + 内容脏标记（供 [`Host::apply_theme_change`] 使用）。
fn invalidate_theme_caches(root: &mut Host) {
    // 关键：主题 = 离屏内容，不是"视口变化"。纯视口变化可以落后一帧，
    // 主题变化落后一帧就表现为「网格慢一步、移动鼠标才恢复」。
    root.render_ctx.mark_render_content_dirty();
    root.ui_dirty = true;
    root.window_ctx.window.request_redraw();
}
