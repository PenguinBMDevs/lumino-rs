//! 右侧栏面板内容：模型镜像与动作翻译。
//!
//! 当前接管「图片转 MIDI」「素材库」「钢琴瀑布流」「事件列表」：参数文本缓冲与
//! 调色板下标全部来自生产 `RightSidebar.config`，动作原样回传
//! `Message::RightSidebar(...)`。钢琴瀑布流的内容是 `lumino-gfx` 离屏纹理，
//! 宿主注册成 egui 外部纹理后由 `RightSidebarPanelModel::PianoWaterfall` 引用；
//! 事件列表模型整体以 `Arc` 传递，由生产 `EventListState` 装配。

use lumino_core::i18n::main_translations;
use lumino_core::{tr, trf};
use lumino_message::{
    EventListFilterField as MessageFilterField, EventListNoteTarget, EventListScopeTarget,
    I2mConfigField, I2mSelectField as MessageSelectField, PianoRollContextMenuItem,
    RightSidebarAction as SidebarAction,
};
use lumino_ui_egui::chrome::right_panel::RightSidebarAction as PanelAction;
use lumino_ui_egui::chrome::{
    EventListDetailField, EventListEditableKind, EventListFilterKind, EventListInsertPosition,
    EventListMenuItemKind, EventListNoteRef, EventListRowAnchorModel, EventListRowRef,
    EventListScopeModel, I2mControlModel, I2mConvertModel, I2mField, I2mPanelModel, I2mRowModel,
    I2mSelectField, RightSidebarModel, RightSidebarPanelKind, RightSidebarPanelModel,
    RightSidebarRailItem, WATERFALL_TEXTURE_ID, WaterfallPanelModel,
};
use lumino_ui_egui::layout;

use crate::Message;
use crate::right_sidebar::event_list::EventListModelInput;
use crate::right_sidebar::{
    RightSidebarPanel, blend_modes, color_id_methods, key_modes, note_length_modes,
    palette_algorithms, resize_algorithms,
};
use crate::root::Root;

mod materials;

/// 右侧栏模型：图标列 + 已接管的面板内容。
pub(super) fn model(
    root: &Root,
    titlebar_present: bool,
    shows_toolbar: bool,
) -> Option<RightSidebarModel> {
    if !root.right_sidebar_visible() {
        return None;
    }
    let active = match root.right_sidebar.active_panel {
        RightSidebarPanel::ImageToMidi => RightSidebarPanelKind::ImageToMidi,
        RightSidebarPanel::Materials => RightSidebarPanelKind::Materials,
        RightSidebarPanel::PianoWaterfall => RightSidebarPanelKind::PianoWaterfall,
        RightSidebarPanel::EventList => RightSidebarPanelKind::EventList,
    };
    Some(RightSidebarModel {
        panel_visible: root.right_sidebar.panel_visible,
        panel_width: root.right_sidebar.panel_width,
        active: root.right_sidebar.panel_visible.then_some(active),
        top_inset: (if titlebar_present {
            layout::TITLEBAR_H
        } else {
            0.0
        }) + if shows_toolbar {
            root.toolbar.height
        } else {
            0.0
        },
        resizing: root.right_sidebar.is_resizing,
        content: content(root),
        rail: rail_items(root.settings.display.language),
    })
}

impl Root {
    /// 右侧栏面板动作 → 生产 `Message`。
    pub(crate) fn right_sidebar_action_message(&self, action: &PanelAction) -> Option<Message> {
        action_message(action)
    }
}

