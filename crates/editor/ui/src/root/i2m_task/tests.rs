//! H-D1d：图片转 MIDI 请求槽与结果注入（Root 侧纯状态行为）。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::right_sidebar::I2mCacheKey;
use crate::root::Root;
use lumino_core::storage::config::UiConfig;
use lumino_editor_state::{ImageToMidiMode, ImageToMidiPreview, PreviewNote};

fn create_root() -> Root {
    Root::new(&UiConfig::default())
}

fn sample_preview() -> ImageToMidiPreview {
    ImageToMidiPreview {
        tracks: vec![vec![PreviewNote {
            tick: 0.0,
            length: 4.0,
            key: 60,
        }]],
        orig_width: 4.0,
    }
}

/// 请求槽：取走即清空。
#[test]
fn request_slot_takes_once() {
    let mut root = create_root();
    assert!(root.take_i2m_request().is_none());

    root.jobs.i2m_request = Some(crate::root::I2mConversionJob {
        path: std::path::PathBuf::from("image.png"),
        config: root.right_sidebar.config.clone(),
        cache_key: None,
        cancel: Arc::new(AtomicBool::new(false)),
    });

    assert!(root.take_i2m_request().is_some());
    assert!(root.take_i2m_request().is_none(), "请求只能被取走一次");
}

/// 成功结果：缓存键写入单条缓存 + 进入框选阶段 + 切 Y 向工具。
#[test]
fn success_writes_cache_and_enters_selection() {
    let mut root = create_root();
    let path = std::env::temp_dir().join("lumino_i2m_apply_ok.png");
    std::fs::write(&path, b"not-a-real-image").expect("写临时文件失败");
    let key = I2mCacheKey::new(&path, root.right_sidebar.config.to_settings()).expect("键应生成");
    root.right_sidebar.converting = true;

    root.apply_i2m_result(Some(key), Ok(sample_preview()));

    assert!(root.right_sidebar.i2m_cache.is_some(), "应写入转换缓存");
    assert!(!root.right_sidebar.converting, "转换结束应解除加载态");
    assert_eq!(
        root.editor.editor_state.image_to_midi.mode,
        ImageToMidiMode::Selecting,
        "成功后应进入框选阶段"
    );
    assert!(root.editor.editor_state.image_to_midi.preview.is_some());
    assert_eq!(
        root.toolbar.current_tool,
        crate::toolbar::Tool::PointerYSelect,
        "应切到 Y 向选择工具"
    );

    let _ = std::fs::remove_file(&path);
}

/// 失败结果：退出转换态并清除还原工具记录。
#[test]
fn failure_cancels_conversion_state() {
    let mut root = create_root();
    root.right_sidebar.converting = true;
    root.jobs.i2m_restore_tool = Some(crate::toolbar::Tool::Pencil);

    root.apply_i2m_result(None, Err("decode failed".to_string()));

    assert!(!root.right_sidebar.converting, "失败后应退出转换态");
    assert!(
        root.jobs.i2m_restore_tool.is_none(),
        "失败后不应保留工具还原记录"
    );
    assert_eq!(
        root.editor.editor_state.image_to_midi.mode,
        ImageToMidiMode::Inactive
    );
}

/// 取消后置位的任务：迟到的成功结果必须被丢弃，不写缓存也不进入框选阶段。
#[test]
fn cancel_discards_late_result() {
    let mut root = create_root();
    root.right_sidebar.converting = true;
    root.jobs.i2m_restore_tool = Some(crate::toolbar::Tool::Pencil);
    root.cancel_i2m_conversion();
    assert!(!root.right_sidebar.converting);
    assert!(root.right_sidebar.i2m_cancel.load(Ordering::Relaxed));
    let cancel = Arc::clone(&root.right_sidebar.i2m_cancel);
    root.apply_i2m_result_if_current(cancel, None, Ok(sample_preview()));
    assert!(root.right_sidebar.i2m_cache.is_none(), "取消后不得写缓存");
    assert_eq!(
        root.editor.editor_state.image_to_midi.mode,
        ImageToMidiMode::Inactive,
        "取消后不得进入选择阶段"
    );
}
