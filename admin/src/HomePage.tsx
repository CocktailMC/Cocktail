import { useState } from 'react'
import type { Instance, InstanceStatus, PanelEvent } from './api'
import { can, formatBps } from './api'
import EventFeed from './EventFeed'

const STATUS_LABEL: Record<InstanceStatus, string> = {
  created: '已创建',
  starting: '启动中',
  running: '运行中',
  stopping: '停止中',
  stopped: '已停止',
  crashed: '崩溃',
}

const FILTERS = [
  ['all', '全部实例'],
  ['running', '运行中'],
  ['stopped', '未启动'],
  ['crashed', '崩溃'],
  ['changing', '启停中'],
] as const

type Filter = typeof FILTERS[number][0]

function group(status: InstanceStatus): Filter {
  if (status === 'starting' || status === 'stopping') return 'changing'
  return status === 'created' ? 'stopped' : status
}

type Props = {
  instances: Instance[]
  busy: boolean
  pending: Set<string>
  events: PanelEvent[]
  onRefresh: () => void
  onEvents: () => void
  onOpenInstance: (id: string) => void
  onCreate: () => void
  onStart: (id: string) => void
  onStop: (id: string) => void
  onRestart: (id: string) => void
  onBulk: (action: 'start' | 'stop' | 'restart' | 'delete', ids: string[]) => void
}

