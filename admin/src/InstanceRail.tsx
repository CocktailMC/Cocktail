import { can } from './api'
import type { Task } from './taskModel'
import { useEffect, useRef, useState, type ReactNode } from 'react'
import type { Instance, InstanceStatus, PanelEvent } from './api'

const STATUS_LABEL: Record<InstanceStatus, string> = {
  created: '已创建',
  starting: '启动中',
  running: '运行中',
  stopping: '停止中',
  stopped: '已停止',
  crashed: '崩溃',
}

type Props = {
  runningTasks: Task[]
  tasks: ReactNode
  instances: Instance[]
  selectedId: string | null
  events: PanelEvent[]
  names: Map<string, string>
  onSelect: (id: string) => void
  onCreate: () => void
}

function fillWidth(inst: Instance): number {
  if (inst.status === 'stopped' || inst.status === 'created') return 0
  const used = inst.last_metrics?.memory_mib
  const total = inst.spec.memory_mib
  // 没有真实采样时返回 0：不再用 40% / 12% 的装饰性填充冒充负载。
  if (used == null || !total) return 0
  return Math.max(4, Math.min(100, (used / total) * 100))
}

export default function InstanceRail({
  instances,
  selectedId,
  events,
  tasks,
  runningTasks,
  names,
  onSelect,
  onCreate,
}: Props) {
  const crashed = instances.filter((i) => i.status === 'crashed').length
  const running = instances.filter((i) => i.status === 'running').length
  const stopped = instances.filter((i) => i.status === 'stopped' || i.status === 'created').length

  const [expanded, setExpanded] = useState(false)
  const [search, setSearch] = useState('')
  const [status, setStatus] = useState('all')
  const work = new Map<string, string[]>()
  for (const task of runningTasks) {
    for (const id of task.targets) {
      const titles = work.get(id) ?? []
      titles.push(task.title)
      work.set(id, titles)
    }
  }
  const terms = search.trim().toLowerCase().split(/\s+/)
  const visible = instances.filter(({ id, spec, node_id, status: state }) => {
    if (status === 'busy' ? !work.has(id) : status !== 'all' && status !== state) return false
    const text = [id, spec.name, spec.port, spec.core, spec.group, node_id, spec.node_id, ...(spec.tags ?? [])]
      .join(' ').toLowerCase()
    return terms.every(term => text.includes(term))
  })

  const current = useRef<HTMLButtonElement>(null)
  const selectedVisible = visible.some(inst => inst.id === selectedId)
  useEffect(() => {
    const item = current.current
    const list = item?.parentElement
    if (!item || !list) return
    // Keep navigation local to the rail so the console never jumps.
    const reveal = () => {
      const rect = item.getBoundingClientRect()
      const bounds = list.getBoundingClientRect()
      if (rect.left < bounds.left || rect.right > bounds.right) list.scrollLeft += rect.left - bounds.left - 9
      if (rect.top < bounds.top) list.scrollTop += rect.top - bounds.top
      else if (rect.bottom > bounds.bottom) list.scrollTop += rect.bottom - bounds.bottom
    }
    reveal()
    window.addEventListener('resize', reveal)
    return () => window.removeEventListener('resize', reveal)
  }, [selectedId, selectedVisible, search, status, expanded])

  return (
    <aside className="rail" aria-label="机群" data-expanded={expanded}>
      <div className="fleet-head">
        <div className="fleet-head-row">
          <h2 className="fleet-title">机群</h2>
          <button type="button" className="rail-toggle" aria-expanded={expanded}
            aria-controls="rail-list" onClick={() => setExpanded(!expanded)}>
            {expanded ? '收起机群' : selectedId ? '切换实例' : '查找实例'} · {instances.length}
          </button>
          {can('instances.manage') && <button type="button" className="create-btn" onClick={() => { setExpanded(false); onCreate() }}>
            创建实例
          </button>}
        </div>
        <p className="fleet-counts">
          运行 <strong>{running}</strong>
          {' · '}停止 <strong>{stopped}</strong>
          {' · '}崩溃{' '}
          <strong className={crashed > 0 ? 'crash-n' : undefined}>{crashed}</strong>
        </p>
        <div className="fleet-find">
          <input type="search" aria-label="搜索机群实例" placeholder="名称、节点、端口"
            value={search} onChange={e => setSearch(e.target.value)} />
          <select aria-label="筛选机群状态" value={status} onChange={e => setStatus(e.target.value)}>
            <option value="all">全部</option>
            <option value="busy">有任务</option>
            {Object.entries(STATUS_LABEL).map(([value,label]) =>
              <option key={value} value={value}>{label}</option>)}
          </select>
        </div>
        {(search || status !== 'all') && <div className="fleet-result">
          <span role="status">匹配 {visible.length} / {instances.length}</span>
          <button type="button" onClick={() => { setSearch(''); setStatus('all') }}>清除筛选</button>
        </div>}
      </div>

      <div id="rail-list" className="rail-list">
        {instances.length === 0 ? (
          <p className="rail-empty">暂无实例</p>
        ) : !visible.length ? (
          <p className="rail-empty">没有匹配的实例</p>
        ) : (
          visible.map((inst) => {
            const titles = work.get(inst.id)
            const node = inst.node_id || inst.spec.node_id
            const tps = inst.last_metrics?.tps
            const live = inst.status === 'running'
            const crash = inst.status === 'crashed'
            const memPct = fillWidth(inst)
            const hasSample = inst.last_metrics != null
            return (
              <button
                key={inst.id}
                ref={inst.id === selectedId ? current : undefined}
                type="button"
                className={inst.id === selectedId ? 'inst is-current' : 'inst'}
                data-status={inst.status}
                aria-current={inst.id === selectedId ? 'true' : undefined}
                onClick={() => { setExpanded(false); onSelect(inst.id) }}
              >
                {crash ? (
                  <span className="crash-mark" aria-hidden />
                ) : (
                  <span className="inst-dot" aria-hidden />
                )}
                <span className="inst-name">{inst.spec.name}</span>
                <span className="inst-spark">
                  {live && tps != null ? (
                    tps.toFixed(2)
                  ) : crash ? (
                    '!'
                  ) : live && hasSample ? (
                    'TPS —'
                  ) : (
                    '—'
                  )}
                </span>
                <span className="inst-sub" title={[node, inst.spec.port, inst.spec.core].filter(Boolean).join(' · ')}>
                  {node && node !== 'local' ? node + ' · ' : ''}:{inst.spec.port} · {inst.spec.core}
                  {crash ? ` · ${STATUS_LABEL.crashed}` : ''}
                  {inst.reattached && live ? ' · 已接管' : ''}
                  {!hasSample && live ? ' · 无采样' : ''}
                </span>
                {titles && <span className="inst-work" title={titles.join('、')}>
                  {titles.length > 1 ? titles.length + ' 个任务' : titles[0]} · 进行中
                </span>}
                <span
                  className="inst-fill"
                  aria-hidden
                  title={hasSample ? `内存 ${Math.round(memPct)}%` : '无采样'}
                >
                  <span style={{ width: `${memPct}%` }} />
                </span>
              </button>
            )
          })
        )}
      </div>

      <div className="events-rail">
        {tasks}
        <p>事件</p>
        {events.length === 0 ? (
          <p className="rail-empty">暂无事件</p>
        ) : (
          <ul>
            {events.slice(0, 4).map((ev) => (
              <li key={ev.id} className={ev.level === 'ok' ? undefined : 'bad'}>
                <b>
                  {ev.instance_id
                    ? names.get(ev.instance_id) ?? ev.instance_id.slice(0, 8)
                    : '控制面'}
                </b>{' '}
                {ev.title}
              </li>
            ))}
          </ul>
        )}
      </div>
    </aside>
  )
}