/// 图标列四项（文案取 i18n，前 3 项与 上一代 `view.rs` 一致，事件列表追加在末尾）。
fn rail_items(language: lumino_core::i18n::Language) -> Vec<RightSidebarRailItem> {
    let translations = main_translations(language);
    vec![
        RightSidebarRailItem {
            kind: RightSidebarPanelKind::ImageToMidi,
            label: translations.tool_image_to_midi.to_string(),
        },
        RightSidebarRailItem {
            kind: RightSidebarPanelKind::Materials,
            label: translations.material_library.to_string(),
        },
        RightSidebarRailItem {
            kind: RightSidebarPanelKind::PianoWaterfall,
            label: translations.piano_waterfall.to_string(),
        },
        RightSidebarRailItem {
            kind: RightSidebarPanelKind::EventList,
            label: translations.event_list.to_string(),
        },
    ]
}
/// 当前页面的右侧栏内容；面板隐藏 / 侧栏不可见时返回 `None`（叠加层不绘制内容区）。
pub(super) fn content(root: &Root) -> Option<RightSidebarPanelModel> {
    if !root.right_sidebar.panel_visible || !root.right_sidebar_visible() {
        return None;
    }
    match root.right_sidebar.active_panel {
        RightSidebarPanel::ImageToMidi => {
            Some(RightSidebarPanelModel::ImageToMidi(i2m_model(root)))
        }
        RightSidebarPanel::Materials => {
            Some(RightSidebarPanelModel::Materials(materials::model(root)))
        }
        RightSidebarPanel::PianoWaterfall => Some(RightSidebarPanelModel::PianoWaterfall(
            waterfall_model(root),
        )),
        RightSidebarPanel::EventList => Some(RightSidebarPanelModel::EventList(
            root.right_sidebar
                .event_list
                .panel_model(EventListModelInput {
                    data: &root.editor.editor_state.data,
                    tracks: root.sidebar.tracks.as_slice(),
                    tracks_revision: root.sidebar.tracks.revision(),
                    language: root.settings.display.language,
                    ppq: root.editor.editor_state.view.ppq,
                    max_key: root
                        .editor
                        .editor_state
                        .view
                        .visible_key_count
                        .saturating_sub(1),
                    current_track: root.editor.current_track(),
                    selected_notes: Some(&root.state.event_list_selection_sync.snapshot),
                    selection_epoch: root.state.event_list_selection_sync.epoch,
                    reveal_row: root.right_sidebar.event_list.reveal_row(),
                }),
        )),
    }
}

/// 钢琴瀑布流面板模型：标题 / 占位文案 / 离屏纹理（已注册时才有 ID）。
fn waterfall_model(root: &Root) -> WaterfallPanelModel {
    let language = root.settings.display.language;
    let translations = main_translations(language);
    let state = &root.right_sidebar.piano_waterfall;
    WaterfallPanelModel {
        title: trf!("{name}预览", name = translations.piano_waterfall),
        empty_hint: tr!("（键盘渲染中或面板不可见）").to_string(),
        texture: state
            .waterfall_view
            .is_some()
            .then_some(WATERFALL_TEXTURE_ID),
    }
}

/// 算法表 (稳定 id, 显示名, 枚举) → 下拉显示名。
fn option_names<T>(table: Vec<(&'static str, &'static str, T)>) -> Vec<String> {
    table
        .into_iter()
        .map(|(_, name, _)| name.to_owned())
        .collect()
}

fn i2m_model(root: &Root) -> I2mPanelModel {
    let sidebar = &root.right_sidebar;
    let cfg = &sidebar.config;
    let selected = sidebar.selected_image_path.is_some();

    I2mPanelModel {
        title: tr!("图片转 MIDI").to_string(),
        select_image: tr!("选择图片文件").to_string(),
        selected_hint: selected.then(|| tr!("选择了一个图片文件").to_string()),
        config_title: tr!("转换参数").to_string(),
        rows: i2m_rows(cfg),
        convert: selected.then(|| I2mConvertModel {
            label: if sidebar.converting {
                tr!("转换中...").to_string()
            } else {
                tr!("转换为 MIDI").to_string()
            },
            enabled: !sidebar.converting,
        }),
    }
}

/// 转换参数总表：基础参数 → 观感调整 → 算法，顺序与面板绘制一致。
fn i2m_rows(cfg: &crate::right_sidebar::I2mConfig) -> Vec<I2mRowModel> {
    let mut rows = i2m_basic_rows(cfg);
    rows.extend(i2m_look_rows(cfg));
    rows.extend(i2m_algorithm_rows(cfg));
    rows
}

