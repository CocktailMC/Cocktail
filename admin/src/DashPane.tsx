import { useId, useState } from 'react'
import { can, formatBps, type Instance, type LogLine, type MetricSample, type PanelEvent } from './api'
import EventFeed from './EventFeed'

type Props = {
  selected: Instance
  events: PanelEvent[]
  history: MetricSample[]
  logs: LogLine[]
  onOpen: (tab: 'network' | 'console' | 'control' | 'version' | 'settings' | 'backups') => void
}

const series = [
  { key: 'cpu_pct', label: 'CPU', unit: '%', digits: 1 },
  { key: 'memory_mib', label: '内存', unit: ' MiB', digits: 0 },
  { key: 'tps', label: 'TPS', unit: '', digits: 2 },
  { key: 'players', label: '玩家', unit: ' 人', digits: 0 },
] as const

function stamp(ts: string) {
  const date = new Date(ts)
  return Number.isFinite(date.getTime()) ? date.toLocaleTimeString('zh-CN', { hour12: false }) : ''
}

function Trends({ history, current }: { history: MetricSample[]; current: MetricSample | null }) {
  const gradient = useId()
  const [metric, setMetric] = useState<typeof series[number]['key']>('cpu_pct')
  const stats = series.find(s => s.key === metric)!
  const rows = history.slice(-60)
  const values = rows.map(row => row[metric])
  const valid = values.filter((n): n is number => n != null && Number.isFinite(n))
  const peak = Math.max(...valid)
  const max = Math.max(1, Math.ceil(peak))
  const format = (value?: number | null) => value == null ? '—' : value.toFixed(stats.digits) + stats.unit
  let path = ''
  let area = ''
  values.forEach((v, i) => {
    if (v == null || !Number.isFinite(v)) return
    const x = i * 600 / Math.max(1, rows.length - 1)
    const y = 98 - 94 * v / max
    const first = values[i - 1] == null
    path += first ? `M${x},${y}l0.1,0` : `L${x},${y}`
    area += (first ? `M${x},100` : '') + `L${x},${y}` + (values[i + 1] == null ? `L${x},100Z` : '')
  })

  return <section className="card-panel trend-panel">
    <div className="section-heading">
      <h3>运行趋势</h3>
      <div className="segment" role="group" aria-label="选择趋势指标">
        {series.map(s => <button key={s.key} type="button" aria-pressed={metric === s.key}
          onClick={() => setMetric(s.key)}>{s.label}</button>)}
      </div>
    </div>
    <div className="trend-summary">
      <strong>{format(current?.[metric])}</strong>
      {valid.length > 0 && <span>峰值 {format(peak)} · 最近 {rows.length} 次采样</span>}
    </div>
    {valid.length >= 2 ? <>
      <svg className="trend-plot" viewBox="0 0 600 100" preserveAspectRatio="none"
        role="img" aria-label={stats.label + ' 趋势，峰值 ' + format(peak)}>
        <defs>
          <linearGradient id={gradient} x1="0" x2="0" y1="0" y2="1">
            <stop stopColor="currentColor" stopOpacity=".19" />
            <stop offset="100%" stopColor="currentColor" stopOpacity=".015" />
          </linearGradient>
        </defs>
        <path d={area} fill={`url(#${gradient})`} />
        <path d={path} vectorEffect="non-scaling-stroke" stroke="currentColor" strokeWidth="2"
          strokeLinejoin="round" strokeLinecap="round" fill="none" />
        {rows.map((row, i) => <rect key={i} fill="transparent" height="100"
          x={(i - 0.5) * 600 / (rows.length - 1)} width={600 / (rows.length - 1)}>
          <title>{stamp(row.ts)} · {format(row[metric])}</title>
        </rect>)}
      </svg>
      <div className="trend-axis"><span>{stamp(rows[0].ts)}</span><span>{stamp(rows[rows.length - 1].ts)}</span></div>
    </> : <p className="meta">{valid.length ? '再收到一个采样点后显示趋势。' : '暂无该指标的采样数据。'}</p>}
  </section>
}

