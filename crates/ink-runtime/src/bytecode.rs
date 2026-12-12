use anyhow::{Result, anyhow};
use ink_protocol::{HostKind, Operation, ReactCommit};
use rquickjs::{Ctx, Exception, FromJs, Persistent, Value, qjs};

mod compiler;
use compiler::MAGIC;
const SCREEN: &[u8; 8] = b"INKUI\x02\0\0";

// Closed screens only construct the initial tree. Externally tagged tuples can be
// decoded in one pass without buffering the general React update protocol.
#[derive(serde::Serialize, serde::Deserialize)]
enum ScreenOp {
    Create(usize, HostKind, serde_json::Map<String, serde_json::Value>),
    Insert(usize, usize, Option<usize>),
}

impl ScreenOp {
    fn pack(op: Operation) -> Option<Self> {
        Some(match op {
            Operation::Create { id, r#type, props } => Self::Create(id, r#type, props),
            Operation::Insert { id, parent, before } => Self::Insert(id, parent, before),
            _ => return None,
        })
    }

    fn unpack(self) -> Operation {
        match self {
            Self::Create(id, r#type, props) => Operation::Create { id, r#type, props },
            Self::Insert(id, parent, before) => Operation::Insert { id, parent, before },
        }
    }
}

/// Package closed screens as data. All other scripts keep their QuickJS bytecode.
pub fn compile(source: &str, filename: &str) -> Result<Vec<u8>> {
    if filename == "app.js"
        && let Some(plan) = source.strip_prefix("/*ink-screen-v1*/__inkCommit(")
            .and_then(|body| body.strip_suffix(");globalThis.__inkReceive=()=>{};"))
        && plan.len() <= crate::MAX_MESSAGE_BYTES
        && let Ok(ReactCommit(ops)) = serde_json::from_str(plan)
        && let Some(ops) = ops.into_iter().map(ScreenOp::pack).collect::<Option<Vec<_>>>()
    {
        let mut bytes = SCREEN.to_vec();
        serde_json::to_writer(&mut bytes, &ops)?;
        if bytes.len() - SCREEN.len() <= crate::MAX_MESSAGE_BYTES {
            return Ok(bytes);
        }
    }
    compiler::compile(source, filename)
}

fn screen(script: &Script) -> Option<&[u8]> {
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

    pub fn native_commit(&self) -> Result<Option<(ink_protocol::ReactCommit, usize)>> {
        let Some(bytes) = screen(self) else { return Ok(None); };
        anyhow::ensure!(bytes.len() <= crate::MAX_MESSAGE_BYTES, "native screen is too large");
        let ops: Vec<ScreenOp> = serde_json::from_slice(bytes)?;
        Ok(Some((ReactCommit(ops.into_iter().map(ScreenOp::unpack).collect()), bytes.len())))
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
    execute(ctx, read(ctx, bytes)?)
}

pub(super) struct Decoded(Persistent<Value<'static>>);

impl Decoded {
    pub fn load(ctx: &Ctx<'_>, bytes: &[u8]) -> Result<Self> {
        let function = read(ctx, bytes)
            .map_err(|error| anyhow!("app.js: {}", rquickjs::CaughtError::from_error(ctx, error)))?;
        Ok(Self(Persistent::save(ctx, function)))
    }

    pub fn evaluate(self, ctx: &Ctx<'_>) -> Result<()> {
        execute(ctx, self.0.restore(ctx)?)
            .map_err(|error| anyhow!("app.js: {}", rquickjs::CaughtError::from_error(ctx, error)))
    }
}

fn read<'js>(ctx: &Ctx<'js>, bytes: &[u8]) -> rquickjs::Result<Value<'js>> {
    let bytes = bytes
        .strip_prefix(MAGIC.as_slice())
        .ok_or_else(|| Exception::throw_type(ctx, "not Ink bytecode for this runtime"))?;
    let raw = ctx.as_raw().as_ptr();
    // Only load trusted bytecode built with this engine: embedded shims or signed APK assets.
    let function = unsafe {
        qjs::JS_ReadObject(raw, bytes.as_ptr(), bytes.len() as _, qjs::JS_READ_OBJ_BYTECODE as i32)
    };
    if unsafe { qjs::JS_IsException(function) } {
        return Err(rquickjs::Error::Exception);
    }
    Ok(unsafe { Value::from_raw(ctx.clone(), function) })
}

fn execute<'js, T: FromJs<'js>>(ctx: &Ctx<'js>, function: Value<'js>) -> rquickjs::Result<T> {
    let raw = ctx.as_raw().as_ptr();
    // EvalFunction takes ownership. The original reference belongs to the Rust value.
    let result = unsafe { qjs::JS_EvalFunction(raw, qjs::JS_DupValue(raw, function.as_raw())) };
    if unsafe { qjs::JS_IsException(result) } {
        return Err(rquickjs::Error::Exception);
    }
    let value = unsafe { Value::from_raw(ctx.clone(), result) };
    T::from_js(ctx, value)
}
