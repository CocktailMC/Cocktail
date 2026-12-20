import { useEffect, useEffectEvent, useMemo, useState } from 'react'
import { parseArgs } from './startupArgs'
import type { FormEvent } from 'react'
import {
  api,
  type CoreLoader,
  type CoreVersion,
  type CreateInstanceBody,
  type DockerImage,
  type Instance,
  type NodeInfo,
} from './api'
import {
  INSTALLABLE_CORE_GROUPS,
  JAVA_MAJORS,
  coreHasLoaders,
  isInstallableCore,
  recommendedJavaMajor,
} from './cores'
import {
  EULA_AKA_URL,
  EULA_OFFICIAL_URL,
  EULA_SECTIONS,
  EULA_ZH_SUMMARY,
} from './eulaText'

const STEPS = ['基本信息', '运行时与资源', '核心与启动', 'EULA', '确认创建'] as const
const ARCHIVE_ACCEPT = '.7z,.zip,.tar,.tar.gz,.tgz,.gz,.xz,.bz2,.jar'

type CustomSource = 'archive' | 'jar' | 'command'

type Props = {
  instances: Instance[]
  dockerAvailable: boolean
  dockerMessage: string
  busy: boolean
  submitTask: import('./taskModel').Submit
  onBusy: (v: boolean, label?: string) => void
  onError: (msg: string | null) => void
  onCancel: () => void
  onCreated: (inst: Instance, next: 'version' | 'dashboard') => void
}

