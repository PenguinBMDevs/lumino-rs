//! 溢出菜单「折叠结果 → 菜单项」展开
//!
//! 从 `interaction.rs` 按职责拆出（REF-001：单文件 ≤ 600 行）：本模块只回答
//! **"折叠掉的东西该怎么出现在「更多」菜单里"**；宽度预算与折叠决策在
//! `interaction.rs`。
//!
//! 两种粒度都要覆盖：
//! - **整组折叠**（录制/播放/循环/仪表盘/右侧开关/协作）→ 各自的分组清单；
//! - **主工具栏逐项折叠** → 只把真正被折叠的那几个条目按视觉顺序补进菜单。
//!   菜单是"缺席者的补位"，不该把仍然可见的按钮再列一遍。

use lumino_core::i18n::{Language, MainTranslations, main_translations};
use lumino_core::storage::config::AutoScrollMode;

use crate::Message;
use crate::resources::icon;
use crate::toolbar::overflow::state::{OverflowMenuItem, ToolItem, ToolbarGroup, ToolbarOverflow};
use crate::toolbar::{Event, FlipHorizontalMode, Tool, Toolbar};

/// 快速构造溢出菜单项的辅助函数（消除重复样板代码）
fn menu_item(
    icon: icon::Icon,
    tooltip: &'static str,
    on_press: Message,
    enabled: bool,
) -> OverflowMenuItem {
    OverflowMenuItem {
        icon,
        tooltip,
        on_press,
        enabled,
    }
}

/// `tool_item_entry` 需要的快捷键派生状态。
///
/// Ctrl/Shift 只影响移调与水平翻转三项；先算一次再逐项取用，避免在每个
/// match 臂里重复判断。
struct ToolItemShortcuts {
    transpose_down_tooltip: &'static str,
    transpose_down_event: Message,
    transpose_up_tooltip: &'static str,
    transpose_up_event: Message,
    flip_horizontal: Message,
}

impl Toolbar {
    /// 把折叠结果展开成「更多」菜单条目（按工具栏显示顺序）
    ///
    /// 主工具栏特殊：部分折叠时只列**被折叠的条目**；整组折叠时列全部条目，
    /// 并补上历史上的「曲线」快捷入口（该按钮原本就不在主工具栏行内，
    /// 是菜单独有的选择路径，不能因为本轮改造把它弄丢）。
    pub fn overflow_menu_items(
        &self,
        overflow: &ToolbarOverflow,
        has_selection: bool,
        language: Language,
        arrangement_mode: bool,
    ) -> Vec<OverflowMenuItem> {
        let translations = main_translations(language);

        let mut items = Vec::new();
        for group in ToolbarGroup::ORDER.iter().copied() {
            let tools_partially_hidden =
                group == ToolbarGroup::Tools && !overflow.hidden_tools.is_empty();
            if !overflow.hidden_groups.contains(&group) && !tools_partially_hidden {
                continue;
            }

            match group {
                // 走带模式的工具区整组折叠（无逐项）
                ToolbarGroup::Tools if arrangement_mode => {
                    items.extend(self.arrangement_tools_items(translations));
                }
                ToolbarGroup::Tools => {
                    items.extend(self.tool_item_entries(
                        &overflow.hidden_tools,
                        translations,
                        has_selection,
                    ));
                    if overflow.hidden_tools.len() == ToolItem::ALL.len() {
                        items.push(menu_item(
                            icon::Curve,
                            translations.tool_curve,
                            Event::tool_selected(Tool::Curve),
                            true,
                        ));
                    }
                }
                other => items.extend(self.group_overflow_items(other, translations)),
            }
        }
        items
    }

    /// 主工具栏被折叠条目 → 菜单项（顺序 = 视觉顺序，由调用方保证）
    fn tool_item_entries(
        &self,
        items: &[ToolItem],
        translations: &'static MainTranslations,
        has_selection: bool,
    ) -> Vec<OverflowMenuItem> {
        let shortcuts = self.tool_item_shortcuts(translations);
        items
            .iter()
            .copied()
            .map(|item| self.tool_item_entry(item, translations, has_selection, &shortcuts))
            .collect()
    }

