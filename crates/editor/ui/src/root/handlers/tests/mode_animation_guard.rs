//! 瀑布流切换**过渡态**行为（CPU 瀑布流播放器落地后与 GPU 同口径）
//!
//! 历史 Step 4b 在 CPU 后端下取消朝向瀑布流的过渡；CPU 播放器实现后该限制移除，
//! 过渡动画与 GPU 后端一致：进度未收敛保持 Editor，收敛后翻成 Waterfall。
//! 本模块锁定 CPU / GPU 两条路径一致。

use crate::message::Message;
use crate::titlebar::mode_toggle::AppMode;
use lumino_core::storage::config::OnionSkinBackend;

use super::root_with_backend;

/// 动画进行中（未收敛）不得提前翻转模式；CPU 与 GPU 行为一致。
#[test]
fn test_animation_in_flight_stays_editor_until_converged() {
    for backend in [OnionSkinBackend::Cpu, OnionSkinBackend::Gpu] {
        let mut root = root_with_backend(backend);
        root.state.toggle_animation.animate_to(1.0);
        assert_eq!(root.state.toggle_animation.position, 0.0);
        assert_eq!(root.state.current_mode, AppMode::Editor);

        root.update(Message::AnimationTick);

        assert_eq!(
            root.state.current_mode,
            AppMode::Editor,
            "{backend:?} 下动画未收敛时 AppMode 仍为 Editor"
        );
        assert!(
            root.state.toggle_animation.is_heading_to_waterfall(),
            "{backend:?} 下过渡不得被取消"
        );
        assert!(root.toast.is_empty(), "不应出现拦截 Toast");
    }
}

/// 动画收敛（position=1.0）后下一帧翻成 Waterfall：CPU 后端不再取消过渡。
#[test]
fn test_cpu_and_gpu_finish_waterfall_transition() {
    for backend in [OnionSkinBackend::Cpu, OnionSkinBackend::Gpu] {
        let mut root = root_with_backend(backend);
        root.state.toggle_animation.target = 1.0;
        root.state.toggle_animation.position = 1.0;
        root.state.toggle_animation.velocity = 0.0;
        root.state.toggle_animation.active = false;

        root.update(Message::AnimationTick);

        assert_eq!(
            root.state.current_mode,
            AppMode::Waterfall,
            "{backend:?} 下收敛后应进入瀑布流"
        );
        assert!(root.toast.is_empty(), "{backend:?} 路径不得出现拦截 Toast");
    }
}

/// CPU 下反复 tick 可正常推进过渡（不再每帧被取消归零）。
#[test]
fn test_cpu_transition_advances_across_ticks() {
    let mut root = root_with_backend(OnionSkinBackend::Cpu);
    root.state.toggle_animation.animate_to(1.0);

    for _ in 0..8 {
        root.update(Message::AnimationTick);
    }
    assert!(
        root.state.toggle_animation.position > 0.0,
        "CPU 下过渡必须继续推进而不是被取消"
    );
}
