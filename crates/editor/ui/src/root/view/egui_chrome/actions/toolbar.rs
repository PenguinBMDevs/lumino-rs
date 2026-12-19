//! 工具栏弹层：模型构建 + 动作解析。
//!
//! `lumino-ui-egui` 只认识纯数据（`SnapMenuModel` / `OnionMenuModel`）与
//! `ToolbarAction`；真正的事件全部在这里翻译成生产 `Message`，
//! 与 上一代 工具栏按钮走同一条 `toolbar::Event` 构造器。

use crate::toolbar::Popover;
use lumino_core::SnapSpec;
use lumino_core::tr;
use lumino_ui_core::button_descs::{ButtonId, button_desc};
use lumino_ui_core::onion_skin_mode::OnionSkinMode;
use lumino_ui_egui::chrome::{
    OnionMenuItem, OnionMenuModel, OverflowItemModel, OverflowMenuModel, SnapMenuItem,
    SnapMenuModel, ToolbarAction, ToolbarCommand, ToolbarGroupsModel, ToolbarTips,
};
use lumino_ui_egui::icons::Icon;
use lumino_ui_egui::widgets::HoverTip;

use crate::Message;
use crate::message::CustomPrecisionAction;
use crate::root::Root;
use crate::toolbar;
use crate::toolbar::overflow::{ToolbarGroup, ToolbarOverflow};

/// 按钮说明 → 悬停浮窗文案（名称 + 解释）。
fn tip(id: ButtonId, language: lumino_core::i18n::Language) -> HoverTip {
    let (name, description) = button_desc(id, language);
    HoverTip::new(name, description)
}

/// 工具栏各按钮的悬停说明（含按当前状态切换的播放 / 录制 / 循环）。
pub(crate) fn tips(
    toolbar: &toolbar::Toolbar,
    language: lumino_core::i18n::Language,
) -> ToolbarTips {
    let play_pause = if toolbar.is_playing {
        tip(ButtonId::Pause, language)
    } else {
        tip(ButtonId::Play, language)
    };
    let record = if toolbar.is_recording {
        tip(ButtonId::RecordStop, language)
    } else {
        tip(ButtonId::Record, language)
    };
    // 顺序必须与 `lumino_ui_egui::chrome::toolbar::tools::TOOLS` 完全一致。
    let tools = vec![
        tip(ButtonId::Pointer, language),
        tip(ButtonId::PointerYSelect, language),
        tip(ButtonId::Pencil, language),
        tip(ButtonId::Eraser, language),
        tip(ButtonId::ToolPanel, language),
        tip(ButtonId::Quantize, language),
        tip(ButtonId::Speed, language),
        tip(ButtonId::FlipVertical, language),
        tip(ButtonId::FlipHorizontal, language),
        tip(ButtonId::Split, language),
        tip(ButtonId::Glue, language),
        tip(ButtonId::TransposeDown, language),
        tip(ButtonId::TransposeUp, language),
        tip(ButtonId::Tie, language),
    ];
    ToolbarTips {
        tools,
        record,
        skip_backward: tip(ButtonId::SkipBackward, language),
        play_pause,
        skip_forward: tip(ButtonId::SkipForward, language),
        loop_toggle: tip(ButtonId::Loop, language),
        undo: tip(ButtonId::Undo, language),
        redo: tip(ButtonId::Redo, language),
        history: tip(ButtonId::History, language),
        precision: tip(ButtonId::Precision, language),
        bpm_cell: HoverTip::new("BPM", tr!("点击编辑 BPM（当前拍速）")),
        ppq_cell: HoverTip::new("PPQ", tr!("点击编辑 PPQ（每四分音符的脉冲数）")),
        onion: tip(ButtonId::OnionSkin, language),
        onion_range: HoverTip::new(tr!("洋葱皮范围"), tr!("选择洋葱皮显示的轨范围")),
        auto_scroll: tip(ButtonId::AutoScroll, language),
        collaboration: tip(ButtonId::Collaboration, language),
        more: tip(ButtonId::More, language),
    }
}

/// 精度下拉是否打开 → egui 模型（关闭时为 `None`）。
pub(crate) fn snap_menu(toolbar: &toolbar::Toolbar) -> Option<SnapMenuModel> {
    toolbar.snap_picker_open.then(|| SnapMenuModel {
        items: SnapSpec::presets()
            .into_iter()
            .map(|spec| SnapMenuItem {
                spec,
                label: spec.text(),
                selected: spec == toolbar.snap_spec,
            })
            .collect(),
        // 与 上一代 视图同结构，但跟随界面语言（上一代侧写死英文 `Custom…`，
        // 中文界面下会突兀；`自定义` 已在运行时目录登记）。
        custom_label: format!("{}…", tr!("自定义")),
    })
}