export default function CreateInstancePage({
  instances,
  dockerAvailable,
  dockerMessage,
  busy,
  onBusy,
  submitTask,
  onError,
  onCancel,
  onCreated,
}: Props) {
  const [step, setStep] = useState(0)
  const [name, setName] = useState('my-server')
  const [group, setGroup] = useState('default')
  const [tags, setTags] = useState('')
  const [core, setCore] = useState('custom')
  const [runtime, setRuntime] = useState<'process' | 'docker'>('process')
  const [image, setImage] = useState('eclipse-temurin:21-jre')
  const [cpu, setCpu] = useState(1)
  const [memory, setMemory] = useState(2048)
  const [nodeId, setNodeId] = useState('local')
  const usedPorts = new Set(instances
    .filter(i => (i.spec.node_id || i.node_id || 'local') === (nodeId || 'local'))
    .map(i => i.spec.port))
  const [port, setPort] = useState(() => {
    let p = 25565
    while (usedPorts.has(p)) p += 1
    return p
  })
  const [autoRestart, setAutoRestart] = useState(false)
  const [command, setCommand] = useState('')
  const [args, setArgs] = useState('')
  const [eulaRead, setEulaRead] = useState(false)
  const [eulaAccepted, setEulaAccepted] = useState(false)
  const [jarFile, setJarFile] = useState<File | null>(null)
  const [archiveFile, setArchiveFile] = useState<File | null>(null)
  const [customSource, setCustomSource] = useState<CustomSource>('archive')
  const [nodes, setNodes] = useState<NodeInfo[]>([])
  const [gameVersions, setGameVersions] = useState<CoreVersion[]>([])
  const [gameVersion, setGameVersion] = useState('')
  const [loaders, setLoaders] = useState<CoreLoader[]>([])
  const [loader, setLoader] = useState('')
  const [versionsLoading, setVersionsLoading] = useState(false)
  const [javaMajor, setJavaMajor] = useState(0)
  const [dockerImages, setDockerImages] = useState<DockerImage[]>([])

  useEffect(() => {
    api
      .listNodes()
      .then((list) => {
        setNodes(list)
        setNodeId((id) => list.some((n) => n.id === id) ? id : list[0]?.id ?? id)
      })
      .catch(() => undefined)
  }, [])

  useEffect(() => {
    if (!dockerAvailable) return
    api
      .dockerImages()
      .then(setDockerImages)
      .catch(() => setDockerImages([]))
  }, [dockerAvailable])

  const reportVersionError = useEffectEvent(onError)
  const chooseVersion = (version: string) => {
    setGameVersion(version)
    setLoaders([])
    setLoader('')
  }
  const chooseCore = (next: string) => {
    if (next === core) return
    setArchiveFile(null)
    setJarFile(null)
    setCore(next)
    chooseVersion('')
    setGameVersions([])
    setVersionsLoading(isInstallableCore(next))
  }

  useEffect(() => {
    if (!isInstallableCore(core)) return
    let cancelled = false
    api
      .listCoreVersions(core)
      .then((list) => {
        if (cancelled) return
        setGameVersions(list)
        setGameVersion(list.find((v) => v.latest)?.id ?? list[0]?.id ?? '')
      })
      .catch((err: Error) => {
        if (cancelled) return
        setGameVersions([])
        setGameVersion('')
        reportVersionError(err.message)
      })
      .finally(() => {
        if (!cancelled) setVersionsLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [core])

  useEffect(() => {
    if (!isInstallableCore(core) || !gameVersion || !coreHasLoaders(core)) return
    let cancelled = false
    api
      .listCoreLoaders(core, gameVersion)
      .then((list) => {
        if (cancelled) return
        setLoaders(list)
        setLoader('')
      })
      .catch(() => {
        if (cancelled) return
        setLoaders([])
        setLoader('')
      })
    return () => {
      cancelled = true
    }
  }, [core, gameVersion])

  const needsEula = core !== 'demo'
  const portConflict = usedPorts.has(port)
  const resourceError = !Number.isInteger(port) || port < 1 || port > 65535
    ? '端口必须为 1 到 65535 的整数'
    : portConflict ? `当前节点的端口 ${port} 已分配给其他实例`
    : !Number.isInteger(memory) || memory < 256 ? '内存至少为 256 MiB，请输入整数'
    : runtime === 'docker' && !image.trim() ? '请填写 Docker 镜像'
    : runtime === 'docker' && cpu < 0.1 ? 'CPU 限制至少为 0.1'
    : ''
  const customCommand = core === 'custom' && (customSource === 'command' ||
    (customSource === 'archive' && !!command.trim()))
  let argv: string[] = []
  let argsError = ''
  if (customCommand) {
    try { argv = parseArgs(args) }
    catch (err) { argsError = (err as Error).message }
  }

  const previewCmd = useMemo(() => {
    if (core === 'demo') return '内置 demo（无需 jar）'
    if (isInstallableCore(core)) return gameVersion ? '安装时自动配置' : '待安装核心'
    if (core === 'custom' && customSource === 'jar' && !jarFile) return '待导入 JAR'
    if (core === 'custom' && customSource === 'jar' && jarFile) {
      return 'java -jar server.jar nogui'
    }
    if (core === 'custom' && customSource === 'archive') {
      if (command.trim()) {
        return `${command.trim()} ${args.trim()}`.trim()
      }
      return archiveFile
        ? `解压 ${archiveFile.name} 后自动检测`
        : '解压后自动检测启动命令'
    }
    return `${command.trim() || 'java'} ${args.trim()}`
  }, [core, gameVersion, command, args, customSource, jarFile, archiveFile])

  const canNext = () => {
    if (step === 0) return name.trim().length > 0
    if (step === 1) return !resourceError
    if (step === 2) return !argsError && !versionsLoading
    if (step === 3) {
      if (!needsEula) return true
      return eulaRead && eulaAccepted
    }
    return !resourceError && !argsError && !versionsLoading
  }

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (busy || !canNext()) return
    if (step < STEPS.length - 1) {
      setStep((s) => s + 1)
      return
    }
    const autoInstall =
      isInstallableCore(core) && Boolean(gameVersion)
    const importArchive = core === 'custom' && customSource === 'archive' && Boolean(archiveFile)
    const importJar = core === 'custom' && customSource === 'jar' && Boolean(jarFile)
    onBusy(true, '创建实例…')
    onError(null)
    try {
      const body: CreateInstanceBody = {
        name: name.trim(),
        core,
        memory_mib: memory,
        port,
        auto_restart: autoRestart,
        eula_accepted: needsEula ? eulaAccepted : true,
        runtime,
        group: group.trim() || 'default',
        node_id: nodeId,
        tags: tags
          .split(',')
          .map((t) => t.trim())
          .filter(Boolean),
        docker_image: runtime === 'docker' ? image.trim() : undefined,
        cpu_limit: runtime === 'docker' ? cpu : undefined,
        java_major: javaMajor >= 8 ? javaMajor : undefined,
      }
      if (customCommand) {
        body.command = command.trim() || 'java'
        body.args = argv
      }
      const created = await api.createInstance(body)
      if (importArchive || importJar || autoInstall) {
        const title = importArchive ? '导入整包' : importJar ? '导入 JAR' : `安装 ${core} ${gameVersion}`
        submitTask(created.id, title, async () => {
          if (importArchive && archiveFile) {
            await api.importArchive(created.id, archiveFile, {
              core: 'custom',
              accept_eula: eulaAccepted || !needsEula,
              command: command.trim() || undefined,
              args: customCommand ? argv : undefined,
            })
          } else if (importJar && jarFile) {
            await api.installJar(created.id, jarFile, {
              path: 'server.jar',
              core: 'custom',
              accept_eula: eulaAccepted || !needsEula,
            })
          } else if (autoInstall) {
            await api.installCore(created.id, core, gameVersion, loader || undefined)
          }
        })
      }
      onCreated(
        created,
        core === 'demo' || importJar || importArchive || autoInstall
          ? 'dashboard'
          : 'version',
      )
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err))
    } finally {
      onBusy(false)
    }
  }

  return (
    <div className="page-flow">
      <div className="page-flow-head">
        <div>
          <p className="eyebrow">新建实例</p>
          <h2>创建 Minecraft 服务器</h2>
          <p className="meta">
            配置运行时、资源与启动方式；正式核心需同意 Mojang EULA。
          </p>
        </div>
        <button type="button" className="btn btn-ghost" onClick={onCancel}>
          返回
        </button>
      </div>

      <ol className="wizard-steps">
        {STEPS.map((label, i) => (
          <li
            key={label}
            className={
              i === step ? 'active' : i < step ? 'done' : undefined
            }
          >
            <span className="step-num">{i + 1}</span>
            {label}
          </li>
        ))}
      </ol>

      <form className="card-panel wizard-panel" onSubmit={submit}>
        {step === 0 && (
          <div className="settings">
            <h3 className="card-title">基本信息</h3>
            <label>
              实例名称
              <input
                value={name}
                onChange={(e) => setName(e.target.value)}
                required
                placeholder="my-server"
              />
            </label>
            <label>
              调度节点
              <select value={nodeId} onChange={(e) => setNodeId(e.target.value)}>
                {(nodes.length ? nodes : [{ id: 'local', name: '本机控制面', kind: 'local', created_at: '', online: true }]).map(
                  (n) => (
                    <option key={n.id} value={n.id}>
                      {n.name}
                      {n.kind === 'local' ? '（本机）' : n.online ? '（在线）' : '（离线）'}
                      {n.instance_count != null ? ` · ${n.instance_count} 实例` : ''}
                    </option>
                  ),
                )}
              </select>
            </label>
            <p className="meta">
              部署节点可选本机或远程 Agent。节点名称建议用「上海 / 北京 / 海外」区分区域。
            </p>
            <label>
              分组
              <input
                value={group}
                onChange={(e) => setGroup(e.target.value)}
                placeholder="default"
              />
            </label>
            <label>
              标签（逗号分隔）
              <input
                value={tags}
                onChange={(e) => setTags(e.target.value)}
                placeholder="survival, smp"
              />
            </label>
          </div>
        )}

        {step === 1 && (
          <div className="settings">
            <h3 className="card-title">运行时与资源</h3>
            <fieldset className="settings" style={{ border: 0, padding: 0, margin: 0 }}>
              <legend className="label">运行方式</legend>
              <label className="check">
                <input
                  type="radio"
                  name="runtime"
                  checked={runtime === 'process'}
                  onChange={() => setRuntime('process')}
                />
                Java 进程（实例 JRE）
              </label>
              <label className="check">
                <input
                  type="radio"
                  name="runtime"
                  checked={runtime === 'docker'}
                  onChange={() => setRuntime('docker')}
                  disabled={!dockerAvailable}
                />
                Docker 容器
              </label>
            </fieldset>
            <label>
              Java 版本
              <select
                value={javaMajor}
                onChange={(e) => {
                  const v = Number(e.target.value)
                  setJavaMajor(v)
                  const major = v || recommendedJavaMajor(gameVersion || undefined)
                  if (
                    runtime === 'docker' &&
                    (!image.trim() || image.startsWith('eclipse-temurin:'))
                  ) {
                    setImage(`eclipse-temurin:${major}-jre`)
                  }
                }}
              >
                <option value={0}>
                  自动（推荐 {recommendedJavaMajor(gameVersion || undefined)}
                  {gameVersion ? ` · ${gameVersion}` : ''}）
                </option>
                {JAVA_MAJORS.map((m) => (
                  <option key={m} value={m}>
                    Java {m}
                    {m === 8 ? '（1.16 及更早）' : ''}
                    {m === 17 ? '（1.17–1.20.4）' : ''}
                    {m === 21 ? '（1.20.5+）' : ''}
                  </option>
                ))}
              </select>
            </label>
            <p className="meta">
              本机进程：每个杯子独占文件根，并从模板复制一份 Temurin 到{' '}
              <code>runtime/jre</code>
              ，不用系统 Java。Docker：默认 eclipse-temurin 镜像，工作目录挂到 /data。
            </p>
            {runtime === 'docker' && (
              <>
                <p className={dockerAvailable ? 'meta ok' : 'error'}>
                  {dockerMessage ||
                    (dockerAvailable ? 'Docker 就绪' : 'Docker 不可用')}
                </p>
                <label>
                  镜像
                  <input
                    value={image}
                    onChange={(e) => setImage(e.target.value)}
                    list="docker-images"
                    placeholder="eclipse-temurin:21-jre"
                  />
                  <datalist id="docker-images">
                    {dockerImages.map((im) => (
                      <option key={im.id + im.repo_tag} value={im.repo_tag}>
                        {im.size}
                      </option>
                    ))}
                  </datalist>
                </label>
                {dockerImages.length > 0 && (
                  <p className="meta">
                    本机已有 {dockerImages.length} 个镜像；端口映射 主机:{port} →
                    容器:25565，内存/CPU 作为资源限制。
                  </p>
                )}
                <label>
                  CPU 限制（--cpus）
                  <input
                    type="number"
                    min={0.1}
                    step={0.1}
                    value={cpu}
                    onChange={(e) => setCpu(Number(e.target.value))}
                  />
                </label>
              </>
            )}
            <label>
              内存 MiB（进程注入 -Xmx；容器同时 --memory）
              <input
                type="number"
                min={256}
                value={memory}
                onChange={(e) => setMemory(Number(e.target.value))}
              />
            </label>
            <label>
              端口
              <input
                type="number"
                min={1}
                max={65535}
                value={port}
                onChange={(e) => setPort(Number(e.target.value))}
              />
            </label>
            {resourceError && <p className="error" role="alert">{resourceError}</p>}
            <p className="meta">
              Docker 映射为 主机:{port} → 容器:25565；进程模式直接监听该端口。
            </p>
            <label className="check">
              <input
                type="checkbox"
                checked={autoRestart}
                onChange={(e) => setAutoRestart(e.target.checked)}
              />
              崩溃后自动重启
            </label>
          </div>
        )}

        {step === 2 && (
          <div className="settings">
            <h3 className="card-title">核心与启动</h3>
            <label>
              服务端类型
              <select
                value={core}
                onChange={(e) => chooseCore(e.target.value)}
              >
                <option value="custom">自定义导入（压缩包 / jar / 命令）</option>
                {INSTALLABLE_CORE_GROUPS.map((g) => (
                  <optgroup key={g.label} label={g.label}>
                    {g.items.map((item) => (
                      <option key={item.id} value={item.id}>
                        {item.label}（创建后可在线安装）
                      </option>
                    ))}
                  </optgroup>
                ))}
                <option value="demo">Demo（无需 jar，仅联调）</option>
              </select>
            </label>
            {core === 'custom' && (
              <>
                <fieldset className="settings" style={{ border: 0, padding: 0, margin: 0 }}>
                  <legend className="label">导入方式</legend>
                  <label className="check">
                    <input
                      type="radio"
                      name="custom-source"
                      checked={customSource === 'archive'}
                      onChange={() => {
                        setCustomSource('archive')
                        setJarFile(null)
                      }}
                    />
                    导入压缩包（7z / zip / tar.gz）
                  </label>
                  <label className="check">
                    <input
                      type="radio"
                      name="custom-source"
                      checked={customSource === 'jar'}
                      onChange={() => {
                        setCustomSource('jar')
                        setArchiveFile(null)
                      }}
                    />
                    导入 server.jar
                  </label>
                  <label className="check">
                    <input
                      type="radio"
                      name="custom-source"
                      checked={customSource === 'command'}
                      onChange={() => {
                        setCustomSource('command')
                        setJarFile(null)
                        setArchiveFile(null)
                        if (!command.trim()) setCommand('java')
                        if (!args.trim()) setArgs('-jar server.jar nogui')
                      }}
                    />
                    仅自定义启动命令
                  </label>
                </fieldset>
                {customSource === 'archive' && (
                  <>
                    <label>
                      服务器压缩包（可选，也可创建后再导入）
                      <input
                        type="file"
                        accept={ARCHIVE_ACCEPT}
                        onChange={(e) =>
                          setArchiveFile(e.target.files?.[0] ?? null)
                        }
                      />
                    </label>
                    {archiveFile && (
                      <p className="meta ok">已选择：{archiveFile.name}</p>
                    )}
                    <p className="meta">
                      内置 7-Zip 解压到实例目录；若压缩包只有一层目录会自动铺平。解压后识别
                      server.jar、Forge/NeoForge 参数或 run.bat / start.sh。
                    </p>
                  </>
                )}
                {customSource === 'jar' && (
                  <>
                    <label>
                      导入 server.jar（可选，也可创建后再导入）
                      <input
                        type="file"
                        accept=".jar"
                        onChange={(e) => setJarFile(e.target.files?.[0] ?? null)}
                      />
                    </label>
                    {jarFile && (
                      <p className="meta ok">已选择：{jarFile.name}</p>
                    )}
                  </>
                )}
                <label>
                  启动命令
                  <input
                    value={command}
                    onChange={(e) => setCommand(e.target.value)}
                    placeholder={
                      customSource === 'archive'
                        ? '留空则解压后自动检测，例如 java 或 cmd.exe'
                        : 'java'
                    }
                    disabled={customSource === 'jar'}
                  />
                </label>
                <label>
                  启动参数（含空格的参数用双引号包裹）
                  <input
                    value={args}
                    onChange={(e) => setArgs(e.target.value)}
                    placeholder={
                      customSource === 'archive'
                        ? '留空则自动检测，例如 -jar server.jar nogui'
                        : '-jar server.jar nogui'
                    }
                    disabled={customSource === 'jar'}
                  />
                </label>
                {argsError && <p role="alert" className="error">{argsError}</p>}
                <p className="meta">
                  {customSource === 'jar' && jarFile
                    ? '导入 jar 后将自动配置为 java -jar server.jar nogui'
                    : `当前预览：${previewCmd}`}
                </p>
              </>
            )}
            {isInstallableCore(core) && (
              <>
                <label>
                  游戏版本（可选，默认最新）
                  <select
                    value={gameVersion}
                    onChange={(e) => chooseVersion(e.target.value)}
                    disabled={versionsLoading}
                  >
                    <option value="">{versionsLoading ? '正在获取版本…' : '稍后安装'}</option>
                    {gameVersions.map((v) => (
                      <option key={v.id} value={v.id}>
                        {v.label ?? v.id}
                        {v.latest ? '（最新）' : ''}
                      </option>
                    ))}
                  </select>
                </label>
                {coreHasLoaders(core) && gameVersion && (
                  <label>
                    {core === 'arclight' ? '混合变体（可选）' : '加载器版本（可选）'}
                    <select
                      value={loader}
                      onChange={(e) => setLoader(e.target.value)}
                    >
                      <option value="">
                        {core === 'arclight'
                          ? '优先 NeoForge，没有则回退'
                          : '最新稳定（默认）'}
                      </option>
                      {loaders.map((l) => (
                        <option key={l.id} value={l.id}>
                          {l.label ? `${l.id}（${l.label}）` : l.id}
                          {l.latest ? ' · latest' : ''}
                          {l.recommended && !l.label ? ' · recommended' : ''}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                <p className="meta">
                  {gameVersion
                    ? core === 'forge' ||
                      core === 'neoforge' ||
                      core === 'quilt'
                      ? '创建后会自动下载安装器；若本机没有合适的 Java，会从 Adoptium 补全 Temurin 再安装。'
                      : '创建后会自动下载服务器包并配置启动命令。'
                    : '未选版本则创建空实例，之后可在「版本 / 导入」页安装。'}
                </p>
              </>
            )}
            {core === 'demo' && (
              <p className="meta">Demo 模式不需要 EULA 与 jar，适合验证控制面。</p>
            )}
          </div>
        )}

        {step === 3 && (
          <div className="eula-step">
            <h3 className="card-title">Minecraft EULA</h3>
            {needsEula ? (
              <>
                <div className="eula-zh">{EULA_ZH_SUMMARY}</div>
                <p className="meta eula-links">
                  官方原文：
                  <a href={EULA_OFFICIAL_URL} target="_blank" rel="noreferrer">
                    minecraft.net/eula
                  </a>
                  {' · '}
                  <a href={EULA_AKA_URL} target="_blank" rel="noreferrer">
                    aka.ms/MinecraftEULA
                  </a>
                </p>
                <div className="eula-scroll" tabIndex={0}>
                  {EULA_SECTIONS.map((sec) => (
                    <section key={sec.title} className="eula-section">
                      <h4>{sec.title}</h4>
                      <pre>{sec.body}</pre>
                    </section>
                  ))}
                </div>
                <label className="check">
                  <input
                    type="checkbox"
                    checked={eulaRead}
                    onChange={(e) => {
                      setEulaRead(e.target.checked)
                      if (!e.target.checked) setEulaAccepted(false)
                    }}
                  />
                  我已阅读上方 EULA 原文（及官网最新版本）
                </label>
                <label className="check">
                  <input
                    type="checkbox"
                    checked={eulaAccepted}
                    onChange={(e) => setEulaAccepted(e.target.checked)}
                    disabled={!eulaRead}
                  />
                  我同意 Minecraft EULA，并授权 Cocktail 写入 eula=true
                </label>
              </>
            ) : (
              <p className="meta">Demo 实例无需同意 EULA，可直接创建。</p>
            )}
          </div>
        )}

        {step === 4 && (
          <div className="settings">
            <h3 className="card-title">确认创建</h3>
            {resourceError && <p className="error" role="alert">{resourceError}，请返回运行时与资源步骤修改。</p>}
            <table className="info-table">
              <tbody>
                <tr>
                  <td>名称</td>
                  <td>{name.trim()}</td>
                </tr>
                <tr>
                  <td>分组 / 标签</td>
                  <td>
                    {group || 'default'}
                    {tags ? ` · ${tags}` : ''}
                  </td>
                </tr>
                <tr>
                  <td>部署节点</td>
                  <td>{nodes.find(n => n.id === nodeId)?.name || nodeId}</td>
                </tr>
                <tr>
                  <td>运行时</td>
                  <td>
                    {runtime === 'docker'
                      ? `Docker · ${image} · ${cpu} CPU`
                      : '本机进程'}
                    {` · Java ${javaMajor >= 8 ? javaMajor : `自动 ${recommendedJavaMajor(gameVersion || undefined)}`}`}
                  </td>
                </tr>
                <tr>
                  <td>内存 / 端口</td>
                  <td>
                    {memory} MiB · :{port}
                  </td>
                </tr>
                <tr>
                  <td>核心</td>
                  <td>
                    {core}
                    {archiveFile
                      ? ` · 将解压 ${archiveFile.name}`
                      : jarFile
                        ? ` · 将导入 ${jarFile.name}`
                        : isInstallableCore(core) && gameVersion
                          ? ` · ${gameVersion}${loader ? ` / ${loader}` : ''}`
                          : isInstallableCore(core)
                            ? ' · 稍后安装'
                            : ''}
                  </td>
                </tr>
                <tr>
                  <td>启动</td>
                  <td>
                    <code>
                      {jarFile && customSource === 'jar'
                        ? 'java -jar server.jar nogui'
                        : previewCmd}
                    </code>
                  </td>
                </tr>
                <tr>
                  <td>EULA</td>
                  <td>{needsEula ? (eulaAccepted ? '已同意' : '未同意') : '不适用'}</td>
                </tr>
                <tr>
                  <td>自动重启</td>
                  <td>{autoRestart ? '是' : '否'}</td>
                </tr>
                <tr>
                  <td>隔离</td>
                  <td>
                    独占文件根 <code>data/instances/&lt;id&gt;</code>
                    {runtime === 'process'
                      ? ' · 独立 JRE runtime/jre（不用系统 Java）'
                      : ' · Docker 镜像内 JRE，工作目录挂到 /data'}
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
        )}

        <div className="wizard-actions">
          <button
            type="button"
            className="btn btn-ghost"
            disabled={busy || step === 0}
            onClick={() => setStep((s) => Math.max(0, s - 1))}
          >
            上一步
          </button>
          <div className="spacer" />
          <button
            type="button"
            className="btn btn-ghost"
            disabled={busy}
            onClick={onCancel}
          >
            取消
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={busy || !canNext()}
          >
            {step < STEPS.length - 1 ? '下一步' : busy ? '创建中…' : '创建实例'}
          </button>
        </div>
      </form>
    </div>
  )
}
