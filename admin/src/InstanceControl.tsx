import { useState } from 'react'
import { api, can, formatBytes, type Instance, type PreflightReport } from './api'
import RconPanel from './RconPanel'
import { startupCommand } from './startupArgs'

type Props = {
  instance: Instance
  busy: boolean
  onClone: () => void
  onDelete: () => void
  onSettings: () => void
  onVersion: () => void
  onEula: () => void
  refresh: () => Promise<void>
}

export default function InstanceControl({ instance, busy, onClone, onDelete, onSettings, onVersion, onEula, refresh }: Props) {
  const { spec, id } = instance
  const [report, setReport] = useState<PreflightReport>()
  const [version, setVersion] = useState('')
  const [checking, setChecking] = useState('')
  const [error, setError] = useState('')
  const manage = can('settings')
  const local = (spec.node_id || instance.node_id || 'local') === 'local'
  const check = async (type: 'start' | 'version') => {
    setChecking(type)
    setError('')
    try {
      if (type === 'start') {
        setReport(undefined)
        setReport(await api.preflight(id))
      } else {
        setVersion('')
        if (manage) await api.rescanVersion(id)
        setVersion((await api.versionCompare(id)).note)
        if (manage) await refresh()
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setChecking('')
    }
  }

  return <div className="instance-page">
    <div className="workspace-grid">
      <section className="card-panel">
        <div className="section-heading">
          <h3>启动配置</h3>
          {manage && <button className="link-btn" onClick={onSettings}>编辑设置</button>}
        </div>
        <dl className="summary-list">
          <dt>启动命令</dt><dd><code>{startupCommand(instance)}</code></dd>
          <dt>工作目录</dt><dd><code>{spec.workdir}</code></dd>
          {spec.runtime === 'docker' && <><dt>容器镜像</dt><dd>{spec.docker_image || '默认镜像'}</dd></>}
          <dt>内存上限</dt><dd>{spec.memory_mib} MiB</dd>
          <dt>崩溃重启</dt><dd>{spec.auto_restart ? '已开启' : '未开启'}</dd>
          {spec.core !== 'demo' && <><dt>Mojang EULA</dt><dd>{spec.eula_accepted ? '已同意'
            : manage ? <button className="link-btn" onClick={onEula}>阅读并确认</button> : '未同意'}</dd></>}
        </dl>
      </section>
      <section className="card-panel">
        <div className="section-heading"><h3>检查与维护</h3></div>
        <div className="maintenance-row">
          <div><strong>启动检查</strong><p>{local ? '检查端口、磁盘和启动条件' : '远程实例的端口和磁盘请在节点上核实'}</p></div>
          <button className="btn btn-ghost" disabled={busy || !!checking} onClick={() => void check('start')}>
            {checking === 'start' ? '检查中…' : '检查'}</button>
        </div>
        {report && <div className="check-report" role="status">
          {local && <p>目录占用 {formatBytes(report.used_bytes)} · 磁盘可用 {formatBytes(report.free_bytes)}</p>}
          {report.warnings.length ? report.warnings.map((warning, i) => <p key={i}>{warning}</p>) : '未发现启动警告'}
        </div>}
        <div className="maintenance-row">
          <div><strong>核心版本</strong><p>{spec.core} {spec.mc_version ?? ''}</p></div>
          <button className="btn btn-ghost" disabled={busy || !!checking} onClick={() => void check('version')}>
            {checking === 'version' ? '检查中…' : '版本检查'}</button>
        </div>
        {version && <p className="check-report" role="status">{version}</p>}
        {error && <p className="error" role="alert">{error}</p>}
        {can('plugins') && <button className="link-btn" onClick={onVersion}>安装核心或导入服务端</button>}
      </section>
    </div>
    {can('rcon') && <RconPanel instanceId={id} status={instance.status} instanceBusy={busy} />}
    {manage && <section className="card-panel">
      <div className="maintenance-row">
        <div><strong>克隆实例</strong><p>复制当前实例，系统会为新实例分配端口。</p></div>
        <button className="btn btn-ghost" disabled={busy} onClick={onClone}>克隆实例</button>
      </div>
      <div className="maintenance-row remove-instance">
        <div><strong>删除实例</strong><p>停止实例并移除面板记录。工作目录和备份会保留。</p></div>
        <button className="btn btn-danger" disabled={busy} onClick={onDelete}>删除实例</button>
      </div>
    </section>}
  </div>
}
