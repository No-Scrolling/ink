//! Platform databases run synchronously on Rust workers; responses bypass the Android UI thread.
use super::assets::BundleAssets;
use ink_data::DataHost;
use ink_runtime::NativeHost;
use crate::java::Env;
use std::sync::{Arc, OnceLock};

#[cfg(feature = "store")]
mod system {
    use ink_data::{Cancellation, DatabaseBackend, DatabaseConnection, Failure};
    use ink_runtime::NativeCall;
    use crate::java::{Env, Global, JObject, Vm, jvalue};
    use std::time::Instant;

    pub(super) struct Backend {
        vm: Vm,
        factory: Global,
    }

    fn object(value: JObject<'_>) -> jvalue {
        jvalue { l: value.as_raw() }
    }

    impl Backend {
        pub(super) fn new(env: Env<'_>, assets: JObject<'_>, store_path: &str, files_path: &str) -> Option<Self> {
            let store = env.new_string(store_path);
            let files = env.new_string(files_path);
            let factory = env.new_object(
                c"com/vandam/ink/InkDatabases",
                c"(Landroid/content/res/AssetManager;Ljava/lang/String;Ljava/lang/String;)V",
                &[object(assets), object(store), object(files)],
            )?;
            let factory = env.global(factory)?;
            Some(Self { vm: factory.vm(), factory })
        }
    }

    impl DatabaseBackend for Backend {
        fn connect(&self, store: bool) -> Result<Box<dyn DatabaseConnection>, Failure> {
            let object = self
                .vm
                .attach(|env| {
                    let connection = env.call_object(
                        self.factory.object(),
                        c"connect",
                        c"(Z)Lcom/vandam/ink/InkDatabaseConnection;",
                        &[jvalue { z: u8::from(store) }],
                    )?;
                    env.global(connection)
                })
                .map_err(Failure::unexpected)?;
            Ok(Box::new(Connection {
                vm: self.vm.clone(),
                object,
            }))
        }

        fn cancellation(&self) -> Result<Cancellation, Failure> {
            let signal = self
                .vm
                .attach(|env| env.global(env.new_object(c"android/os/CancellationSignal", c"()V", &[])?))
                .map_err(Failure::unexpected)?;
            Ok(Cancellation::with_interrupt(signal, |signal| {
                let _ = signal.vm().attach(|env| env.call_void(signal.object(), c"cancel", c"()V", &[]));
            }))
        }
    }

    struct Connection {
        vm: Vm,
        object: Global,
    }

    impl DatabaseConnection for Connection {
        fn execute(
            &mut self,
            call: &NativeCall,
            cancellation: &Cancellation,
            _: Instant,
        ) -> Result<String, Failure> {
            let [value, kind, message] = self.vm.attach(|env| {
                let operation = env.new_string(&call.operation);
                let payload = env.new_string(ink_protocol::json::write(&call.payload));
                let signal = cancellation.context::<Global>().map_or_else(JObject::default, Global::object);
                let result = env.call_object(self.object.object(), c"execute",
                    c"(Ljava/lang/String;Ljava/lang/String;Landroid/os/CancellationSignal;)[Ljava/lang/String;",
                    &[object(operation), object(payload), object(signal)])?;
                let mut values = [None, None, None];
                for (index, slot) in values.iter_mut().enumerate() {
                    let value = env.element(result, index)?;
                    *slot = if value.is_null() { None } else { Some(env.read_string(value)?) };
                }
                Some(values)
            }).map_err(Failure::unexpected)?;
            if let Some(value) = value {
                return Ok(value);
            }
            let kind = match kind.as_deref() {
                Some("protocol") => "protocol",
                _ => "unexpected",
            };
            Err(Failure(
                kind,
                message.unwrap_or_else(|| "Database operation failed".into()),
                false,
            ))
        }

        fn discard(&mut self, id: &str) {
            let _ = self.vm.attach(|env| {
                let id = env.new_string(id);
                env.call_void(self.object.object(), c"discard", c"(Ljava/lang/String;)V", &[object(id)])
            });
        }
    }

    impl Drop for Connection {
        fn drop(&mut self) {
            let _ = self.vm.attach(|env| env.call_void(self.object.object(), c"close", c"()V", &[]));
        }
    }
}

/// Foreground and background runtimes share one store worker and its change notifications.
pub(super) fn host(
    env: Env<'_>,
    assets: &BundleAssets,
    store_path: String,
    files_path: String,
) -> Option<Arc<dyn NativeHost>> {
    static HOST: OnceLock<Arc<DataHost>> = OnceLock::new();
    if let Some(host) = HOST.get() {
        return Some(host.clone());
    }
    #[cfg(feature = "store")]
    let host = DataHost::with_backend(Arc::new(system::Backend::new(
        env,
        assets.java_manager(),
        &store_path,
        &files_path,
    )?));
    #[cfg(not(feature = "store"))]
    let host = {
        let _ = (env, assets, store_path, files_path);
        DataHost::crypto_only()
    };
    Some(HOST.get_or_init(|| host).clone())
}
