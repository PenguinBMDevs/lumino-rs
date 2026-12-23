//! 主窗口每帧的通道载荷。
//!
//! 生产侧每帧整体写入一次（[`set_chrome_frame`]），绘制侧每帧读取一次
//! （[`chrome_frame`]）。逐通道 `set_*` 入口保留，转成对同一载荷的原地
//! 读改写，以兼容离屏 harness 与原生运行时的逐字段发布路径。
//!
//! 与旧实现的区别：旧实现是 24 个独立 `ctx.data` 键，每帧 24 次哈希插入、
//! 16 个模型深拷贝、绘制侧再加 20 多次哈希查找。集中成一个载荷后，整帧
//! 写入 1 次、读取 1 次，模型在正常路径上只被移动、不被克隆。

use std::sync::Arc;

use super::channels::CanvasHitModel;
use super::egg::EggModel;
use super::first_screen::FirstScreenModel;
use super::model::{ArrangementModel, HelpTipModel, TexturePreviewModel, ToastModel};

/// 一帧内主窗口所有叠加层与内嵌面板模型的聚合载荷。
///
/// 字段全部是 `Option`：`None` 表示本帧不显示该层。「空模型」由
/// [`ChromeFrame::normalize`] 统一归一为 `None`，整帧写入与逐通道写入
/// 两条路径共用同一处判定，不会出现一条过滤、另一条不过滤的分叉。
///
/// 字段数超过结构体软目标，是因为它按定义就是「一帧的完整绘制输入」的
/// 传输对象：每个字段对应一个独立叠加层，拆开只会退回逐通道写读。
#[derive(Clone, Default)]
pub struct ChromeFrame {
    /// 画布命中模型：编辑器画布矩形 + 该处应有的系统光标。
    pub canvas_hit: Option<CanvasHitModel>,
    /// 「无面板」默认第一屏（品牌块 / 欢迎操作）。
    pub first_screen: Option<FirstScreenModel>,
    /// 走带标尺。
    pub arrangement: Option<ArrangementModel>,
    /// 视频剪辑时间轴（真实窗口矩形 + 模型）。
    pub video_timeline: Option<(egui::Rect, crate::video_clip_timeline::VideoTimelineModel)>,
    /// 渲染器入口面板（全屏 / 16:9 预览 / 时间轴卡片）。
    pub renderer_panel: Option<crate::renderer_panel::RendererPanelModel>,
    /// 纹理预览（渲染器卡片 / 全屏瀑布流）。
    pub video_preview: Option<TexturePreviewModel>,
    /// 遮罩参数面板。
    pub mask_panel: Option<crate::mask_panel::MaskPanelModel>,
    /// Toast 卡片。
    pub toast: Option<ToastModel>,
    /// 首次使用帮助提示。
    pub help_tip: Option<HelpTipModel>,
    /// 「关于」页 logo 彩蛋飞行层。
    pub egg: Option<EggModel>,
    /// 钢琴卷帘右键菜单。
    pub piano_roll_menu: Option<crate::piano_roll_context_menu::PianoRollMenuModel>,
    /// 编辑器悬浮 √× 按钮。
    pub editor_buttons: Option<crate::editor_action_buttons::EditorButtonsModel>,
    /// 框选框。
    pub marquee: Option<crate::marquee::MarqueeModel>,
    /// 选中框 / 编辑框 / 8+1 锚点。
    pub shape_edit: Option<crate::shape_edit::ShapeEditModel>,
    /// 形状列表（只读）。
    pub shape_list: Option<crate::shape_list::ShapeListModel>,
    /// 区域着色调色板。
    pub area_palette: Option<crate::area_palette::AreaPaletteModel>,
    /// 形状工具预览。
    pub shape_preview: Option<crate::shape_preview::ShapePreviewModel>,
    /// 曲线工具预览。
    pub curve_preview: Option<crate::curve_preview::CurvePreviewModel>,
    /// 协作远程光标。
    pub remote_cursors: Option<crate::remote_cursors::RemoteCursorModel>,
    /// 编辑器叠加层预览（切割 / 擦除 / 角度量化）。
    pub editor_overlay: Option<crate::editor_overlay::EditorOverlayModel>,
    /// 图片转 MIDI 区域框。
    pub i2m_region: Option<crate::image_to_midi::I2mRegionModel>,
    /// 曲线弯折按钮。
    pub bend_buttons: Option<crate::bend_buttons::BendButtonsModel>,
    /// 文字工具覆盖层。
    pub text_tool: Option<crate::text_tool::TextToolModel>,
    /// 力度 / CC / Tempo 骨架。
    pub velocity_panel: Option<crate::velocity_panel::VelocityPanelModel>,
}

