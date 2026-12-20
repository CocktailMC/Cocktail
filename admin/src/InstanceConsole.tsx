import { useLayoutEffect, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { can, type Instance, type LogLine } from './api'

type Props = {
  instance: Instance
  power: ReactNode
  logs: LogLine[]
  busy: boolean
  command: string
  onCommand: (value: string) => void
  onSubmit: (event: FormEvent) => void
}

export default function InstanceConsole({ instance, power, logs, busy, command, onCommand, onSubmit }: Props) {
  const box = useRef<HTMLPreElement>(null)
  const [follow, setFollow] = useState(true)
  const { status } = instance
  const running = status === 'running'
  const live = running || status === 'starting'
  const output = logs.map(log => log.line).join('\n')
  const hint = status === 'starting' ? '正在启动，请稍候' : status === 'stopping' ? '正在停止'
    : status === 'crashed' ? '实例已崩溃' : '实例未运行'

  useLayoutEffect(() => {
    const el = box.current
    if (el && follow) el.scrollTop = el.scrollHeight
  }, [logs, follow])

  useLayoutEffect(() => {
    const el = box.current
    if (!el || !follow) return
    const observer = new ResizeObserver(() => { el.scrollTop = el.scrollHeight })
    observer.observe(el)
    return () => observer.disconnect()
  }, [follow])

  const download = () => {
    const url = URL.createObjectURL(new Blob([output + '\n'], { type: 'text/plain;charset=utf-8' }))
    const link = document.createElement('a')
    link.href = url
    link.download = `${instance.spec.name}-${Date.now()}.log`
    link.click()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
  }

  return <>
    <div className="terminal-toolbar">
      {power}
      <div className="terminal-tools">
        <label><input type="checkbox" checked={follow} onChange={e => setFollow(e.target.checked)} />跟随日志</label>
        <button type="button" className="link-btn" onClick={download} disabled={!logs.length}
          title={`下载当前缓冲区的 ${logs.length} 条日志（最多 400 条）`}>下载日志</button>
      </div>
    </div>
    <div className={`console-well ${status === 'crashed' ? 'is-spill' : live ? 'is-live' : 'is-empty'}`}>
      <pre className="console-box tall" ref={box} tabIndex={0} aria-label="实例日志"
        onScroll={({ currentTarget: el }) => {
          setFollow(el.scrollHeight - el.clientHeight - el.scrollTop < 16)
        }}
      >{logs.length ? output : live ? '等待日志…' : hint + '，暂无日志。'}</pre>
      {can('console') && <form className="cmd-row" onSubmit={onSubmit}>
        <input aria-label="控制台命令" value={command} onChange={e => onCommand(e.target.value)}
          placeholder={running ? '输入命令，如 list' : hint}
          autoComplete="off" spellCheck={false} disabled={busy || !running} />
        <button type="submit" className="btn btn-primary" disabled={busy || !command.trim() || !running}>发送</button>
      </form>}
    </div>
  </>
}
