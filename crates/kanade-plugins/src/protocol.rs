use std::path::PathBuf;

use base64::{Engine, prelude::BASE64_STANDARD};
use kanade_core::PluginBlob;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Blob {
    component: String,
    controller: String,
}

impl From<&PluginBlob> for Blob {
    fn from(b: &PluginBlob) -> Self {
        Self { component: BASE64_STANDARD.encode(&b.component), controller: BASE64_STANDARD.encode(&b.controller) }
    }
}

impl From<Blob> for PluginBlob {
    fn from(b: Blob) -> Self {
        let read = |s: &str| BASE64_STANDARD.decode(s).unwrap_or_default();
        Self { component: read(&b.component), controller: read(&b.controller) }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Ask {
    /// `class` is hexadecimal; empty takes the first one in the file.
    Open { path: PathBuf, class: String, rate: u32, offline: bool, state: Blob },
    State,
    Restore { state: Blob },
    Params,
    Set { id: u32, value: f64 },
    Show { title: String },
    Hide,
    /// Inside a window of Kanade: its handle (0 hides it), left, top, width and height there, and how far it is scrolled. Pixels.
    Place { parent: i64, area: [i32; 4], scroll: [i32; 2] },
    Quit,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub n: u32,
    #[serde(flatten)]
    pub ask: Ask,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Opened {
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub class: String,
    pub instrument: bool,
    pub latency: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamInfo {
    pub id: u32,
    pub name: String,
    /// 0 to 1.
    pub value: f64,
    /// The value as the plugin writes it, with its unit.
    pub text: String,
    pub automatable: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "say", rename_all = "snake_case")]
pub enum Say {
    Reply { n: u32, value: serde_json::Value },
    Failed { n: u32, error: String },
    /// Its settings changed, by its own window or by itself.
    Changed,
    /// The user moved this knob in the plugin's window.
    Moved { id: u32, value: f64 },
    WindowClosed,
    /// Of the interface inside Kanade's window.
    Size { width: i32, height: i32 },
    Latency { samples: u32 },
}

pub fn hex(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}
