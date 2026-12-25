//! Runs JavaScript source in development builds.
mod array;
mod collation;
mod commit;
mod data_views;
mod encoding;

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use ink_error::{Error, Result, error};
use rquickjs::IntoJs;
#[cfg(feature = "network")]
use rquickjs::function::Opt;
use rquickjs::{Context, Ctx, Exception, FromJs, Function, Persistent, Runtime, TypedArray, Value, context::EvalOptions};

use crate::{Engine, Script, WebLoader, bridge::{Bridge, Thrown}, host::NativeResult};

pub(crate) struct QuickJs {
    // Fields drop in this order: saved values and the context must go before the runtime.
    /// Promises that were rejected with nothing to handle that, and the reasons.
    rejections: Rc<RefCell<HashMap<Persistent<Value<'static>>, Persistent<Value<'static>>>>>,
    context: Context,
    runtime: Runtime,
}

impl QuickJs {
    pub(crate) fn start(
        script: Script,
        bridge: Rc<Bridge>,
        stopped: Arc<AtomicBool>,
        load_web: Option<WebLoader>,
    ) -> Result<Self> {
        let runtime = Runtime::new().map_err(Error::caused_by)?;
        runtime.set_memory_limit(64 * 1024 * 1024);
        runtime.set_max_stack_size(if cfg!(target_os = "android") { 512 * 1024 } else { 1024 * 1024 });
        runtime.set_interrupt_handler(Some(Box::new(move || stopped.load(Ordering::Acquire))));
        let context = Context::full(&runtime).map_err(Error::caused_by)?;
        let rejections = Rc::new(RefCell::new(
            HashMap::<Persistent<Value<'static>>, Persistent<Value<'static>>>::new(),
        ));
        let pending = Rc::downgrade(&rejections);
        runtime.set_host_promise_rejection_tracker(Some(Box::new(
            move |ctx, promise, reason, handled| {
                if let Some(pending) = pending.upgrade() {
                    let promise = Persistent::save(&ctx, promise);
                    if handled {
                        pending.borrow_mut().remove(&promise);
                    } else {
                        pending.borrow_mut().insert(promise, Persistent::save(&ctx, reason));
                    }
                }
            },
        )));
        let engine = Self { rejections, context, runtime };
        engine.call(|ctx| install(ctx, bridge))?;
        if let Some(load_web) = load_web {
            engine.context.with(|ctx| -> rquickjs::Result<()> {
                ctx.globals().set(
                    "__inkLoadWeb",
                    Function::new(ctx.clone(), move |ctx: Ctx<'_>| {
                        load_web()
                            .and_then(|source| run(&ctx, source, "ink-web.js"))
                            .map_err(|error| Exception::throw_message(&ctx, &error.to_string()))
                    })?,
                )
            }).map_err(Error::caused_by)?;
        }
        engine.context.with(|ctx| run(&ctx, script, "app.js"))?;
        Ok(engine)
    }

    fn call(&self, run: impl FnOnce(&Ctx<'_>) -> rquickjs::Result<()>) -> Result<()> {
        self.context.with(|ctx| {
            run(&ctx).map_err(|error| caught(&ctx, error))
        })
    }
}

fn run(ctx: &Ctx<'_>, script: Script, filename: &str) -> Result<()> {
    match script {
        Script::Source(source) => evaluate(ctx, source, filename)
            .map_err(|error| caught(ctx, error)),
        Script::Compiled(..) => Err(error!("{filename}: QuickJS cannot load a compiled program")),
        Script::Load(load) => run(ctx, load()?, filename),
    }
}

/// What an error of a call says: that of the program, if the program threw one.
fn caught(ctx: &Ctx<'_>, error: rquickjs::Error) -> Error {
    if matches!(error, rquickjs::Error::Exception) { describe(ctx, ctx.catch(), false) } else { Error::caused_by(error) }
}

/// Says what nothing caught, as `host.js` does.
fn describe<'js>(ctx: &Ctx<'js>, value: Value<'js>, rejection: bool) -> Error {
    let described = ctx
        .globals()
        .get("__inkDescribe")
        .and_then(|describe: Function<'js>| describe.call::<_, String>((value.clone(), rejection)));
    // A value whose own code fails, or the engine has no memory left.
    described.map_or_else(
        |_| {
            ctx.catch();
            value.as_exception().map_or_else(|| error!("{value:?}"), |exception| error!("{exception}"))
        },
        Error::new,
    )
}