/// 基础参数行：Key 范围 / 目标高度 / 每像素 tick / 颜色数 / 最长音符。
fn i2m_basic_rows(cfg: &crate::right_sidebar::I2mConfig) -> Vec<I2mRowModel> {
    vec![
        I2mRowModel {
            label: tr!("Key 范围").to_string(),
            control: I2mControlModel::KeyRange {
                start_field: I2mField::StartKey,
                start_text: cfg.start_key_text.clone(),
                end_field: I2mField::EndKey,
                end_text: cfg.end_key_text.clone(),
            },
        },
        I2mRowModel {
            label: tr!("目标高度").to_string(),
            control: I2mControlModel::Input {
                field: I2mField::TargetHeight,
                text: cfg.target_height_text.clone(),
            },
        },
        I2mRowModel {
            label: tr!("每像素 tick").to_string(),
            control: I2mControlModel::Input {
                field: I2mField::TicksPerPixel,
                text: cfg.ticks_per_pixel_text.clone(),
            },
        },
        I2mRowModel {
            label: tr!("颜色数").to_string(),
            control: I2mControlModel::Input {
                field: I2mField::ColorCount,
                text: cfg.color_count_text.clone(),
            },
        },
        I2mRowModel {
            label: tr!("最长音符").to_string(),
            control: I2mControlModel::Input {
                field: I2mField::MaxNoteLength,
                text: cfg.max_note_length_text.clone(),
            },
        },
    ]
}

/// 观感调整小节：亮度 / 对比度 / 饱和度 / 锐化。
fn i2m_look_rows(cfg: &crate::right_sidebar::I2mConfig) -> Vec<I2mRowModel> {
    vec![
        I2mRowModel {
            label: String::new(),
            control: I2mControlModel::Section {
                title: tr!("观感调整").to_string(),
            },
        },
        I2mRowModel {
            label: tr!("亮度").to_string(),
            control: I2mControlModel::Input {
                field: I2mField::Brightness,
                text: cfg.brightness_text.clone(),
            },
        },
        I2mRowModel {
            label: tr!("对比度").to_string(),
            control: I2mControlModel::Input {
                field: I2mField::Contrast,
                text: cfg.contrast_text.clone(),
            },
        },
        I2mRowModel {
            label: tr!("饱和度").to_string(),
            control: I2mControlModel::Input {
                field: I2mField::Saturation,
                text: cfg.saturation_text.clone(),
            },
        },
        I2mRowModel {
            label: tr!("锐化").to_string(),
            control: I2mControlModel::Input {
                field: I2mField::Sharpen,
                text: cfg.sharpen_text.clone(),
            },
        },
    ]
}

/// 算法小节：调色板 / 混合模式 / key 映射 / 音符长度 / 重采样 / 颜色匹配。
fn i2m_algorithm_rows(cfg: &crate::right_sidebar::I2mConfig) -> Vec<I2mRowModel> {
    vec![
        I2mRowModel {
            label: String::new(),
            control: I2mControlModel::Section {
                title: tr!("算法").to_string(),
            },
        },
        I2mRowModel {
            label: tr!("调色板").to_string(),
            control: I2mControlModel::Select {
                field: I2mSelectField::Palette,
                options: option_names(palette_algorithms()),
                selected: cfg.palette_index,
            },
        },
        I2mRowModel {
            label: tr!("混合模式").to_string(),
            control: I2mControlModel::Select {
                field: I2mSelectField::Blend,
                options: option_names(blend_modes()),
                selected: cfg.blend_index,
            },
        },
        I2mRowModel {
            label: tr!("key 映射").to_string(),
            control: I2mControlModel::Select {
                field: I2mSelectField::KeyMode,
                options: option_names(key_modes()),
                selected: cfg.key_mode_index,
            },
        },
        I2mRowModel {
            label: tr!("音符长度").to_string(),
            control: I2mControlModel::Select {
                field: I2mSelectField::NoteLengthMode,
                options: option_names(note_length_modes()),
                selected: cfg.note_length_mode_index,
            },
        },
        I2mRowModel {
            label: tr!("重采样").to_string(),
            control: I2mControlModel::Select {
                field: I2mSelectField::ResizeAlgorithm,
                options: option_names(resize_algorithms()),
                selected: cfg.resize_algorithm_index,
            },
        },
        I2mRowModel {
            label: tr!("颜色匹配").to_string(),
            control: I2mControlModel::Select {
                field: I2mSelectField::ColorIdMethod,
                options: option_names(color_id_methods()),
                selected: cfg.color_id_method_index,
            },
        },
    ]
}

