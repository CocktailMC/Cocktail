use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::db_backend::Connection;
use argon2::Argon2;
use argon2::password_hash::{
    PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng,
};
use uuid::Uuid;

use crate::db::{self, AdminRow};

pub const SESSION_TTL_HOURS: i64 = 12 * 24;
pub const LOGIN_MAX_FAILS: u32 = 5;
pub const LOGIN_WINDOW: Duration = Duration::from_secs(600);
pub const LOGIN_LOCK: Duration = Duration::from_secs(900);
const LOGIN_MAX_KEYS: usize = 4096;

#[derive(Clone, Copy)]
struct FailState {
    count: u32,
    first: Instant,
    locked_until: Option<Instant>,
}

fn fail_table() -> &'static Mutex<HashMap<String, FailState>> {
    static TABLE: OnceLock<Mutex<HashMap<String, FailState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn login_allowed(key: &str) -> bool {
    let now = Instant::now();
    let mut table = match fail_table().lock() {
        Ok(t) => t,
        // mutex 中毒说明上游发生过 panic，此时拒绝登录比放行更安全。
        // 修复人员需重启进程清除中毒状态。
        Err(_) => {
            tracing::error!("login fail table mutex poisoned — denying login");
            return false;
        }
    };
    table.retain(|_, s| {
        now.saturating_duration_since(s.first) < LOGIN_WINDOW
            || s.locked_until.is_some_and(|until| until > now)
    });
    match table.get(key) {
        Some(state) => {
            if let Some(until) = state.locked_until {
                if until > now {
                    return false;
                }
            }
            if now.saturating_duration_since(state.first) >= LOGIN_WINDOW {
                table.remove(key);
                return true;
            }
            state.count < LOGIN_MAX_FAILS
        }
        None => true,
    }
}

pub fn login_failed(key: &str) {
    let now = Instant::now();
    let mut table = match fail_table().lock() {
        Ok(t) => t,
        Err(_) => return,
    };
    evict_for_capacity(&mut table, now);
    let entry = table.entry(key.to_string()).or_insert(FailState {
        count: 0,
        first: now,
        locked_until: None,
    });
    if now.saturating_duration_since(entry.first) >= LOGIN_WINDOW {
        entry.count = 0;
        entry.first = now;
        entry.locked_until = None;
    }
    entry.count += 1;
    if entry.count >= LOGIN_MAX_FAILS {
        entry.locked_until = Some(now + LOGIN_LOCK);
    }
}

pub fn login_succeeded(key: &str) {
    if let Ok(mut table) = fail_table().lock() {
        table.remove(key);
    }
}

/// 失败表达到容量上限时的淘汰策略。
///
/// 绝不再 `clear()` 整表：一次随机用户名的失败洪水会把所有已锁定账号
/// 一并解封（评审 D-09）。这里只淘汰过期项与最旧的未锁定项，仍处于
/// 锁定窗口内的条目始终保留；若全部条目都在锁定中则允许表暂时超出上限
/// （上限本身有界，且锁定数量受失败率限制）。
fn evict_for_capacity(table: &mut HashMap<String, FailState>, now: Instant) {
    if table.len() < LOGIN_MAX_KEYS {
        return;
    }
    table.retain(|_, s| {
        s.locked_until.is_some_and(|until| until > now)
            || now.saturating_duration_since(s.first) < LOGIN_WINDOW
    });
    if table.len() < LOGIN_MAX_KEYS {
        return;
    }
    let mut oldest: Vec<(String, Instant)> = table
        .iter()
        .filter(|(_, s)| !s.locked_until.is_some_and(|until| until > now))
        .map(|(k, s)| (k.clone(), s.first))
        .collect();
    oldest.sort_by_key(|(_, first)| *first);
    // 预留一个槽位给即将插入的新 key。
    let excess = table.len() - LOGIN_MAX_KEYS + 1;
    for (key, _) in oldest.into_iter().take(excess) {
        table.remove(&key);
    }
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("hash password: {e}"))?
        .to_string();
    Ok(hash)
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn validate_username(raw: &str) -> anyhow::Result<String> {
    let name = raw.trim();
    if name.len() < 3 || name.len() > 32 {
        anyhow::bail!("用户名长度须为 3–32 个字符");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        anyhow::bail!("用户名仅允许字母、数字、下划线和短横线");
    }
    Ok(name.to_string())
}

