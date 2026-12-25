use std::sync::Arc;

mod binary;
pub mod hash_map;
pub mod json;
mod props;
mod small_map;
mod value;
pub use binary::{DecodeError, Decoder, decode, encode};
pub use props::{Prop, Props};
pub use small_map::{SmallMap, SmallSet};
pub use smol_str::SmolStr;
pub use value::{MAX_DEPTH, Map, Value};

pub struct ReactCommit(pub Vec<Operation>);

pub enum Operation {
    Create {
        id: usize,
        r#type: HostKind,
        props: Props,
    },
    Update {
        id: usize,
        props: Props,
    },
    CanvasPath {
        id: usize,
        create: bool,
        points: Option<Arc<[[f32; 2]]>>,
        // An omitted style property retains its value. Resets send the default explicitly.
        props: Props,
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

/// A canvas path's coordinates.
pub type Points = Arc<[[f32; 2]]>;

impl ReactCommit {
    /// Read a whole commit from one value, its canvas points being numbers in x, y pairs.
    pub fn from_value(value: Value) -> Result<Self, &'static str> {
        let Value::Array(operations) = value else { return Err("invalid React commit") };
        let operations = operations.into_iter().map(|operation| {
            let Value::Object(mut fields) = operation else { return Err("invalid React operation") };
            let points = match fields.remove("points") {
                Some(Value::Array(numbers)) if numbers.len() % 2 == 0 => {
                    let number = |value: &Value| value.as_f64().map(|number| number as f32)
                        .filter(|number| number.is_finite())
                        .ok_or("CanvasPath points must be finite numbers");
                    Some(numbers.chunks_exact(2).map(|pair| Ok([number(&pair[0])?, number(&pair[1])?]))
                        .collect::<Result<Points, &'static str>>()?)
                }
                Some(Value::Null) | None => None,
                _ => return Err("CanvasPath points must be x, y pairs"),
            };
            Operation::from_fields(fields, points)
        });
        operations.collect::<Result<_, _>>().map(Self)
    }
}

impl Operation {
    /// Read an operation as React writes it. A canvas path's points travel apart from its fields.
    pub fn from_fields(mut fields: Map, points: Option<Points>) -> Result<Self, &'static str> {
        let id = |value: Option<&Value>| {
            value
                .and_then(Value::as_f64)
                .filter(|number| number.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(number))
                .and_then(|number| usize::try_from(number as u64).ok())
                .ok_or("invalid React identifier")
        };
        let props = |fields: &mut Map| match fields.remove("props") {
            Some(Value::Object(props)) => Ok(props.into()),
            _ => Err("invalid React properties"),
        };
        let target = || id(fields.get("id"));
        Ok(match fields.get("op").and_then(Value::as_str) {
            Some("create") => Self::Create {
                id: target()?,
                r#type: fields.get("type").and_then(Value::as_str).and_then(HostKind::from_name)
                    .ok_or("unknown React component")?,
                props: props(&mut fields)?,
            },
            Some("update") => Self::Update { id: target()?, props: props(&mut fields)? },
            Some("canvaspath") => {
                let (id, create) = (target()?, fields.get("create").and_then(Value::as_bool).unwrap_or(false));
                if create && points.is_none() {
                    return Err("CanvasPath requires points");
                }
                Self::CanvasPath { id, create, points, props: props(&mut fields)? }
            }
            Some("insert") => Self::Insert {
                id: target()?,
                parent: id(fields.get("parent"))?,
                before: fields.get("before").filter(|before| !before.is_null()).map(|before| id(Some(before))).transpose()?,
            },
            Some("remove") => Self::Remove { id: target()?, parent: id(fields.get("parent"))? },
            Some("hidden") => Self::Hidden {
                id: target()?,
                value: fields.get("value").and_then(Value::as_bool).ok_or("invalid React visibility")?,
            },
            Some("text") => {
                let changes = match fields.remove("changes") {
                    Some(Value::Array(changes)) => changes,
                    _ => Vec::new(),
                };
                if changes.len() % 2 != 0 {
                    return Err("invalid text batch length");
                }
                let mut ids = Vec::with_capacity(changes.len() / 2);
                let mut values = Vec::with_capacity(changes.len() / 2);
                for pair in changes.chunks_exact(2) {
                    ids.push(id(Some(&pair[0]))?);
                    let Value::String(text) = &pair[1] else { return Err("invalid React text") };
                    values.push(text.clone());
                }
                Self::Text { ids, values }
            }
            _ => return Err("unknown React operation"),
        })
    }
}

/// `Root` is the tree's own node, which no app creates.
macro_rules! host_kinds {
    ($($kind:ident = $name:literal,)*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum HostKind {
            #[default]
            Root,
            $($kind,)*
        }

        impl HostKind {
            pub fn from_name(name: &str) -> Option<Self> {
                // A table search is a fifth of the size of a match on every name.
                [$(($name, Self::$kind),)*]
                    .iter()
                    .find(|(known, _)| *known == name)
                    .map(|&(_, kind)| kind)
            }
        }
    };
}

host_kinds! {
    RawText = "#text",
    NativeList = "NativeList",
    PlayingScreen = "PlayingScreen",
    List = "List",
    Navigator = "Navigator",
    Tab = "Tab",
    Tabs = "Tabs",
    Confirmation = "Confirmation",
    Screen = "Screen",
    ScreenState = "ScreenState",
    ScreenOverlay = "ScreenOverlay",
    Stack = "Stack",
    Canvas = "Canvas",
    CanvasRectangle = "CanvasRectangle",
    CanvasPath = "CanvasPath",
    CanvasText = "CanvasText",
    CanvasIcon = "CanvasIcon",
    Text = "Text",
    TextInput = "TextInput",
    Barcode = "Barcode",
    CameraPreview = "CameraPreview",
    MapView = "MapView",
    VideoView = "VideoView",
    MediaPickerScreen = "MediaPickerScreen",
    MediaGridRow = "MediaGridRow",
    MediaCell = "MediaCell",
    Image = "Image",
    Icon = "Icon",
    Toggle = "Toggle",
    Button = "Button",
    Field = "Field",
    Row = "Row",
    RowContent = "RowContent",
    Avatar = "Avatar",
    RowTitle = "RowTitle",
    Message = "Message",
    MessageContent = "MessageContent",
    MessageQuote = "MessageQuote",
    LinkPreview = "LinkPreview",
    ConversationComposer = "ConversationComposer",
    PlayingLayout = "PlayingLayout",
    PlayingTransport = "PlayingTransport",
    Pressable = "Pressable",
    PlayingProgress = "PlayingProgress",
    PlayingLabel = "PlayingLabel",
    PitchIndicator = "PitchIndicator",
    CaptureReadout = "CaptureReadout",
}
