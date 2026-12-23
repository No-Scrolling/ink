//! Errors as a message, for what ships inside apps.
//!
//! `anyhow` can print an error's causes as a report for developers, and the code for that, with all of
//! Rust's own for quoting text, went into every app. These hold one message, which names the cause.
use std::{any::Any, array, borrow::Cow, error, ffi, fmt, io, num, str, sync::mpsc};

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub struct Error(Box<Report>);

struct Report {
    message: Cow<'static, str>,
    cause: Option<Box<dyn Any + Send + Sync>>,
}

impl Error {
    #[cold]
    pub fn new(message: impl Into<Cow<'static, str>>) -> Self {
        Self(Box::new(Report { message: message.into(), cause: None }))
    }

    #[cold]
    pub fn format(message: fmt::Arguments<'_>) -> Self {
        message.as_str().map_or_else(|| Self::new(message.to_string()), Self::new)
    }

    /// Keeps `cause`, so that callers can tell it from others.
    #[cold]
    pub fn caused_by(cause: impl error::Error + Send + Sync + 'static) -> Self {
        Self(Box::new(Report { message: cause.to_string().into(), cause: Some(Box::new(cause)) }))
    }

    /// Says what was being done.
    #[cold]
    pub fn context(mut self, context: &str) -> Self {
        self.0.message = [context, ": ", &self.0.message].concat().into();
        self
    }

    /// The cause, if it was a `T`.
    pub fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        self.0.cause.as_ref()?.downcast_ref()
    }

    pub fn is<T: 'static>(&self) -> bool {
        self.downcast_ref::<T>().is_some()
    }
}

impl error::Error for Error {}

/// Lets `?` make an [`Error`] of others.
#[macro_export]
macro_rules! causes {
    ($($cause:ty),+ $(,)?) => {
        $(impl ::std::convert::From<$cause> for $crate::Error {
            fn from(cause: $cause) -> Self {
                Self::caused_by(cause)
            }
        })+
    };
}

causes!(
    array::TryFromSliceError,
    ffi::NulError,
    io::Error,
    mpsc::RecvError,
    num::ParseIntError,
    num::TryFromIntError,
    str::Utf8Error,
);

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0.message)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

/// Says what was being done, or what was missing.
pub trait Context<T> {
    fn context(self, context: &'static str) -> Result<T>;
}

impl<T> Context<T> for Option<T> {
    fn context(self, context: &'static str) -> Result<T> {
        self.ok_or_else(|| Error::new(context))
    }
}

impl<T, E: Into<Error>> Context<T> for Result<T, E> {
    fn context(self, context: &'static str) -> Result<T> {
        self.map_err(|error| error.into().context(context))
    }
}

/// An error with a formatted message.
#[macro_export]
macro_rules! error {
    ($($message:tt)+) => { $crate::Error::format(::std::format_args!($($message)+)) };
}

/// Returns an error with a formatted message.
#[macro_export]
macro_rules! bail {
    ($($message:tt)+) => { return ::std::result::Result::Err($crate::error!($($message)+)) };
}

/// Returns an error with a formatted message unless the condition holds.
#[macro_export]
macro_rules! ensure {
    ($condition:expr, $($message:tt)+) => { if !$condition { $crate::bail!($($message)+) } };
}
