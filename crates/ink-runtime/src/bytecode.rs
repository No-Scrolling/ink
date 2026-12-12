use anyhow::{Result, anyhow};
use rquickjs::{Ctx, Exception, FromJs, Value, qjs};

mod compiler;
use compiler::MAGIC;
const SCREEN: &[u8; 8] = b"INKUI\x01\0\0";

/// Package closed screens as data. All other scripts keep their QuickJS bytecode.
pub fn compile(source: &str, filename: &str) -> Result<Vec<u8>> {
    if filename == "app.js"
        && let Some(plan) = source.strip_prefix("/*ink-screen-v1*/__inkCommit(")
            .and_then(|body| body.strip_suffix(");globalThis.__inkReceive=()=>{};"))
        && plan.len() <= crate::MAX_MESSAGE_BYTES
        && serde_json::from_str::<ink_protocol::ReactCommit>(plan).is_ok()
    {
        return Ok([SCREEN.as_slice(), plan.as_bytes()].concat());
    }
    compiler::compile(source, filename)
}

pub(crate) fn screen(script: &Script) -> Option<&[u8]> {
    match script {
        Script::Bytecode(bytes) => bytes.strip_prefix(SCREEN),
        Script::SharedBytecode(bytes) => bytes.strip_prefix(SCREEN),
        _ => None,
    }
}

/// JavaScript to evaluate when a runtime starts.
pub enum Script {
    /// JavaScript source for development and host runtimes. Android releases reject it.
    Source(String),
    /// Output of [`compile`], produced by the same Ink build as this runtime.
    Bytecode(Vec<u8>),
    /// Immutable code shared by isolated runtimes. Each runtime still owns its globals.
    SharedBytecode(std::sync::Arc<[u8]>),
    /// Read the script on the JavaScript thread, keeping file IO off the caller's thread.
    Load(Box<dyn FnOnce() -> Result<Script> + Send>),
}

impl Script {
    pub fn is_native_screen(&self) -> bool {
        screen(self).is_some()
    }

    /// Interpret a bundle file: Ink bytecode when it carries the bytecode header, otherwise UTF-8 source.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        if bytes.starts_with(MAGIC) || bytes.starts_with(SCREEN) {
            return Ok(Self::Bytecode(bytes));
        }
        Ok(Self::Source(
            String::from_utf8(bytes).map_err(|_| anyhow!("JavaScript bundle is not UTF-8"))?,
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

pub(crate) fn evaluate(ctx: &Ctx<'_>, script: Script, filename: &str) -> Result<()> {
    match script {
        Script::Source(source) => {
            anyhow::ensure!(
                !cfg!(all(target_os = "android", not(debug_assertions))),
                "{filename}: Android release runtimes require precompiled Ink bytecode; JavaScript source evaluation is unavailable"
            );
            ctx.eval_with_options::<(), _>(source, {
                let mut options = rquickjs::context::EvalOptions::default();
                options.filename = Some(filename.into());
                options
            })
            .map_err(|error| anyhow!("{}", rquickjs::CaughtError::from_error(ctx, error)))
        }
        Script::Bytecode(bytes) => run_bytecode(ctx, &bytes, filename),
        Script::SharedBytecode(bytes) => run_bytecode(ctx, &bytes, filename),
        Script::Load(load) => evaluate(ctx, load()?, filename),
    }
}

fn run_bytecode(ctx: &Ctx<'_>, bytes: &[u8], filename: &str) -> Result<()> {
    evaluate_bytecode::<()>(ctx, bytes).map_err(|error| {
        anyhow!("{filename}: {}", rquickjs::CaughtError::from_error(ctx, error))
    })
}

pub(crate) fn evaluate_bytecode<'js, T: FromJs<'js>>(
    ctx: &Ctx<'js>,
    bytes: &[u8],
) -> rquickjs::Result<T> {
    let bytes = bytes
        .strip_prefix(MAGIC.as_slice())
        .ok_or_else(|| Exception::throw_type(ctx, "not Ink bytecode for this runtime"))?;
    let raw = ctx.as_raw().as_ptr();
    // Only load trusted bytecode built with this engine: embedded shims or signed APK assets.
    let result = unsafe {
        let function = qjs::JS_ReadObject(
            raw,
            bytes.as_ptr(),
            bytes.len() as _,
            qjs::JS_READ_OBJ_BYTECODE as i32,
        );
        if qjs::JS_IsException(function) {
            function
        } else {
            qjs::JS_EvalFunction(raw, function)
        }
    };
    if unsafe { qjs::JS_IsException(result) } {
        return Err(rquickjs::Error::Exception);
    }
    let value = unsafe { Value::from_raw(ctx.clone(), result) };
    T::from_js(ctx, value)
}