impl ChromeFrame {
    /// 把「空模型」归一成 `None`。
    ///
    /// 归一放在写入侧而不是读取侧：读取侧每帧要判 10 多次，而且一旦某条
    /// 生产路径忘了过滤，绘制侧就会拿到一个「存在但画不出东西」的模型，
    /// 表现为布局被占位但是没有像素——这类 bug 很难从测试里看出来。
    fn normalize(&mut self) {
        fn drop_empty<T>(slot: &mut Option<T>, is_empty: impl Fn(&T) -> bool) {
            if slot.as_ref().is_some_and(is_empty) {
                *slot = None;
            }
        }

        drop_empty(&mut self.editor_buttons, |model| model.is_empty());
        drop_empty(&mut self.marquee, |model| model.is_empty());
        drop_empty(&mut self.shape_edit, |model| model.is_empty());
        drop_empty(&mut self.shape_list, |model| model.is_empty());
        drop_empty(&mut self.area_palette, |model| model.is_empty());
        drop_empty(&mut self.shape_preview, |model| model.is_empty());
        drop_empty(&mut self.curve_preview, |model| model.is_empty());
        drop_empty(&mut self.remote_cursors, |model| model.is_empty());
        drop_empty(&mut self.editor_overlay, |model| model.is_empty());
        drop_empty(&mut self.bend_buttons, |model| model.is_empty());
        drop_empty(&mut self.text_tool, |model| model.is_empty());
        // I2M 区域框没有 `is_empty`：判据是「有没有矩形」。
        if self
            .i2m_region
            .as_ref()
            .is_some_and(|model| model.rect.is_none())
        {
            self.i2m_region = None;
        }
    }
}

/// 通道载荷在 `ctx.data` 中的键。
const CHROME_FRAME_ID: &str = "lumino.chrome-frame";

/// 载荷的 `ctx.data` 标识。
fn frame_id() -> egui::Id {
    egui::Id::unique(CHROME_FRAME_ID)
}

/// 整帧写入：生产侧每帧调用一次，替换上一帧的全部载荷。
///
/// 用 `Arc` 而不是裸值存放，是为了让绘制侧的多次读取只做一次引用计数
/// 递增，避免把整帧模型拷贝一遍。
pub fn set_chrome_frame(ctx: &egui::Context, mut frame: ChromeFrame) {
    frame.normalize();
    ctx.data_mut(|data| data.insert_temp(frame_id(), Arc::new(frame)));
}

/// 取本帧载荷；未写入时返回全空载荷。
///
/// 返回 `Arc` 而不是 `&ChromeFrame`：`ctx.data` 的借用无法跨绘制函数传递，
/// 而 `Arc::clone` 只是一次原子递增，不拷贝模型。
pub(crate) fn chrome_frame(ctx: &egui::Context) -> Arc<ChromeFrame> {
    ctx.data(|data| data.get_temp::<Arc<ChromeFrame>>(frame_id()))
        .unwrap_or_default()
}

/// 逐通道写入：对同一载荷做原地读改写。
///
/// 只在兼容路径上使用（离屏 harness、原生运行时、9 个只设单通道的测试）。
/// 整帧写入路径直接调用 [`set_chrome_frame`]，不经过这里。
fn with_frame(ctx: &egui::Context, write: impl FnOnce(&mut ChromeFrame)) {
    ctx.data_mut(|data| {
        let slot = data.get_temp_mut_or_default::<Arc<ChromeFrame>>(frame_id());
        match Arc::get_mut(slot) {
            // 正常路径：没有其它读者持有引用，原地改，不拷贝。
            Some(frame) => {
                write(frame);
                frame.normalize();
            }
            // 有读者仍持有上一帧的 `Arc`：退化成「拷贝—改—换回」。
            None => {
                let mut owned = (**slot).clone();
                write(&mut owned);
                owned.normalize();
                *slot = Arc::new(owned);
            }
        }
    });
}

