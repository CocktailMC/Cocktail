import { useEffect, useRef, useState } from 'react'
import { api, can, type JobDetail } from './api'
import { active, errorText, problem, states, type Task } from './taskModel'
import type { TaskCenter } from './useTasks'
import './tasks.css'

type Names = Map<string, string>
type Props = { center: TaskCenter; names: Names }

const time = (v: number) => Number.isFinite(v) ? new Date(v).toLocaleString('zh-CN', {
  month: '2-digit', day: '2-digit', hour:'2-digit',minute:'2-digit', second:'2-digit', hour12:false,
}) : '—'
function target(t: Task, names: Names) {
  return t.targets.length > 1 ? t.targets.length + ' 个实例' : names.get(t.targets[0]) ?? t.job?.unit ?? t.targets[0]
}
function tone(t: Task) {
  return active(t.state) ? 'live' : problem(t.state) ? 'bad' : t.state === 'succeeded' ? 'ok' : 'quiet'
}

export function TaskPreview({ center, names }: Props) {
  const first = center.tasks[0]
  const recentFailure = center.tasks.find(t => problem(t.state) && t.key !== first?.key && (t.ended ?? t.started) >= (first?.started ?? 0))
  return <button type="button" className="tc-preview" onClick={() => center.setOpen(true)}
    aria-controls="task-center" aria-expanded={center.open}>
    <span className="tc-heading">任务中心 <span>{center.running.length ? center.running.length + ' 进行中' : '查看记录'} ›</span></span>
    <span role="status" className="tc-recent">
      {first ? <><span className={'tc-state ' + tone(first)}>{states[first.state]}</span>
        <span>{target(first, names)} · {first.title}</span></> : center.syncError ? '任务同步失败' : '暂无任务'}
    </span>
    {center.syncError && first && <span className="tc-alert">同步失败 · 请刷新任务中心</span>}
    {recentFailure && <span className="tc-alert" role="status">
      {states[recentFailure.state]} · {target(recentFailure, names)} · {recentFailure.title}
    </span>}
    {center.transfers[0] && <span className="tc-file">{transferText(center.transfers[0])}</span>}
  </button>
}

function transferText(item: TaskCenter['transfers'][number]) {
  const phase = ({download:'下载',extract:'解压',install:'安装',upload:'上传'} as Record<string,string>)[item.phase] || item.phase
  return phase + ' · ' + item.label + ' · ' + (item.pct != null && Number.isFinite(item.pct)
    ? Math.round(item.pct) + '%' : (item.received / 1048576).toFixed(1) + ' MiB')
}

function Timeline({ id, state }: {id: string; state: Task['state']}) {
  const [detail, setDetail] = useState<JobDetail>()
  const [error, setError] = useState('')
  useEffect(() => {
    let alive = true
    let timer: number
    async function load() {
      try {
        const data = await api.getJob(id)
        if (alive) { setDetail(data); setError('') }
      } catch (e) { if (alive) setError(errorText(e)) }
      if (alive && active(state)) timer = window.setTimeout(load, 3500)
    }
    void load()
    return () => { alive = false; window.clearTimeout(timer) }
  }, [id, state])
  return <>
    {error && <p role="alert" className="tc-error">{error}</p>}
    {!detail && !error && <p>正在读取执行记录…</p>}
    {detail && <ol className="tc-timeline">
      {detail.events.map(ev => <li key={ev.seq}>
        <time>{time(Date.parse(ev.at))}</time> {ev.kind}
        {ev.data && <pre>{ev.data}</pre>}
      </li>)}
      {!detail.events.length && <li>暂无执行事件</li>}
    </ol>}
  </>
}

