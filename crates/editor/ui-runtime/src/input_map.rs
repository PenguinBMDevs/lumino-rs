//! winit → egui 的纯输入映射。
//!
//! 本模块不依赖探针（`probe`）特性，也不持有窗口 / GPU：按钮、修饰键、
//! 文本、滚轮与画布几何都只做数值转换，便于在无窗口环境回归。
//! 真实 `egui_winit::State` 的转发仍在 `EguiInput`。

use egui::{Event as EguiEvent, PointerButton as EguiButton, Pos2};
use winit::event::MouseButton;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// winit 鼠标键 → egui 指针键（未知键统一落到 `Extra1`）。
pub fn pointer_button(button: MouseButton) -> EguiButton {
    match button {
        MouseButton::Left => EguiButton::Primary,
        MouseButton::Right => EguiButton::Secondary,
        MouseButton::Middle => EguiButton::Middle,
        _ => EguiButton::Extra1,
    }
}

/// winit 修饰键 → egui 修饰键（`command` 取 Ctrl / Super 的并集）。
pub fn modifiers(state: ModifiersState) -> egui::Modifiers {
    egui::Modifiers {
        alt: state.alt_key(),
        ctrl: state.control_key(),
        shift: state.shift_key(),
        mac_cmd: state.super_key(),
        command: state.control_key() || state.super_key(),
    }
}

/// 只把导航 / 编辑类命名键映射给 egui；字符键交给文本事件。
pub fn egui_key(key: &Key) -> Option<egui::Key> {
    Some(match key {
        Key::Named(NamedKey::Escape) => egui::Key::Escape,
        Key::Named(NamedKey::Enter) => egui::Key::Enter,
        Key::Named(NamedKey::Space) => egui::Key::Space,
        Key::Named(NamedKey::Tab) => egui::Key::Tab,
        Key::Named(NamedKey::Backspace) => egui::Key::Backspace,
        Key::Named(NamedKey::Delete) => egui::Key::Delete,
        Key::Named(NamedKey::ArrowLeft) => egui::Key::ArrowLeft,
        Key::Named(NamedKey::ArrowRight) => egui::Key::ArrowRight,
        Key::Named(NamedKey::ArrowUp) => egui::Key::ArrowUp,
        Key::Named(NamedKey::ArrowDown) => egui::Key::ArrowDown,
        _ => return None,
    })
}

/// 键盘文本事件：Ctrl / Super 组合是快捷键，不再当作文本输入。
pub fn text_event(text: Option<&str>, modifiers: &ModifiersState) -> Option<EguiEvent> {
    let text = text?;
    if text.is_empty() || modifiers.control_key() || modifiers.super_key() {
        return None;
    }
    Some(EguiEvent::Text(text.to_string()))
}

/// 窗口物理尺寸 + DPI → 编辑器画布逻辑尺寸（至少 1×1）。
///
/// 侧栏 / 标题栏 / 工具栏宽度由调用方传入，避免运行时本体依赖 `ui-egui`。
pub fn canvas_size_for(
    physical: (u32, u32),
    ppp: f32,
    sidebar_w: f32,
    titlebar_h: f32,
    toolbar_h: f32,
) -> (f32, f32) {
    let ppp = if ppp.is_finite() && ppp > 0.0 {
        ppp
    } else {
        1.0
    };
    let width = (physical.0 as f32 / ppp - sidebar_w).max(1.0);
    let height = (physical.1 as f32 / ppp - titlebar_h - toolbar_h).max(1.0);
    (width, height)
}

