//! 右键菜单色板：从当前主题色板派生（暗色亮色自适应）。
//!
//! 此前模板全套硬编码深色（面板 15,15,20、近白字、白色叠底），放到
//! 浅色主题下就是一整块黑底白字浮在浅色界面上，与主题风格完全脱节。
//! 现在唯一取色口径是 [`crate::theme::Palette`]：
//! - 面板底 = `card_bg`（与标题栏菜单浮层同一先例），边框 = `border`
//!   （深色下 `card_bg` 与卷帘底同色，边框是面板与画布的唯一分界）；
//! - 正文 / 图标 = `text`（暗主题亮字、亮主题深字，黑白自动翻转），
//!   置灰文字 = `text_dim`，置灰图标在其基础上再向面板底混合一级；
//! - hover / 按下 / 滚动条 = 文字色低 alpha 预乘叠加（12% / 22%）：
//!   暗底上呈亮色叠加、亮底上呈深色叠加，两边都可见；
//! - 选中行填充 = `accent_strong`，其上的文字走
//!   [`crate::theme::contrast_text`]（按填充亮度取深字或白字）；
//! - 焦点环 = `accent`，分隔线 = `border`，提示框底 = `toolbar_bg`
//!   （弱底），提示文字 = `text_on_weak`（弱底专用正文色）。

use egui::Color32;

use crate::theme::{Palette, contrast_text};

/// 文字色以 `alpha` 预乘叠加（egui 颜色即预乘存储，分量须同比缩放）。
fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    let scale = f32::from(alpha) / 255.0;
    let scaled = |channel: u8| (f32::from(channel) * scale).round() as u8;
    Color32::from_rgba_premultiplied(
        scaled(color.r()),
        scaled(color.g()),
        scaled(color.b()),
        alpha,
    )
}

/// 两色按 `t`（0 = `a`，1 = `b`）线性混合（不透明色，输出不透明）。
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let channel = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(
        channel(a.r(), b.r()),
        channel(a.g(), b.g()),
        channel(a.b(), b.b()),
    )
}

/// 一帧菜单绘制的全部颜色（每帧从当前主题色板派生，主题切换即时生效）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MenuPalette {
    /// 面板底色（`card_bg`）。
    pub panel_bg: Color32,
    /// 面板边框（`border`，1px 内描）。
    pub border: Color32,
    /// 正文 / 启用图标色（`text`）。
    pub text: Color32,
    /// 置灰文字色（`text_dim`）。
    pub text_disabled: Color32,
    /// 置灰图标色（`text_dim` 向面板底再混 35%，比置灰文字再弱一级）。
    pub icon_disabled: Color32,
    /// 组间分隔线色（`border`）。
    pub separator: Color32,
    /// 行悬停底色（`text` 12% 预乘叠加）。
    pub row_hover: Color32,
    /// 行按下底色（`text` 22% 预乘叠加）。
    pub row_pressed: Color32,
    /// 选中行填充色（`accent_strong`）。
    pub selected_fill: Color32,
    /// 选中行上的文字/图标色（按填充亮度经 `contrast_text` 取深/白）。
    pub selected_text: Color32,
    /// 键盘聚焦环色（`accent`）。
    pub focus_ring: Color32,
    /// 滚动条轨道色（`text` 8% 预乘叠加）。
    pub scroll_track: Color32,
    /// 滚动条滑块色（`text` 26% 预乘叠加）。
    pub scroll_thumb: Color32,
    /// 置灰说明提示框底色（`toolbar_bg`，245 alpha）。
    pub tooltip_fill: Color32,
    /// 提示框文字色（`text_on_weak`，弱底专用正文）。
    pub tooltip_text: Color32,
}

impl MenuPalette {
    /// 当前生效主题色板派生的菜单色板。
    pub fn current() -> Self {
        Self::from_theme(&crate::theme::palette())
    }

