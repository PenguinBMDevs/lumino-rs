//! 音符核心模块
//!
//! 提供音符存储、历史记录、MIDI 类型、音符操作等核心功能。

pub mod arrange_selection;
pub mod automation;
pub mod batch_edit;
pub mod channels;
pub mod font_scanner;
pub mod history;
pub mod instance;
pub mod midi_types;
pub mod note;
pub mod note_store;
pub mod spatial_index;

pub use arrange_selection::{ArrangeSelection, SelectionRect, TickKeyRect};
pub use automation::curve::{MAX_BEND_SAMPLE_EVENTS, bezier_value};
pub use automation::{
    AutomationEdit, AutomationEvent, AutomationLane, AutomationTarget, SegmentShape,
};
pub use batch_edit::{BatchEditOperation, parse_batch_edit_input};
pub use channels::{ChannelMode, MIN_NOTE_TICKS, apply_channel_mode, resolve_single_channel};
pub use font_scanner::{FontInfo, get_cached_fonts, prewarm_font_cache, scan_system_fonts};
pub use history::{EditorSnapshot, History, HistoryEntry, MoveOp, OpKind, OperationEntry};
pub use instance::{
    NOTE_BORDER_PX_MASK, NOTE_TRACK_ENC_SHIFT, NOTE_VELOCITY_MASK, NOTE_VELOCITY_SHIFT,
    NoteInstance, PREVIEW_BORDER_SENTINEL, border_px, encode_border_width, note_velocity,
    pack_key_color, track_enc, unpack_key_color, with_velocity,
};
pub use midi_types::{
    BendDisplay, BendPoint, CC_CONTROLLER_NAMES, CcDisplay, CcPoint, EditMode, PITCH_BEND_CENTER,
    TempoPoint, VelocityPoint,
};
pub use note::Note;
pub use note_store::{BitSet, NoteView};
pub use spatial_index::{NoteRef, NoteSpatialIndex};
