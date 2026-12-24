//! The little of JNI that Ink calls. The `jni` crate costs a release about 60 KB of code for the
//! same calls, most of it looking up and describing exception classes.
//!
//! A `None` or a null result means Java threw. In a native method the exception stays pending
//! and reaches the Java caller; [`Vm::attach`] takes it instead.
use std::{
    cell::Cell,
    ffi::{CStr, CString, c_void},
    marker::PhantomData,
    ptr::null_mut,
};

use jni_sys as sys;
#[cfg(any(feature = "store", feature = "network", feature = "intl"))]
pub use sys::jvalue;
pub use sys::{jfloat, jint, jlong};

/// `bool` has the size and the two values of JNI's `jboolean`.
#[allow(non_camel_case_types)]
pub type jboolean = bool;

/// A reference Java owns, valid for `'local`. JNI's object types differ only in what they allow.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct JObject<'local>(sys::jobject, PhantomData<&'local ()>);
pub type JClass<'local> = JObject<'local>;
pub type JString<'local> = JObject<'local>;
pub type JByteArray<'local> = JObject<'local>;
pub type JIntArray<'local> = JObject<'local>;
#[cfg(feature = "audio")]
pub type JShortArray<'local> = JObject<'local>;
pub type JByteBuffer<'local> = JObject<'local>;
pub type JObjectArray<'local> = JObject<'local>;

impl JObject<'_> {
    pub fn is_null(self) -> bool {
        self.0.is_null()
    }

    pub fn as_raw(self) -> sys::jobject {
        self.0
    }
}

impl Default for JObject<'_> {
    fn default() -> Self {
        Self(null_mut(), PhantomData)
    }
}

/// The calling thread's JNI environment, which every native method receives first.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Env<'local>(*mut sys::JNIEnv, PhantomData<&'local ()>);

macro_rules! jni {
    ($env:expr, $function:ident $(, $argument:expr)*) => {
        // Every Android VM implements the whole table.
        unsafe { ((**$env.0).$function.unwrap_unchecked())($env.0 $(, $argument)*) }
    };
}

impl<'local> Env<'local> {
    pub fn as_raw(self) -> *mut sys::JNIEnv {
        self.0
    }