    /// Ctrl/Shift 派生出的移调文案、移调事件与水平翻转模式。
    fn tool_item_shortcuts(&self, translations: &'static MainTranslations) -> ToolItemShortcuts {
        let ctrl = self.ctrl_pressed;
        let shift = self.shift_pressed;

        ToolItemShortcuts {
            transpose_down_tooltip: if ctrl {
                translations.tool_transpose_down_octave
            } else {
                translations.tool_transpose_down
            },
            transpose_down_event: if ctrl {
                Event::transpose_down(12)
            } else {
                Event::transpose_down(1)
            },
            transpose_up_tooltip: if ctrl {
                translations.tool_transpose_up_octave
            } else {
                translations.tool_transpose_up
            },
            transpose_up_event: if ctrl {
                Event::transpose_up(12)
            } else {
                Event::transpose_up(1)
            },
            flip_horizontal: if shift {
                Event::flip_horizontal(FlipHorizontalMode::Right)
            } else if ctrl {
                Event::flip_horizontal(FlipHorizontalMode::Left)
            } else {
                Event::flip_horizontal(FlipHorizontalMode::Center)
            },
        }
    }

    /// 单个被折叠条目 → 菜单项。
    fn tool_item_entry(
        &self,
        item: ToolItem,
        translations: &'static MainTranslations,
        has_selection: bool,
        shortcuts: &ToolItemShortcuts,
    ) -> OverflowMenuItem {
        match item {
            ToolItem::Pointer => menu_item(
                icon::MousePointer,
                translations.tool_pointer,
                Event::tool_selected(Tool::Pointer),
                true,
            ),
            ToolItem::PointerYSelect => menu_item(
                icon::MousePointerYSelect,
                translations.tool_pointer_y_select,
                Event::tool_selected(Tool::PointerYSelect),
                true,
            ),
            ToolItem::Pencil => menu_item(
                icon::Pencil,
                translations.tool_pencil,
                Event::tool_selected(Tool::Pencil),
                true,
            ),
            ToolItem::Eraser => menu_item(
                icon::Eraser,
                translations.tool_eraser,
                Event::tool_selected(Tool::Eraser),
                true,
            ),
            ToolItem::DrawToolbox => menu_item(
                icon::DrawToolbox,
                translations.tool_panel_tooltip,
                Event::toggle_tool_panel(),
                true,
            ),
            ToolItem::Quantize => menu_item(
                icon::Quantize,
                translations.tool_quantize,
                Event::quantize(),
                true,
            ),
            ToolItem::Speed => menu_item(
                icon::Speed,
                translations.tool_speed,
                Event::speed_change(),
                true,
            ),
            ToolItem::FlipVertical => menu_item(
                icon::FlipVertical,
                translations.tool_flip_vertical,
                Event::flip_vertical(),
                has_selection,
            ),
            ToolItem::FlipHorizontal => menu_item(
                icon::FlipHorizontal,
                translations.tool_flip_horizontal,
                shortcuts.flip_horizontal.clone(),
                has_selection,
            ),
            ToolItem::Split => {
                menu_item(icon::Split, translations.tool_split, Event::split(), true)
            }
            ToolItem::Glue => menu_item(icon::Glue, translations.tool_glue, Event::glue(), true),
            ToolItem::TransposeDown => menu_item(
                icon::TransposeDown,
                shortcuts.transpose_down_tooltip,
                shortcuts.transpose_down_event.clone(),
                has_selection,
            ),
            ToolItem::TransposeUp => menu_item(
                icon::TransposeUp,
                shortcuts.transpose_up_tooltip,
                shortcuts.transpose_up_event.clone(),
                has_selection,
            ),
            ToolItem::Tie => menu_item(icon::Tie, translations.tool_tie, Event::tie(), true),
        }
    }

    /// 工程走带模式的工具项（指针/曲线/橡皮/变速）
    fn arrangement_tools_items(
        &self,
        translations: &'static MainTranslations,
    ) -> Vec<OverflowMenuItem> {
        vec![
            menu_item(
                icon::MousePointer,
                translations.tool_pointer,
                Event::tool_selected(Tool::Pointer),
                true,
            ),
            menu_item(
                icon::Curve,
                translations.tool_curve,
                Event::tool_selected(Tool::Curve),
                true,
            ),
            menu_item(
                icon::Eraser,
                translations.tool_eraser,
                Event::tool_selected(Tool::Eraser),
                true,
            ),
            menu_item(
                icon::Speed,
                translations.tool_speed,
                Event::speed_change(),
                true,
            ),
        ]
    }

