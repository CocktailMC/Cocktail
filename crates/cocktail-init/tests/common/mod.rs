use std::path::PathBuf;

// The test harness only selects an executable. The child always runs the real gate.
pub fn signed_init() -> Option<PathBuf> {
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_cocktail-init"));
    if let Some(dir) = std::env::var_os("COCKTAIL_TEST_BUNDLE") {
        return Some(PathBuf::from(dir).join(binary.file_name().unwrap()));
    }
    let status = std::process::Command::new(binary)
        .arg("--verify-components")
        .status()
        .unwrap();
    assert_eq!(
        status.code(),
        Some(78),
        "use node scripts/test-signed.mjs for signed IPC tests"
    );
    None
}