/// 面板动作 → 生产 `Message`。
pub(super) fn action_message(action: &PanelAction) -> Option<Message> {
    if let Some(message) = materials::action_message(action) {
        return Some(message);
    }
    Some(match action {
        PanelAction::ResizeStarted => Message::RightSidebar(SidebarAction::ResizeDragStarted),
        PanelAction::ResizeEnded => Message::RightSidebar(SidebarAction::ResizeDragEnded),
        PanelAction::RailClicked(kind) => Message::RightSidebar(match kind {
            RightSidebarPanelKind::ImageToMidi => SidebarAction::ImageToMidiClicked,
            RightSidebarPanelKind::Materials => SidebarAction::MaterialLibraryClicked,
            RightSidebarPanelKind::PianoWaterfall => SidebarAction::PianoWaterfallClicked,
            RightSidebarPanelKind::EventList => SidebarAction::EventListClicked,
        }),
        PanelAction::SelectImageFile => Message::RightSidebar(SidebarAction::SelectImageFile),
        PanelAction::I2mConfigTextChanged { field, text } => {
            Message::RightSidebar(SidebarAction::I2mConfigTextChanged {
                field: config_field(*field),
                text: text.clone(),
            })
        }
        PanelAction::I2mSelectionChanged { field, index } => {
            Message::RightSidebar(SidebarAction::I2mSelectionChanged {
                field: select_field(*field),
                index: *index,
            })
        }
        PanelAction::ConvertClicked => Message::RightSidebar(SidebarAction::ConvertClicked),
        PanelAction::EventListScopeChanged(scope) => {
            Message::RightSidebar(SidebarAction::EventListScopeChanged(match scope {
                EventListScopeModel::Global => EventListScopeTarget::Global,
                EventListScopeModel::Conductor => EventListScopeTarget::Conductor,
                EventListScopeModel::Track(track_id) => EventListScopeTarget::Track(*track_id),
            }))
        }
        PanelAction::EventListFilterToggled { kind, enabled } => {
            Message::RightSidebar(SidebarAction::EventListFilterChanged {
                field: map_filter_kind(*kind),
                enabled: *enabled,
            })
        }
        PanelAction::EventListPageMoved(delta) => {
            Message::RightSidebar(SidebarAction::EventListPageMoved(*delta))
        }
        PanelAction::EventListRowClicked { tick, track, note } => {
            Message::RightSidebar(SidebarAction::EventListJump {
                tick: *tick,
                track: *track,
                note: note.as_ref().map(note_event_from_ref),
            })
        }
        PanelAction::EventListSelectionChanged {
            notes,
            from_drag,
            drag_started,
        } => Message::RightSidebar(SidebarAction::EventListSelectionChanged {
            notes: notes
                .iter()
                .map(|target| EventListNoteTarget {
                    track: target.track,
                    note: note_event_from_ref(&target.note),
                })
                .collect(),
            from_drag: *from_drag,
            drag_started: *drag_started,
        }),
        PanelAction::EventListContextMenuOpened {
            notes,
            tick,
            track,
            note,
            anchor,
            shell,
            x,
            y,
        } => Message::RightSidebar(SidebarAction::EventListContextMenuOpened {
            notes: notes
                .iter()
                .map(|target| EventListNoteTarget {
                    track: target.track,
                    note: note_event_from_ref(&target.note),
                })
                .collect(),
            row: lumino_message::EventListContextMenuRow {
                tick: *tick,
                track: *track,
                note: note.as_ref().map(note_event_from_ref),
                anchor: anchor.map(anchor_from_model),
                shell: *shell,
            },
            x: *x,
            y: *y,
        }),
        PanelAction::EventListContextMenuClosed => {
            Message::RightSidebar(SidebarAction::EventListContextMenuClosed)
        }
        // 插入家族不走条目通道（父项不回传、子项走专属插入动作），`?` 在此返回 None。
        PanelAction::EventListContextMenuItemClicked(kind) => Message::RightSidebar(
            SidebarAction::EventListContextMenuItemClicked(event_list_menu_item(*kind)?),
        ),
        PanelAction::EventListContextMenuInsertClicked(position) => Message::RightSidebar(
            SidebarAction::EventListContextMenuInsertClicked(event_list_insert_position(*position)),
        ),
        // 行引用为 Other（不可编辑行）时 UI 本不发，防御性返回 None。
        PanelAction::EventListRowTypeChanged { target, anchor, to } => {
            Message::RightSidebar(SidebarAction::EventListRowTypeChanged {
                target: row_target_from_ref(*target)?,
                anchor: anchor_from_model(*anchor),
                to: editable_kind_from_model(*to),
            })
        }
        PanelAction::EventListDetailCellEdited {
            target,
            field,
            value,
        } => Message::RightSidebar(SidebarAction::EventListDetailCellEdited {
            target: row_target_from_ref(*target)?,
            field: detail_field_from_model(*field),
            value: *value,
        }),
        _ => return None,
    })
}

