use anyhow::{Context, Result};
use ink_core::{ReactCommit, ReactTree};
use jni::{EnvUnowned, objects::{JClass, JObject}, sys::{jboolean, jlong}};

use super::{ANDROID_LOG_ERROR, APP, android_log, assets::BundleAssets, engine, take_prewarmed_app};

pub(super) type Session = ReactTree;
pub(super) type PreparedApp = (ReactTree, ReactCommit);

fn load(assets: &BundleAssets) -> Result<PreparedApp> {
    let screen = ink_runtime::Script::Bytecode(assets.read(c"app.jsbc")?);
    let (commit, _) = screen.native_commit()?.context("expected a native screen")?;
    let tree = ReactTree::with_icons(&assets.read(c"ink-icons-v1.bin")?)?;
    Ok((tree, commit))
}

pub(super) fn prewarm_app(assets: BundleAssets) {
    if APP.lock().claimed { return; }
    let Ok(screen) = load(&assets) else { return; };
    let mut app = APP.lock();
    if !app.claimed { app.ready = Some(screen); }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeStartScreen(
    mut env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong, assets: JObject<'_>,
) -> jboolean {
    if let Err(error) = start(&mut env, handle, &assets) {
        android_log(ANDROID_LOG_ERROR, &format!("could not load screen: {error:#}"));
        return false as jboolean;
    }
    true as jboolean
}

fn start(env: &mut EnvUnowned<'_>, handle: jlong, assets: &JObject<'_>) -> Result<()> {
    let (mut tree, commit) = match take_prewarmed_app() {
        Some(screen) => screen,
        None => {
            let assets = env.with_env(|env| BundleAssets::new(env, assets).map(Some))
                .resolve::<jni::errors::LogErrorAndDefault>().context("missing Android assets")?;
            load(&assets)?
        }
    };
    let engine = engine(handle).context("missing engine")?;
    let mut host = engine.lock_arc();
    host.engine.reset_session();
    tree.apply(commit, &mut host.engine)?;
    tree.viewport_events(&mut host.engine)?;
    host.script = Some(tree);
    ink_renderer_vulkan::startup_marker("first_commit_applied");
    Ok(())
}
