//! `SettingsPanel::new` — 设置面板的构造器
//!
//! 从 `panel.rs` 纯结构拆出（把 `panel.rs` 保持在 600 行以内），**语义零变化**：
//! 本文件只负责把各分组装配成 `SettingsPanel`，每个分组自己的 `UiConfig` 映射
//! 在 [`crate::from_config`]——新增配置字段时，改动点落在该分组的 `from_config`。
//!
//! 事件分发（`SettingsPanel::update`）仍留在 `panel.rs`，其 `match` 保持对
//! `Event` 全变体的**编译期穷尽**，不引入 `_ => {}` 通配臂。

use crate::{
    AutoScrollSettings, CloudSettings, CompatSettings, DisplaySettings, EditingSettings,
    LoggingSettings, MidiSettings, OnionSkinSettings, SettingsPanel, SynthSettings,
};

impl SettingsPanel {
    /// 根据给定的 UI 配置创建设置面板状态。
    ///
    /// 从 `ui_config` 中初始化各子设置，解析并填充可用/选中的调色板名称。
    ///
    /// # 参数
    /// * `ui_config` — 应用 UI 配置来源
    ///
    /// # 返回值
    /// 返回按配置类别初始化完成的 `SettingsPanel` 实例
    pub fn new(ui_config: &lumino_core::storage::config::UiConfig) -> Self {
        Self {
            // 关于页永远不是初始页：该索引同时是回声洞彩蛋的装填信号。
            selected_menu_index: 0,
            synth: SynthSettings::from_config(ui_config),
            editing: EditingSettings::from_config(ui_config),
            display: DisplaySettings::from_config(ui_config),
            auto_scroll: AutoScrollSettings::from_config(ui_config),
            midi: MidiSettings::from_config(ui_config),
            onion_skin: OnionSkinSettings::from_config(ui_config),
            logging: LoggingSettings::from_config(ui_config),
            cloud: CloudSettings::empty(),
            compat: CompatSettings::from_config(ui_config),
        }
    }
}
