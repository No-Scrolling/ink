// The generated app supplies the constructor. Surface ownership and rendering
// stay in the same AndroidEngine as every other Ink app.
pub use ink_core::compiled::*;
pub use jni::{
    EnvUnowned,
    objects::{JClass, JObject},
    sys::{jboolean, jlong},
};

pub fn start(handle: jlong, create: fn() -> (Node, Session)) -> jboolean {
    let Some(engine) = super::engine(handle) else {
        return false as jboolean;
    };
    let (root, session) = create();
    let mut host = engine.lock_arc();
    session.mount(&mut host.engine, root);
    host.script = Some(session);
    ink_renderer_vulkan::startup_marker("first_commit_applied");
    true as jboolean
}

#[macro_export]
macro_rules! mount_screen {
    ($create:ident) => {
        #[unsafe(no_mangle)]
        pub extern "system" fn Java_com_vandam_ink_InkNative_nativeStartScreen(
            _env: $crate::compiled::EnvUnowned<'_>,
            _class: $crate::compiled::JClass<'_>,
            handle: $crate::compiled::jlong,
            _assets: $crate::compiled::JObject<'_>,
        ) -> $crate::compiled::jboolean {
            $crate::compiled::start(handle, $create)
        }
    };
}
