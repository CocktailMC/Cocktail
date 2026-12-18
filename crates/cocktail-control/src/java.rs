//! Java 运行时管理客户端：阶段 2 起实际逻辑搬到 cocktail-init 子进程。
//!
//! 本模块只做：
//! - async RPC 客户端封装：每个 pub async fn 调 `crate::init_call("java.*", ...)`
//!   跨进程完成 JRE 探测/下载/解压/缓存校验；
//! - Local Java version, image and command selection.
//!
//! `ImageType` / `InstalledRuntime` /
//! `JavaInventory` / `InstallJavaRequest` / `EnsureJavaRequest` /
//! `EnsureJavaResponse` 全部从 `cocktail_shared::java` re-export，
//! 跨进程复用同一份定义，调用方 `crate::java::ImageType` 等无需改动。
//!
//! TODO 阶段 3：init 不可达时考虑 fallback 到本地实现（兼容单进程老部署）。

use std::path::{Path, PathBuf};

pub use cocktail_shared::java::{
    EnsureJavaRequest, EnsureJavaResponse, ImageType, InstallJavaRequest, InstalledRuntime,
    JavaInventory,
};

/// 根据 Minecraft 版本号推荐 Java 主版本（无 IO，control 本地算）。
pub fn recommended_java_major(mc: Option<&str>) -> u32 {
    let Some(id) = mc.map(str::trim).filter(|s| !s.is_empty()) else {
        return 21;
    };
    let nums: Vec<u32> = id
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect();
    let minor = if nums.first() == Some(&1) {
        nums.get(1).copied().unwrap_or(0)
    } else {
        nums.first().copied().unwrap_or(0)
    };
    let patch = if nums.first() == Some(&1) {
        nums.get(2).copied().unwrap_or(0)
    } else {
        nums.get(1).copied().unwrap_or(0)
    };
    if minor >= 21 || (minor == 20 && patch >= 5) {
        21
    } else if minor >= 17 {
        17
    } else {
        8
    }
}

/// Docker 镜像名（无 IO，control 本地算）。
pub fn docker_image_for(major: u32) -> String {
    format!("eclipse-temurin:{major}-jre")
}

/// 替换启动命令中的 java 为绝对路径（无 IO，control 本地算）。
pub fn rewrite_java_command(command: Option<String>, java_bin: &Path) -> Option<String> {
    let path = java_bin.to_string_lossy().into_owned();
    match command {
        None => Some(path),
        Some(cmd) if crate::util::is_java_command(&cmd) => Some(path),
        Some(cmd) => Some(cmd),
    }
}

/// 盘点系统 + 已安装的 JRE。
pub async fn inventory() -> anyhow::Result<JavaInventory> {
    let v = crate::init_call("java.inventory", serde_json::json!({})).await?;
    Ok(serde_json::from_value(v)?)
}

/// 按 major + image 下载并安装一份 Temurin JRE/JDK。
pub async fn install(major: u32, image: ImageType) -> anyhow::Result<InstalledRuntime> {
    let v = crate::init_call(
        "java.install",
        serde_json::json!({ "major": major, "image_type": image.as_str() }),
    )
    .await?;
    Ok(serde_json::from_value(v)?)
}

/// 按 id 删除已安装的运行时。原 sync，改 async（实际删除在 init 子进程）。
pub async fn remove(id: &str) -> anyhow::Result<()> {
    let _ = crate::init_call("java.remove", serde_json::json!({ "id": id })).await?;
    Ok(())
}

/// 按 EnsureJavaRequest 选合适的 JRE，找不到就装。
pub async fn ensure_api(req: EnsureJavaRequest) -> anyhow::Result<EnsureJavaResponse> {
    let v = crate::init_call("java.ensure_api", serde_json::to_value(&req)?).await?;
    Ok(serde_json::from_value(v)?)
}

/// 按 workdir + java_major + mc_version 确保实例有可用 JRE。
pub async fn ensure_for_spec(
    workdir: &str,
    java_major: Option<u32>,
    mc_version: Option<&str>,
) -> anyhow::Result<PathBuf> {
    let v = crate::init_call(
        "java.ensure_for_spec",
        serde_json::json!({
            "workdir": workdir,
            "java_major": java_major,
            "mc_version": mc_version,
        }),
    )
    .await?;
    let bin = v["java_bin"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("java.ensure_for_spec 响应缺少 java_bin"))?
        .to_string();
    Ok(PathBuf::from(bin))
}
