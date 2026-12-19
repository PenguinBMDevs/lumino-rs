//! `MidiScanRequests` 纯数据行为。

use crate::root::MidiScanRequests;

#[test]
fn merge_is_logical_or() {
    let a = MidiScanRequests {
        winmm_outputs: true,
        inputs: false,
    };
    let b = MidiScanRequests {
        winmm_outputs: false,
        inputs: true,
    };
    assert_eq!(
        a.merge(b),
        MidiScanRequests {
            winmm_outputs: true,
            inputs: true
        }
    );
    assert_eq!(MidiScanRequests::default().merge(b), b);
}

#[test]
fn empty_only_when_both_flags_clear() {
    assert!(MidiScanRequests::default().is_empty());
    assert!(
        !MidiScanRequests {
            winmm_outputs: false,
            inputs: true
        }
        .is_empty()
    );
    assert!(
        !MidiScanRequests {
            winmm_outputs: true,
            inputs: false
        }
        .is_empty()
    );
}
