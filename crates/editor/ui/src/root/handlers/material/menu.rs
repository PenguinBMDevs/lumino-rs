//! 素材右键菜单：打开 / 关闭 / 项点击 / 重命名 / 删除确认
//!
//! 2026-08-18 拆分：原 `root/handlers/material.rs`（803 行）按职责拆分，
//! 本模块承载素材右键菜单及其重命名 / 删除确认流程。

use lumino_core::tr;
use lumino_message::MaterialContextMenuItem;

use crate::root::Root;
use crate::toast::ToastLevel;

impl Root {
    // ── 素材右键菜单 ──

    /// 处理打开素材右键菜单
    pub(crate) fn open_material_context_menu(&mut self, index: usize) {
        if self.right_sidebar.materials.entries.get(index).is_none() {
            return;
        }
        // 互斥：关闭其他浮动状态
        self.right_sidebar.materials.add_menu_open = false;
        self.right_sidebar.materials.renaming_material = None;
        self.right_sidebar.materials.pending_delete = None;
        // 快照当前鼠标位置（面板局部坐标）作为菜单弹出位置；
        // 菜单打开期间该位置冻结，不跟随鼠标移动
        self.right_sidebar.materials.context_menu_pos =
            self.right_sidebar.materials.context_cursor_pos;
        self.right_sidebar.materials.context_menu_target = Some(index);
    }

    /// 处理关闭素材右键菜单
    pub(crate) fn close_material_context_menu(&mut self) {
        self.right_sidebar.materials.context_menu_target = None;
        self.right_sidebar.materials.context_menu_pos = None;
    }

    /// 处理点击素材右键菜单项
    pub(crate) fn handle_material_context_menu_item_clicked(
        &mut self,
        index: usize,
        item: MaterialContextMenuItem,
    ) {
        self.right_sidebar.materials.context_menu_target = None;
        match item {
            MaterialContextMenuItem::Rename => {
                // 仅用户素材可重命名（内置素材的按钮已置灰，此处为防御）
                if let Some(entry) = self.right_sidebar.materials.entries.get(index)
                    && entry.path.is_some()
                {
                    self.right_sidebar.materials.renaming_material =
                        Some((index, entry.name.clone()));
                }
            }
            MaterialContextMenuItem::Delete => {
                // 仅用户素材可删除（内置素材的按钮已置灰，此处为防御）
                if let Some(entry) = self.right_sidebar.materials.entries.get(index)
                    && entry.path.is_some()
                {
                    // DRAW-045：确认框是独立 OS 窗口。主窗口保留待确认下标，
                    // 作为回执配对依据（列表在对话框展示期间可能刷新）。
                    self.right_sidebar.materials.pending_delete = Some(index);
                    self.right_sidebar.materials.pending_delete_name = Some(entry.name.clone());
                    crate::event::emit(crate::event::Event::Window(
                        crate::event::window::Event::open_material_delete_dialog(
                            index,
                            entry.name.clone(),
                        ),
                    ));
                }
            }
            MaterialContextMenuItem::UploadToCloud => {
                // 仅用户素材可上传到云（内置素材为程序资产，按钮已置灰，此处为防御）
                if let Some(entry) = self.right_sidebar.materials.entries.get(index)
                    && entry.path.is_some()
                {
                    self.upload_material_to_cloud(index);
                }
            }
        }
    }

    // ── 素材重命名 ──

    /// 处理素材重命名输入变化
    pub(crate) fn handle_material_rename_input_changed(&mut self, value: String) {
        if let Some((_, buffer)) = &mut self.right_sidebar.materials.renaming_material {
            *buffer = value;
        }
    }

    /// 处理取消素材重命名
    pub(crate) fn cancel_material_rename(&mut self) {
        self.right_sidebar.materials.renaming_material = None;
    }

    /// 处理确认素材重命名（H-D1c2：只排队，不在 UI 线程做文件 IO）
    ///
    /// 名称校验与内置素材守卫留在 UI；加载工程 → 新名称保存 → 删除旧文件由
    /// Runner 后台线程执行，结果经 `Root::apply_material_file_outcome` 弹 toast
    /// 并重新扫描。
    pub(crate) fn confirm_material_rename(&mut self) {
        let Some((index, buffer)) = self.right_sidebar.materials.renaming_material.take() else {
            return;
        };
        let new_name = buffer.trim().replace(['/', '\\'], "_");
        if new_name.is_empty() || new_name == "." || new_name == ".." {
            self.toast.push(ToastLevel::Error, tr!("素材名称不能为空"));
            return;
        }
        let Some(entry) = self.right_sidebar.materials.entries.get(index) else {
            return;
        };
        let Some(old_path) = &entry.path else {
            self.toast
                .push(ToastLevel::Error, tr!("内置素材不可重命名"));
            return;
        };
        self.jobs
            .material_file_ops
            .push(crate::right_sidebar::MaterialFileOp::Rename {
                old_path: old_path.clone(),
                new_name,
                user_dir: crate::right_sidebar::user_materials_dir(),
            });
    }

    // ── 素材删除确认 ──

    /// 处理取消素材删除确认
    ///
    /// 独立删除确认窗口的「取消」/ 窗口 X 关闭都会走到这里，清除主窗口的待确认态。
    /// 跨 crate 入口：Runner 经 `host::update_root` 调用（H-B1）。
    pub fn cancel_material_delete(&mut self) {
        self.right_sidebar.materials.pending_delete = None;
        self.right_sidebar.materials.pending_delete_name = None;
    }

    /// 处理确认素材删除（H-D1c2：只排队，文件删除由 Runner 后台线程执行）
    ///
    /// `index` 必须与当前待确认索引一致（防御：只允许确认与请求配对的素材项）。
    /// 独立删除确认窗口的「删除」按钮经 Runner 分派后调用。
    pub fn confirm_material_delete(&mut self, index: usize) {
        if self.right_sidebar.materials.pending_delete != Some(index) {
            return;
        }
        self.right_sidebar.materials.pending_delete = None;
        self.right_sidebar.materials.pending_delete_name = None;
        let Some(entry) = self.right_sidebar.materials.entries.get(index) else {
            return;
        };
        let Some(path) = &entry.path else {
            self.toast.push(ToastLevel::Error, tr!("内置素材不可删除"));
            return;
        };
        self.jobs
            .material_file_ops
            .push(crate::right_sidebar::MaterialFileOp::Delete { path: path.clone() });
    }
}
