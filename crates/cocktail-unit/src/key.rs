use crate::JobAction;

/// 幂等键上限。超过后折叠为 `action:hash`，避免 SQLite 索引过长。
pub const MAX_KEY_LEN: usize = 200;

/// 生成稳定幂等键：`<action>:<unit>:<generation>:<trigger>`。
///
/// 同一 Unit 的同一代次、同一触发源只会产生一个 Job。客户端可通过
/// `Idempotency-Key` 显式指定 trigger 来获得"重试不重复执行"的语义。
pub fn idempotency_key(action: JobAction, unit: &str, generation: u64, trigger: &str) -> String {
    let unit = clean(unit);
    let trigger = {
        let t = clean(trigger);
        if t.is_empty() { "auto".to_string() } else { t }
    };
    let raw = format!("{}:{}:{}:{}", action.as_str(), unit, generation, trigger);
    if raw.chars().count() <= MAX_KEY_LEN {
        raw
    } else {
        format!("{}:{:016x}", action.as_str(), fnv1a64(raw.as_bytes()))
    }
}

fn clean(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .replace('|', "/")
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_stable() {
        let a = idempotency_key(JobAction::Backup, "mc-survival", 3, "cron-04:00");
        let b = idempotency_key(JobAction::Backup, "mc-survival", 3, "cron-04:00");
        assert_eq!(a, b);
        assert_eq!(a, "backup:mc-survival:3:cron-04:00");
    }

    #[test]
    fn key_varies_by_generation_and_trigger() {
        let base = idempotency_key(JobAction::Backup, "mc", 1, "manual");
        assert_ne!(base, idempotency_key(JobAction::Backup, "mc", 2, "manual"));
        assert_ne!(
            base,
            idempotency_key(JobAction::Backup, "mc", 1, "client:abc")
        );
        assert_ne!(
            base,
            idempotency_key(JobAction::Activate, "mc", 1, "manual")
        );
    }

    #[test]
    fn empty_trigger_is_auto() {
        assert_eq!(
            idempotency_key(JobAction::Activate, "mc", 1, "   "),
            "activate:mc:1:auto"
        );
    }

    #[test]
    fn long_key_is_folded() {
        let long = "x".repeat(400);
        let key = idempotency_key(JobAction::Backup, "mc", 1, &long);
        assert!(key.chars().count() <= MAX_KEY_LEN);
        assert!(key.starts_with("backup:"));
        assert_eq!(key.len(), "backup:".len() + 16);
    }

    #[test]
    fn control_chars_are_stripped() {
        let key = idempotency_key(JobAction::Backup, "m\u{7}c", 1, "a\nb");
        assert_eq!(key, "backup:mc:1:ab");
    }
}