/// 洋葱皮范围菜单是否打开 → egui 模型。
pub(crate) fn onion_menu(toolbar: &toolbar::Toolbar) -> Option<OnionMenuModel> {
    toolbar
        .is_popover_open(Popover::OnionSkinMenu)
        .then(|| OnionMenuModel {
            items: OnionSkinMode::all()
                .into_iter()
                .map(|mode| OnionMenuItem {
                    label: onion_label(mode).to_owned(),
                    selected: mode == toolbar.onion_skin_mode,
                })
                .collect(),
        })
}

/// 与 上一代 `render_onion_skin_button` 同口径的本地化标签。
fn onion_label(mode: OnionSkinMode) -> &'static str {
    match mode {
        OnionSkinMode::AllTracks => tr!("显示全部音轨"),
        OnionSkinMode::PreviousTrack => tr!("显示上一个音轨"),
        OnionSkinMode::NextTrack => tr!("显示下一个音轨"),
        OnionSkinMode::SpecificTrack => tr!("显示指定音轨…"),
    }
}

impl Root {
    /// 工具栏弹层动作 → 生产 `Message`。
    pub(crate) fn toolbar_action_message(&self, action: &ToolbarAction) -> Option<Message> {
        Some(match action {
            ToolbarAction::ToggleSnapPicker => toolbar::Event::toggle_snap_picker(),
            ToolbarAction::SnapSpec(spec) => toolbar::Event::snap_spec_changed(*spec),
            ToolbarAction::SnapCustom => Message::Batch(vec![
                Message::CustomPrecision(CustomPrecisionAction::OpenDialog),
                toolbar::Event::close_snap_picker(),
            ]),
            ToolbarAction::CloseSnapPicker => toolbar::Event::close_snap_picker(),
            ToolbarAction::ToggleOnionSkin => toolbar::Event::toggle_onion_skin(),
            ToolbarAction::ToggleOnionMenu => toolbar::Event::toggle_onion_skin_menu(),
            ToolbarAction::OnionMode(index) => {
                let mode = *OnionSkinMode::all().get(*index)?;
                toolbar::Event::onion_skin_mode_selected(mode)
            }
            ToolbarAction::CloseOnionMenu => toolbar::Event::close_onion_skin_menu(),
            ToolbarAction::ToggleOverflowMenu => toolbar::Event::toggle_overflow_menu(),
            ToolbarAction::CloseOverflowMenu => toolbar::Event::close_overflow_menu(),
            // 溢出项按「同宽度重算折叠结果」解析，需要视口宽度，见
            // [`Root::overflow_action_message`]（Host 单独调用）。
            ToolbarAction::OverflowItem(_) => return None,
            // 走带 / 撤销 / 仪表盘 / 右侧开关 / 工具区：与 上一代 按钮同一批构造器。
            ToolbarAction::RecordToggled => {
                if self.toolbar.is_recording {
                    toolbar::Event::record_stop()
                } else {
                    toolbar::Event::record()
                }
            }
            ToolbarAction::SkipBackward => toolbar::Event::skip_backward(),
            ToolbarAction::SkipBackwardToStart => toolbar::Event::skip_backward_to_start(),
            ToolbarAction::Play => toolbar::Event::play(),
            ToolbarAction::Pause => toolbar::Event::pause(),
            ToolbarAction::SkipForward => toolbar::Event::skip_forward(),
            ToolbarAction::SkipForwardToEnd => toolbar::Event::skip_forward_to_end(),
            ToolbarAction::ToggleLoop => toolbar::Event::toggle_loop(),
            ToolbarAction::Undo => toolbar::Event::undo(),
            ToolbarAction::Redo => toolbar::Event::redo(),
            ToolbarAction::OpenHistory => toolbar::Event::open_history_dialog(),
            ToolbarAction::BpmEditToggled => toolbar::Event::bpm_edit_toggled(self.dashboard_bpm()),
            ToolbarAction::BpmEditChanged(text) => toolbar::Event::bpm_edit_changed(text.clone()),
            ToolbarAction::BpmEditConfirmed => toolbar::Event::bpm_edit_confirmed(),
            ToolbarAction::PpqEditToggled => {
                toolbar::Event::ppq_edit_toggled(self.editor.editor_state.view.ppq)
            }
            ToolbarAction::PpqEditChanged(text) => toolbar::Event::ppq_edit_changed(text.clone()),
            ToolbarAction::PpqEditConfirmed => toolbar::Event::ppq_edit_confirmed(),
            ToolbarAction::AutoScrollModeChanged => toolbar::Event::auto_scroll_mode_changed(),
            ToolbarAction::OpenCollaborationDialog => toolbar::Event::open_collaboration_dialog(),
            ToolbarAction::ToolSelected(tool) => toolbar::Event::tool_selected(*tool),
            ToolbarAction::ToggleToolPanel => toolbar::Event::toggle_tool_panel(),
            ToolbarAction::ToolCommand(command) => match command {
                ToolbarCommand::Quantize => toolbar::Event::quantize(),
                ToolbarCommand::SpeedChange => toolbar::Event::speed_change(),
                ToolbarCommand::FlipVertical => toolbar::Event::flip_vertical(),
                ToolbarCommand::FlipHorizontalCenter => {
                    toolbar::Event::flip_horizontal(toolbar::FlipHorizontalMode::Center)
                }
                ToolbarCommand::FlipHorizontalRight => {
                    toolbar::Event::flip_horizontal(toolbar::FlipHorizontalMode::Right)
                }
                ToolbarCommand::FlipHorizontalLeft => {
                    toolbar::Event::flip_horizontal(toolbar::FlipHorizontalMode::Left)
                }
                ToolbarCommand::Split => toolbar::Event::split(),
                ToolbarCommand::Glue => toolbar::Event::glue(),
                ToolbarCommand::TransposeDown => toolbar::Event::transpose_down(1),
                ToolbarCommand::TransposeDownOctave => toolbar::Event::transpose_down(12),
                ToolbarCommand::TransposeUp => toolbar::Event::transpose_up(1),
                ToolbarCommand::TransposeUpOctave => toolbar::Event::transpose_up(12),
                ToolbarCommand::Tie => toolbar::Event::tie(),
            },
            ToolbarAction::ResizeStarted => toolbar::Event::resize_drag_started(),
            ToolbarAction::ResizeDragged(_) => toolbar::Event::resize_dragged(),
            ToolbarAction::ResizeEnded => toolbar::Event::resize_drag_ended(),
            // 悬浮条及其锚定面板的动作在独立模块里翻译（保持单文件行数纪律）。
            other => return super::super::panels::tool_panel::action_message(self, other),
        })
    }