/// egui 侧音符摘要 → MIDI 模型音符值（逐字段保真转换）。
fn note_event_from_ref(note: &EventListNoteRef) -> lumino_midi_model::NoteEvent {
    lumino_midi_model::NoteEvent::new_with_release(
        note.start_tick,
        note.end_tick,
        note.key,
        note.velocity,
        note.release_velocity,
        note.channel,
    )
}

/// 事件列表菜单项：egui 侧枚举 → 卷帘菜单共用枚举（叶子项逐项对应）。
/// 插入父项/子项不在条目通道内（见调用处），返回 `None`。
fn event_list_menu_item(kind: EventListMenuItemKind) -> Option<PianoRollContextMenuItem> {
    match kind {
        EventListMenuItemKind::Cut => Some(PianoRollContextMenuItem::Cut),
        EventListMenuItemKind::Copy => Some(PianoRollContextMenuItem::Copy),
        EventListMenuItemKind::Paste => Some(PianoRollContextMenuItem::Paste),
        EventListMenuItemKind::Delete => Some(PianoRollContextMenuItem::Delete),
        EventListMenuItemKind::BatchEdit => Some(PianoRollContextMenuItem::BatchEdit),
        EventListMenuItemKind::Insert
        | EventListMenuItemKind::InsertBefore
        | EventListMenuItemKind::InsertAfter => None,
    }
}

/// 事件列表「插入」位置：egui 侧枚举 → 生产消息枚举（逐项一一对应）。
fn event_list_insert_position(
    position: EventListInsertPosition,
) -> lumino_message::EventListInsertPosition {
    match position {
        EventListInsertPosition::Before => lumino_message::EventListInsertPosition::Before,
        EventListInsertPosition::After => lumino_message::EventListInsertPosition::After,
    }
}

/// 行排序锚：egui 侧模型 → 生产消息锚（逐字段对应）。
fn anchor_from_model(anchor: EventListRowAnchorModel) -> lumino_message::EventListRowAnchor {
    lumino_message::EventListRowAnchor {
        tick: anchor.tick,
        track: anchor.track,
        channel: anchor.channel,
        kind_rank: anchor.kind_rank,
        secondary: anchor.secondary,
        duration: anchor.duration,
    }
}

