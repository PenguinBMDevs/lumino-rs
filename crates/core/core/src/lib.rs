//! Lumino 核心基础类型
//!
//! 提供基础错误类型、共享领域类型、视图状态、滚动动画和存储配置。

/// 共享自动化值类型模块
pub mod automation;
/// 核心错误类型与结果别名
pub mod error;
/// 运行时文案目录（i18n 长尾覆盖层：原文即 key，见模块文档）
pub mod i18n;
/// 图片转 MIDI 的工程级参数（DRAW-030）
pub mod i2m;
/// 文件 I/O 基础工具（原子替换等）
pub mod io;
/// 系统语言检测与界面语言偏好模块（UI-018）
pub mod locale;
/// 形状数据模型模块（Spiderweb 图形工具移植底座）
pub mod shape;
/// 平滑滚动动画模块
pub mod smooth_scroll;
/// 吸附规格（DRAW-037）
pub mod snap;
/// 应用存储配置与界面状态模块
pub mod storage;
/// 共享领域类型模块
pub mod types;
/// 视图状态模块
pub mod view_state;

pub use automation::{AutomationEdit, AutomationTarget, SegmentShape};
pub use error::{CoreError, Result};
pub use i2m::I2mSettings;
pub use locale::{LanguagePreference, detect_system_language};
pub use shape::{
    AnchorBend, AreaMap, AreaSpot, BetweenParams, BetweenRole, BetweenSet, ChopParams, ChopPiece,
    ClawMode, ClawParams, ClawPeriod, ClawTrash, ColourMode, CopyMode, CopyPathParams, CurveRef,
    CycleBy, CycleParams, DEFAULT_FONT, DrawingParams, DrawingRef, ENV_EPS, Expr, ExprError,
    FlipMode, FlipWay, FunnelParams, FunnelStart, GateRangeParams, GlueParams, JoinedParams,
    LiveShapeParams, LiveWarning, LoopCurve, MaskMode, MaskParams, MaskShow, MergeParams,
    NestedParams, NestedWay, OpStage, PATTERN_PRESETS, PathKind, PatternParams, PatternPreset,
    PatternRef, PolyStyle, PolygonParams, RangeDir, RowRestart, SUB_ROWS, ShapeAnchor, ShapeFill,
    ShapeGeometry, ShapeKind, ShapeModel, ShapeOp, ShapeRect, ShapeStyle, SpamAlign, SpamEnds,
    Speed, StopsParams, StraightenParams, StrokeRole, StrumParams, SustainParams, Sym, SymAxis,
    SymParams, TextAlign, TextLayoutMode, TextOp, TextOpV2, TextParams, TextUnit, TileBy, TileFlip,
    TileLayout, TilesParams, TumourGraphs, TumourParams, TumourShape, TumourSide, TumourWrap,
    VelocityEnv, convert_size_unit, env_at, paint_env, pattern_from_preset, pattern_preset,
    tidy_env,
};
pub use smooth_scroll::SmoothScrollAnimation;
pub use snap::{SnapError, SnapSpec, snap_text, snap_ticks, snap_ticks_in_measure};
pub use types::{AudioAction, BrushConfig, DotType, Language, NotePrecision, Tool};
pub use view_state::ViewState;
