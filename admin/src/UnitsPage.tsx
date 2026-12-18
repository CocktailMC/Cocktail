import { scheduleLoad } from './scheduleLoad'
import { Fragment, useEffect, useEffectEvent, useState } from 'react'
import {
  api,
  can,
  type JobState,
  type JobView,
  type UnitActionDef,
  type UnitDriverDef,
  type UnitLogsResponse,
  type UnitTemplateDef,
  type UnitView,
} from './api'
import { confirmDanger } from './confirm'

type Props = {
  onBack: () => void
  onError: (msg: string | null) => void
}

type Pane = 'units' | 'jobs'

type LogsState = {
  unitId: string
  loading: boolean
  lines: string[]
  error: string | null
}

type ActionsState = {
  unitId: string
  defs: UnitActionDef[]
}

const JOB_CANCELLABLE: ReadonlySet<JobState> = new Set<JobState>([
  'queued',
  'blocked',
  'ready',
  'leased',
  'dispatched',
  'running',
  'cancelling',
  'unknown',
])

const JOB_STATE_LABEL: Record<JobState, string> = {
  queued: '排队中',
  blocked: '阻塞',
  ready: '就绪',
  leased: '已租约',
  dispatched: '已派发',
  running: '运行中',
  cancelling: '取消中',
  succeeded: '成功',
  failed: '失败',
  timed_out: '超时',
  cancelled: '已取消',
  unknown: '未知',
  superseded: '已替代',
}

function timeText(iso?: string | null): string {
  if (!iso) return '—'
  const t = Date.parse(iso)
  if (!Number.isFinite(t)) return iso
  return new Date(t).toLocaleString('zh-CN', { hour12: false })
}

function unitStateText(unit: UnitView): string {
  const st = unit.state
  if (!st) return '—'
  return `${st.active_state}/${st.sub_state}`
}

function healthyText(unit: UnitView): string {
  const h = unit.state?.healthy
  if (h == null) return '—'
  return h ? '健康' : '异常'
}

function normalizeLogs(res: UnitLogsResponse): string[] {
  if (Array.isArray(res)) return res.map((line) => String(line))
  if (res && Array.isArray(res.lines)) return res.lines.map((line) => String(line))
  return []
}