/// The value of a script which stack traces call `filename`.
fn evaluate<'js, T: FromJs<'js>>(ctx: &Ctx<'js>, source: impl Into<Vec<u8>>, filename: &str) -> rquickjs::Result<T> {
    let mut options = EvalOptions::default();
    options.filename = Some(filename.into());
    ctx.eval_with_options(source, options)
}

impl Engine for QuickJs {
    fn run_jobs(&mut self, limit: u32, stopped: &AtomicBool) -> Result<bool> {
        for _ in 0..limit {
            if stopped.load(Ordering::Acquire) {
                return Ok(true);
            }
            match self.runtime.execute_pending_job() {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    return Err(error.0.with(|ctx| caught(&ctx, rquickjs::Error::Exception)));
                }
            }
        }
        let pending = self.runtime.is_job_pending();
        if !pending && let Some(reason) = self.rejections.borrow().values().next().cloned() {
            return Err(self.context.with(|ctx| match reason.restore(&ctx) {
                Ok(reason) => describe(&ctx, reason, true),
                Err(error) => Error::caused_by(error),
            }));
        }
        Ok(pending)
    }

    fn receive(&mut self, message: Vec<u8>, bytes: Option<Vec<u8>>) -> Result<()> {
        let message = ink_protocol::json::write(&ink_protocol::decode(&message)?);
        self.call(|ctx| {
            let receive: Function = ctx.globals().get("__inkReceive")?;
            let bytes = match bytes {
                Some(bytes) => TypedArray::new(ctx.clone(), bytes)?.into_value(),
                None => Value::new_undefined(ctx.clone()),
            };
            receive.call::<_, ()>((ctx.json_parse(message)?, bytes))
        })
    }

    fn resolve(&mut self, result: NativeResult) -> Result<()> {
        self.call(|ctx| {
            let resolver: Value = ctx.globals().get("__inkResolveNativeResult")?;
            if let Some(resolver) = resolver.as_function() {
                resolver.call((result.id, result.value, result.kind, result.message, result.retryable))
            } else {
                // Embedders can supply __inkReceive without loading the Ink SDK.
                let receive: Function = ctx.globals().get("__inkReceive")?;
                receive.call((ctx.json_parse(ink_protocol::json::write(&result.value()))?,))
            }
        })
    }

    fn fire_timer(&mut self, id: u32) -> Result<()> {
        self.call(|ctx| {
            let fire: Function = ctx.globals().get("__inkFireTimer")?;
            fire.call::<_, ()>((id,))
        })
    }

    fn collect(&mut self) -> bool {
        self.runtime.run_gc();
        #[cfg(target_os = "android")]
        unsafe {
            const M_PURGE_ALL: i32 = -104;
            unsafe extern "C" {
                fn mallopt(option: i32, value: i32) -> i32;
            }
            mallopt(M_PURGE_ALL, 0);
        }
        self.runtime.is_job_pending()
    }

    #[cfg(debug_assertions)]
    fn evaluate_development(&mut self, source: String) -> Result<()> {
        self.context.with(|ctx| {
            ctx.eval_with_options::<(), _>(source, {
                let mut options = rquickjs::context::EvalOptions::default();
                options.filename = Some("app.js".into());
                options
            })
            .map_err(|error| caught(&ctx, error))
        })
    }
}

/// What `JSON.stringify` makes of a value, and the length of its text.
fn read(value: Value<'_>) -> rquickjs::Result<(ink_protocol::Value, usize)> {
    let ctx = &value.ctx().clone();
    let text = ctx.json_stringify(value)?
        .ok_or_else(|| Exception::throw_type(ctx, "the value has no JSON form"))?
        .to_cstring()?;
    let value = ink_protocol::json::parse(&text).map_err(|error| throw(ctx, crate::commit::refused(error)))?;
    Ok((value, text.len()))
}

fn throw(ctx: &Ctx<'_>, error: Thrown) -> rquickjs::Error {
    match error {
        Thrown::Error(message) => Exception::throw_message(ctx, &message),
        Thrown::Type(message) => Exception::throw_type(ctx, &message),
        Thrown::Range(message) => Exception::throw_range(ctx, &message),
    }
}