    /// 整组折叠的分组 → 菜单项。
    ///
    /// 每个分组的条目由独立 helper 负责，新增分组只改这里与对应 helper，
    /// 不再把十几种分支堆进一个函数。
    fn group_overflow_items(
        &self,
        group: ToolbarGroup,
        translations: &'static MainTranslations,
    ) -> Vec<OverflowMenuItem> {
        match group {
            ToolbarGroup::Record => self.record_overflow_items(translations),
            ToolbarGroup::Playback => self.playback_overflow_items(translations),
            ToolbarGroup::Loop => self.loop_overflow_items(translations),
            ToolbarGroup::UndoRedo => undo_redo_overflow_items(translations),
            // 仪表盘是纯显示信息，没有可点击的操作，折叠后不进菜单
            ToolbarGroup::Dashboard => Vec::new(),
            ToolbarGroup::OnionSkin => self.onion_skin_overflow_items(translations),
            ToolbarGroup::AutoScroll => self.auto_scroll_overflow_items(translations),
            ToolbarGroup::Collaboration => collaboration_overflow_items(translations),
            // 主工具栏与走带工具区由 `overflow_menu_items` 单独处理
            ToolbarGroup::Tools => Vec::new(),
        }
    }

    /// 录制组：开始/停止随当前状态切换。
    fn record_overflow_items(
        &self,
        translations: &'static MainTranslations,
    ) -> Vec<OverflowMenuItem> {
        vec![menu_item(
            icon::PlayCircle,
            if self.is_recording {
                translations.record_stop
            } else {
                translations.record_start
            },
            if self.is_recording {
                Event::record_stop()
            } else {
                Event::record()
            },
            true,
        )]
    }

    /// 播放组：上一帧 / 播放-暂停 / 下一帧。
    fn playback_overflow_items(
        &self,
        translations: &'static MainTranslations,
    ) -> Vec<OverflowMenuItem> {
        vec![
            menu_item(
                icon::SkipBackward,
                translations.skip_backward,
                Event::skip_backward(),
                true,
            ),
            menu_item(
                if self.is_playing {
                    icon::Pause
                } else {
                    icon::Play
                },
                if self.is_playing {
                    translations.pause
                } else {
                    translations.play
                },
                if self.is_playing {
                    Event::pause()
                } else {
                    Event::play()
                },
                true,
            ),
            menu_item(
                icon::SkipForward,
                translations.skip_forward,
                Event::skip_forward(),
                true,
            ),
        ]
    }

    /// 循环组：开/关随当前状态切换。
    fn loop_overflow_items(
        &self,
        translations: &'static MainTranslations,
    ) -> Vec<OverflowMenuItem> {
        vec![menu_item(
            if self.is_looping {
                icon::ArrowsLeftRight
            } else {
                icon::Ban
            },
            if self.is_looping {
                translations.loop_on
            } else {
                translations.loop_off
            },
            Event::toggle_loop(),
            true,
        )]
    }

    /// 洋葱皮组。
    fn onion_skin_overflow_items(
        &self,
        translations: &'static MainTranslations,
    ) -> Vec<OverflowMenuItem> {
        vec![menu_item(
            icon::OnionSkin,
            translations.onion_skin_tooltip,
            Event::toggle_onion_skin(),
            true,
        )]
    }

    /// 自动滚动组：图标随当前模式切换。
    fn auto_scroll_overflow_items(
        &self,
        translations: &'static MainTranslations,
    ) -> Vec<OverflowMenuItem> {
        vec![menu_item(
            match self.auto_scroll_mode {
                AutoScrollMode::FixedIndicatorLeft => icon::ArrowsLeftRight,
                AutoScrollMode::ScrollingIndicator => icon::Scroll,
                AutoScrollMode::Off => icon::Ban,
            },
            translations.auto_scroll_tooltip,
            Event::auto_scroll_mode_changed(),
            true,
        )]
    }
}

/// 撤销/重做组：撤销、重做、撤销历史。
fn undo_redo_overflow_items(translations: &'static MainTranslations) -> Vec<OverflowMenuItem> {
    vec![
        menu_item(icon::Undo, translations.undo, Event::undo(), true),
        menu_item(icon::Redo, translations.redo, Event::redo(), true),
        menu_item(
            icon::Clock,
            lumino_core::tr!("撤销历史"),
            Event::open_history_dialog(),
            true,
        ),
    ]
}

/// 协作组。
fn collaboration_overflow_items(translations: &'static MainTranslations) -> Vec<OverflowMenuItem> {
    vec![menu_item(
        icon::Users,
        translations.collaboration_tooltip,
        Event::open_collaboration_dialog(),
        true,
    )]
}
