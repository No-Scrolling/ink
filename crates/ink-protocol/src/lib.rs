use std::{collections::HashMap, sync::Arc};

pub use smol_str::SmolStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

// A worker query shares immutable records and the collection's key index
// with the scene. Filtered results map source positions to display positions.
pub struct CollectionRows {
    pub key: String,
    pub rows: Vec<Arc<Json>>,
    pub positions: Arc<HashMap<String, usize>>,
    pub ranks: Option<Vec<u32>>,
}

impl CollectionRows {
    pub fn position(&self, key: &str) -> Option<usize> {
        let index = *self.positions.get(key)?;
        match &self.ranks {
            None => Some(index),
            Some(ranks) => (ranks[index] != u32::MAX).then_some(ranks[index] as usize),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(transparent)]
pub struct ReactCommit(pub Vec<Operation>);

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Operation {
    #[serde(skip_deserializing)]
    CollectionRows {
        id: usize,
        #[serde(skip)]
        rows: Arc<CollectionRows>,
    },
    Create {
        id: usize,
        r#type: HostKind,
        props: Map<String, Json>,
    },
    Update {
        id: usize,
        props: Map<String, Json>,
    },
    CanvasPath {
        id: usize,
        #[serde(default)]
        create: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        points: Option<Arc<[[f32; 2]]>>,
        // An omitted style property retains its value. Resets send the default explicitly.
        props: Map<String, Json>,
    },
    Insert {
        id: usize,
        parent: usize,
        before: Option<usize>,
    },
    Remove {
        id: usize,
        parent: usize,
    },
    Text {
        ids: Vec<usize>,
        values: Vec<SmolStr>,
    },
    Hidden {
        id: usize,
        value: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum HostKind {
    #[default]
    #[serde(skip)]
    Root,
    #[serde(rename = "#text")]
    RawText,
    NativeList,
    PlayingScreen,
    List,
    Navigator,
    Tab,
    Tabs,
    Confirmation,
    Screen,
    ScreenState,
    ScreenOverlay,
    Stack,
    Canvas,
    CanvasRectangle,
    CanvasPath,
    CanvasText,
    CanvasIcon,
    Text,
    TextInput,
    Barcode,
    CameraPreview,
    MapView,
    VideoView,
    MediaPickerScreen,
    MediaGridRow,
    MediaCell,
    Image,
    Icon,
    Toggle,
    Button,
    Field,
    Row,
    RowContent,
    Avatar,
    RowTitle,
    Message,
    MessageContent,
    MessageQuote,
    LinkPreview,
    ConversationComposer,
    PlayingLayout,
    PlayingTransport,
    Pressable,
    PlayingProgress,
    PlayingLabel,
    PitchIndicator,
    CaptureReadout,
}