export default function DashPane({ selected, events, history, logs, onOpen }: Props) {
  const { spec, status, health_reasons: reasons } = selected
  const live = status === 'running'
  const m = live ? selected.last_metrics : null
  const missing = !spec.command && spec.core !== 'demo'
  const backup = spec.backup_hour
  const summary = status === 'crashed' ? '实例异常退出'
    : status === 'starting' ? '正在启动' : status === 'stopping' ? '正在停止'
    : missing ? '尚未配置启动命令' : status === 'created' ? '实例已创建' : '实例已停止'

  return <div className="instance-page">
    <div className="workspace-grid">
      {live ? <Trends history={history} current={m} /> :
        <section className={'card-panel status-summary' + (status === 'crashed' ? ' has-failure' : '')}>
          <h3>{summary}</h3>
          <p className="meta">{missing ? '导入服务端文件或安装核心后再启动。'
            : status === 'crashed' ? '查看退出前的日志，或在维护页检查端口和磁盘。'
            : status === 'starting' || status === 'stopping' ? '可在控制台跟踪进度。'
            : '启动后，这里将显示资源使用趋势。'}</p>
          {logs.length > 0 && <pre className="last-output">{logs.slice(-4).map(l => l.line).join('\n')}</pre>}
          <div className="btn-row">
            {missing && can('plugins') && <button className="btn btn-primary" onClick={() => onOpen('version')}>安装或导入核心</button>}
            <button className="btn btn-ghost" onClick={() => onOpen('console')}>查看日志</button>
            <button className="btn btn-ghost" onClick={() => onOpen('control')}>启动检查</button>
          </div>
        </section>}
      <section className="card-panel">
        <div className="section-heading">
          <h3>实例配置</h3>
          {can('settings') && <button className="link-btn" onClick={() => onOpen('settings')}>编辑设置</button>}
        </div>
        <dl className="summary-list">
          <dt>内存上限</dt><dd>{spec.memory_mib} MiB</dd>
          <dt>Java 版本</dt><dd>{spec.java_major || '自动选择'}</dd>
          <dt>崩溃重启</dt><dd>{spec.auto_restart ? '已开启' : '未开启'}</dd>
          <dt>每日备份</dt><dd>{backup == null ? '未开启' : `${String(backup).padStart(2, '0')}:00（主机时间）`}</dd>
          {can('backups') && <><dt>备份保留</dt><dd><button className="link-btn" onClick={() => onOpen('backups')}>{spec.backup_keep ?? 7} 份 · 管理备份</button></dd></>}
        </dl>
      </section>
    </div>
    {!!reasons?.length && <p className="health-note">健康提示 · {reasons.join(' · ')}</p>}
    {m && <section className="card-panel">
      <div className="section-heading">
        <h3>运行详情</h3>
        <button className="link-btn" onClick={() => onOpen('network')}>网络详情</button>
      </div>
      <dl className="metric-strip">
        <div><dt>下行 / 上行</dt><dd>{formatBps(m.net_rx_bps)} / {formatBps(m.net_tx_bps)}</dd></div>
        <div><dt>TCP 连接 / 独立 IP</dt><dd>{m.net_connections ?? '—'} / {m.net_unique_ips ?? '—'}</dd></div>
        {m.net_rtt_ms != null && <div><dt>延迟</dt><dd>{m.net_rtt_ms.toFixed(0)} ms</dd></div>}
        {m.mspt != null && <div><dt>平均刻耗时</dt><dd>{m.mspt.toFixed(1)} ms</dd></div>}
        {(m.entities != null || m.chunks != null) && <div><dt>实体 / 区块</dt><dd>{m.entities ?? '—'} / {m.chunks ?? '—'}</dd></div>}
        {m.heap_used_mib != null && <div><dt>堆内存 (MiB) / GC</dt><dd>{Math.round(m.heap_used_mib)}{m.heap_max_mib != null && ' / ' + Math.round(m.heap_max_mib)} · {m.gc_count ?? '—'}</dd></div>}
      </dl>
    </section>}
    <section className="card-panel recent-feed">
      <div className="section-heading"><h3>实例事件</h3></div>
      <EventFeed events={events} names={new Map([[selected.id, spec.name]])} />
    </section>
  </div>
}