export default function UnitsPage({ onBack, onError }: Props) {
  const [pane, setPane] = useState<Pane>('units')
  const [units, setUnits] = useState<UnitView[]>([])
  const [jobs, setJobs] = useState<JobView[]>([])
  const [drivers, setDrivers] = useState<UnitDriverDef[]>([])
  const [templates, setTemplates] = useState<UnitTemplateDef[]>([])
  const [loading, setLoading] = useState(false)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [expanded, setExpanded] = useState<string | null>(null)
  const [logs, setLogs] = useState<LogsState | null>(null)
  const [actions, setActions] = useState<ActionsState | null>(null)
  const [busyId, setBusyId] = useState<string | null>(null)

  const load = async () => {
    setLoading(true)
    setLoadError(null)
    try {
      const [unitList, driverList, templateList, jobList] = await Promise.all([
        api.listUnits(),
        api.listUnitDrivers().catch(() => [] as UnitDriverDef[]),
        api.listUnitTemplates().catch(() => [] as UnitTemplateDef[]),
        api.listJobs({ limit: 100 }),
      ])
      setUnits(unitList)
      setDrivers(driverList)
      setTemplates(templateList)
      setJobs(jobList)
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e)
      setLoadError(msg)
      onError(msg)
    } finally {
      setLoading(false)
    }
  }

  const loadOnChange = useEffectEvent(() => {
    void load()
  })
  useEffect(() => scheduleLoad(() => loadOnChange()), [])

  const loadUnitExtras = async (id: string) => {
    setLogs({ unitId: id, loading: true, lines: [], error: null })
    try {
      const res = await api.listUnitLogs(id, 200)
      setLogs({ unitId: id, loading: false, lines: normalizeLogs(res), error: null })
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e)
      // 后端尚未提供日志端点时（404/未实现），按「无日志」处理而不是报错。
      const missing = /404|not found|未找到/i.test(msg)
      setLogs({
        unitId: id,
        loading: false,
        lines: [],
        error: missing ? null : msg,
      })
    }
    try {
      const defs = await api.listUnitActions(id)
      setActions({ unitId: id, defs })
    } catch {
      setActions({ unitId: id, defs: [] })
    }
  }

  const toggleExpand = (id: string) => {
    if (expanded === id) {
      setExpanded(null)
      setLogs(null)
      setActions(null)
      return
    }
    setExpanded(id)
    void loadUnitExtras(id)
  }

  const runUnitOp = async (
    unit: UnitView,
    op: 'activate' | 'deactivate',
  ) => {
    const verb = op === 'activate' ? '启动' : '停止'
    const ok = confirmDanger({
      title: `${verb} Unit「${unit.name || unit.id}」？`,
      detail:
        op === 'activate'
          ? '将按 desired=active 由对应 Driver 拉起进程/容器，并可能占用端口。'
          : '将按 desired=inactive 停止该 Unit；若 Driver 配置为强制停止，进程会被直接结束。',
    })
    if (!ok) return
    setBusyId(unit.id)
    onError(null)
    try {
      if (op === 'activate') await api.activateUnit(unit.id)
      else await api.deactivateUnit(unit.id)
      const fresh = await api.getUnit(unit.id)
      setUnits((prev) => prev.map((u) => (u.id === fresh.id ? fresh : u)))
    } catch (e) {
      onError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusyId(null)
    }
  }

  const invokeAction = async (unit: UnitView, def: UnitActionDef) => {
    let params: Record<string, unknown> = {}
    const schema = def.schema as
      | { required?: string[]; properties?: Record<string, unknown> }
      | undefined
    const required = Array.isArray(schema?.required) ? schema.required : []
    if (required.includes('command')) {
      const command = window.prompt(`执行「${def.name}」：请输入命令`, '')
      if (command == null) return
      if (!command.trim()) return
      params = { command: command.trim() }
    } else if (required.length > 0) {
      onError(`该动作需要参数（${required.join(', ')}），当前只读控制台暂不支持。`)
      return
    }
    setBusyId(unit.id)
    onError(null)
    try {
      await api.invokeUnitAction(unit.id, def.name, params)
    } catch (e) {
      onError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusyId(null)
    }
  }

  const cancelJob = async (job: JobView) => {
    if (
      !confirmDanger({
        title: `取消 Job ${job.id.slice(0, 12)}？`,
        detail: `Unit ${job.unit} · 动作 ${job.action}。取消后不会回滚已执行的部分。`,
      })
    ) {
      return
    }
    setBusyId(job.id)
    onError(null)
    try {
      await api.cancelJob(job.id)
      setJobs(await api.listJobs({ limit: 100 }))
    } catch (e) {
      onError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusyId(null)
    }
  }

  const mayStart = can('start')
  const mayStop = can('stop')
  const mayInvoke = can('settings')
  const mayCancel = can('settings')

  return (
    <div className="page-flow">
      <div className="page-head">
        <div>
          <p className="page-eyebrow">控制面</p>
          <h2 className="page-title">Units / Job</h2>
        </div>
        <div className="actions">
          <button
            type="button"
            className="btn btn-ghost"
            disabled={loading}
            onClick={() => void load()}
          >
            {loading ? '刷新中…' : '刷新'}
          </button>
          <button type="button" className="btn btn-ghost" onClick={onBack}>
            返回主界面
          </button>
        </div>
      </div>

      <p className="meta" style={{ marginBottom: '0.75rem' }}>
        通用 Unit 平台（process / container Driver）与 Job 记录。这里以观测为主：
        启动/停止按 <code>start</code> / <code>stop</code> 权限控制，Job 取消与
        Driver 动作需要 <code>settings</code> 权限。Minecraft 实例也会以 unit: 前缀
        出现在列表中，请优先在实例页操作。
      </p>

      <div className="actions" style={{ marginBottom: '0.75rem' }}>
        <button
          type="button"
          className={pane === 'units' ? 'btn btn-primary' : 'btn btn-ghost'}
          onClick={() => setPane('units')}
        >
          Units（{units.length}）
        </button>
        <button
          type="button"
          className={pane === 'jobs' ? 'btn btn-primary' : 'btn btn-ghost'}
          onClick={() => {
            setPane('jobs')
            void load()
          }}
        >
          Jobs（{jobs.length}）
        </button>
      </div>

      {loadError && (
        <div className="error-banner" role="alert">
          <span>加载失败：{loadError}</span>
          <button type="button" aria-label="关闭" onClick={() => setLoadError(null)}>
            ×
          </button>
        </div>
      )}

      {loading && units.length === 0 && jobs.length === 0 ? (
        <div className="card-panel">
          <p className="empty">正在加载 Unit / Job 数据…</p>
        </div>
      ) : pane === 'units' ? (
        <div className="card-panel">
          {units.length === 0 ? (
            <p className="empty">还没有通用 Unit。可通过 API 或模板创建，创建后会显示在这里。</p>
          ) : (
            <table className="data-table">
              <thead>
                <tr>
                  <th>ID</th>
                  <th>类型</th>
                  <th>Driver</th>
                  <th>期望</th>
                  <th>状态</th>
                  <th>健康</th>
                  <th>更新时间</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {units.map((u) => {
                  const open = expanded === u.id
                  return (
                    <Fragment key={u.id}>
                      <tr>
                        <td>
                          <code className="mono" title={u.id}>
                            {u.name || u.id}
                          </code>
                          {u.name && <div className="meta mono">{u.id}</div>}
                        </td>
                        <td>{u.kind}</td>
                        <td className="mono">{u.driver}</td>
                        <td>{u.desired}</td>
                        <td>
                          {unitStateText(u)}
                          {u.state?.last_error && (
                            <div className="meta" title={u.state.last_error}>
                              {u.state.last_error}
                            </div>
                          )}
                        </td>
                        <td className={u.state?.healthy === false ? 'v bad' : undefined}>
                          {healthyText(u)}
                        </td>
                        <td className="meta">{timeText(u.updated_at)}</td>
                        <td className="actions">
                          <button
                            type="button"
                            className="link-btn"
                            aria-expanded={open}
                            onClick={() => toggleExpand(u.id)}
                          >
                            {open ? '收起' : '展开'}
                          </button>
                          {mayStart && u.desired !== 'active' && (
                            <button
                              type="button"
                              className="link-btn"
                              disabled={busyId === u.id}
                              onClick={() => void runUnitOp(u, 'activate')}
                            >
                              启动
                            </button>
                          )}
                          {mayStop && u.desired === 'active' && (
                            <button
                              type="button"
                              className="link-btn danger"
                              disabled={busyId === u.id}
                              onClick={() => void runUnitOp(u, 'deactivate')}
                            >
                              停止
                            </button>
                          )}
                        </td>
                      </tr>
                      {open && (
                        <tr>
                          <td colSpan={8}>
                            <div className="card-panel" style={{ marginTop: '0.5rem' }}>
                              <h3 className="card-title">Spec</h3>
                              <pre
                                className="console"
                                style={{ whiteSpace: 'pre-wrap', maxHeight: 220 }}
                              >
                                {JSON.stringify(u.spec, null, 2)}
                              </pre>
                              <h3 className="card-title" style={{ marginTop: '0.75rem' }}>
                                实例
                              </h3>
                              {u.instances.length === 0 ? (
                                <p className="meta">没有运行实例</p>
                              ) : (
                                <ul className="backup-list" style={{ paddingLeft: 0 }}>
                                  {u.instances.map((inst) => (
                                    <li
                                      key={`${u.id}-${inst.replica}-${inst.node_id ?? 'local'}`}
                                      className="meta"
                                    >
                                      副本 {inst.replica} · 节点 {inst.node_id ?? 'local'} ·{' '}
                                      {inst.active_state}/{inst.sub_state} · pid{' '}
                                      {inst.pid ?? '—'} ·{' '}
                                      {inst.healthy == null ? '健康未知' : inst.healthy ? '健康' : '异常'}
                                    </li>
                                  ))}
                                </ul>
                              )}
                              {actions?.unitId === u.id && actions.defs.length > 0 && (
                                <>
                                  <h3 className="card-title" style={{ marginTop: '0.75rem' }}>
                                    Driver 动作
                                  </h3>
                                  <div className="actions">
                                    {actions.defs.map((def) => (
                                      <button
                                        key={def.name}
                                        type="button"
                                        className="btn btn-ghost"
                                        disabled={!mayInvoke || busyId === u.id}
                                        title={def.description ?? def.name}
                                        onClick={() => void invokeAction(u, def)}
                                      >
                                        {def.name}
                                      </button>
                                    ))}
                                  </div>
                                  {!mayInvoke && (
                                    <p className="meta">当前角色没有 settings 权限，动作不可用。</p>
                                  )}
                                </>
                              )}
                              <h3 className="card-title" style={{ marginTop: '0.75rem' }}>
                                最近日志
                              </h3>
                              {logs?.unitId === u.id ? (
                                logs.loading ? (
                                  <p className="meta">加载日志…</p>
                                ) : logs.error ? (
                                  <p className="error">读取日志失败：{logs.error}</p>
                                ) : logs.lines.length === 0 ? (
                                  <p className="meta">无日志</p>
                                ) : (
                                  <pre
                                    className="console"
                                    style={{ whiteSpace: 'pre-wrap', maxHeight: 260 }}
                                  >
                                    {logs.lines.join('\n')}
                                  </pre>
                                )
                              ) : (
                                <p className="meta">展开后加载…</p>
                              )}
                            </div>
                          </td>
                        </tr>
                      )}
                    </Fragment>
                  )
                })}
              </tbody>
            </table>
          )}
        </div>
      ) : (
        <div className="card-panel">
          {jobs.length === 0 ? (
            <p className="empty">还没有 Job 记录。实例启停 / Unit 操作会生成 Job。</p>
          ) : (
            <table className="data-table">
              <thead>
                <tr>
                  <th>ID</th>
                  <th>Unit</th>
                  <th>动作</th>
                  <th>状态</th>
                  <th>创建</th>
                  <th>更新</th>
                  <th>截止</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {jobs.map((job) => {
                  const updated = job.finished_at ?? job.started_at ?? job.created_at
                  return (
                    <tr key={job.id}>
                      <td>
                        <code className="mono" title={job.id}>
                          {job.id.slice(0, 12)}
                        </code>
                      </td>
                      <td className="mono" title={job.unit}>
                        {job.unit}
                      </td>
                      <td className="mono">{job.action}</td>
                      <td
                        className={
                          job.state === 'failed' || job.state === 'timed_out'
                            ? 'v bad'
                            : undefined
                        }
                      >
                        {JOB_STATE_LABEL[job.state] ?? job.state}
                        {job.error && (
                          <div className="meta" title={job.error}>
                            {job.error}
                          </div>
                        )}
                      </td>
                      <td className="meta">{timeText(job.created_at)}</td>
                      <td className="meta">{timeText(updated)}</td>
                      <td className="meta">{timeText(job.deadline_at)}</td>
                      <td>
                        {JOB_CANCELLABLE.has(job.state) && (
                          <button
                            type="button"
                            className="link-btn danger"
                            disabled={!mayCancel || busyId === job.id}
                            onClick={() => void cancelJob(job)}
                          >
                            取消
                          </button>
                        )}
                      </td>
                    </tr>
                  )
                })}
              </tbody>
            </table>
          )}
        </div>
      )}

      <details className="card-panel" style={{ marginTop: '1rem' }}>
        <summary className="card-title" style={{ cursor: 'pointer' }}>
          Driver 与模板（只读）
        </summary>
        <div style={{ marginTop: '0.75rem' }}>
          <h3 className="card-title">Driver</h3>
          {drivers.length === 0 ? (
            <p className="meta">没有可用 Driver</p>
          ) : (
            <ul className="backup-list" style={{ paddingLeft: 0 }}>
              {drivers.map((driver) => (
                <li key={driver.id} className="meta">
                  <strong>{driver.id}</strong> · 支持类型 {driver.kinds.join(' / ')} ·
                  spec 为 JSON Schema，字段见下方模板
                </li>
              ))}
            </ul>
          )}
          <h3 className="card-title" style={{ marginTop: '0.75rem' }}>
            模板
          </h3>
          {templates.length === 0 ? (
            <p className="meta">没有内置模板</p>
          ) : (
            <ul className="backup-list" style={{ paddingLeft: 0 }}>
              {templates.map((tpl) => (
                <li key={tpl.id} className="meta">
                  <strong>{tpl.name}</strong> · {tpl.kind} / {tpl.driver}
                  {tpl.description ? ` · ${tpl.description}` : ''}
                  <pre className="console" style={{ whiteSpace: 'pre-wrap' }}>
                    {JSON.stringify(tpl.spec, null, 2)}
                  </pre>
                </li>
              ))}
            </ul>
          )}
        </div>
      </details>
    </div>
  )
}
