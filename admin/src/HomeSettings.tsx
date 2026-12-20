import { scheduleLoad } from './scheduleLoad'
import { BrandImg } from './BrandImg'
import { useEffect, useEffectEvent, useState } from 'react'
import type { FormEvent } from 'react'
import { api, setSession, type AuthSession, type HealthInfo, type PanelSettings } from './api'
import { BRAND } from './brandIcons'
import JavaRuntimePanel from './JavaRuntimePanel'
import UpdatePanel from './UpdatePanel'
import TwoFactorPanel from './TwoFactorPanel'

const sections = ['面板设置', '通知与告警', '账号安全', 'Java 与更新'] as const
type Section = typeof sections[number]

type Props = {
  tasks: import('./useTasks').TaskCenter
  health: string
  env: HealthInfo | null
  dockerAvailable: boolean
  dockerMessage: string
  instanceCount: number
  adminName: string
  onPanelName: (name: string) => void
  onAdminName: (name: string) => void
  onBack: () => void
  busy: boolean
  onBusy: (v: boolean, label?: string) => void
  onError: (msg: string | null) => void
}

export default function HomeSettings({
  tasks,
  health,
  env,
  dockerAvailable,
  dockerMessage,
  instanceCount,
  adminName,
  onPanelName,
  onAdminName,
  onBack,
  busy,
  onBusy,
  onError,
}: Props) {
  const [section, setSection] = useState<Section>('面板设置')
  const [loadFailed, setLoadFailed] = useState(false)
  const [settings, setSettings] = useState<PanelSettings | null>(null)
  const [panelName, setPanelName] = useState('')
  const [webhook, setWebhook] = useState('')
  const [username, setUsername] = useState(adminName)
  const [currentPw, setCurrentPw] = useState('')
  const [newPw, setNewPw] = useState('')
  const [confirmPw, setConfirmPw] = useState('')
  const [qqAppId, setQqAppId] = useState('')
  const [qqSecret, setQqSecret] = useState('')
  const [qqGroup, setQqGroup] = useState('')
  const [qqUser, setQqUser] = useState('')
  const [qqSandbox, setQqSandbox] = useState(false)
  const [qqAlerts, setQqAlerts] = useState(true)
  const [qqStatusSecs, setQqStatusSecs] = useState(0)
  const [rxAlertMbps, setRxAlertMbps] = useState(80)
  const [saved, setSaved] = useState<string | null>(null)

  const load = async () => {
    setLoadFailed(false)
    const s = await api.getSettings()
    setSettings(s)
    setPanelName(s.panel_name)
    setWebhook(s.webhook_url ?? '')
    setUsername(s.admin_username)
    setQqAppId(s.qq_app_id ?? '')
    setQqSecret('')
    setQqGroup(s.qq_group_openid ?? '')
    setQqUser(s.qq_user_openid ?? '')
    setQqSandbox(!!s.qq_sandbox)
    setQqAlerts(s.qq_alerts !== false)
    setQqStatusSecs(s.qq_status_secs ?? 0)
    setRxAlertMbps(s.net_alert_rx_mbps ?? 80)
    onPanelName(s.panel_name)
    onAdminName(s.admin_username)
  }

  const loadOnChange = useEffectEvent(() => {
    load().catch((e: Error) => { setLoadFailed(true); onError(e.message) })
  })
  useEffect(() => scheduleLoad(() => loadOnChange()), [])

  const save = async (patch: Parameters<typeof api.updateSettings>[0], test = false) => {
    if (!settings || busy) return
    onBusy(true, test ? '保存配置并发送 QQ 测试…' : '保存设置…')
    onError(null)
    setSaved(null)
    try {
      const s = await api.updateSettings(patch)
      setSettings(s)
      if (patch.panel_name !== undefined) {
        setPanelName(s.panel_name)
        onPanelName(s.panel_name)
      }
      if (patch.username !== undefined) {
        setUsername(s.admin_username)
        onAdminName(s.admin_username)
      }
      if (patch.qq_app_id !== undefined) setQqSecret('')
      setSaved('设置已保存')
      if (test) {
        await api.testQqBot()
        setSaved('配置已保存，测试消息已发送')
      }
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err))
    } finally {
      onBusy(false)
    }
  }

  const botSettings = () => ({
    qq_app_id: qqAppId.trim(),
    qq_app_secret: qqSecret.trim() || undefined,
    qq_group_openid: qqGroup.trim(),
    qq_user_openid: qqUser.trim(),
    qq_sandbox: qqSandbox,
    qq_alerts: qqAlerts,
    qq_status_secs: qqStatusSecs,
  })

  const savePassword = async (e: FormEvent) => {
    e.preventDefault()
    if (newPw !== confirmPw) {
      onError('两次新密码不一致')
      return
    }
    onBusy(true, '更新密码…')
    onError(null)
    setSaved(null)
    try {
      const rotated = await api.changePassword({
        current_password: currentPw,
        new_password: newPw,
      })
      if (rotated && typeof rotated === 'object' && 'token' in rotated) {
        setSession(rotated as AuthSession)
      }
      setCurrentPw('')
      setNewPw('')
      setConfirmPw('')
      setSaved('密码已更新，本会话已自动续期')
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err))
    } finally {
      onBusy(false)
    }
  }

  return (
    <div className="home-page platform-settings">
      <div className="section-heading">
        <h2 className="page-title">服务器设置</h2>
        <button type="button" className="btn btn-ghost" onClick={onBack}>返回总览</button>
      </div>
      <nav className="settings-switch" aria-label="服务器设置分区">
        {sections.map(name => <button type="button" key={name} aria-pressed={section === name}
          onClick={() => { setSection(name); setSaved(null); onError(null) }}>{name}</button>)}
      </nav>
      {saved && <p className="notice-banner" role="status">{saved}</p>}
      {!settings && section !== 'Java 与更新' && (loadFailed
        ? <button className="btn btn-ghost" onClick={() => {
            onError(null)
            load().catch((e: Error) => { setLoadFailed(true); onError(e.message) })
          }}>重新加载设置</button>
        : <p className="meta" role="status">正在读取设置…</p>)}
      {settings && section === '面板设置' && <div className="workspace-grid">
        <form className="card-panel" onSubmit={e => {
          e.preventDefault()
          void save({ panel_name: panelName.trim() })
        }}>
          <h3 className="card-title">面板名称</h3>
          <div className="settings">
            <label>
              显示名称
              <input
                value={panelName}
                onChange={(e) => setPanelName(e.target.value)}
              />
            </label>
            <p className="meta">显示在管理面板左上角，所有账号可见。</p>
            <button className="btn btn-primary" disabled={busy || !panelName.trim() || panelName.trim() === settings.panel_name}>保存名称</button>
          </div>
        </form>
        <div className="card-panel">
          <h3 className="card-title">
            <BrandImg src={BRAND.openjdk} alt="" height={16} /> 控制面信息
          </h3>
          <table className="info-table">
            <tbody>
              <tr>
                <td>健康状态</td>
                <td>{health === 'offline' ? '离线' : '在线'}</td>
              </tr>
              <tr>
                <td>版本</td>
                <td>{health}</td>
              </tr>
              <tr>
                <td>监听</td>
                <td>{settings?.bind ?? '—'}</td>
              </tr>
              <tr>
                <td>数据库</td>
                <td>
                  <code>{settings.db_path || '—'}</code>
                </td>
              </tr>
              {settings?.database_redundant && (
                <tr>
                  <td>主备状态</td>
                  <td>{settings.database_endpoint === 'standby' ? '正在使用晋升备库' : '主库运行中'}</td>
                </tr>
              )}
              <tr>
                <td>系统</td>
                <td>
                  {[env?.distro_name || env?.os, env?.arch, env?.hostname]
                    .filter(Boolean)
                    .join(' · ') || '—'}
                </td>
              </tr>
              <tr>
                <td>实例数</td>
                <td>{instanceCount}</td>
              </tr>
              <tr>
                <td>
                  <BrandImg src={BRAND.docker} alt="" height={14} /> Docker
                </td>
                <td>
                  {dockerAvailable ? '就绪' : '不可用'}
                  {dockerMessage ? ` · ${dockerMessage}` : ''}
                </td>
              </tr>
              <tr>
                <td>环境 Token</td>
                <td>{settings?.env_api_token_set ? '已配置 COCKTAIL_API_TOKEN' : '未配置'}</td>
              </tr>
            </tbody>
          </table>
        </div>

      </div>}
      {settings && section === '通知与告警' && <div className="workspace-grid">
        <form className="card-panel" onSubmit={e => {
          e.preventDefault()
          void save({ webhook_url: webhook.trim(), net_alert_rx_mbps: rxAlertMbps })
        }}>
          <h3 className="card-title">告警规则</h3>
          <div className="settings">
            <label>
              崩溃 Webhook URL
              <input
                value={webhook}
                onChange={(e) => setWebhook(e.target.value)}
                placeholder={
                  settings?.env_webhook_set
                    ? '留空则使用 COCKTAIL_WEBHOOK_URL'
                    : 'https://…'
                }
              />
            </label>
            <label>
              主机下行告警阈值（MiB/s）
              <input
                type="number"
                min={1}
                required
                step={1}
                value={rxAlertMbps}
                onChange={(e) => setRxAlertMbps(Number(e.target.value))}
              />
            </label>
            <button className="btn btn-primary" disabled={busy}>保存规则</button>
          </div>
        </form>
        <form className="card-panel" onSubmit={e => {
          e.preventDefault()
          void save(botSettings())
        }}>
          <div className="section-heading">
            <h3>QQ 机器人</h3>
            <a className="link-btn" href="https://bot.q.qq.com/wiki/develop/api-v2/" target="_blank" rel="noreferrer">接入文档</a>
          </div>
          <p className="meta">{settings.qq_ready ? '已配置，请使用对应机器人的 OpenID。' : '填写应用凭据和至少一个接收方 OpenID。'}</p>
          <div className="settings bot-fields">
            <label>
              AppID
              <input
                value={qqAppId}
                onChange={(e) => setQqAppId(e.target.value)}
                autoComplete="off"
              />
            </label>
            <label>
              AppSecret
              <input
                type="password"
                value={qqSecret}
                onChange={(e) => setQqSecret(e.target.value)}
                placeholder={
                  settings?.qq_app_secret_set ? '已保存，留空则不改' : 'clientSecret'
                }
                autoComplete="new-password"
              />
            </label>
            <label>
              群 openid
              <input
                value={qqGroup}
                onChange={(e) => setQqGroup(e.target.value)}
                placeholder="group_openid"
              />
            </label>
            <label>
              单聊用户 openid（可选）
              <input
                value={qqUser}
                onChange={(e) => setQqUser(e.target.value)}
                placeholder="user_openid"
              />
            </label>
            <label>
              定时状态（秒，0 关闭）
              <select
                value={qqStatusSecs}
                onChange={(e) => setQqStatusSecs(Number(e.target.value))}
              >
                <option value={0}>关闭</option>
                <option value={300}>每 5 分钟</option>
                <option value={900}>每 15 分钟</option>
                <option value={1800}>每 30 分钟</option>
                <option value={3600}>每小时</option>
                <option value={21600}>每 6 小时</option>
              </select>
            </label>
            <label className="check">
              <input
                type="checkbox"
                checked={qqAlerts}
                onChange={(e) => setQqAlerts(e.target.checked)}
              />
              发送崩溃 / 网络告警
            </label>
            <label className="check">
              <input
                type="checkbox"
                checked={qqSandbox}
                onChange={(e) => setQqSandbox(e.target.checked)}
              />
              使用沙箱环境
            </label>
            <div className="btn-row span-full">
              <button className="btn btn-primary" disabled={busy}>保存机器人配置</button>
              <button type="button" className="btn btn-ghost" onClick={() => void save(botSettings(), true)}
                disabled={busy || !qqAppId.trim() || (!qqSecret.trim() && !settings.qq_app_secret_set) || (!qqGroup.trim() && !qqUser.trim())}>
                保存并发送测试消息
              </button>
            </div>
          </div>
        </form>
      </div>}
      {settings && section === '账号安全' && <div className="workspace-grid">
        <div>
          <form className="card-panel" onSubmit={e => {
            e.preventDefault()
            void save({ username: username.trim() })
          }}>
            <h3 className="card-title">当前账号</h3>
            <div className="settings">
            <label>
              登录用户名
              <input
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                autoComplete="username"
              />
            </label>
              <button disabled={busy || !username.trim() || username.trim() === settings.admin_username} className="btn btn-primary">更新用户名</button>
            </div>
          </form>
          <TwoFactorPanel onError={onError} />
        </div>
        <form className="card-panel" onSubmit={savePassword}>
          <h3 className="card-title">
            <i className="fa fa-user-secret" /> 修改密码
          </h3>
          <p className="meta" style={{ marginBottom: '0.85rem' }}>
            当前账号 <strong>{settings?.admin_username ?? adminName}</strong>
            {settings?.admin_created_at
              ? ` · 创建于 ${settings.admin_created_at.slice(0, 10)}`
              : ''}
          </p>
          <div className="settings">
            <label>
              当前密码
              <input
                type="password"
                value={currentPw}
                onChange={(e) => setCurrentPw(e.target.value)}
                autoComplete="current-password"
              />
            </label>
            <label>
              新密码（至少 8 位）
              <input
                type="password"
                value={newPw}
                onChange={(e) => setNewPw(e.target.value)}
                autoComplete="new-password"
              />
            </label>
            <label>
              确认新密码
              <input
                type="password"
                value={confirmPw}
                onChange={(e) => setConfirmPw(e.target.value)}
                autoComplete="new-password"
              />
            </label>
            <button
              type="submit"
              className="btn btn-primary"
              disabled={!currentPw || newPw.length < 8}
            >
              更新密码
            </button>
          </div>
        </form>
      </div>}
      {section === 'Java 与更新' && <div className="runtime-settings">
        <JavaRuntimePanel busy={busy || tasks.pending.has('Java')} submit={tasks.submit} onError={onError} />
        <UpdatePanel onError={onError} />
      </div>}
    </div>
  )
}
