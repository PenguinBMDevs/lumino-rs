//! 素材扫描 / 导入的「请求-注入」状态（H-D1c）。
//!
//! 扫描会遍历用户素材目录并解析每个 `.lmmaterial`；导入会打开原生对话框、
//! 校验并复制文件——两者都是阻塞 IO，只能在 Runner 的后台线程执行。
//! Root 只保存两个请求位与列表快照，Runner 完成后注入
//! [`Root::apply_material_entries`] / [`Root::apply_material_import_outcome`]。
//!
//! 与设备枚举（H-D1a）同一模板；素材 UI 只在主窗，故请求与注入都只走主窗。

use lumino_core::{tr, trf};

use crate::right_sidebar::{
    MaterialEntry, MaterialFileOp, MaterialFileOutcome, MaterialImportOutcome,
};
use crate::root::Root;

/// 待执行的素材后台任务。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MaterialRequests {
    /// 重新扫描素材列表
    pub scan: bool,
    /// 打开导入对话框（选择 → 校验 → 复制）
    pub import: bool,
}

impl MaterialRequests {
    /// 是否没有任何待执行任务。
    pub fn is_empty(self) -> bool {
        !self.scan && !self.import
    }
}

impl Root {
    /// 请求重新扫描素材库（内置 + 用户配置目录）。
    ///
    /// 只置位并标记 `scanning`（面板显示加载态）；扫描由 Runner 执行，
    /// 结果经 [`Root::apply_material_entries`] 注入。重复请求幂等。
    pub fn request_material_scan(&mut self) {
        if self.jobs.material_requests.scan {
            return;
        }
        self.right_sidebar.materials.scanning = true;
        self.jobs.material_requests.scan = true;
    }

    /// 请求导入本地素材文件。
    ///
    /// 对话框、格式校验与复制全部由 Runner 在后台线程完成，结果经
    /// [`Root::apply_material_import_outcome`] 注入；重复请求幂等。
    pub fn import_material_from_local(&mut self) {
        if self.jobs.material_requests.import {
            return;
        }
        self.jobs.material_requests.import = true;
    }

    /// 取走待执行的素材任务（Runner 每帧调用一次）。
    pub fn take_material_requests(&mut self) -> MaterialRequests {
        std::mem::take(&mut self.jobs.material_requests)
    }

    /// 注入素材扫描结果（Runner 后台扫描完成后调用）。
    pub fn apply_material_entries(&mut self, entries: Vec<MaterialEntry>) {
        self.right_sidebar.materials.scanning = false;
        self.right_sidebar.materials.entries = entries;
        tracing::info!(
            "素材库扫描完成：{} 个素材（内置 + 本地）",
            self.right_sidebar.materials.entries.len()
        );
    }

    /// 取走待执行的素材文件操作（重命名 / 删除；Runner 每帧调用一次）。
    pub fn take_material_file_ops(&mut self) -> Vec<MaterialFileOp> {
        std::mem::take(&mut self.jobs.material_file_ops)
    }

    /// 注入素材文件操作结果（Runner 后台线程完成后调用）。
    pub fn apply_material_file_outcome(&mut self, outcome: MaterialFileOutcome) {
        match outcome {
            MaterialFileOutcome::Renamed => {
                self.toast
                    .push(crate::toast::ToastLevel::Success, tr!("素材已重命名"));
                self.request_material_scan();
            }
            MaterialFileOutcome::RenamedOldFileKept(e) => {
                self.toast.push(
                    crate::toast::ToastLevel::Error,
                    trf!("素材已保存为新名称，但旧文件删除失败：{e}", e = e),
                );
                self.request_material_scan();
            }
            MaterialFileOutcome::RenameFailed(message) => {
                self.toast.push(crate::toast::ToastLevel::Error, message);
            }
            MaterialFileOutcome::Deleted => {
                self.toast
                    .push(crate::toast::ToastLevel::Success, tr!("素材已删除"));
                self.request_material_scan();
            }
            MaterialFileOutcome::DeleteFailed(e) => {
                self.toast.push(
                    crate::toast::ToastLevel::Error,
                    trf!("素材删除失败：{e}", e = e),
                );
            }
            MaterialFileOutcome::UnexpectedFailure(e) => {
                self.toast.push(
                    crate::toast::ToastLevel::Error,
                    trf!("素材操作失败：{e}", e = e),
                );
            }
        }
    }

    /// 注入素材导入结果（Runner 后台流程完成后调用）。
    ///
    /// 只负责用户可见反馈与重扫请求；文件操作已经在线程里完成。
    pub fn apply_material_import_outcome(&mut self, outcome: MaterialImportOutcome) {
        match outcome {
            MaterialImportOutcome::Cancelled => {}
            MaterialImportOutcome::Invalid => {
                tracing::error!("导入失败：所选文件不是素材文件（.lmmaterial）");
                self.toast.push(
                    crate::toast::ToastLevel::Error,
                    tr!("素材导入失败：不是有效的素材文件"),
                );
            }
            MaterialImportOutcome::Imported => {
                self.toast
                    .push(crate::toast::ToastLevel::Success, tr!("素材已导入"));
                // 重新扫描列表
                self.request_material_scan();
            }
            MaterialImportOutcome::CopyFailed(e) => {
                tracing::error!("素材导入失败：{e}");
                self.toast.push(
                    crate::toast::ToastLevel::Error,
                    tr!("素材导入失败：复制文件出错"),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
