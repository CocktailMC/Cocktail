import { useEffect, useMemo, useRef, useState } from 'react'
import { api, can, type JobView, type JobState, type DownloadProgress } from './api'
import { confirmDanger } from './confirm'
import { active, errorText, includeRunning, mergeTasks, type Submit, type Task } from './taskModel'

export function useTasks(enabled: boolean, refresh: () => Promise<void>) {
  const [open, setOpen] = useState(false)
  const [jobs, setJobs] = useState<JobView[]>([])
  const [local, setLocal] = useState<Task[]>([])
  const [syncError, setSyncError] = useState('')
  const [version, setVersion] = useState(0)
  const [cancelling, setCancelling] = useState('')
  const [cancelError, setCancelError] = useState('')
  const [transfers, setTransfers] = useState<(DownloadProgress & { updated: number })[]>([])
  const hasTransfers = transfers.length > 0
  useEffect(() => {
    if (!hasTransfers) return
    const timer = window.setInterval(() => {
      setTransfers(prev => prev.filter(p => Date.now() - p.updated < 60000))
    }, 10000)
    return () => window.clearInterval(timer)
  }, [hasTransfers])
  const epoch = useRef({ alive: true })
  const locks = useRef(new Set<string>())
  const reload = () => setVersion(v => v + 1)
  const readable = enabled && can('view')
  const tasks = useMemo(() => mergeTasks(local, jobs), [local, jobs])
  const running = tasks.filter(t => active(t.state))
  const pending = new Set(
    [...running, ...local.filter(t => active(t.state))].flatMap(t => t.targets),
  )

  const [wasEnabled, setWasEnabled] = useState(enabled)
  if (enabled !== wasEnabled) {
    setWasEnabled(enabled)
    if (!enabled) {
      setLocal([]); setJobs([]); setOpen(false); setSyncError('')
      setCancelling(''); setCancelError(''); setTransfers([])
    }
  }
  useEffect(() => {
    const session = { alive: true }
    epoch.current = session
    const held = locks.current
    return () => { session.alive = false; held.clear() }
  }, [enabled])

  const fast = open || running.length > 0
  useEffect(() => {
    if (!readable) return
    let alive = true
    let timer: number
    let loading = false
    async function poll() {
      if (loading || !alive) return
      window.clearTimeout(timer)
      loading = true
      try {
        const rows = await api.listJobs({ limit: 100 })
        if (!alive) return
        const older = rows.length === 100 ? await api.listJobs({ state: 'running', limit: 200 }) : []
        if (alive) {
          setJobs(includeRunning(rows, older))
          setSyncError('')
        }
      } catch (e) {
        if (alive) setSyncError(errorText(e))
      } finally {
        loading = false
        if (alive) timer = window.setTimeout(poll, document.hidden ? 30000 : fast ? 3000 : 15000)
      }
    }
    const resume = () => { if (!document.hidden) void poll() }
    timer = window.setTimeout(poll, 80)
    document.addEventListener('visibilitychange', resume)
    return () => {
      alive = false
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', resume)
    }
  }, [readable, version, fast])

  const submit: Submit = (target, title, work) => {
    const targets = Array.isArray(target) ? [...target] : [target]
    if (!enabled || !targets.length) return
    if (targets.some(id => locks.current.has(id) || pending.has(id))) {
      setOpen(true)
      return
    }
    for (const id of targets) locks.current.add(id)
    const session = epoch.current
    const key = 'ui-' + Array.from(crypto.getRandomValues(new Uint32Array(4)), n => n.toString(16).padStart(8,'0')).join('')
    const task: Task = { key, targets, title, state: 'running', started: Date.now() }
    setLocal(prev => [
      task,
      ...prev.filter(t => active(t.state)),
      ...prev.filter(t => !active(t.state)).slice(0, 49),
    ])
    reload()
    const finish = (state: JobState, note?: string) => {
      if (!session.alive) return
      for (const id of targets) locks.current.delete(id)
      setLocal(prev => prev.map(t => t.key === key ? { ...t, state, note, ended: Date.now() } : t))
      reload()
      void refresh().catch(() => undefined)
    }
    void Promise.resolve().then(() => work(key)).then(
      result => finish('succeeded', typeof result === 'string' ? result : undefined),
      e => finish('failed', errorText(e)),
    )
  }

  async function cancel(job: JobView) {
    if (!can('settings') || cancelling || !active(job.state) || job.state === 'cancelling') return
    if (!confirmDanger({ title: '取消任务？', detail: job.unit + ' · ' + job.action + '。已执行的步骤不会回滚。' })) return
    const session = epoch.current
    setCancelling(job.id); setCancelError('')
    try {
      const next = await api.cancelJob(job.id)
      if (session.alive) setJobs(prev => prev.map(j => j.id === job.id ? next : j))
    } catch (e) {
      if (session.alive) setCancelError(errorText(e))
    } finally {
      if (session.alive) { setCancelling(''); reload() }
    }
  }

  function transfer(progress: DownloadProgress) {
    setTransfers(prev => {
      const rest = prev.filter(p => p.id !== progress.id)
      return progress.phase === 'done' || progress.phase === 'failed' ? rest : [{ ...progress, updated: Date.now() }, ...rest].slice(0, 10)
    })
  }
  return { tasks, jobs, running, pending, open, setOpen, submit, reload, syncError, cancel,
    cancelling, cancelError, transfers, transfer, readable }
}
export type TaskCenter = ReturnType<typeof useTasks>