export default function HomePage({
  instances, busy, pending, events, onOpenInstance, onCreate, onStart, onStop, onRestart,
  onBulk, onEvents, onRefresh,
}: Props) {
  const [filter, setFilter] = useState<Filter>('all')
  const [checked, setChecked] = useState<string[]>([])
  const visible = instances.filter(i => filter === 'all' || group(i.status) === filter)
  const selected = visible.filter(i => checked.includes(i.id)).map(i => i.id)
  // A status change can remove a row from the filtered list. Do not silently
  // select it again when it comes back.
  if (selected.length !== checked.length) setChecked(selected)
  const bulk = can('stop') && instances.length > 0
  const locked = busy || selected.some(id => pending.has(id))
  const counts = instances.reduce((result, i) => {
    result[group(i.status)]++
    return result
  }, { all: instances.length, running: 0, stopped: 0, changing: 0, crashed: 0 })
  const recent = events.slice(0, 3)
  return (
    <div className="home-page fleet-overview">
      <div className="section-heading">
        <h2 className="page-title">机群总览</h2>
        <button type="button" className="btn btn-ghost" disabled={busy} onClick={onRefresh}>刷新</button>
      </div>
      <div className="fleet-filters" role="group" aria-label="按实例状态筛选">
        {FILTERS.map(([key, label]) => (
          <button key={key} type="button" aria-pressed={filter === key} data-state={key} data-empty={!counts[key]}
            onClick={() => {
              if (filter === key) return
              setChecked([])
              setFilter(key)
            }}>
            <span>{label}</span><strong>{counts[key]}</strong>
          </button>
        ))}
      </div>
      <section className="card-panel">
        <div className="section-heading">
          <h3>实例列表 <small>{visible.length}</small></h3>
          {bulk && visible.length > 0 && <label className="home-check">
            <input type="checkbox" checked={selected.length === visible.length}
              ref={el => { if (el) el.indeterminate = selected.length > 0 && selected.length < visible.length }}
              onChange={e => setChecked(e.target.checked ? visible.map(i => i.id) : [])} />
            全选当前列表
          </label>}
        </div>
        {bulk && selected.length > 0 && <div className="bulk-toolbar">
          <strong>已选 {selected.length} 项</strong>
          {can('start') && <button type="button" className="btn btn-ghost" disabled={locked} onClick={() => onBulk('start', selected)}>批量启动</button>}
          <button type="button" className="btn btn-ghost" disabled={locked} onClick={() => onBulk('stop', selected)}>批量停止</button>
          <button type="button" className="btn btn-ghost" disabled={locked} onClick={() => onBulk('restart', selected)}>批量重启</button>
          {can('settings') && <button type="button" className="link-btn danger" disabled={locked} onClick={() => onBulk('delete', selected)}>批量删除</button>}
          <button type="button" className="link-btn" onClick={() => setChecked([])}>取消选择</button>
        </div>}

        {instances.length === 0 ? (
          <div className="empty-cup" style={{ marginTop: '0.75rem' }}>
            <h2>暂无实例</h2>
            {can('instances.manage') && <div className="power-row" style={{ marginTop: 16, marginBottom: 0 }}>
              <button type="button" className="power primary" onClick={onCreate}>
                创建实例
              </button>
            </div>}
          </div>
        ) : !visible.length ? (
          <p className="empty">该状态下暂无实例。<button className="link-btn" onClick={() => setFilter('all')}>查看全部</button></p>
        ) : (
          <table className="data-table fleet-table" style={{ marginTop: '0.75rem' }}>
            <thead>
              <tr>
                {bulk && <th aria-label="选择" />}
                <th>名称</th>
                <th>状态</th>
                <th>TPS</th>
                <th>玩家</th>
                <th>内存 (MiB)</th>
                <th>网络</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {visible.map((inst) => {
                const running = inst.status === 'running'
                const changing = group(inst.status) === 'changing'
                const mem = inst.last_metrics?.memory_mib
                const players = inst.last_metrics?.players
                const tps = inst.last_metrics?.tps
                return (
                  <tr key={inst.id}>
                    {bulk && <td className="fleet-select">
                      <input
                        aria-label={`选择 ${inst.spec.name}（${inst.id}）`}
                        type="checkbox"
                        checked={checked.includes(inst.id)}
                        onChange={e => setChecked(e.target.checked
                          ? [...checked, inst.id] : checked.filter(id => id !== inst.id))}
                      />
                    </td>}
                    <td className="fleet-name">
                      <button
                        type="button"
                        className="link-btn"
                        onClick={() => onOpenInstance(inst.id)}
                      >
                        {inst.spec.name}
                      </button>
                      <div className="meta">
                        {inst.spec.core}
                        {' · '}
                        <span className="mono">:{inst.spec.port}</span>
                        {' · '}
                        {inst.spec.runtime === 'docker' ? 'docker' : 'process'}
                        {inst.reattached && running ? ' · 已接管' : ''}
                      </div>
                    </td>
                    <td data-label="状态">
                      <span className="fleet-state" data-state={group(inst.status)}>{STATUS_LABEL[inst.status]}</span>
                    </td>
                    <td data-label="TPS" className="mono">
                      {running && tps != null ? tps.toFixed(2) : '—'}
                    </td>
                    <td data-label="玩家" className="mono">{running ? (players ?? '—') : '—'}</td>
                    <td data-label="内存" className="mono">
                      {running && mem != null
                        ? `${mem}/${inst.spec.memory_mib}`
                        : `—/${inst.spec.memory_mib}`}
                    </td>
                    <td data-label="网络" className="mono">
                      {running
                        ? `${formatBps(inst.last_metrics?.net_rx_bps)} ↓`
                        : '—'}
                    </td>
                    <td className="actions">
                      {pending.has(inst.id) ? <span className="meta">任务进行中</span> : !changing && (
                        running ? can('stop') && <>
                          <button type="button" className="link-btn" disabled={busy} onClick={() => onStop(inst.id)}>停止</button>
                          <button type="button" className="link-btn" disabled={busy} onClick={() => onRestart(inst.id)}>重启</button>
                        </> : can('start') && <button type="button" className="link-btn" disabled={busy} onClick={() => onStart(inst.id)}>启动</button>
                      )}
                      <button type="button" className="link-btn" onClick={() => onOpenInstance(inst.id)}>控制台</button>
                    </td>
                  </tr>
                )
              })}
            </tbody>
          </table>
        )}
      </section>
      <section className="card-panel recent-feed">
        <div className="section-heading">
          <h3>最近事件</h3>
          <button type="button" className="link-btn" onClick={onEvents}>查看全部事件</button>
        </div>
        <EventFeed events={recent} names={new Map(instances.map(i => [i.id, i.spec.name]))} onOpenInstance={onOpenInstance} />
      </section>
    </div>
  )
}