/// 记录本帧画布命中模型（`None` = 画布不在屏幕上 / 指针被 egui 占用）。
pub fn set_canvas_hit(ctx: &egui::Context, model: Option<CanvasHitModel>) {
    with_frame(ctx, |frame| frame.canvas_hit = model);
}

/// 记录本帧「无面板」默认第一屏模型（`None` = 不显示）。
pub fn set_first_screen(ctx: &egui::Context, model: Option<FirstScreenModel>) {
    with_frame(ctx, |frame| frame.first_screen = model);
}

/// 记录本帧的走带标尺模型（`None` = 不接管或不在走带路由）。
pub fn set_arrangement(ctx: &egui::Context, model: Option<ArrangementModel>) {
    with_frame(ctx, |frame| frame.arrangement = model);
}

/// 记录本帧的视频剪辑时间轴模型（`None` = 不接管或不在渲染器入口）。
pub fn set_video_timeline(
    ctx: &egui::Context,
    model: Option<(egui::Rect, crate::video_clip_timeline::VideoTimelineModel)>,
) {
    with_frame(ctx, |frame| frame.video_timeline = model);
}

/// 记录本帧渲染器入口面板（`None` = 当前不是渲染器入口）。
pub fn set_renderer_panel(
    ctx: &egui::Context,
    model: Option<crate::renderer_panel::RendererPanelModel>,
) {
    with_frame(ctx, |frame| frame.renderer_panel = model);
}

/// 记录本帧的纹理预览模型（渲染器面板 16:9 卡片 / 全屏瀑布流）。
pub fn set_video_preview(ctx: &egui::Context, model: Option<TexturePreviewModel>) {
    with_frame(ctx, |frame| frame.video_preview = model);
}

/// 记录本帧的遮罩参数面板模型（`None` = 面板未打开）。
pub fn set_mask_panel(ctx: &egui::Context, model: Option<crate::mask_panel::MaskPanelModel>) {
    with_frame(ctx, |frame| frame.mask_panel = model);
}

/// 记录本帧 Toast 卡片（`None` = 不显示）。
pub fn set_toast(ctx: &egui::Context, model: Option<ToastModel>) {
    with_frame(ctx, |frame| frame.toast = model);
}

/// 记录本帧首次使用帮助提示（`None` = 不显示）。
pub fn set_help_tip(ctx: &egui::Context, model: Option<HelpTipModel>) {
    with_frame(ctx, |frame| frame.help_tip = model);
}

/// 记录本帧「关于」页 logo 彩蛋飞行层（`None` = 不在飞行中）。
pub fn set_egg(ctx: &egui::Context, model: Option<EggModel>) {
    with_frame(ctx, |frame| frame.egg = model);
}

/// 记录本帧钢琴卷帘右键菜单（`None` = 关闭）。
pub fn set_piano_roll_menu(
    ctx: &egui::Context,
    model: Option<crate::piano_roll_context_menu::PianoRollMenuModel>,
) {
    with_frame(ctx, |frame| frame.piano_roll_menu = model);
}

/// 记录本帧编辑器悬浮 √× 按钮（空模型 = 不显示）。
pub fn set_editor_buttons(
    ctx: &egui::Context,
    model: crate::editor_action_buttons::EditorButtonsModel,
) {
    with_frame(ctx, |frame| frame.editor_buttons = Some(model));
}

/// 记录本帧框选框（空模型 = 不显示）。
pub fn set_marquee(ctx: &egui::Context, model: crate::marquee::MarqueeModel) {
    with_frame(ctx, |frame| frame.marquee = Some(model));
}

/// 记录本帧选中框 / 编辑框 / 锚点（空模型 = 不显示）。
pub fn set_shape_edit(ctx: &egui::Context, model: crate::shape_edit::ShapeEditModel) {
    with_frame(ctx, |frame| frame.shape_edit = Some(model));
}

/// 记录本帧形状列表（空模型 = 不显示）。
pub fn set_shape_list(ctx: &egui::Context, model: crate::shape_list::ShapeListModel) {
    with_frame(ctx, |frame| frame.shape_list = Some(model));
}

