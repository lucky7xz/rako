//! Which build of rako is running.

/// The full name of the application, used for display.
pub const APP_NAME: &str = "lucky7xz/rako";

/// The drako release this rako version mirrors (rako 0.2.0 = drako 0.5.0).
pub const DRAKO_VERSION: &str = "0.5.0";

/// The running build's version.
pub fn string() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}
