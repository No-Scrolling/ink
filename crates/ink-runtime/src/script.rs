use ink_error::{Result, error};

include!("magic.rs");

/// JavaScript to evaluate when a runtime starts.
pub enum Script {
    /// JavaScript source for development and host runtimes. Android releases reject it.
    /// Needs the `quickjs` feature.
    Source(String),
    /// Output of `compile`, produced by the same QuickJS build as this runtime.
    /// Needs the `quickjs` feature.
    Bytecode(Vec<u8>),
    /// One bundle of an app compiled to machine code and linked into this process.
    Compiled(&'static crate::Program, crate::Entry),
    /// Read the script on the JavaScript thread, keeping file IO off the caller's thread.
    Load(Box<dyn FnOnce() -> Result<Script> + Send>),
}

impl Script {
    /// Interpret a bundle file: Ink bytecode when it carries the bytecode header, otherwise UTF-8 source.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        if bytes.starts_with(MAGIC) {
            return Ok(Self::Bytecode(bytes));
        }
        Ok(Self::Source(
            String::from_utf8(bytes).map_err(|_| error!("JavaScript bundle is not UTF-8"))?,
        ))
    }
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
