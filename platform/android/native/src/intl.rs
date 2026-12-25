//! Locale data and formatting, by `android.icu` through `InkIntl.kt`.
use std::sync::OnceLock;

use crate::java::{Env, Global, jvalue};

static INTL: OnceLock<Global> = OnceLock::new();

/// Only a thread that Java called can find the app's own classes.
pub(crate) fn install(env: Env<'_>) {
    if INTL.get().is_none()
        && let Some(intl) = env.new_object(c"com/vandam/ink/InkIntl", c"()V", &[]).and_then(|intl| env.global(intl))
    {
        let _ = INTL.set(intl);
        ink_runtime::set_intl(answer);
    }
}

fn answer(operation: u32, request: &str, value: &str) -> Option<String> {
    let intl = INTL.get()?;
    let answer = intl.vm().attach(|env| {
        let (request, value) = (env.new_string(request), env.new_string(value));
        let answer = env.call_object(
            intl.object(),
            c"answer",
            c"(ILjava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[jvalue { i: operation as i32 }, jvalue { l: request.as_raw() }, jvalue { l: value.as_raw() }],
        )?;
        // Null is an answer too, and `None` would be a failure.
        Some(if answer.is_null() { None } else { env.read_string(answer) })
    });
    answer.unwrap_or_else(|error| {
        crate::android::android_log(crate::android::ANDROID_LOG_ERROR, &error);
        None
    })
}
