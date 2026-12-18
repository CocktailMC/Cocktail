//! Data-root resolution shared by the control plane and runtime.
use std::path::PathBuf;

/// Keep the historical relative default while honoring the configured root.
pub fn data_dir() -> PathBuf {
    std::env::var_os("COCKTAIL_DATA_DIR")
        .and_then(|value| match value.to_str() {
            Some(text) => {
                let text = text.trim();
                (!text.is_empty()).then(|| PathBuf::from(text))
            }
            None => Some(PathBuf::from(value)),
        })
        .unwrap_or_else(|| PathBuf::from("data"))
}

/// Absolute identity for comparing roots across process boundaries.
pub fn absolute_data_dir() -> PathBuf {
    let root = data_dir();
    let absolute = if root.is_absolute() {
        root
    } else {
        std::env::current_dir().unwrap_or_default().join(root)
    };
    std::fs::canonicalize(&absolute).unwrap_or(absolute)
}