const filters = ['全部','进行中','异常','已结束'] as const
export function TaskDrawer({ center, names, onInstance, selectedId }: Props & { selectedId?: string; onInstance: (id:string) => void }) {
  const [scope,setScope] = useState<string>()
  const [filter,setFilter] = useState<number>(0)
  const [query,setQuery] = useState('')
  const [expanded,setExpanded] = useState('')
  const close = useRef<HTMLButtonElement>(null)
  const [now,setNow] = useState(Date.now)
  const { setOpen, tasks, running } = center
  useEffect(() => {
    const previous = document.activeElement
    close.current?.focus()
    const esc = (ev: KeyboardEvent) => { if (ev.key === 'Escape') setOpen(false) }
    document.addEventListener('keydown',esc)
    return () => {
      document.removeEventListener('keydown',esc)
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus()
    }
  },[setOpen])
  useEffect(() => {
    if (!running.length) return
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  },[running.length])
  const scopeId = scope || selectedId
  const scoped = scope ? tasks.filter(t => t.targets.includes(scope)) : tasks
  const matches = scoped.filter(t => [t.title,t.job?.id,t.job?.action,t.job?.unit,t.job?.node,...t.targets,...t.targets.map(id => names.get(id))]
    .join(' ').toLowerCase().includes(query.trim().toLowerCase()))
  const groups = [matches, matches.filter(t => active(t.state)),matches.filter(t => problem(t.state)),
    matches.filter(t => !active(t.state) && !problem(t.state))]
  return <aside className="tc-panel" id="task-center" aria-label="任务中心">
    <header>
      <div><h2>任务中心</h2><span className="meta">{scoped.filter(t => active(t.state)).length} 进行中 · {scoped.filter(t => problem(t.state)).length} 异常</span></div>
      <button type="button" className="btn btn-ghost" onClick={center.reload}>刷新</button>
      <button type="button" className="tc-close" aria-label="关闭任务中心" ref={close} onClick={() => setOpen(false)}>×</button>
    </header>
    <div className="tc-tools">
      {scopeId && <button type="button" className="tc-scope" aria-pressed={!!scope}
        title={scopeId} onClick={() => setScope(scope ? undefined : selectedId)}>
        <span>{scope ? '仅看' : '只看当前实例'} · {names.get(scopeId) ?? scopeId}</span>
        {scope && <b>取消筛选 ×</b>}
      </button>}
      <input aria-label="搜索任务" type="search" placeholder="搜索实例、节点、操作或 Job ID" value={query} onChange={e=>setQuery(e.target.value)} />
      <div className="tc-filters">{filters.map((text,i) => <button key={text} type="button" aria-pressed={filter===i} onClick={()=>setFilter(i)}>{text} {groups[i].length}</button>)}</div>
    </div>
    <div className="tc-scroll">
      {center.syncError && <p className="tc-error" role="alert">Job 同步失败，记录可能已过期。{center.syncError}</p>}
      {center.cancelError && <p className="tc-error" role="alert">取消失败 · {center.cancelError}</p>}
      {!scope && !query && !filter && center.transfers.map(file => <div className="tc-transfer" key={file.id}>{transferText(file)}</div>)}
      {!groups[filter].length && <p className="empty">{scope || query || filter ? '没有匹配的任务' : '暂无任务，备份和启停记录会显示在这里。'}</p>}
      {groups[filter].map(t => {
        const show = t.key===expanded
        const job = t.job
        const seconds = Math.max(0, Math.floor(((t.ended ?? now)-t.started)/1000))
        return <article className={'tc-row ' + tone(t)} key={t.key}>
          <button className="tc-summary" type="button" aria-expanded={show} onClick={()=>setExpanded(show?'':t.key)}>
            <span className={'tc-state '+tone(t)}>{states[t.state] ?? t.state}</span>
            <span><strong>{t.title}</strong><span className="tc-target">{target(t,names)}{job?.node && ' · '+job.node}</span></span>
            <span className="tc-time">{time(t.started)}{(t.ended || active(t.state)) && Number.isFinite(seconds) ? <small>{Math.floor(seconds/60) ? Math.floor(seconds/60) + '分 ' : ''}{seconds%60}秒</small> : null}</span>
          </button>
          {t.note && <p className={problem(t.state)?'tc-error':'tc-note'}>{t.note}</p>}
          {show && <div className="tc-detail">
            {job ? <>
              <div>Job <code>{job.id}</code></div>
              <div>Unit <code>{job.unit}</code> · 尝试 {job.attempts}/{job.max_attempts}</div>
              {job.deadline_at && <div>截止 {time(Date.parse(job.deadline_at))}</div>}
              {job.result && <pre>{job.result}</pre>}
              <Timeline id={job.id} state={job.state} />
            </> : <p>本页请求 · 仅在当前会话跟踪，请保持页面打开。</p>}
            <div className="actions">
              {t.targets.map(id => names.has(id) && <button type="button" className="btn btn-ghost" key={id}
                onClick={()=>{ setOpen(false); onInstance(id) }}>打开 {names.get(id)}</button>)}
              {job && can('settings') && active(job.state) && job.state!=='cancelling' &&
                <button type="button" className="btn btn-danger" disabled={!!center.cancelling} onClick={()=>void center.cancel(job)}>请求取消</button>}
            </div>
          </div>}
        </article>
      })}
    </div>
    <footer>{center.readable ? '运行中及最近 100 条 Job · 本页请求' : '本页请求'} · 切换实例不影响执行</footer>
  </aside>
}
