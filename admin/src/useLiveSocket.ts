import { useEffect, useRef, useState } from 'react'

/**
 * 带指数退避重连的只读 WebSocket。
 *
 * 控制面重启 / 网络抖动后浏览器不会自动恢复 WS：这里的 `onclose` 会把
 * `liveDown` 置为 true（用于顶部横幅），并按 1s → 2s → 4s …（上限 30s）
 * 的间隔重连；重连成功且此前确实断过时调用 `onReconnect`（刷新列表 /
 * 回填日志）。组件卸载或 url 变化时会主动关闭连接并清掉定时器。
 */

export type LiveSocketOptions = {
  /** 连接地址；传 null 表示当前不需要连接（例如未选中实例）。 */
  url: string | null
  /** 是否启用；false 时不建连并清掉断线状态。 */
  enabled?: boolean
  /** 每条消息的原始文本（调用方自行 JSON.parse）。 */
  onMessage: (data: string) => void
  /** 断开后重连成功时触发一次；首次建连不会触发。 */
  onReconnect?: () => void
}

const BASE_DELAY_MS = 1000
const MAX_DELAY_MS = 30000
const MAX_ATTEMPT = 10

export function useLiveSocket({
  url,
  enabled = true,
  onMessage,
  onReconnect,
}: LiveSocketOptions): boolean {
  const [liveDown, setLiveDown] = useState(false)
  const messageRef = useRef(onMessage)
  const reconnectRef = useRef(onReconnect)
  messageRef.current = onMessage
  reconnectRef.current = onReconnect

  useEffect(() => {
    if (!enabled || !url) {
      setLiveDown(false)
      return
    }
    let disposed = false
    let socket: WebSocket | null = null
    let timer: ReturnType<typeof setTimeout> | null = null
    let attempt = 0
    let wasDown = false

    const schedule = () => {
      if (disposed || timer != null) return
      const delay = Math.min(MAX_DELAY_MS, BASE_DELAY_MS * 2 ** attempt)
      attempt = Math.min(attempt + 1, MAX_ATTEMPT)
      timer = setTimeout(() => {
        timer = null
        connect()
      }, delay)
    }

    const connect = () => {
      if (disposed) return
      let ws: WebSocket
      try {
        ws = new WebSocket(url)
      } catch {
        schedule()
        return
      }
      socket = ws
      ws.onopen = () => {
        if (disposed) return
        attempt = 0
        setLiveDown(false)
        if (wasDown) {
          wasDown = false
          reconnectRef.current?.()
        }
      }
      ws.onmessage = (ev) => {
        if (disposed) return
        messageRef.current(String(ev.data))
      }
      ws.onclose = () => {
        if (disposed) return
        socket = null
        wasDown = true
        setLiveDown(true)
        schedule()
      }
      // onerror 之后浏览器通常还会触发 onclose，这里不重复调度。
      ws.onerror = () => undefined
    }

    connect()

    return () => {
      disposed = true
      if (timer != null) {
        clearTimeout(timer)
        timer = null
      }
      if (socket != null) {
        socket.onclose = null
        socket.onmessage = null
        socket.onopen = null
        socket.onerror = null
        socket.close()
        socket = null
      }
    }
  }, [url, enabled])

  return liveDown
}
