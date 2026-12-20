import { scheduleLoad } from './scheduleLoad'
import { useCallback, useEffect, useState } from 'react'
import { api, can, type InstanceStatus } from './api'

type Props = {
  instanceId: string
  status: InstanceStatus
  instanceBusy: boolean
}

const QUICK: string[] = [
  'list',
  'tps',
  'seed',
  'difficulty',
  'weather clear',
  'time set day',
  'save-all',
  'whitelist list',
  'banlist players',
]

export default function RconPanel({ instanceId, status, instanceBusy }: Props) {
  const [config, setConfig] = useState<Awaited<ReturnType<typeof api.rconStatus>>>()
  const [error, setError] = useState('')
  const [password, setPassword] = useState('')
  const [command, setCommand] = useState('')
  const [busy, setBusy] = useState(false)
  const [output, setOutput] = useState<string[]>([])
  const stopped = status === 'stopped' || status === 'created' || status === 'crashed'
  const ready = config?.enabled && status === 'running'
  const locked = busy || instanceBusy

  const load = useCallback(async () => {
    setError('')
    try {
      setConfig(await api.rconStatus(instanceId))
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    }
  }, [instanceId])
  useEffect(() => scheduleLoad(load), [load])

  const toggle = async () => {
    if (!config || locked || !stopped) return
    setBusy(true)
    setError('')
    try {
      await api.rconSetup(instanceId, {
        enable: !config.enabled,
        password: config.enabled ? undefined : password.trim() || undefined,
        port: config.port,
      })
      setPassword('')
      setConfig(undefined)
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  const exec = async (cmd: string) => {
    if (!ready || locked || !cmd.trim()) return
    setBusy(true)
    setError('')
    try {
      const res = await api.rconExec(instanceId, cmd)
      if (cmd === command) setCommand('')
      setOutput((prev) => [`$ ${cmd}`, res.response || '(空响应)', ...prev].slice(0, 60))
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <details className="card-panel rcon-panel">
      <summary>
        <strong>RCON 控制通道</strong>
        <span>{!config ? (error ? '读取失败' : '读取中…') : config.enabled ? '已开启' : '未开启'}</span>
      </summary>
      {error && <p className="error" role="alert">{error}
        {!config && <button className="link-btn" onClick={() => void load()}>重试</button>}
      </p>}
      {config && <>
        <p className="meta">
          {config.enabled && config.host && config.port && <>连接地址 {config.host}:{config.port} · </>}
          {ready ? '通过 RCON 发送命令并查看返回结果。'
            : config.enabled ? '实例运行后可发送命令。'
            : !can('rcon.setup') ? '如需开启，请联系管理员。'
            : stopped ? '开启后，启动实例即可发送远程命令。' : '请先停止实例，再开启 RCON。'}
        </p>
        {can('rcon.setup') && stopped && (
          <form className="settings" onSubmit={e => { e.preventDefault(); void toggle() }}>
            {!config.enabled && <label>RCON 密码
              <input type="password" autoComplete="new-password" value={password} disabled={locked}
                onChange={e => setPassword(e.target.value)} placeholder="留空则随机生成" />
            </label>}
            <button className="btn btn-ghost" disabled={locked}>
              {config.enabled ? '关闭 RCON' : '开启 RCON'}
            </button>
          </form>
        )}
        {ready && <>
          <form className="settings" onSubmit={e => { e.preventDefault(); void exec(command) }}>
            <label>RCON 命令
              <input value={command} onChange={e => setCommand(e.target.value)} placeholder="list" disabled={locked} />
            </label>
            <button className="btn btn-primary" disabled={locked || !command.trim()}>发送</button>
          </form>
          <div className="chip-row">
            {QUICK.map(q => <button key={q} type="button" className="link-btn"
              disabled={locked} onClick={() => void exec(q)}>{q}</button>)}
          </div>
        </>}
      </>}
      {output.length > 0 && (
        <pre className="last-output" aria-label="RCON 响应">
          {output.join('\n')}
        </pre>
      )}
    </details>
  )
}