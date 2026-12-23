//! The domain names of URLs which are beyond ASCII, mapped by `android.icu.text.IDNA`.
use std::sync::OnceLock;

use crate::java::{Env, JObject, Vm, jvalue};

static VM: OnceLock<Vm> = OnceLock::new();

/// `CHECK_BIDI`, `CHECK_CONTEXTJ` and `NONTRANSITIONAL_TO_ASCII`.
const OPTIONS: i32 = 4 | 8 | 16;

/// The errors of a strict mapping, which the URL Standard does not ask for.
const ALLOWED: [&str; 6] =
    ["LEADING_HYPHEN", "TRAILING_HYPHEN", "HYPHEN_3_4", "EMPTY_LABEL", "LABEL_TOO_LONG", "DOMAIN_NAME_TOO_LONG"];

pub(crate) fn install(env: Env<'_>) {
    if let Some(vm) = env.vm() {
        let _ = VM.set(vm);
        ink_runtime::set_idna(to_ascii);
    }
}

fn to_ascii(domain: &str) -> Option<String> {
    let object = |value: JObject<'_>| jvalue { l: value.as_raw() };
    let mapped = VM.get()?.attach(|env| {
        let idna = env.call_static_object(
            c"android/icu/text/IDNA",
            c"getUTS46Instance",
            c"(I)Landroid/icu/text/IDNA;",
            &[jvalue { i: OPTIONS }],
        )?;
        // Newer tables than Android 14's lower this to U+00DF, not to "ss".
        let name = env.new_string(domain.replace('\u{1e9e}', "\u{df}"));
        let output = env.new_object(c"java/lang/StringBuilder", c"()V", &[])?;
        let info = env.new_object(c"android/icu/text/IDNA$Info", c"()V", &[])?;
        env.call_object(
            idna,
            c"nameToASCII",
            c"(Ljava/lang/CharSequence;Ljava/lang/StringBuilder;Landroid/icu/text/IDNA$Info;)Ljava/lang/StringBuilder;",
            &[object(name), object(output), object(info)],
        )?;
        let text = |value| env.call_object(value, c"toString", c"()Ljava/lang/String;", &[]);
        let errors = env.read_string(text(env.call_object(info, c"getErrors", c"()Ljava/util/Set;", &[])?)?)?;
        let allowed = errors.trim_matches(['[', ']']).split(", ").all(|error| error.is_empty() || ALLOWED.contains(&error));
        if !allowed {
            return Some(None);
        }
        env.read_string(text(output)?).map(Some)
    });
    mapped.unwrap_or_else(|error| {
        crate::android::android_log(crate::android::ANDROID_LOG_ERROR, &error);
        None
    })
}