#[cfg(feature = "network")]
fn url<'js>(ctx: Ctx<'js>, operation: u32, input: String, base: Opt<Option<String>>) -> rquickjs::Result<Value<'js>> {
    answer(&ctx, crate::url::url(operation, &input, base.0.flatten().as_deref()))
}

fn answer<'js>(ctx: &Ctx<'js>, text: Option<String>) -> rquickjs::Result<Value<'js>> {
    match text {
        Some(text) => text.into_js(ctx),
        None => Ok(Value::new_null(ctx.clone())),
    }
}

fn install<'js>(ctx: &Ctx<'js>, bridge: Rc<Bridge>) -> rquickjs::Result<()> {
    encoding::install(ctx)?;
    let global = ctx.globals();
    #[cfg(feature = "network")]
    global.set("__inkUrl", Function::new(ctx.clone(), url)?)?;
    array::install(ctx)?;
    let state = bridge.clone();
    global.set(
        "__inkPostBytes",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, message: Value<'_>, bytes: TypedArray<'_, u8>| {
            let (message, length) = read(message)?;
            // No JavaScript executes while borrowing the typed array; the queue owns its copy.
            let bytes = unsafe { bytes.as_bytes() };
            state.post_bytes(message, length, bytes).map_err(|error| throw(&ctx, error))
        })?,
    )?;
    evaluate::<()>(ctx, include_str!("../encoding.js"), "ink/encoding.js")?;
    global.set("__inkIsProxy", Function::new(ctx.clone(), |value: Value<'_>| {
        unsafe { rquickjs::qjs::JS_IsProxy(value.as_raw()) }
    })?)?;
    let state = bridge.clone();
    global.set(
        "__inkNextId",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>| {
            state.next_id().map_err(|error| throw(&ctx, error))
        })?,
    )?;
    commit::install(ctx, bridge.clone())?;
    let state = bridge.clone();
    global.set(
        "__inkPost",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, message: Value<'_>| {
            let (message, length) = read(message)?;
            state.post(message, length).map_err(|error| throw(&ctx, error))
        })?,
    )?;
    let state = bridge.clone();
    global.set(
        "__inkSchedule",
        Function::new(ctx.clone(), move |id: u32, delay: u32| state.schedule(id, delay))?,
    )?;
    let state = bridge.clone();
    global.set(
        "__inkCancelTimer",
        Function::new(ctx.clone(), move |id: u32| state.cancel(id))?,
    )?;
    global.set("__inkNow", Function::new(ctx.clone(), move || bridge.now())?)?;
    evaluate::<()>(ctx, include_str!("../host.js"), "ink/host.js")?;
    evaluate::<()>(ctx, include_str!("../events.js"), "ink/events.js")?;
    evaluate::<()>(
        ctx,
        concat!("(() => {", include_str!("../../native/modules/clone.js"), "globalThis.structuredClone = structuredClone; })()"),
        "ink/clone.js",
    )?;
    global.set("__inkIntl", Function::new(ctx.clone(), |ctx: Ctx<'js>, operation: u32, request: String, value: String| {
        answer(&ctx, crate::intl::intl(operation, &request, &value))
    })?)?;
    collation::install(ctx)?;
    evaluate::<()>(ctx, INTL, "ink/intl.js")?;
    data_views::install(ctx)
}

/// `Intl` and the methods that follow a locale, whose modules use each other's names.
const INTL: &str = concat!(
    "(() => {",
    include_str!("../locale.js"),
    include_str!("../../native/modules/locale.js"),
    include_str!("../../native/modules/formats.js"),
    include_str!("../../native/modules/intl.js"),
    include_str!("../../native/modules/collation.js"),
    include_str!("../../native/modules/collator.js"),
    include_str!("../../native/modules/dates.js"),
    include_str!("../../native/modules/digits.js"),
    include_str!("../../native/modules/numbers.js"),
    include_str!("../../native/modules/date-time-format.js"),
    include_str!("../../native/modules/number-format.js"),
    include_str!("../../native/modules/plural-rules.js"),
    include_str!("../../native/modules/relative-time-format.js"),
    "Object.defineProperty(globalThis, 'Intl', { value: intlObject({ getCanonicalLocales, Collator, DateTimeFormat, NumberFormat, PluralRules, RelativeTimeFormat }), writable: true, configurable: true }); })()",
);
