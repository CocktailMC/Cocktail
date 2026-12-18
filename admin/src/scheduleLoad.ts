export function scheduleLoad(load: () => void, intervalMs?: number) {
  // Skip the first request if the effect was already disposed (including StrictMode remounts).
  let disposed = false
  queueMicrotask(() => {
    if (!disposed) load()
  })
  const timer = intervalMs ? setInterval(load, intervalMs) : undefined
  return () => {
    disposed = true
    clearInterval(timer)
  }
}
