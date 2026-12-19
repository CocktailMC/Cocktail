import type { JobView, JobState } from './api'

export const states: Record<JobState, string> = {
  queued: '排队中', blocked: '等待条件', ready: '就绪', leased: '已分配',
  dispatched: '已派发', running: '运行中', cancelling: '取消中',
  succeeded: '成功', failed: '失败', timed_out: '超时', cancelled: '已取消',
  unknown: '状态未知', superseded: '已替代',
}
const labels: Record<string, string> = {
  activate: '启动', deactivate: '停止', restart: '重启', backup: '创建备份',
  restore: '恢复', prune: '清理', apply_config: '应用配置', run_command: '执行命令',
  place: '分配节点', migrate: '迁移', probe: '探测',
}
export const active = (state: JobState) =>
  ['queued', 'blocked', 'ready', 'leased', 'dispatched', 'running', 'cancelling'].includes(state)
export const problem = (state: JobState) => ['failed', 'timed_out', 'unknown'].includes(state)
export const owner = (unit: string) => unit.replace(/^(service|group):/, '')
export const errorText = (e: unknown) => e instanceof Error ? e.message : String(e)

export type Task = {
  key: string
  targets: string[]
  title: string
  state: JobState
  started: number
  ended?: number
  note?: string
  job?: JobView
}
type Work = (key: string) => Promise<unknown>
export type Submit = (target: string | string[], title: string, work: Work) => void

// Bind HTTP submissions to the backend's client trigger. A timestamp or a
// shared instance name cannot distinguish simultaneous jobs from other users.
export function mergeTasks(local: Task[], jobs: JobView[]): Task[] {
  const seen = new Set<string>()
  const byKey = new Map(local.map(t => [t.key, t]))
  const rows = jobs.map((job): Task => {
    const key = job.idempotency_key?.match(/:client:(ui-[0-9a-f]{32})$/)?.[1]
    const candidate = key && !seen.has(key) ? byKey.get(key) : undefined
    const id = owner(job.unit)
    const request = candidate?.targets.includes(id) ? candidate : undefined
    if (request) seen.add(request.key)
    return {
      job, key: request?.key ?? 'job:' + job.id, targets: [id],
      title: request?.title ?? labels[job.action] ?? job.action,
      state: job.state, started: Date.parse(job.created_at),
      ended: job.finished_at ? Date.parse(job.finished_at) : undefined,
      note: job.error || job.blocked_reason || undefined,
    }
  })
  return [...rows, ...local.filter(t => !seen.has(t.key))]
    .sort((a,b) => Number(active(b.state)) - Number(active(a.state)) ||
      (b.ended ?? b.started) - (a.ended ?? a.started))
}

// The recent page is ordered by creation time. Older backups can still be running.
export function includeRunning(recent: JobView[], running: JobView[]) {
  const ids = new Set(recent.map(job => job.id))
  return [...recent, ...running.filter(job => !ids.has(job.id))]
}
