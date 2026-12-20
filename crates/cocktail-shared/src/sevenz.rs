//! 7z 压缩包文件名识别：control 与 init 共用的纯函数。
//!
//! 启动预检和解压前复检共用相同的受签名保护的内嵌字节。

/// 当前平台是否内置 7z 二进制。`pub` 供 RPC handler 上报给 control。
#[cfg(all(windows, target_arch = "aarch64"))]
pub const EMBEDDED: Option<(&[u8], &str)> = Some((
    include_bytes!("../../cocktail-init/vendor/7z/windows-arm64/7za.exe"),
    "7za.exe",
));

#[cfg(all(windows, not(target_arch = "aarch64")))]
pub const EMBEDDED: Option<(&[u8], &str)> = Some((
    include_bytes!("../../cocktail-init/vendor/7z/windows-x64/7za.exe"),
    "7za.exe",
));

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub const EMBEDDED: Option<(&[u8], &str)> = Some((
    include_bytes!("../../cocktail-init/vendor/7z/linux-x64/7zzs"),
    "7zzs",
));

#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
pub const EMBEDDED: Option<(&[u8], &str)> = Some((
    include_bytes!("../../cocktail-init/vendor/7z/linux-arm64/7zzs"),
    "7zzs",
));

#[cfg(not(any(
    windows,
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
)))]
pub const EMBEDDED: Option<(&[u8], &str)> = None;

pub fn matches_embedded(path: &std::path::Path, bytes: &[u8]) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
        && std::fs::read(path).is_ok_and(|actual| actual == bytes)
}

/// 判断文件名是否属于 cocktail 支持的压缩包格式。
/// 大小写不敏感；用于上传/导入时的快速过滤。
pub fn is_supported_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".7z")
        || n.ends_with(".zip")
        || n.ends_with(".tar")
        || n.ends_with(".tar.gz")
        || n.ends_with(".tgz")
        || n.ends_with(".tar.xz")
        || n.ends_with(".tar.bz2")
        || n.ends_with(".gz")
        || n.ends_with(".xz")
        || n.ends_with(".bz2")
        || n.ends_with(".jar")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_common_pack_names() {
        assert!(is_supported_name("server.7z"));
        assert!(is_supported_name("pack.TAR.GZ"));
        assert!(!is_supported_name("notes.txt"));
    }
}
