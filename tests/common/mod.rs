/// Common test utilities shared across integration tests
use std::path::PathBuf;

/// Helper to get the binary path
///
/// Cargo sets `CARGO_BIN_EXE_<name>` when building integration tests, so this
/// does not depend on where Cargo places the test executables.
pub fn get_binary_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_plantuml-generator"))
}