/// 记录本帧区域着色调色板（空模型 = 不显示）。
pub fn set_area_palette(ctx: &egui::Context, model: crate::area_palette::AreaPaletteModel) {
    with_frame(ctx, |frame| frame.area_palette = Some(model));
}

/// 记录本帧形状工具预览（空模型 = 不显示）。
pub fn set_shape_preview(ctx: &egui::Context, model: crate::shape_preview::ShapePreviewModel) {
    with_frame(ctx, |frame| frame.shape_preview = Some(model));
}

/// 记录本帧曲线预览（空模型 = 不显示）。
pub fn set_curve_preview(ctx: &egui::Context, model: crate::curve_preview::CurvePreviewModel) {
    with_frame(ctx, |frame| frame.curve_preview = Some(model));
}

/// 记录本帧远程光标（空模型 = 不显示）。
pub fn set_remote_cursors(ctx: &egui::Context, model: crate::remote_cursors::RemoteCursorModel) {
    with_frame(ctx, |frame| frame.remote_cursors = Some(model));
}

/// 记录本帧编辑器叠加层预览（空模型 = 不显示）。
pub fn set_editor_overlay(ctx: &egui::Context, model: crate::editor_overlay::EditorOverlayModel) {
    with_frame(ctx, |frame| frame.editor_overlay = Some(model));
}

/// 记录本帧 I2M 区域框（无矩形 = 不显示）。
pub fn set_i2m_region(ctx: &egui::Context, model: crate::image_to_midi::I2mRegionModel) {
    with_frame(ctx, |frame| frame.i2m_region = Some(model));
}

/// 记录本帧曲线弯折按钮（空模型 = 不显示）。
pub fn set_bend_buttons(ctx: &egui::Context, model: crate::bend_buttons::BendButtonsModel) {
    with_frame(ctx, |frame| frame.bend_buttons = Some(model));
}

/// 记录本帧文字工具覆盖层（`None` = 不显示）。
pub fn set_text_tool(ctx: &egui::Context, model: Option<crate::text_tool::TextToolModel>) {
    with_frame(ctx, |frame| frame.text_tool = model);
}

/// 记录本帧力度面板骨架（`None` = 面板不可见）。
pub fn set_velocity_panel(
    ctx: &egui::Context,
    model: Option<crate::velocity_panel::VelocityPanelModel>,
) {
    with_frame(ctx, |frame| frame.velocity_panel = model);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 非空框选框夹具：一个 4×4 的矩形。
    fn marquee_with_one_rect() -> crate::marquee::MarqueeModel {
        crate::marquee::MarqueeModel {
            rects: vec![egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(4.0, 4.0),
            )],
            selected_note_rects: Vec::new(),
            clip: None,
        }
    }

    #[test]
    fn test_empty_models_normalize_to_none_on_whole_frame_write() {
        let ctx = egui::Context::default();
        set_chrome_frame(
            &ctx,
            ChromeFrame {
                marquee: Some(crate::marquee::MarqueeModel::default()),
                editor_buttons: Some(crate::editor_action_buttons::EditorButtonsModel::default()),
                ..ChromeFrame::default()
            },
        );

        let frame = chrome_frame(&ctx);
        // 空模型若留在载荷里，绘制侧会占位但不画像素，表现为「布局被吃掉」。
        assert!(frame.marquee.is_none(), "整帧写入应把空框选框归一为 None");
        assert!(
            frame.editor_buttons.is_none(),
            "整帧写入应把空按钮组归一为 None"
        );
    }

    #[test]
    fn test_adapter_setter_normalizes_empty_model() {
        let ctx = egui::Context::default();
        set_marquee(&ctx, crate::marquee::MarqueeModel::default());

        assert!(
            chrome_frame(&ctx).marquee.is_none(),
            "逐通道写入与整帧写入必须共用同一套归一规则"
        );
    }

    #[test]
    fn test_whole_frame_write_replaces_previous_payload() {
        let ctx = egui::Context::default();
        set_marquee(&ctx, marquee_with_one_rect());
        assert!(
            chrome_frame(&ctx).marquee.is_some(),
            "非空框选框应保留在载荷里"
        );

        set_chrome_frame(&ctx, ChromeFrame::default());
        assert!(
            chrome_frame(&ctx).marquee.is_none(),
            "整帧写入必须替换上一帧，不能残留旧模型"
        );
    }
}
