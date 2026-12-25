use ink_error::Result;

/// JavaScript to evaluate when a runtime starts.
pub enum Script {
    /// JavaScript source, for development builds. Needs the `quickjs` feature.
    Source(String),
    /// One bundle of an app compiled to machine code and linked into this process.
    Compiled(&'static crate::Program, crate::Entry),
    /// Read the script on the JavaScript thread, keeping file IO off the caller's thread.
    Load(Box<dyn FnOnce() -> Result<Script> + Send>),
}

impl From<String> for Script {
    fn from(source: String) -> Self {
        Self::Source(source)
    }
}

impl From<&str> for Script {
    fn from(source: &str) -> Self {
        Self::Source(source.to_owned())
    }
}
