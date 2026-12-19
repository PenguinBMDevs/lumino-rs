//! H-D1a 测试支撑：Root 构造与最小 MIDI API 假实现。

use crate::root::Root;
use lumino_core::storage::config::UiConfig;
use lumino_midi_io::{
    Api, Error, InputConnection, InputInfo, MidiInputCallback, OutputInfo, PlaybackOutput,
};

/// 辅助函数：创建带默认配置的 Root
pub fn create_root() -> Root {
    Root::new(&UiConfig::default())
}

/// 最小 Fake API：`inputs()` 返回固定 2 个设备，供验证显式请求与注入路径。
pub struct FakeApi;

impl Api for FakeApi {
    fn version(&self) -> Option<String> {
        Some("fake".to_string())
    }

    fn inputs(&self) -> Result<Vec<InputInfo>, Error> {
        Ok(vec![
            InputInfo {
                id: 7,
                name: "loopMIDI Port".to_string(),
            },
            InputInfo {
                id: 9,
                name: "Fake Keyboard".to_string(),
            },
        ])
    }

    fn outputs(&self) -> Result<Vec<OutputInfo>, Error> {
        Ok(Vec::new())
    }

    fn open_output(&self, _id: u32) -> Result<Box<dyn PlaybackOutput>, Error> {
        Err(Error::OpenOutputFailed("FakeApi 不支持输出".to_string()))
    }

    fn open_input(
        &self,
        _id: u32,
        _callback: MidiInputCallback,
    ) -> Result<Box<dyn InputConnection>, Error> {
        Err(Error::OpenInputFailed("FakeApi 不支持输入".to_string()))
    }
}
