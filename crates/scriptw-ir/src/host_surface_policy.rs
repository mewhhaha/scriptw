/// The host-global surface an IR compilation is authorized to expose.
///
/// This is deliberately a closed policy over global exposure classes, not a
/// caller-provided list of names. Adding another exposure class therefore
/// requires an explicit decision for both compilation modes below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostSurfacePolicy {
    Product,
    Test262,
}

impl Default for HostSurfacePolicy {
    fn default() -> Self {
        Self::Product
    }
}