/// 窗口逻辑坐标 → 编辑器画布局部坐标；落在左栏 / 标题栏内返回 `None`。
pub fn editor_local(pos: Pos2, left: f32, top: f32) -> Option<(f32, f32)> {
    if pos.x < left || pos.y < top {
        return None;
    }
    Some((pos.x - left, pos.y - top))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_button_maps_standard_and_extra_buttons() {
        assert_eq!(pointer_button(MouseButton::Left), EguiButton::Primary);
        assert_eq!(pointer_button(MouseButton::Right), EguiButton::Secondary);
        assert_eq!(pointer_button(MouseButton::Middle), EguiButton::Middle);
        assert_eq!(pointer_button(MouseButton::Back), EguiButton::Extra1);
        assert_eq!(pointer_button(MouseButton::Forward), EguiButton::Extra1);
        assert_eq!(
            pointer_button(MouseButton::Other(u16::MAX)),
            EguiButton::Extra1
        );
    }

    #[test]
    fn modifiers_sets_command_for_ctrl_or_super() {
        let ctrl = modifiers(ModifiersState::CONTROL);
        assert!(ctrl.ctrl && ctrl.command && !ctrl.mac_cmd);
        assert!(!ctrl.shift && !ctrl.alt);

        let super_key = modifiers(ModifiersState::SUPER);
        assert!(super_key.mac_cmd && super_key.command && !super_key.ctrl);

        let combined = modifiers(ModifiersState::CONTROL | ModifiersState::SHIFT);
        assert!(combined.ctrl && combined.shift && combined.command);
    }

    #[test]
    fn egui_key_maps_only_named_navigation_keys() {
        assert_eq!(
            egui_key(&Key::Named(NamedKey::Escape)),
            Some(egui::Key::Escape)
        );
        assert_eq!(
            egui_key(&Key::Named(NamedKey::Enter)),
            Some(egui::Key::Enter)
        );
        assert_eq!(
            egui_key(&Key::Named(NamedKey::Delete)),
            Some(egui::Key::Delete)
        );
        assert_eq!(
            egui_key(&Key::Named(NamedKey::ArrowLeft)),
            Some(egui::Key::ArrowLeft)
        );
        assert_eq!(egui_key(&Key::Character("a".into())), None);
        assert_eq!(egui_key(&Key::Named(NamedKey::F1)), None);
    }

    #[test]
    fn text_event_drops_shortcuts_and_empty_text() {
        assert_eq!(text_event(None, &ModifiersState::empty()), None);
        assert_eq!(text_event(Some(""), &ModifiersState::empty()), None);
        assert_eq!(
            text_event(Some("a"), &ModifiersState::CONTROL),
            None,
            "Ctrl 组合必须留给快捷键，不能重复打成文本"
        );
        assert_eq!(
            text_event(Some("a"), &ModifiersState::SUPER),
            None,
            "Super 组合同样不能当文本"
        );
        assert_eq!(
            text_event(Some("a"), &ModifiersState::SHIFT),
            Some(EguiEvent::Text("a".to_owned()))
        );
        // 防止误把滚轮等其它事件类型当成文本。
        assert!(matches!(
            text_event(Some("中"), &ModifiersState::empty()),
            Some(EguiEvent::Text(_))
        ));
    }

    #[test]
    fn canvas_size_uses_dpi_and_clamps_to_one() {
        let (width, height) = canvas_size_for((2560, 1440), 2.0, 240.0, 30.0, 72.0);
        assert!((width - (1280.0 - 240.0)).abs() < 0.01);
        assert!((height - (720.0 - 30.0 - 72.0)).abs() < 0.01);

        let (tiny_w, tiny_h) = canvas_size_for((1, 1), 2.0, 240.0, 30.0, 72.0);
        assert_eq!((tiny_w, tiny_h), (1.0, 1.0), "退化尺寸必须夹到 1×1");

        let (fallback_w, fallback_h) = canvas_size_for((800, 600), 0.0, 0.0, 0.0, 0.0);
        assert!(
            fallback_w > 1.0 && fallback_h > 1.0,
            "非法 DPI 必须回退到 1.0"
        );
    }

    #[test]
    fn editor_local_subtracts_offset_and_rejects_chrome() {
        assert_eq!(editor_local(Pos2::new(239.5, 200.0), 240.0, 102.0), None);
        assert_eq!(editor_local(Pos2::new(300.0, 101.5), 240.0, 102.0), None);
        assert_eq!(
            editor_local(Pos2::new(240.0, 102.0), 240.0, 102.0),
            Some((0.0, 0.0))
        );
        assert_eq!(
            editor_local(Pos2::new(252.5, 109.5), 240.0, 102.0),
            Some((12.5, 7.5))
        );
    }
}