    /// 工具栏溢出菜单项 → 生产 `Message`。
    ///
    /// 下标按**同一视口宽度**重新计算折叠结果，与渲染时的模型同源；
    /// 禁用项不产生消息（与 上一代 的 `button` 无 `on_press` 等价）。
    pub(crate) fn overflow_action_message(
        &self,
        index: usize,
        viewport_width: f32,
    ) -> Option<Message> {
        let arrangement_mode = self.sidebar.is_arrangement_route();
        // 与模型构建同一入口：语言 + 吸附文本 → 同一精度选择器宽度 → 同一折叠结果。
        let overflow = self.toolbar.compute_overflow_localized(
            right_content_width(self, viewport_width),
            arrangement_mode,
            self.settings.display.language,
        );
        if !overflow.has_overflow() {
            return None;
        }
        let has_selection = self.editor.selected_notes_count() > 0;
        self.toolbar
            .overflow_menu_items(
                &overflow,
                has_selection,
                self.settings.display.language,
                arrangement_mode,
            )
            .get(index)
            .filter(|item| item.enabled)
            .map(|item| item.on_press.clone())
    }
}

/// 右侧内容区宽度（窗口逻辑宽 − 左侧栏），与生产 `responsive` 的 `size.width` 同源。
pub(crate) fn right_content_width(root: &Root, viewport_width: f32) -> f32 {
    let sidebar = 48.0
        + if root.sidebar.panel_visible {
            root.sidebar.panel_width
        } else {
            0.0
        };
    (viewport_width - sidebar).max(0.0)
}

/// 折叠结果 → 分组可见性。
pub(crate) fn groups(overflow: &ToolbarOverflow) -> ToolbarGroupsModel {
    let visible = |group: ToolbarGroup| overflow.visible_groups.contains(&group);
    ToolbarGroupsModel {
        record: visible(ToolbarGroup::Record),
        playback: visible(ToolbarGroup::Playback),
        looping: visible(ToolbarGroup::Loop),
        undo_redo: visible(ToolbarGroup::UndoRedo),
        dashboard: visible(ToolbarGroup::Dashboard),
        tools: visible(ToolbarGroup::Tools),
        onion: visible(ToolbarGroup::OnionSkin),
        auto_scroll: visible(ToolbarGroup::AutoScroll),
    }
}

/// 工具区可见条目数（`ALL` 前缀）；走带模式固定四枚、不参与逐项折叠。
pub(crate) fn visible_tools(overflow: &ToolbarOverflow, arrangement_mode: bool) -> usize {
    if arrangement_mode {
        usize::MAX
    } else {
        overflow.visible_tools.len()
    }
}

