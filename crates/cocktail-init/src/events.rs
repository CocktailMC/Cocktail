//! 全局事件出口：handler 侧任意位置可调 [`emit`]，把 Event 回推给 control。
//!
//! 这里用进程级 broadcast：embedded 模式只有一个连接，detached manager
//! 可能先后/并发接受多个连接；每个 `Server::run` 订阅同一广播，把事件写到
//! 自己的 writer。没有任何连接时事件被丢弃（control 重连后靠 reattach 对账），
//! 不阻塞 handler。
//!
//! `emit` 同步、非阻塞：handler 在 async 上下文里调用，不能 `blocking_send`。

use std::sync::OnceLock;

use tokio::sync::broadcast;

use crate::proto::Event;

static EVENTS: OnceLock<broadcast::Sender<Event>> = OnceLock::new();

fn sender() -> &'static broadcast::Sender<Event> {
    EVENTS.get_or_init(|| broadcast::channel(2048).0)
}

/// 订阅进程级事件流。每个连接消费自己的 receiver。
pub(crate) fn subscribe() -> broadcast::Receiver<Event> {
    sender().subscribe()
}

/// 全局事件出口：任意 handler 可调用。无订阅者时静默丢弃。
pub fn emit(method: &str, params: serde_json::Value) {
    let _ = sender().send(Event::new(method, params));
}
