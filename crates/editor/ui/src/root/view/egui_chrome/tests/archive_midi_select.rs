//! 压缩包多文件选择：模型镜像（条目 / 序号 / 默认无选中）与动作映射。

use super::*;
use crate::Message;
use crate::message::ArchiveMidiSelectAction as Prod;
use crate::state::root_state::DialogType;
use lumino_ui_egui::archive_midi_select::ArchiveMidiSelectAction as EguiAction;
use lumino_ui_egui::chrome::DialogModel;

fn dialog_root() -> Root {
    Root::new_dialog(
        &lumino_ui_core::Theme::TokyoNightStorm.to_string(),
        DialogType::ArchiveMidiSelect,
    )
}

fn filled_root() -> Root {
    let mut root = dialog_root();
    root.set_archive_midi_select_dialog(vec![
        "a.mid".to_owned(),
        "folder/b.mid".to_owned(),
        "folder/中文.c.mid".to_owned(),
    ]);
    root
}

#[test]
fn archive_model_mirrors_entries_and_defaults_to_no_selection() {
    let root = filled_root();
    let model = root.egui_chrome_model();
    let Some(DialogModel::ArchiveMidiSelect(panel)) = model.dialog else {
        panic!("压缩包多文件选择应由 egui 整窗接管");
    };
    assert!(panel.titlebar, "默认配置使用自制标题栏");
    assert_eq!(panel.title, "选择要加载的文件");
    assert_eq!(
        panel.hint,
        "该压缩包中包含多个可加载的文件，请选择要加载的一个："
    );
    assert_eq!(panel.empty, "无可加载的文件");
    assert_eq!(panel.confirm, "加载");
    assert_eq!(panel.cancel, "取消");
    assert_eq!(panel.entries.len(), 3);
    assert_eq!(panel.entries[0].index, 1, "展示序号从 1 起");
    assert_eq!(panel.entries[2].index, 3);
    assert_eq!(panel.entries[1].name, "folder/b.mid");
    assert_eq!(
        panel.entries[2].name, "folder/中文.c.mid",
        "解码后的条目名原样镜像"
    );
    assert!(panel.entries.iter().all(|row| !row.selected));
    assert!(panel.selected.is_none(), "打开时默认无选中");
    assert!(!panel.can_confirm, "未选中时确认按钮置灰");
}

#[test]
fn archive_model_marks_selected_entry() {
    let mut root = filled_root();
    root.state.dialogs.archive_midi_select_dialog.selected_index = Some(1);

    let model = root.egui_chrome_model();
    let Some(DialogModel::ArchiveMidiSelect(panel)) = model.dialog else {
        panic!("压缩包多文件选择应由 egui 整窗接管");
    };
    assert!(!panel.entries[0].selected);
    assert!(panel.entries[1].selected, "第 2 行应高亮");
    assert!(!panel.entries[2].selected);
    assert!(panel.can_confirm);
    let selected = panel.selected.expect("应携带所选条目");
    assert_eq!(selected.name, "folder/b.mid");
}

#[test]
fn archive_actions_map_to_messages() {
    let root = dialog_root();
    assert!(matches!(
        root.archive_midi_select_action_message(&EguiAction::SelectionChanged(2)),
        Some(Message::ArchiveMidiSelect(Prod::SelectionChanged(2)))
    ));
    match root
        .archive_midi_select_action_message(&EguiAction::Confirm {
            name: "folder/b.mid".to_owned(),
        })
        .expect("确认应映射为消息")
    {
        Message::ArchiveMidiSelect(Prod::Confirm { name }) => {
            assert_eq!(name, "folder/b.mid");
        }
        other => panic!("确认映射错误：{other:?}"),
    }
    assert!(matches!(
        root.archive_midi_select_action_message(&EguiAction::Cancel),
        Some(Message::ArchiveMidiSelect(Prod::Cancel))
    ));
}