pub fn validate_password(raw: &str) -> anyhow::Result<()> {
    if raw.chars().count() < 8 {
        anyhow::bail!("密码至少 8 位");
    }
    if raw.len() > 128 {
        anyhow::bail!("密码过长");
    }
    Ok(())
}

pub fn new_session_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub fn new_csrf_token() -> String {
    Uuid::new_v4().simple().to_string()
}

pub fn permissions(role: &str) -> Vec<&'static str> {
    match role {
        "observer" => vec!["view"],
        "support" => vec![
            "view",
            "start",
            "stop",
            "console",
            "logs",
            "players",
            "players.detail",
            "players.kick",
            "players.ban",
            "players.pardon",
            "players.whitelist",
            "rcon",
            "backups",
            "backups.read",
            "netops.view",
        ],
        "developer" => vec![
            "view",
            "console",
            "logs",
            "files",
            "files.read",
            "files.write",
            "plugins",
            "plugins.read",
            "plugins.install",
            "backups.read",
            "start",
            "stop",
            "rcon",
        ],
        "admin" => vec![
            "view",
            "start",
            "stop",
            "console",
            "logs",
            "files",
            "files.read",
            "files.write",
            "plugins",
            "plugins.read",
            "plugins.install",
            "players",
            "players.detail",
            "players.kick",
            "players.ban",
            "players.pardon",
            "players.op",
            "players.deop",
            "players.whitelist",
            "players.gamemode",
            "players.teleport",
            "players.give",
            "players.effect",
            "players.kill",
            "players.clear",
            "rcon",
            "rcon.setup",
            "backups",
            "backups.read",
            "settings",
            "instances.manage",
            "automations",
            "netops.view",
            "netops.write",
            "nodes",
        ],
        // 插件受限角色（评审 D-03）：`COCKTAIL_PLUGIN_TOKEN` / data/.plugin-token
        // 不再等价于超管，只授予实例/文件/插件/玩家等受控能力。
        // 注意：路径白名单在 lib.rs 的 auth_middleware 中额外收紧
        // （仅 /instances 前缀、/nodes 只读、/events、/tutorials、/health）。
        // nodes（只读）保留是为了不打断插件通过 SDK 读取节点列表。
        "plugin" => vec![
            "view",
            "start",
            "stop",
            "console",
            "logs",
            "files",
            "files.read",
            "files.write",
            "plugins",
            "plugins.read",
            "plugins.install",
            "players",
            "players.detail",
            "players.kick",
            "players.ban",
            "players.whitelist",
            "rcon",
            "backups.read",
            "netops.view",
            "nodes",
            // 内置 GameOps 插件需要创建实例（仅 create / update / apply-spec），
            // 删除实例等仍要求 settings，插件继续被拒。
            "instances.manage",
        ],
        // 超管显式分支：包含全部权限，含 users 与 2fa.manage。
        // 注意 can() 已对 "superadmin" 直接放行，这里只是 permissions() 的返回值。
        "superadmin" => vec![
            "view",
            "start",
            "stop",
            "console",
            "logs",
            "files",
            "files.read",
            "files.write",
            "plugins",
            "plugins.install",
            "players",
            "players.detail",
            "players.kick",
            "players.ban",
            "players.pardon",
            "players.op",
            "players.deop",
            "players.whitelist",
            "players.gamemode",
            "players.teleport",
            "players.give",
            "players.effect",
            "players.kill",
            "players.clear",
            "rcon",
            "rcon.setup",
            "backups",
            "settings",
            "instances.manage",
            "automations",
            "netops.view",
            "netops.write",
            "nodes",
            "nodes.manage",
            "users",
            "2fa.manage",
        ],
        // 未知角色 fail-closed：仅授予最小 view 权限，
        // 防止 DB 中出现非法 role 字符串时静默获得超管级权限。
        _ => vec!["view"],
    }
}

