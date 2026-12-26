use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const MANIFEST_NAME: &str = "ink-capabilities-v1.json";
const MANIFEST_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    Audio,
    AudioCapture,
    AudioDetached,
    AudioMicrophone,
    AudioPlayback,
    AudioRecording,
    Auth,
    Background,
    BarcodeGenerate,
    CameraPermission,
    Clipboard,
    CodeScanner,
    Connections,
    ConnectionsForeground,
    Connectivity,
    Contacts,
    Crypto,
    DeviceVolume,
    Downloads,
    External,
    FileImages,
    Files,
    Image,
    Intl,
    IntlDates,
    IntlNumbers,
    LightSdk,
    LightSdkPush,
    LightSdkRingtone,
    LightSdkToolManager,
    Location,
    LocationTracking,
    Maps,
    MediaImages,
    MediaLibrary,
    MediaLibraryManage,
    MediaLocation,
    MediaVideos,
    MicrophonePermission,
    Network,
    NetworkCleartext,
    Nfc,
    NotificationPermission,
    Notifications,
    NotificationsAlerts,
    NotificationsExact,
    NotificationsSchedule,
    Overlays,
    OverlaysAccessibilityService,
    OverlaysApplication,
    PhotoCapture,
    SecureStore,
    Store,
    TextInput,
    UiCanvas,
    UiLists,
    UiMessages,
    UiPlaying,
    Vibration,
    Video,
    WebSockets,
}

impl Capability {
    pub fn name(self) -> &'static str {
        let value = serde_json::to_value(self).expect("capability name");
        catalogue()
            .as_object()
            .expect("capability catalogue")
            .get_key_value(value.as_str().expect("capability name"))
            .expect("capability exists in catalogue")
            .0
    }

    pub fn native_cost(self) -> &'static str {
        catalogue()[self.name()]["cost"]
            .as_str()
            .expect("catalogue cost")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    set: BTreeSet<Capability>,
    /// The groups of `elements.json` which the program cannot name, and behind a dot the properties no element can have.
    without: Vec<String>,
    /// The barcode formats the program can draw and scan, or `None` for all of them.
    drawn_formats: Option<BTreeSet<String>>,
    scanned_formats: Option<BTreeSet<String>>,
}

impl Capabilities {
    pub(crate) fn insert(&mut self, capability: Capability) {
        self.set.insert(capability);
    }

    pub(crate) fn resolve_dependencies(&mut self) -> Result<()> {
        loop {
            let before = self.set.len();
            for capability in self.iter().collect::<Vec<_>>() {
                for dependency in catalogue()[capability.name()]["dependencies"]
                    .as_array()
                    .context("missing capability dependencies")?
                {
                    self.insert(serde_json::from_value(dependency.clone())?);
                }
            }
            if self.set.len() == before {
                return Ok(());
            }
        }
    }

    /// Each permission the app asks for, and which of these capabilities bring it, themselves or through another.
    pub(crate) fn permissions(&self) -> Result<BTreeMap<String, Vec<Capability>>> {
        let mut permissions = BTreeMap::<String, Vec<Capability>>::new();
        for capability in self.iter() {
            let mut needed = Self::default();
            needed.insert(capability);
            needed.resolve_dependencies()?;
            let names: BTreeSet<String> = needed
                .iter()
                .map(|each| serde_json::from_value::<Vec<String>>(catalogue()[each.name()]["permissions"].clone()))
                .collect::<serde_json::Result<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect();
            for name in names {
                permissions.entry(name).or_default().push(capability);
            }
        }
        Ok(permissions)
    }

    pub(crate) fn leave_out(&mut self, used: &[String]) -> Result<()> {
        let groups: BTreeMap<String, serde::de::IgnoredAny> = serde_json::from_str(include_str!("elements.json"))?;
        let props: Vec<String> = serde_json::from_str(include_str!("../../ink-protocol/src/props.json"))?;
        let props = props.iter().map(|name| format!(".{name}"));
        self.without = groups.into_keys().chain(props).filter(|name| !used.contains(name)).collect();
        Ok(())
    }

    pub(crate) fn formats(&mut self, drawn: Option<Vec<String>>, scanned: Option<Vec<String>>) {
        self.drawn_formats = drawn.map(|names| names.into_iter().collect());
        self.scanned_formats = scanned.map(|names| names.into_iter().collect());
    }

    pub fn iter(&self) -> impl Iterator<Item = Capability> + '_ {
        self.set.iter().copied()
    }

    pub(crate) fn encode(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(&Manifest {
            version: MANIFEST_VERSION,
            capabilities: self.iter().collect(),
            without: &self.without,
            drawn_formats: self.drawn_formats.as_ref(),
            scanned_formats: self.scanned_formats.as_ref(),
        })
        .context("could not encode Ink capabilities")
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest<'a> {
    version: u32,
    capabilities: Vec<Capability>,
    without: &'a [String],
    drawn_formats: Option<&'a BTreeSet<String>>,
    scanned_formats: Option<&'a BTreeSet<String>>,
}

fn catalogue() -> &'static serde_json::Value {
    static VALUE: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    &VALUE.get_or_init(|| {
        serde_json::from_str(include_str!("../capabilities-v1.json"))
            .expect("valid capability catalogue")
    })["capabilities"]
}
