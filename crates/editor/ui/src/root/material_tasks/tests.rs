//! H-D1c：素材任务的请求位与结果注入（Root 侧纯状态行为）。

use crate::right_sidebar::{MaterialEntry, MaterialImportOutcome};
use crate::root::Root;
use lumino_core::storage::config::UiConfig;
use std::path::PathBuf;

fn create_root() -> Root {
    Root::new(&UiConfig::default())
}

/// 请求扫描：置请求位 + 面板进入加载态；重复请求幂等。
#[test]
fn request_scan_sets_flag_and_scanning() {
    let mut root = create_root();
    assert!(!root.right_sidebar.materials.scanning);

    root.request_material_scan();
    assert!(root.jobs.material_requests.scan);
    assert!(root.right_sidebar.materials.scanning);

    root.request_material_scan();
    assert!(root.jobs.material_requests.scan, "重复请求不得清除请求位");
}

/// 取走请求后清空，Runner 可据此起线程。
#[test]
fn take_requests_clears_flags() {
    let mut root = create_root();
    root.request_material_scan();
    root.import_material_from_local();

    let requests = root.take_material_requests();
    assert!(requests.scan && requests.import);
    assert!(!root.jobs.material_requests.scan && !root.jobs.material_requests.import);
}

/// 注入扫描结果：写入列表并结束加载态。
#[test]
fn apply_entries_stores_list_and_stops_scanning() {
    let mut root = create_root();
    root.request_material_scan();

    root.apply_material_entries(vec![MaterialEntry::user(PathBuf::from("a.lmmaterial"))]);

    assert_eq!(root.right_sidebar.materials.entries.len(), 1);
    assert!(
        !root.right_sidebar.materials.scanning,
        "结果注入后应结束加载态"
    );
}

/// 导入成功：请求重扫（面板必须看到新文件）。
#[test]
fn imported_outcome_requests_rescan() {
    let mut root = create_root();
    root.import_material_from_local();
    let requests = root.take_material_requests();
    assert!(requests.import);

    root.apply_material_import_outcome(MaterialImportOutcome::Imported);

    assert!(
        root.jobs.material_requests.scan,
        "导入成功后应请求重新扫描素材列表"
    );
    assert!(root.right_sidebar.materials.scanning);
}

/// 导入失败 / 取消：不请求重扫，避免无意义扫描。
#[test]
fn failed_or_cancelled_outcome_does_not_request_rescan() {
    for outcome in [
        MaterialImportOutcome::Cancelled,
        MaterialImportOutcome::Invalid,
        MaterialImportOutcome::CopyFailed("boom".to_string()),
    ] {
        let mut root = create_root();
        root.apply_material_import_outcome(outcome);
        assert!(
            !root.jobs.material_requests.scan,
            "失败 / 取消不应请求重新扫描"
        );
    }
}