pub fn can(role: &str, perm: &str) -> bool {
    if role == "superadmin" {
        return true;
    }
    if perm.is_empty() || perm == "view" {
        return true;
    }
    permissions(role).iter().any(|p| *p == perm)
}

pub fn setup_required(conn: &Connection) -> anyhow::Result<bool> {
    Ok(db::superadmin(conn)?.is_none())
}

pub fn create_session(conn: &Connection, admin: &AdminRow) -> anyhow::Result<(String, String)> {
    let token = new_session_token();
    let csrf = new_csrf_token();
    let now = chrono::Utc::now().to_rfc3339();
    let expires = (chrono::Utc::now() + chrono::Duration::hours(SESSION_TTL_HOURS)).to_rfc3339();
    db::insert_session(conn, &token, admin.id, &now, &expires, &csrf)?;
    Ok((token, csrf))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unlocked(now: Instant) -> FailState {
        FailState {
            count: 1,
            first: now,
            locked_until: None,
        }
    }

    #[test]
    fn plugin_role_is_restricted() {
        // 受控能力保留
        assert!(can("plugin", "view"));
        assert!(can("plugin", "start"));
        assert!(can("plugin", "stop"));
        assert!(can("plugin", "console"));
        assert!(can("plugin", "files.write"));
        assert!(can("plugin", "rcon"));
        assert!(can("plugin", "nodes")); // 只读节点保留
        assert!(can("plugin", "instances.manage")); // GameOps 创建实例
        // 超管/设置类能力必须拒绝
        assert!(!can("plugin", "settings"));
        assert!(!can("plugin", "users"));
        assert!(!can("plugin", "2fa.manage"));
        assert!(!can("plugin", "nodes.manage"));
        assert!(!can("plugin", "automations"));
        assert!(!can("plugin", "backups"));
        assert!(!can("plugin", "players.op"));
        assert!(!can("plugin", "players.pardon"));
    }

    #[test]
    fn capacity_eviction_never_unlocks_existing_lock() {
        let now = Instant::now();
        let mut table = HashMap::new();
        // 已锁定账号：淘汰时绝不能被清掉，否则失败洪水可绕过锁定。
        table.insert(
            "victim".to_string(),
            FailState {
                count: LOGIN_MAX_FAILS,
                first: now - Duration::from_secs(1),
                locked_until: Some(now + LOGIN_LOCK),
            },
        );
        for i in 0..LOGIN_MAX_KEYS {
            table.insert(format!("flood-{i}"), unlocked(now));
        }
        assert_eq!(table.len(), LOGIN_MAX_KEYS + 1);

        evict_for_capacity(&mut table, now);

        assert!(table.len() <= LOGIN_MAX_KEYS);
        let victim = table
            .get("victim")
            .expect("locked entry must survive eviction");
        assert!(victim.locked_until.is_some_and(|until| until > now));
    }

    #[test]
    fn eviction_drops_expired_entries_first() {
        let now = Instant::now();
        let mut table = HashMap::new();
        // 过期且未锁定的条目最该被淘汰。
        table.insert(
            "expired".to_string(),
            FailState {
                count: 1,
                first: now - LOGIN_WINDOW - Duration::from_secs(1),
                locked_until: None,
            },
        );
        for i in 0..LOGIN_MAX_KEYS {
            table.insert(format!("active-{i}"), unlocked(now));
        }
        evict_for_capacity(&mut table, now);
        assert!(!table.contains_key("expired"));
        assert!(table.len() <= LOGIN_MAX_KEYS);
    }
}
