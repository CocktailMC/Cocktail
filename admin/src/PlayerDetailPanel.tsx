import { scheduleLoad } from './scheduleLoad'
import { useEffect, useEffectEvent, useState } from 'react'
import { api, can } from './api'
import { confirmDanger } from './confirm'

type Detail = Awaited<ReturnType<typeof api.playerDetail>>

type Props = {
  instanceId: string
  player: string
  running: boolean
  onClose: () => void
  onError: (msg: string | null) => void
}

const ACTIONS: [string, string][] = [
  ['kick', '踢出'],
  ['ban', '封禁'],
  ['pardon', '解封'],
  ['op', '给 op'],
  ['deop', '撤 op'],
  ['whitelist', '加白名单'],
  ['unwhitelist', '移出白名单'],
  ['gamemode', '切换模式'],
  ['give', '给物品'],
  ['teleport', '传送'],
  ['effect', '给药水效果'],
  ['kill', '击杀'],
  ['clear', '清空背包'],
]

function buildCommand(action: string, player: string, arg: string): string {
  const extra = arg.trim()
  switch (action) {
    case 'kick':
      return `kick ${player}${extra ? ` ${extra}` : ''}`
    case 'ban':
      return `ban ${player}${extra ? ` ${extra}` : ''}`
    case 'pardon':
      return `pardon ${player}`
    case 'op':
      return `op ${player}`
    case 'deop':
      return `deop ${player}`
    case 'whitelist':
      return `whitelist add ${player}`
    case 'unwhitelist':
      return `whitelist remove ${player}`
    case 'gamemode':
      return `gamemode ${extra || 'survival'} ${player}`
    case 'give':
      return `give ${player} ${extra || 'minecraft:stone 1'}`
    case 'teleport':
      return `tp ${player} ${extra || '~ ~ ~'}`
    case 'effect':
      return `effect give ${player} ${extra || 'minecraft:speed 30 1'}`
    case 'kill':
      return `kill ${player}`
    case 'clear':
      return `clear ${player}`
    default:
      return ''
  }
}

export default function PlayerDetailPanel({
  instanceId,
  player,
  running,
  onClose,
  onError,
}: Props) {
  const [detail, setDetail] = useState<Detail | null>(null)
  const [loadError, setLoadError] = useState('')
  const [busy, setBusy] = useState(false)
  const [action, setAction] = useState('kick')
  const [arg, setArg] = useState('')
  const [raw, setRaw] = useState('')
  const [output, setOutput] = useState<string[]>([])

  const load = async () => {
    try {
      setDetail(await api.playerDetail(instanceId, player))
      setLoadError('')
    } catch (e) {
      setLoadError(e instanceof Error ? e.message : String(e))
    }
  }

  const loadOnChange = useEffectEvent(() => {
    void load()
  })
  useEffect(() => scheduleLoad(() => loadOnChange()), [instanceId, player])

  const exec = async (command: string) => {
    if (!command || busy || !running || !can('rcon')) return
    if (!confirmDanger({ title: `对玩家「${player}」执行命令？`, detail: command })) return
    setBusy(true)
    onError(null)
    try {
      const res = await api.playerRconAction(instanceId, player, command)
      setOutput((prev) => [
        `$ ${command}`,
        res.response || '(空响应)',
        ...prev,
      ].slice(0, 40))
      await load()
    } catch (e) {
      onError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  const caps = detail?.rcon_capabilities ?? []
  const actions = ACTIONS.filter(([a]) => caps.includes(a) &&
    can('players.' + (a === 'unwhitelist' ? 'whitelist' : a)))
  const selectedAction = actions.some(([a]) => a === action) ? action : actions[0]?.[0]
  const available = can('rcon') && running && caps.length > 0

  return (
    <div className="card-panel" style={{ marginTop: '1rem' }}>
      <div className="page-head" style={{ marginBottom: '0.5rem' }}>
        <div>
          <p className="page-eyebrow">玩家详情</p>
          <h3 className="card-title">{player}</h3>
        </div>
        <button type="button" className="btn btn-ghost" onClick={onClose}>
          关闭
        </button>
      </div>
      {loadError && <p className="error" role="alert">
        {loadError} <button type="button" className="link-btn" onClick={() => void load()}>重试</button>
      </p>}
      {detail && !loadError ? (
        <>
          <div className="kv-grid">
            <div>
              <span className="meta">UUID</span>
              <div className="mono">{detail.info.uuid ?? '—'}</div>
            </div>
            <div>
              <span className="meta">在线</span>
              <div>{detail.info.online ? '是' : '否'}</div>
            </div>
            <div>
              <span className="meta">本次会话</span>
              <div>{detail.info.session_secs ?? 0} 秒</div>
            </div>
            <div>
              <span className="meta">累计时长</span>
              <div>{detail.info.total_secs ?? 0} 秒</div>
            </div>
            <div>
              <span className="meta">OP</span>
              <div>{detail.ops.includes(player) ? '是' : '否'}</div>
            </div>
            <div>
              <span className="meta">白名单</span>
              <div>{detail.whitelist.includes(player) ? '在' : '不在'}</div>
            </div>
            <div>
              <span className="meta">封禁</span>
              <div>{detail.banned_players.includes(player) ? '已封禁' : '正常'}</div>
            </div>
            <div>
              <span className="meta">IP 封禁条目</span>
              <div>{detail.banned_ips.length}</div>
            </div>
          </div>
          {!available && <p className="meta">
            {!running ? '实例未运行' : !can('rcon') ? '当前账号没有 RCON 权限' : '尚未配置 RCON，请停服后在「维护」中开启'}
          </p>}
          {available && selectedAction && <div className="settings" style={{ marginTop: '0.75rem' }}>
            <label>
              动作
              <select
                value={selectedAction}
                onChange={(e) => { setAction(e.target.value); setArg('') }}
                disabled={busy || !running}
              >
                {actions.map(
                  ([a, label]) => (
                    <option key={a} value={a}>
                      {label}
                    </option>
                  ),
                )}
              </select>
            </label>
            <label>
              参数
              <input
                value={arg}
                onChange={(e) => setArg(e.target.value)}
                placeholder="可选，如 survival / minecraft:stone 64"
                disabled={busy || !running}
              />
            </label>
            <button
              type="button"
              className="btn btn-primary"
              disabled={busy || !running}
              onClick={() => void exec(buildCommand(selectedAction, player, arg))}
            >
              执行
            </button>
          </div>}
          {available && <div className="settings" style={{ marginTop: '0.5rem' }}>
            <label>
              玩家 RCON 命令（含目标玩家名）
              <input
                value={raw}
                onChange={(e) => setRaw(e.target.value)}
                placeholder={`tell ${player} hello`}
                disabled={busy || !running}
              />
            </label>
            <button
              type="button"
              className="btn btn-ghost"
              disabled={busy || !running || !raw.trim()}
              onClick={() => void exec(raw.trim())}
            >
              发送
            </button>
          </div>}
          {output.length > 0 && (
            <pre className="console" style={{ whiteSpace: 'pre-wrap', marginTop: '0.75rem' }}>
              {output.join('\n')}
            </pre>
          )}
        </>
      ) : (
        !loadError && <p className="meta">加载中…</p>
      )}
    </div>
  )
}