/// 行编辑引用：egui 侧模型 → 生产消息引用；`Other`（不可编辑行）返回 `None`。
fn row_target_from_ref(row_ref: EventListRowRef) -> Option<lumino_message::EventListRowTarget> {
    match row_ref {
        EventListRowRef::Note { track, note } => Some(lumino_message::EventListRowTarget::Note {
            track,
            note: note_event_from_ref(&note),
        }),
        EventListRowRef::Cc {
            track,
            channel,
            tick,
            controller,
            value,
        } => Some(lumino_message::EventListRowTarget::Cc {
            track,
            channel,
            tick,
            controller,
            value,
        }),
        EventListRowRef::Bend {
            track,
            channel,
            tick,
            value,
        } => Some(lumino_message::EventListRowTarget::Bend {
            track,
            channel,
            tick,
            value,
        }),
        EventListRowRef::Shell(id) => Some(lumino_message::EventListRowTarget::Shell(id)),
        EventListRowRef::Other => None,
    }
}

/// 可编辑类型：egui 侧枚举 → 生产消息枚举（逐项一一对应）。
fn editable_kind_from_model(kind: EventListEditableKind) -> lumino_message::EventListRowKind {
    match kind {
        EventListEditableKind::Note => lumino_message::EventListRowKind::Note,
        EventListEditableKind::Cc => lumino_message::EventListRowKind::Cc,
        EventListEditableKind::Bend => lumino_message::EventListRowKind::Bend,
    }
}

/// 详情格字段：egui 侧枚举 → 生产消息枚举（逐项一一对应）。
fn detail_field_from_model(field: EventListDetailField) -> lumino_message::EventListDetailField {
    match field {
        EventListDetailField::Key => lumino_message::EventListDetailField::Key,
        EventListDetailField::Velocity => lumino_message::EventListDetailField::Velocity,
        EventListDetailField::Gate => lumino_message::EventListDetailField::Gate,
        EventListDetailField::CcNumber => lumino_message::EventListDetailField::CcNumber,
        EventListDetailField::CcValue => lumino_message::EventListDetailField::CcValue,
        EventListDetailField::BendValue => lumino_message::EventListDetailField::BendValue,
    }
}

/// 事件列表筛选项：egui 侧枚举 → 生产消息枚举（逐项一一对应）。
fn map_filter_kind(kind: EventListFilterKind) -> MessageFilterField {
    match kind {
        EventListFilterKind::Notes => MessageFilterField::Notes,
        EventListFilterKind::Automation => MessageFilterField::Automation,
        EventListFilterKind::ProgramChange => MessageFilterField::ProgramChange,
        EventListFilterKind::Text => MessageFilterField::Text,
        EventListFilterKind::Tempo => MessageFilterField::Tempo,
        EventListFilterKind::TimeSignature => MessageFilterField::TimeSignature,
        EventListFilterKind::KeySignature => MessageFilterField::KeySignature,
        EventListFilterKind::Markers => MessageFilterField::Markers,
    }
}

fn config_field(field: I2mField) -> I2mConfigField {
    match field {
        I2mField::StartKey => I2mConfigField::StartKey,
        I2mField::EndKey => I2mConfigField::EndKey,
        I2mField::TargetHeight => I2mConfigField::TargetHeight,
        I2mField::TicksPerPixel => I2mConfigField::TicksPerPixel,
        I2mField::ColorCount => I2mConfigField::ColorCount,
        I2mField::MaxNoteLength => I2mConfigField::MaxNoteLength,
        I2mField::Brightness => I2mConfigField::Brightness,
        I2mField::Contrast => I2mConfigField::Contrast,
        I2mField::Saturation => I2mConfigField::Saturation,
        I2mField::Sharpen => I2mConfigField::Sharpen,
    }
}

fn select_field(field: I2mSelectField) -> MessageSelectField {
    match field {
        I2mSelectField::Palette => MessageSelectField::Palette,
        I2mSelectField::Blend => MessageSelectField::Blend,
        I2mSelectField::KeyMode => MessageSelectField::KeyMode,
        I2mSelectField::NoteLengthMode => MessageSelectField::NoteLengthMode,
        I2mSelectField::ResizeAlgorithm => MessageSelectField::ResizeAlgorithm,
        I2mSelectField::ColorIdMethod => MessageSelectField::ColorIdMethod,
    }
}