    /// 纯派生（测试用：任意色板直接验算，不触碰线程局部状态）。
    pub fn from_theme(theme: &Palette) -> Self {
        Self {
            panel_bg: theme.card_bg,
            border: theme.border,
            text: theme.text,
            text_disabled: theme.text_dim,
            icon_disabled: mix(theme.text_dim, theme.card_bg, 0.35),
            separator: theme.border,
            row_hover: with_alpha(theme.text, 31),
            row_pressed: with_alpha(theme.text, 56),
            selected_fill: theme.accent_strong,
            selected_text: contrast_text(theme.accent_strong),
            focus_ring: theme.accent,
            scroll_track: with_alpha(theme.text, 20),
            scroll_thumb: with_alpha(theme.text, 66),
            tooltip_fill: with_alpha(theme.toolbar_bg, 245),
            tooltip_text: theme.text_on_weak,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MenuPalette;
    use crate::theme::{Palette, contrast_text};
    use egui::Color32;

    fn luminance(color: Color32) -> f32 {
        (0.2126 * f32::from(color.r())
            + 0.7152 * f32::from(color.g())
            + 0.0722 * f32::from(color.b()))
            / 255.0
    }

    /// 浅色主题（`Theme::Light` 精确值派生）：菜单底必须浅、正文必须深，
    /// 且 hover 是深色低 alpha 叠加（不是旧实现写死的白色叠加）。
    #[test]
    fn menu_palette_follows_light_theme_dark_text_on_light_panel() {
        let light = Palette {
            is_dark: false,
            card_bg: Color32::from_rgb(0xF5, 0xF5, 0xF5),
            toolbar_bg: Color32::from_rgb(0xDE, 0xDE, 0xDE),
            border: Color32::from_rgb(0xCE, 0xCE, 0xCE),
            text: Color32::BLACK,
            text_dim: Color32::from_rgb(0x6B, 0x6B, 0x6B),
            text_on_weak: Color32::BLACK,
            accent: Color32::from_rgb(0x58, 0x65, 0xF2),
            accent_strong: Color32::from_rgb(0x6B, 0x75, 0xFF),
            ..Palette::TOKYO_NIGHT_STORM
        };
        let menu = MenuPalette::from_theme(&light);
        assert_eq!(menu.panel_bg, light.card_bg, "面板底跟随主题卡片底");
        assert_eq!(menu.text, Color32::BLACK, "亮主题正文必须转深字");
        assert!(
            luminance(menu.panel_bg) > 0.9 && luminance(menu.text) < 0.1,
            "浅底深字对比必须成立: panel={:?} text={:?}",
            menu.panel_bg,
            menu.text
        );
        assert_eq!(menu.row_hover.a(), 31, "hover 保持 12% 叠加档");
        assert_eq!(menu.row_hover.r(), 0, "黑文字的 12% 预乘叠加应为深色");
        assert_eq!(menu.tooltip_text, Color32::BLACK);
        assert_eq!(menu.tooltip_fill.a(), 245);
    }

    /// 深色主题（Tokyo Night Storm 基线）：菜单底 = 卡片底、正文为亮色，
    /// hover 叠加呈亮色——与旧深色外观大体一致，但底色换成主题色值。
    #[test]
    fn menu_palette_follows_dark_theme_light_text_on_dark_panel() {
        let menu = MenuPalette::from_theme(&Palette::TOKYO_NIGHT_STORM);
        assert_eq!(
            menu.panel_bg,
            Color32::from_rgb(0x24, 0x28, 0x3B),
            "深色菜单底 = 主题 card_bg，不再是硬编码 15,15,20"
        );
        assert_eq!(menu.text, Color32::from_rgb(0xB6, 0xC4, 0xFA));
        assert!(
            luminance(menu.text) > 0.6 && luminance(menu.panel_bg) < 0.2,
            "深底亮字对比必须成立"
        );
        assert_eq!(menu.row_hover.a(), 31);
        assert!(
            menu.row_hover.r() > 0,
            "亮文字的 12% 预乘叠加应为可见的亮色，实际 {:?}",
            menu.row_hover
        );
        assert_eq!(menu.focus_ring, Palette::TOKYO_NIGHT_STORM.accent);
        assert_eq!(menu.separator, Palette::TOKYO_NIGHT_STORM.border);
    }

    /// 选中行：填充跟随强调色强态，其上的文字按填充亮度黑白翻转，
    /// 不能沿用正文色（亮强调色上配亮字会糊成一片）。
    #[test]
    fn selected_text_flips_with_accent_fill_luminance() {
        let light_fill = Palette {
            accent_strong: Color32::from_rgb(0xF7, 0x76, 0x8E),
            ..Palette::TOKYO_NIGHT_STORM
        };
        let on_light = MenuPalette::from_theme(&light_fill);
        assert_eq!(on_light.selected_fill, light_fill.accent_strong);
        assert_eq!(
            on_light.selected_text,
            contrast_text(light_fill.accent_strong),
            "选中文字必须与填充同口径取对比色"
        );
        assert_eq!(
            on_light.selected_text,
            Color32::from_rgb(0x12, 0x1A, 0x2A),
            "亮填充（TNS danger 粉）上必须用深字"
        );

        let dark_fill = MenuPalette::from_theme(&Palette::TOKYO_NIGHT_STORM);
        assert_eq!(
            dark_fill.selected_text,
            Color32::WHITE,
            "暗填充（TNS accent_strong 青）上必须用白字"
        );
    }
}