    fn local(object: sys::jobject) -> JObject<'local> {
        JObject(object, PhantomData)
    }

    fn check(self) -> Option<()> {
        (jni!(self, ExceptionCheck) == sys::JNI_FALSE).then_some(())
    }

    fn created(self, object: sys::jobject) -> Option<JObject<'local>> {
        self.check()?;
        (!object.is_null()).then(|| Self::local(object))
    }

    /// The text of a Java string, or `None` for a null reference.
    pub fn read_string(self, value: JString<'_>) -> Option<String> {
        if value.is_null() {
            return None;
        }
        let length = jni!(self, GetStringLength, value.0);
        let size = usize::try_from(jni!(self, GetStringUTFLength, value.0)).ok()?;
        // A VM may write a NUL after the text.
        let mut text = vec![0_u8; size + 1];
        jni!(self, GetStringUTFRegion, value.0, 0, length, text.as_mut_ptr().cast());
        self.check()?;
        text.truncate(size);
        // Java's own UTF-8 differs for emoji and NUL, and is not valid with either.
        String::from_utf8(text).ok().or_else(|| {
            let mut units = vec![0; usize::try_from(length).ok()?];
            jni!(self, GetStringRegion, value.0, 0, length, units.as_mut_ptr());
            self.check()?;
            Some(String::from_utf16_lossy(&units))
        })
    }

    /// The text of a Java string, or nothing when it cannot be read.
    pub fn string(self, value: JString<'_>) -> String {
        self.read_string(value).unwrap_or_else(|| {
            crate::android::android_log(crate::android::ANDROID_LOG_ERROR, "could not read a Java string");
            String::new()
        })
    }

    pub fn new_string(self, value: impl AsRef<str>) -> JString<'local> {
        let value = value.as_ref();
        // Java's own UTF-8 differs for emoji and NUL.
        if value.bytes().all(|byte| byte < 0xf0) && let Ok(text) = CString::new(value) {
            return Self::local(jni!(self, NewStringUTF, text.as_ptr()));
        }
        let units: Vec<u16> = value.encode_utf16().collect();
        let Ok(length) = jint::try_from(units.len()) else { return JString::default(); };
        Self::local(jni!(self, NewString, units.as_ptr(), length))
    }

    fn length(self, array: JObject<'_>) -> Option<usize> {
        if array.is_null() {
            return None;
        }
        usize::try_from(jni!(self, GetArrayLength, array.0)).ok()
    }

    pub fn read_bytes(self, array: JByteArray<'_>) -> Option<Vec<u8>> {
        let mut bytes = vec![0_u8; self.length(array)?];
        jni!(self, GetByteArrayRegion, array.0, 0, bytes.len() as jint, bytes.as_mut_ptr().cast());
        self.check()?;
        Some(bytes)
    }

    /// The bytes of an array, or nothing when it cannot be read.
    pub fn bytes(self, array: JByteArray<'_>) -> Vec<u8> {
        self.read_bytes(array).unwrap_or_else(|| {
            crate::android::android_log(crate::android::ANDROID_LOG_ERROR, "could not read a Java byte array");
            Vec::new()
        })
    }

    pub fn ints(self, array: JIntArray<'_>) -> Option<Vec<i32>> {
        let mut values = vec![0; self.length(array)?];
        jni!(self, GetIntArrayRegion, array.0, 0, values.len() as jint, values.as_mut_ptr());
        self.check()?;
        Some(values)
    }

    #[cfg(feature = "audio")]
    pub fn shorts(self, array: JShortArray<'_>) -> Option<Vec<i16>> {
        let mut values = vec![0; self.length(array)?];
        jni!(self, GetShortArrayRegion, array.0, 0, values.len() as jint, values.as_mut_ptr());
        self.check()?;
        Some(values)
    }

    pub fn byte_array(self, bytes: &[u8]) -> JByteArray<'local> {
        let Ok(length) = jint::try_from(bytes.len()) else { return JByteArray::default(); };
        let array = jni!(self, NewByteArray, length);
        if !array.is_null() {
            jni!(self, SetByteArrayRegion, array, 0, length, bytes.as_ptr().cast());
        }
        Self::local(array)
    }

    pub fn string_array(self, values: &[&str]) -> JObjectArray<'local> {
        let Some(class) = self.created(jni!(self, FindClass, c"java/lang/String".as_ptr())) else {
            return JObjectArray::default();
        };
        let Ok(length) = jint::try_from(values.len()) else { return JObjectArray::default(); };
        let array = jni!(self, NewObjectArray, length, class.0, null_mut());
        if array.is_null() {
            return JObjectArray::default();
        }
        for (index, value) in values.iter().enumerate() {
            let element = self.new_string(value);
            if element.is_null() {
                return JObjectArray::default();
            }
            jni!(self, SetObjectArrayElement, array, index as jint, element.0);
            jni!(self, DeleteLocalRef, element.0);
        }
        Self::local(array)
    }

    /// A read-only Java view of memory that lives as long as the process.
    pub fn direct_buffer(self, data: &'static [u8]) -> JByteBuffer<'local> {
        Self::local(jni!(self, NewDirectByteBuffer, data.as_ptr().cast_mut().cast(), data.len() as jlong))
    }

    /// Where a direct buffer's bytes are and how many it holds.
    #[cfg(any(feature = "camera-photo", feature = "text-input"))]
    pub fn buffer(self, buffer: JByteBuffer<'_>) -> Option<(*const u8, usize)> {
        if buffer.is_null() {
            return None;
        }
        let address: *mut c_void = jni!(self, GetDirectBufferAddress, buffer.0);
        let capacity = jni!(self, GetDirectBufferCapacity, buffer.0);
        (!address.is_null()).then_some((address.cast_const().cast(), usize::try_from(capacity).ok()?))
    }

    #[cfg(feature = "camera-photo")]
    pub fn throw(self, class: &CStr, message: &CStr) {
        if let Some(class) = self.created(jni!(self, FindClass, class.as_ptr())) {
            jni!(self, ThrowNew, class.0, message.as_ptr());
        }
    }

    #[cfg(any(feature = "store", feature = "network", feature = "intl"))]
    pub fn new_object(self, class: &CStr, signature: &CStr, arguments: &[jvalue]) -> Option<JObject<'local>> {
        let class = self.created(jni!(self, FindClass, class.as_ptr()))?;
        let constructor = jni!(self, GetMethodID, class.0, c"<init>".as_ptr(), signature.as_ptr());
        self.check()?;
        self.created(jni!(self, NewObjectA, class.0, constructor, arguments.as_ptr()))
    }

    #[cfg(feature = "network")]
    pub fn call_static_object(self, class: &CStr, name: &CStr, signature: &CStr, arguments: &[jvalue]) -> Option<JObject<'local>> {
        let class = self.created(jni!(self, FindClass, class.as_ptr()))?;
        let method = jni!(self, GetStaticMethodID, class.0, name.as_ptr(), signature.as_ptr());
        self.check()?;
        self.created(jni!(self, CallStaticObjectMethodA, class.0, method, arguments.as_ptr()))
    }

    fn method(self, object: sys::jobject, name: &CStr, signature: &CStr) -> Option<sys::jmethodID> {
        let class = jni!(self, GetObjectClass, object);
        let method = jni!(self, GetMethodID, class, name.as_ptr(), signature.as_ptr());
        jni!(self, DeleteLocalRef, class);
        self.check()?;
        Some(method)
    }

    #[cfg(any(feature = "store", feature = "network", feature = "intl"))]
    pub fn call_object(self, object: JObject<'_>, name: &CStr, signature: &CStr, arguments: &[jvalue]) -> Option<JObject<'local>> {
        let method = self.method(object.0, name, signature)?;
        let result = jni!(self, CallObjectMethodA, object.0, method, arguments.as_ptr());
        self.check()?;
        Some(Self::local(result))
    }

    pub fn call_void(self, object: JObject<'_>, name: &CStr, signature: &CStr, arguments: &[sys::jvalue]) -> Option<()> {
        let method = self.method(object.0, name, signature)?;
        jni!(self, CallVoidMethodA, object.0, method, arguments.as_ptr());
        self.check()
    }

    #[cfg(feature = "store")]
    pub fn element(self, array: JObjectArray<'_>, index: usize) -> Option<JObject<'local>> {
        let element = jni!(self, GetObjectArrayElement, array.0, index as jint);
        self.check()?;
        Some(Self::local(element))
    }

    /// Keep an object past the current call.
    pub fn global(self, object: JObject<'_>) -> Option<Global> {
        let vm = self.vm()?;
        let reference = jni!(self, NewGlobalRef, object.0);
        (!reference.is_null()).then_some(Global { vm, reference })
    }

    pub fn vm(self) -> Option<Vm> {
        let mut vm = null_mut();
        (jni!(self, GetJavaVM, &mut vm) == sys::JNI_OK).then_some(Vm(vm))
    }

    /// Clear the pending exception and describe it.
    fn take_exception(self) -> Option<String> {
        let exception = jni!(self, ExceptionOccurred);
        if exception.is_null() {
            return None;
        }
        jni!(self, ExceptionClear);
        let class = jni!(self, GetObjectClass, exception);
        let method = jni!(self, GetMethodID, class, c"toString".as_ptr(), c"()Ljava/lang/String;".as_ptr());
        let text = jni!(self, CallObjectMethodA, exception, method, std::ptr::null());
        jni!(self, ExceptionClear);
        Some(self.read_string(Self::local(text)).unwrap_or_else(|| "Java exception".into()))
    }
}

#[derive(Clone, Copy)]
pub struct Vm(*mut sys::JavaVM);

// A `JavaVM` may be used from any thread.
unsafe impl Send for Vm {}
unsafe impl Sync for Vm {}

/// Detaches a thread Ink attached when it ends, which Android requires.
struct Attached(*mut sys::JavaVM);

impl Drop for Attached {
    fn drop(&mut self) {
        unsafe { ((**self.0).DetachCurrentThread.unwrap_unchecked())(self.0) };
    }
}

thread_local! {
    static ATTACHED: Cell<Option<Attached>> = const { Cell::new(None) };
}

impl Vm {
    fn env(self) -> Option<*mut sys::JNIEnv> {
        let mut env = null_mut();
        let status = unsafe { ((**self.0).GetEnv.unwrap_unchecked())(self.0, &mut env, sys::JNI_VERSION_1_6) };
        if status == sys::JNI_OK {
            return Some(env.cast());
        }
        let mut env = null_mut();
        let status = unsafe { ((**self.0).AttachCurrentThread.unwrap_unchecked())(self.0, &mut env, null_mut()) };
        if status != sys::JNI_OK {
            return None;
        }
        ATTACHED.set(Some(Attached(self.0)));
        Some(env.cast())
    }

    /// Run `work` on this thread, attaching it to the VM first if need be. Local references
    /// end with `work`; an exception it leaves is cleared and returned as the error.
    pub fn attach<T>(self, work: impl FnOnce(Env<'_>) -> Option<T>) -> Result<T, String> {
        let env = Env(self.env().ok_or("could not attach to Java")?, PhantomData);
        if jni!(env, PushLocalFrame, 16) != sys::JNI_OK {
            return Err(env.take_exception().unwrap_or_else(|| "no local references".into()));
        }
        let result = work(env);
        let exception = env.take_exception();
        jni!(env, PopLocalFrame, null_mut());
        match (result, exception) {
            (Some(result), None) => Ok(result),
            (_, exception) => Err(exception.unwrap_or_else(|| "Java call failed".into())),
        }
    }
}

/// An object kept for later calls, on any thread.
pub struct Global {
    vm: Vm,
    reference: sys::jobject,
}

// A global reference is valid on every attached thread.
unsafe impl Send for Global {}
unsafe impl Sync for Global {}

impl Global {
    pub fn object(&self) -> JObject<'_> {
        JObject(self.reference, PhantomData)
    }

    pub fn vm(&self) -> Vm {
        self.vm
    }
}

impl Drop for Global {
    fn drop(&mut self) {
        let _ = self.vm.attach(|env| {
            jni!(env, DeleteGlobalRef, self.reference);
            Some(())
        });
    }
}
