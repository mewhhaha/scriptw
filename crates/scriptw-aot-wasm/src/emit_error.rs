#[cfg(feature = "compiler")]
use crate::emitted_function::{FunctionBodyBudget, FunctionBodySize, FunctionIdentity};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmitError {
    message: String,
    /// The execution profile this emission was given cannot be used for it.
    profile: Option<crate::profile::ProfileError>,
}

impl EmitError {
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            profile: None,
        }
    }

    #[cfg(feature = "compiler")]
    pub(crate) fn profile(error: crate::profile::ProfileError) -> Self {
        Self {
            message: error.to_string(),
            profile: Some(error),
        }
    }

    /// Why the emission's execution profile was refused, when it was: a
    /// profile is never ignored, so emission fails instead.
    pub fn profile_error(&self) -> Option<&crate::profile::ProfileError> {
        self.profile.as_ref()
    }

    /// A function body exceeded the configured per-function budget.
    ///
    /// The constructor takes the [`FunctionIdentity`] rather than a name or a
    /// bare size, so this diagnostic cannot be produced without knowing which
    /// function it is about — precisely what the `[origin:unknown] ... Code for
    /// function is too large` failure lacks. The budget arrives as a
    /// [`FunctionBodyBudget`], validated once at construction, so there is no
    /// bare `u32` threshold to mis-thread.
    #[cfg(feature = "compiler")]
    pub(crate) fn function_too_large(
        identity: &FunctionIdentity,
        body_bytes: FunctionBodySize,
        budget: FunctionBodyBudget,
    ) -> Self {
        Self {
            message: format!(
                "emitted function body exceeds the configured budget: {} ({}) is {} against a budget of {}",
                identity.wasm_name(),
                identity.category(),
                body_bytes,
                budget
            ),
            profile: None,
        }
    }
}

impl core::fmt::Display for EmitError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for EmitError {}