/// 溢出菜单是否打开 → egui 模型。
pub(crate) fn overflow_menu(
    toolbar: &toolbar::Toolbar,
    overflow: &ToolbarOverflow,
    has_selection: bool,
    language: lumino_core::i18n::Language,
    arrangement_mode: bool,
) -> Option<OverflowMenuModel> {
    if !toolbar.is_popover_open(Popover::OverflowMenu) || !overflow.has_overflow() {
        return None;
    }
    Some(OverflowMenuModel {
        items: toolbar
            .overflow_menu_items(overflow, has_selection, language, arrangement_mode)
            .into_iter()
            .map(|item| OverflowItemModel {
                icon: overflow_icon(item.icon),
                tooltip: item.tooltip.to_owned(),
                enabled: item.enabled,
            })
            .collect(),
    })
}

/// 生产图标 → egui 图标。
///
/// 溢出菜单当前只用到下列图标；新增条目若引入新图标会落到兜底并触发 debug
/// 断言（发布版仍画一个占位图标，不至于让菜单缺项）。
fn overflow_icon(icon: crate::resources::icon::Icon) -> Icon {
    use crate::resources::icon::Icon as I;
    match icon {
        I::PlayCircle => Icon::PlayCircle,
        I::SkipBackward => Icon::SkipBackward,
        I::SkipForward => Icon::SkipForward,
        I::Play => Icon::Play,
        I::Pause => Icon::Pause,
        I::ArrowsLeftRight => Icon::ArrowsLeftRight,
        I::Ban => Icon::Ban,
        I::Undo => Icon::Undo,
        I::Redo => Icon::Redo,
        I::Clock => Icon::Clock,
        I::OnionSkin => Icon::OnionSkin,
        I::Scroll => Icon::Scroll,
        I::Users => Icon::Users,
        I::MousePointer => Icon::MousePointer,
        I::MousePointerYSelect => Icon::MousePointerYSelect,
        I::Pencil => Icon::Pencil,
        I::Eraser => Icon::Eraser,
        I::DrawToolbox => Icon::DrawToolbox,
        I::Quantize => Icon::Quantize,
        I::Speed => Icon::Speed,
        I::FlipVertical => Icon::FlipVertical,
        I::FlipHorizontal => Icon::FlipHorizontal,
        I::Split => Icon::Split,
        I::Glue => Icon::Glue,
        I::TransposeDown => Icon::TransposeDown,
        I::TransposeUp => Icon::TransposeUp,
        I::Tie => Icon::Tie,
        I::Curve => Icon::Curve,
        other => {
            debug_assert!(false, "溢出菜单图标未映射：{other:?}");
            Icon::EllipsisVertical
        }
    }
}

#[cfg(test)]
mod tooltip_tests {
    use super::*;
    use lumino_core::i18n::Language;

    /// 所有工具栏按钮都必须有名称 + 解释说明，且工具区条目与 `TOOLS` 同长。
    #[test]
    fn toolbar_tips_cover_every_button() {
        let tips = tips(&toolbar::Toolbar::new(), Language::ZhCn);
        assert_eq!(tips.tools.len(), 14, "工具区提示数量必须与 TOOLS 一致");
        for (index, tip) in tips.tools.iter().enumerate() {
            assert!(!tip.name.is_empty(), "工具 {index} 缺少名称");
            assert!(!tip.description.is_empty(), "工具 {index} 缺少解释");
        }
        for (label, tip) in [
            ("record", tips.record),
            ("skip_backward", tips.skip_backward),
            ("play_pause", tips.play_pause),
            ("skip_forward", tips.skip_forward),
            ("loop_toggle", tips.loop_toggle),
            ("undo", tips.undo),
            ("redo", tips.redo),
            ("history", tips.history),
            ("precision", tips.precision),
            ("bpm_cell", tips.bpm_cell),
            ("ppq_cell", tips.ppq_cell),
            ("onion", tips.onion),
            ("onion_range", tips.onion_range),
            ("auto_scroll", tips.auto_scroll),
            ("collaboration", tips.collaboration),
            ("more", tips.more),
        ] {
            assert!(!tip.name.is_empty(), "{label} 缺少名称");
            assert!(!tip.description.is_empty(), "{label} 缺少解释");
        }
    }

    /// 播放 / 暂停、录制 / 停止录制的文案必须跟随当前状态切换。
    #[test]
    fn transport_tips_follow_state() {
        let mut toolbar = toolbar::Toolbar::new();
        let idle = tips(&toolbar, Language::ZhCn);
        assert_eq!(idle.play_pause.name, "播放");
        assert_eq!(idle.record.name, "开始录制");

        toolbar.is_playing = true;
        toolbar.is_recording = true;
        let active = tips(&toolbar, Language::ZhCn);
        assert_eq!(active.play_pause.name, "暂停");
        assert_eq!(active.record.name, "停止录制");
    }
}
