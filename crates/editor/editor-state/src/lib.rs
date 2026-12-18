//! 编辑器状态管理模块
//!
//! 管理编辑器状态，包括画布状态、编辑数据、交互状态等。

pub mod editor_state;
pub mod editor_transform;

/// Tracy 剖析插桩（`tracy` feature，默认零开销）
mod profiling;

pub use editor_state::brush_tool;
pub use editor_state::editor_data::accessors::{event_to_note, f32_to_tick, note_to_event};
pub use editor_state::editor_data::cpu_onion_dirty::{
    CpuOnionChange, CpuOnionDirty, MAX_CPU_ONION_CHANGES,
};
pub use editor_state::shape_ops;
pub use editor_state::shape_store::{MAX_SHAPE_LOG, ShapeEntry, ShapeStore};
pub use editor_state::shape_tool;
pub use editor_state::text_tool;
pub use editor_state::{
    AnchorBend, BezierAnchor, HandleSide, LinePath, LineToolInteraction, LineToolState,
    PathSnapshot,
};
pub use editor_state::{BrushInteraction, BrushStroke, BrushToolState};
pub use editor_state::{
    CanvasState, CollabCreateSyncEntry, CollabTransformSyncEntry, DEFAULT_BPM,
    DEFAULT_PREVIEW_VELOCITY, DragState, EditState, EditorData, EditorState,
    GLUE_PROXIMITY_THRESHOLD, HitType, InteractionState, NoteDeltaEvent, PreviewSequenceNote,
    SELECTION_BOX_EDGE_THRESHOLD, SelectionHitType, SelectionSet,
};
pub use editor_state::{
    ComposedKind, ComposedPart, DrawnShape, DrawnShapeSource, PendingComposed, PendingShapeRef,
    PendingSource, ShapeDrag, ShapeMarquee, ShapeMove, ShapeNote, ShapeSelectState,
};
pub use editor_state::{
    I2mInteraction, ImageToMidiMode, ImageToMidiPreview, ImageToMidiState, PreviewNote, RegionRect,
};
pub use editor_state::{
    ShapeInstance, ShapeKind, ShapePreview, ShapeSpec, ShapeToolInteraction, ShapeToolState,
};
pub use editor_transform::EditorTransform;
