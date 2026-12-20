import { scheduleLoad } from './scheduleLoad'
import { formatArgs, parseArgs, startupCommand } from './startupArgs'
import { useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import {
  api,
  eventsWsUrl,
  hasSession,
  logsWsUrl,
  clearSession,
  can,
  sessionExpired,
  setUnauthorizedHandler,
  setPermissions,
  formatBps,
  formatBytes,
  formatDuration,
  type AuthSession,
  type BackupInfo,
  type FileEntry,
  type HealthInfo,
  type Instance,
  type InstanceStatus,
  type UpdateInstanceBody,
  type LogLine,
  type PlayerInfo,
  type PropertyEntry,
  type Schedule,
  type WorldInfo,
  type CoreVersion,
  type CoreLoader,
  type MetricSample,
  type PanelEvent,
  type DownloadProgress,
} from './api'
import CreateInstancePage from './CreateInstancePage'
import EulaPage from './EulaPage'
import { useTasks } from './useTasks'
import { TaskDrawer, TaskPreview } from './TaskCenter'
import BusyOverlay from './BusyOverlay'
import PropertiesPanel from './PropertiesPanel'
import PluginStore from './PluginStore'
import HomePage from './HomePage'
import HomeSettings from './HomeSettings'
import AuditPage from './AuditPage'
import NetworkPage from './NetworkPage'
import GlobalNetworkPage from './GlobalNetworkPage'
import NodesPage from './NodesPage'
import PlayerDetailPanel from './PlayerDetailPanel'
import InstanceConsole from './InstanceConsole'
import ExtensionsPage from './ExtensionsPage'
import { parseHash, writeHash, type HomeTab } from './hashRoute'
import AutomationsPage from './AutomationsPage'
import EventFeed from './EventFeed'
import UsersPage from './UsersPage'
import SpecYamlPanel from './SpecYamlPanel'
import SetupPage from './SetupPage'
import TutorialsPage from './TutorialsPage'
import CommunityPage from './CommunityPage'
import LeaderboardPage from './LeaderboardPage'
import AboutPage from './AboutPage'
import UnitsPage from './UnitsPage'
import Wordmark from './Wordmark'
import LoginPage from './LoginPage'
import { confirmDanger } from './confirm'
import { useLiveSocket } from './useLiveSocket'
import {
  INSTALLABLE_CORE_GROUPS,
  JAVA_MAJORS,
  coreHasLoaders,
  defaultModrinthLoader,
  defaultModrinthProjectType,
  isInstallableCore,
  recommendedJavaMajor,
} from './cores'
import './App.css'
import './shell.css'
import './pages.css'
import './polish.css'
import InstanceRail from './InstanceRail'
import DashPane from './DashPane'
import InstanceControl from './InstanceControl'
import './workspace.css'

const STATUS_LABEL: Record<InstanceStatus, string> = {
  created: '已创建',
  starting: '启动中',
  running: '运行中',
  stopping: '停止中',
  stopped: '已停止',
  crashed: '崩溃',
}

type Tab =
  | 'dashboard'
  | 'control'
  | 'console'
  | 'files'
  | 'backups'
  | 'settings'
  | 'properties'
  | 'version'
  | 'players'
  | 'automations'
  | 'network'
  | 'worlds'
  | 'plugins'
  | 'schedules'

type InstanceTab = { id: Tab; label: string; perm?: string }

const PRIMARY_TABS: InstanceTab[] = [
  { id: 'dashboard', label: '仪表盘' },
  { id: 'console', label: '控制台' },
  { id: 'players', label: '玩家' },
  { id: 'network', label: '网络' },
  { id: 'control', label: '维护' },
]

const MORE_TABS: InstanceTab[] = [
  { id: 'automations', label: '自动化', perm: 'automations' },
  { id: 'properties', label: '服务端配置', perm: 'settings' },
  { id: 'plugins', label: '插件/模组', perm: 'plugins' },
  { id: 'files', label: '文件', perm: 'files' },
  { id: 'worlds', label: '世界', perm: 'backups' },
  { id: 'backups', label: '备份', perm: 'backups' },
  { id: 'schedules', label: '计划任务', perm: 'automations' },
  { id: 'version', label: '版本 / 导入', perm: 'plugins' },
  { id: 'settings', label: '系统设置', perm: 'settings' },
]

const PLANE_LINKS: { tab: HomeTab; label: string; perm?: string }[] = [
  { tab: 'overview', label: '机群总览' },
  { tab: 'network', label: '全局网络', perm: 'netops.view' },
  { tab: 'events', label: '事件中心' },
  { tab: 'users', label: '用户权限', perm: 'users' },
  { tab: 'settings', label: '服务器设置', perm: 'settings' },
  { tab: 'nodes', label: '节点 / Agent', perm: 'nodes' },
  { tab: 'units', label: 'Units / Job' },
  { tab: 'extensions', label: '扩展中心', perm: 'settings' },
  { tab: 'audit', label: '审计日志', perm: 'settings' },
  { tab: 'tutorials', label: '视频教程' },
  { tab: 'community', label: '封禁与工单', perm: 'players' },
  { tab: 'leaderboard', label: '排行榜', perm: 'players' },
  { tab: 'about', label: '关于 Cocktail' },
]

function closeDetails(el: HTMLElement) {
  el.closest('details')?.removeAttribute('open')
}

export default function App() {
  const [instances, setInstances] = useState<Instance[]>([])
  const [selectedId, commitSelectedId] = useState<string | null>(null)
  const selectedIdRef = useRef<string | null>(null)
  const selectionEpoch = useRef(0)
  const refreshEpoch = useRef(0)
  const statusRefreshTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const fileReadEpoch = useRef(0)
  const propsReadEpoch = useRef(0)
  const [logs, setLogs] = useState<LogLine[]>([])
  const [view, setView] = useState<'manager' | 'create' | 'eula'>('manager')
  const [homeTab, setHomeTab] = useState<HomeTab>('overview')
  const [pluginFocus, setPluginFocus] = useState<string | null>(null)
  const [wasmPlugins, setWasmPlugins] = useState<
    { id: string; label: string; icon: string }[]
  >([])
  const [mkdirName, setMkdirName] = useState('')
  const [setCommand, setSetCommand] = useState('java')
  const [setArgs, setSetArgs] = useState('-jar server.jar nogui')
  const [fleet, setFleet] = useState<{
    total: number
    running: number
    stopped: number
    starting: number
    crashed: number
    docker: { available: boolean; message: string }
  } | null>(null)
  const [busy, setBusy] = useState(false)
  const [busyLabel, setBusyLabel] = useState('处理中…')
  const [error, setError] = useState<string | null>(null)
  const [logoutState, setLogoutState] = useState<'idle' | 'pending' | 'failed'>('idle')
  const [notice, setNotice] = useState<string | null>(null)
  const [health, setHealth] = useState<string>('…')
  const [envInfo, setEnvInfo] = useState<HealthInfo | null>(null)
  const [tab, setTab] = useState<Tab>('console')
  const [cmd, setCmd] = useState('')

  const [filePath, commitFilePath] = useState('')
  const filePathRef = useRef('')
  const [files, setFiles] = useState<FileEntry[]>([])
  const [editPath, setEditPath] = useState<string | null>(null)
  const [editContent, setEditContent] = useState('')
  const [editOwner, setEditOwner] = useState<string | null>(null)

  const [backups, setBackups] = useState<BackupInfo[]>([])

  const [setNameVal, setSetNameVal] = useState('')
  const [setMem, setSetMem] = useState(1024)
  const [setPort, setSetPort] = useState(25565)
  const [setAuto, setSetAuto] = useState(false)
  const [setEula, setSetEula] = useState(false)
  const [setRuntime, setSetRuntime] = useState<'process' | 'docker'>('process')
  const [setImage, setSetImage] = useState('eclipse-temurin:21-jre')
  const [setCpu, setSetCpu] = useState(1)
  const [setGroup, setSetGroup] = useState('default')
  const [setTags, setSetTags] = useState('')
  const [setBackupKeep, setSetBackupKeep] = useState(7)
  const [setBackupHour, setSetBackupHour] = useState<number | ''>('')
  const [setJavaMajor, setSetJavaMajor] = useState(0)
  const [propsEntries, setPropsEntries] = useState<PropertyEntry[]>([])
  const [propsOwner, setPropsOwner] = useState<string | null>(null)
  const [propsEpoch, setPropsEpoch] = useState(0)
  const [authRequired, setAuthRequired] = useState(false)
  const [gate, setGate] = useState<
    'loading' | 'setup' | 'login' | 'offline' | 'app'
  >('loading')
  const [adminName, setAdminName] = useState('管理员')
  const [panelName, setPanelName] = useState('Cocktail')
  const [coreVersions, setCoreVersions] = useState<CoreVersion[]>([])
  const [installCore, setInstallCore] = useState('paper')
  const [installVer, setInstallVer] = useState('')
  const [installLoaders, setInstallLoaders] = useState<CoreLoader[]>([])
  const [installLoader, setInstallLoader] = useState('')
  const [players, setPlayers] = useState<PlayerInfo[] | null>(null)
  const [playerHistory, setPlayerHistory] = useState<PlayerInfo[]>([])
  const [playerQuery, setPlayerQuery] = useState('')
  const [detailPlayer, setDetailPlayer] = useState<string | null>(null)
  const [panelEvents, setPanelEvents] = useState<PanelEvent[]>([])
  const [metricHistory, setMetricHistory] = useState<MetricSample[]>([])
  const [worlds, setWorlds] = useState<WorldInfo[]>([])
  const [plugins, setPlugins] = useState<
    { name: string; path: string; size: number; enabled: boolean }[]
  >([])
  const [schedules, setSchedules] = useState<Schedule[]>([])
  const [schedKind, setSchedKind] = useState<'backup' | 'restart' | 'command'>(
    'backup',
  )
  const [schedSecs, setSchedSecs] = useState<number | ''>(3600)
  const [schedCmd, setSchedCmd] = useState('')
  const currentSchedules = schedules.filter(s => s.instance_id === selectedId)
  const scheduleLabel = { backup: '定时备份', restart: '定时重启', command: '定时命令' }
  const scheduleError = !schedSecs || !Number.isInteger(schedSecs) || schedSecs < 30 || schedSecs > 366 * 86400
    ? '间隔应为 30 至 31622400 秒的整数（最长 366 天）'
    : schedKind === 'command' && !schedCmd.trim() ? '请输入要定时执行的命令' : ''
  const [importWorldName, setImportWorldName] = useState('world')

  const setFilePath = (path: string) => {
    if (filePathRef.current !== path) {
      fileReadEpoch.current += 1
      setFiles([])
      setEditPath(null)
      setEditOwner(null)
    }
    filePathRef.current = path
    commitFilePath(path)
  }

  const setSelectedId = (id: string | null) => {
    if (selectedIdRef.current !== id) {
      selectedIdRef.current = id
      selectionEpoch.current += 1
      fileReadEpoch.current += 1
      propsReadEpoch.current += 1
      setLogs([])
      setCmd('')
      setMkdirName('')
      setSchedKind('backup')
      setSchedSecs(3600)
      setSchedCmd('')
      setSchedules([])
      setImportWorldName('world')
      setNotice(null)
      setError(null)
      setFilePath('')
      setFiles([])
      setEditPath(null)
      setEditContent('')
      setEditOwner(null)
      setPropsEntries([])
      setPropsOwner(null)
      setPlayers(null)
      setPlayerHistory([])
      setDetailPlayer(null)
      setPlayerQuery('')
      setMetricHistory([])
      setWorlds([])
      setPlugins([])
      setBackups([])
    }
    commitSelectedId(id)
  }

  const isCurrentInstance = (id: string, epoch: number) =>
    selectedIdRef.current === id && selectionEpoch.current === epoch

  const updateInstanceList = async <T,>(id: string, request: () => Promise<T>, apply: (value: T) => void) => {
    const epoch = selectionEpoch.current
    const value = await request()
    if (isCurrentInstance(id, epoch)) apply(value)
  }

  const updateFiles = (id: string, path: string) => updateInstanceList(id, () => api.listFiles(id, path), (value) => {
    if (filePathRef.current === path) setFiles(value)
  })

  const loadProperties = async (id: string) => {
    const epoch = selectionEpoch.current
    const request = ++propsReadEpoch.current
    const list = await api.getProperties(id)
    if (!isCurrentInstance(id, epoch) || request !== propsReadEpoch.current) return
    setPropsEntries(list)
    setPropsOwner(id)
    setPropsEpoch((n) => n + 1)
  }

  const selected = useMemo(
    () => instances.find((i) => i.id === selectedId) ?? null,
    [instances, selectedId],
  )
  const instanceNames = useMemo(
    () => new Map(instances.map((i) => [i.id, i.spec.name])),
    [instances],
  )

  const displayPlayers = useMemo((): PlayerInfo[] => {
    if (players !== null) return players
    return (selected?.last_players ?? []).map((n) => ({
      name: n,
      online: true,
    }))
  }, [players, selected?.last_players])

  const matchPlayer = (p: PlayerInfo) =>
    (p.name + ' ' + (p.uuid ?? '')).toLowerCase().includes(playerQuery.trim().toLowerCase())

  const goHome = (tab: HomeTab = 'overview') => {
    setSelectedId(null)
    setHomeTab(tab)
    setView('manager')
    setPluginFocus(null)
    setError(null)
    writeHash({ kind: 'home', tab })
  }

  const refresh = async () => {
    const request = ++refreshEpoch.current
    const selectedAtRequest = selectedIdRef.current
    const [list, summary, events] = await Promise.all([
      api.listInstances(),
      api.fleetSummary(),
      api.listEvents().catch(() => [] as PanelEvent[]),
    ])
    if (refreshEpoch.current !== request) return
    setInstances(list)
    setFleet(summary)
    setPanelEvents(events)
    if (selectedIdRef.current && selectedIdRef.current === selectedAtRequest && !list.some((i) => i.id === selectedIdRef.current)) {
      goHome()
    }
  }

  const tasks = useTasks(gate === 'app', refresh)
  const instanceBusy = busy || (!!selectedId && tasks.pending.has(selectedId))

  const boot = async () => {
    try {
      const h = await api.health()
      setEnvInfo(h)
      setHealth(`${h.name} ${h.version} · ${h.release}`)
      setAuthRequired(h.auth_required)
      if (h.panel_name) setPanelName(h.panel_name)
      if (h.admin_username) setAdminName(h.admin_username)
      if (h.status !== 'ok') {
        setGate('offline')
        return
      }
      if (h.setup_required) {
        setGate('setup')
        return
      }
      if (!hasSession() || sessionExpired()) {
        clearSession()
        setGate('login')
        return
      }
      try {
        const me = await api.me()
        if (me.permissions) setPermissions(me.permissions)
        setAdminName(me.username)
        setPanelName(me.panel_name)
        await refresh()
        if (hasSession()) setGate('app')
      } catch {
        setGate(hasSession() ? 'offline' : 'login')
      }
    } catch {
      setEnvInfo(null)
      setHealth('offline')
      setGate('offline')
    }
  }

  useEffect(() => scheduleLoad(() => {
    boot().catch(() => setGate('offline'))
  }), [])

  const enterSession = async (session: AuthSession) => {
    setAdminName(session.username)
    setPanelName(session.panel_name)
    setAuthRequired(true)
    try {
      await refresh()
      if (hasSession()) setGate('app')
    } catch {
      // Setup/login succeeded. Retry the data load without submitting credentials again.
      setGate(hasSession() ? 'offline' : 'login')
    }
  }

  const leaveSession = () => {
    setLogoutState('idle')
    if (statusRefreshTimer.current) clearTimeout(statusRefreshTimer.current)
    refreshEpoch.current += 1
    clearSession()
    setSelectedId(null)
    setSchedules([])
    setInstances([])
    setWasmPlugins([])
    setView('manager')
    setHomeTab('overview')
    setError(null)
    setGate('login')
  }

  useEffect(() => {
    setUnauthorizedHandler(leaveSession)
    return () => setUnauthorizedHandler(null)
  }, [])

  useEffect(() => {
    if (gate !== 'app') return
    const timer = setInterval(() => {
      if (sessionExpired()) {
        leaveSession()
      }
    }, 60000)
    return () => clearInterval(timer)
  }, [gate])

  // 切换页面或实例标签时清空成功/信息提示，避免旧提示串到新页面。
  const [noticePage, setNoticePage] = useState({ tab, homeTab })
  if (noticePage.tab !== tab || noticePage.homeTab !== homeTab) {
    setNoticePage({ tab, homeTab })
    setNotice(null)
  }

  // 事件 WS 的刷新合并定时器（跨渲染保存；卸载时清掉）。
  useEffect(
    () => () => {
      if (statusRefreshTimer.current) clearTimeout(statusRefreshTimer.current)
    },
    [],
  )

  const handleEventsMessage = (raw: string) => {
    try {
      const msg = JSON.parse(raw) as {
        type?: string
        instance_id?: string
        status?: InstanceStatus
        id?: string
        label?: string
        phase?: string
        received?: number
        total?: number | null
        pct?: number | null
        sample?: {
          ts: string
          cpu_pct: number
          memory_mib: number
          tps?: number | null
          players: number
          net_rx_bps?: number
          net_tx_bps?: number
          net_connections?: number
          net_unique_ips?: number
          net_listen?: string | null
          net_peers?: { ip: string; connections: number }[]
        }
        line?: LogLine
      }

      if (msg.type === 'log') return
      if (msg.type === 'download_progress') {
        const next: DownloadProgress = {
          id: String(msg.id ?? ''),
          label: String(msg.label ?? ''),
          phase: String(msg.phase ?? 'download'),
          received: Number(msg.received ?? 0),
          total: msg.total ?? null,
          pct: msg.pct ?? null,
        }
        tasks.transfer(next)
        return
      }
      if (msg.type === 'metric' && msg.instance_id && msg.sample) {
        const sample = msg.sample
        setInstances((prev) =>
          prev.map((inst) =>
            inst.id === msg.instance_id
              ? {
                  ...inst,
                  last_metrics: {
                    ...(inst.last_metrics ?? {
                      ts: sample.ts,
                      cpu_pct: sample.cpu_pct,
                      memory_mib: sample.memory_mib,
                      tps: null,
                      players: 0,
                    }),
                    ...sample,
                    tps: sample.tps ?? null,
                  },
                }
              : inst,
          ),
        )
        if (msg.instance_id === selectedIdRef.current) {
          setMetricHistory((prev) => [...prev, sample as MetricSample].slice(-120))
        }
        return
      }
      if (msg.type === 'status_changed') {
        if (msg.instance_id && msg.status) {
          setInstances((prev) =>
            prev.map((inst) => {
              if (inst.id !== msg.instance_id) return inst
              const next = msg.status as InstanceStatus
              const cur = inst.status
              if (
                (cur === 'stopped' || cur === 'crashed' || cur === 'created') &&
                next === 'stopping'
              ) {
                return inst
              }
              if (cur === 'running' && next === 'starting') return inst
              if (
                cur === 'stopping' &&
                (next === 'running' || next === 'starting')
              ) {
                return inst
              }
              return { ...inst, status: next }
            }),
          )
        }

        if (statusRefreshTimer.current) clearTimeout(statusRefreshTimer.current)
        statusRefreshTimer.current = setTimeout(() => {
          statusRefreshTimer.current = null
          refresh().catch(() => undefined)
        }, 400)
      }
    } catch {
      // 无法解析的消息（例如心跳/未知类型）直接忽略，不打断实时通道。
    }
  }

  const eventsLiveDown = useLiveSocket({
    url: gate === 'app' ? eventsWsUrl() : null,
    enabled: gate === 'app',
    onMessage: handleEventsMessage,
    onReconnect: () => {
      // 断线期间错过状态/指标，重连后整体刷新一次。
      refresh().catch(() => undefined)
      const current = selectedIdRef.current
      if (current && (tab === 'players' || tab === 'dashboard')) {
        updateInstanceList(current, () => api.listPlayers(current), setPlayers).catch(() => undefined)
      }
    },
  })

  const applyRoute = useEffectEvent(() => {
    const loc = parseHash()
    const unavailable = (message: string) => {
      window.history.replaceState(null, '', '#/')
      setSelectedId(null)
      setHomeTab('overview')
      setPluginFocus(null)
      setView('manager')
      setError(message)
    }
    if ((loc.kind === 'instance' || loc.kind === 'eula') && !instanceNames.has(loc.id)) {
      unavailable('实例不存在或已被删除')
      return
    }
    setPluginFocus(null)
    if (loc.kind === 'home') {
      const perm = PLANE_LINKS.find(link => link.tab === loc.tab)?.perm
      if (perm && !can(perm)) return unavailable('没有访问该页面的权限')
      setSelectedId(null)
      setHomeTab(loc.tab)
      setView('manager')
    } else if (loc.kind === 'plugin') {
      setSelectedId(null)
      setPluginFocus(loc.id)
      setHomeTab('extensions')
      setView('manager')
    } else if (loc.kind === 'instance') {
      const target = MORE_TABS.find(item => item.id === loc.tab) ?? PRIMARY_TABS.find(item => item.id === loc.tab)
      const allowed = target && (!target.perm || can(target.perm))
      setSelectedId(loc.id)
      setTab(allowed ? target.id : 'console')
      if (!allowed) {
        window.history.replaceState(null, '', `#/instances/${loc.id}/console`)
        setError(target ? '没有访问该页面的权限' : '未找到该页面，已返回控制台')
      }
      setView('manager')
    } else if (loc.kind === 'create') {
      if (!can('instances.manage')) return unavailable('没有创建实例的权限')
      setSelectedId(null)
      setView('create')
    } else {
      if (!can('settings')) return unavailable('没有修改 EULA 的权限')
      setSelectedId(loc.id)
      setView('eula')
    }
  })

  useEffect(() => {
    if (gate !== 'app') return
    const apply = () => applyRoute()
    apply()
    window.addEventListener('hashchange', apply)
    return () => window.removeEventListener('hashchange', apply)
  }, [gate])

  useEffect(() => {
    if (gate !== 'app') return
    let cancelled = false
    api
      .listExtensions()
      .then((list) => {
        if (cancelled) return
        setWasmPlugins(
          (list.items ?? [])
            .filter((p) => p.ui?.nav !== false && p.enabled)
            .map((p) => ({
              id: p.id,
              label: p.ui?.label || p.name,
              icon: p.ui?.icon || 'fa-puzzle-piece',
            })),
        )
      })
      .catch(() => { if (!cancelled) setWasmPlugins([]) })
    return () => { cancelled = true }
  }, [gate, homeTab])

  const showLogs = gate === 'app' && view === 'manager' && (tab === 'console' || tab === 'dashboard')
  // A new subscription replays the server buffer. Drop old lines before resubscribing.
  if (!showLogs && logs.length) setLogs([])
  const logsLiveDown = useLiveSocket({
    url: showLogs && selectedId ? logsWsUrl(selectedId) : null,
    onMessage: (raw) => {
      try {
        const line = JSON.parse(raw) as LogLine
        setLogs((prev) => [...prev.slice(-399), line])
      } catch {
        // 单条日志解析失败不影响后续日志。
      }
    },
    // Each new logs socket replays the server buffer before streaming live lines.
    onReconnect: () => setLogs([]),
  })
  const liveDown = eventsLiveDown || logsLiveDown

  const [settingsOwner, setSettingsOwner] = useState<string>()
  const [settingsSource, setSettingsSource] = useState<Instance['spec']>()
  const [settingsDirty, setSettingsDirty] = useState(false)
  const editingSpec = view === 'manager' && tab === 'settings' ? selected?.spec : undefined
  if (!editingSpec && settingsSource && !settingsDirty) setSettingsSource(undefined)
  if (settingsOwner !== selected?.id) {
    setSettingsOwner(selected?.id)
    setSettingsDirty(false)
    setSettingsSource(undefined)
    if (selected) {
      const core = selected.spec.core
      setInstallCore(core && isInstallableCore(core) ? core : 'paper')
    }
  }
  if (selected && editingSpec && (!settingsSource || settingsOwner !== selected.id)) {
    setSettingsSource(editingSpec)
    setSetNameVal(selected.spec.name)
    setSetMem(selected.spec.memory_mib)
    setSetPort(selected.spec.port)
    setSetAuto(selected.spec.auto_restart)
    setSetEula(selected.spec.eula_accepted)
    setSetRuntime(selected.spec.runtime ?? 'process')
    setSetImage(selected.spec.docker_image || 'eclipse-temurin:21-jre')
    setSetCpu(selected.spec.cpu_limit ?? 1)
    setSetGroup(selected.spec.group || 'default')
    setSetTags((selected.spec.tags ?? []).join(','))
    setSetBackupKeep(selected.spec.backup_keep ?? 7)
    setSetBackupHour(
      selected.spec.backup_hour == null ? '' : selected.spec.backup_hour,
    )
    setSetJavaMajor(selected.spec.java_major ?? 0)
    setSetCommand(selected.spec.command ?? '')
    setSetArgs(formatArgs(selected.spec.args ?? []))
  }

  useEffect(() => {
    if (!selectedId || tab !== 'properties') return
    const epoch = selectionEpoch.current
    loadProperties(selectedId).catch((e: Error) => {
      if (isCurrentInstance(selectedId, epoch)) setError(e.message)
    })
    return () => { propsReadEpoch.current += 1 }
  }, [selectedId, tab])

  const versionSource = tab === 'version' && selectedId ? selectedId + ':' + installCore : ''
  const [versionOwner, setVersionOwner] = useState('')
  if (versionOwner !== versionSource) {
    setVersionOwner(versionSource)
    setCoreVersions([])
    setInstallVer('')
  }
  useEffect(() => {
    if (!versionSource) return
    let cancelled = false
    api
      .listCoreVersions(installCore)
      .then((list) => {
        if (cancelled) return
        setCoreVersions(list)
        setInstallVer(list.find((v) => v.latest)?.id ?? list[0]?.id ?? '')
      })
      .catch((e: Error) => { if (!cancelled) setError(e.message) })
    return () => { cancelled = true }
  }, [versionSource, installCore])

  const [loaderSource, setLoaderSource] = useState({ installCore, installVer, tab })
  if (loaderSource.installCore !== installCore || loaderSource.installVer !== installVer || loaderSource.tab !== tab) {
    setLoaderSource({ installCore, installVer, tab })
    setInstallLoaders([])
    setInstallLoader('')
  }
  useEffect(() => {
    if (tab !== 'version' || !installVer || !coreHasLoaders(installCore)) return
    let cancelled = false
    api
      .listCoreLoaders(installCore, installVer)
      .then((list) => {
        if (cancelled) return
        setInstallLoaders(list)
        setInstallLoader('')
      })
      .catch(() => {
        if (cancelled) return
        setInstallLoaders([])
        setInstallLoader('')
      })
    return () => {
      cancelled = true
    }
  }, [tab, installCore, installVer])


  useEffect(() => {
    if (!selectedId || (tab !== 'network' && tab !== 'dashboard')) return
    const epoch = selectionEpoch.current
    updateInstanceList(selectedId, () => api.listMetrics(selectedId), setMetricHistory)
      .catch(() => { if (isCurrentInstance(selectedId, epoch)) setMetricHistory([]) })
  }, [selectedId, tab])

  useEffect(() => {
    if (!selectedId || (tab !== 'players' && tab !== 'dashboard')) return
    const epoch = selectionEpoch.current
    const report = (e: Error) => { if (isCurrentInstance(selectedId, epoch)) setError(e.message) }
    updateInstanceList(selectedId, () => api.listPlayers(selectedId), setPlayers).catch(report)
    if (tab === 'players') {
      updateInstanceList(selectedId, () => api.listPlayerHistory(selectedId), setPlayerHistory).catch(report)
    }
  }, [selectedId, tab])

  useEffect(() => {
    if (!selectedId || tab !== 'worlds') return
    const epoch = selectionEpoch.current
    updateInstanceList(selectedId, () => api.listWorlds(selectedId), setWorlds)
      .catch((e: Error) => { if (isCurrentInstance(selectedId, epoch)) setError(e.message) })
  }, [selectedId, tab])

  useEffect(() => {
    if (!selectedId || tab !== 'plugins') return
    const epoch = selectionEpoch.current
    updateInstanceList(selectedId, () => api.listPlugins(selectedId), setPlugins)
      .catch((e: Error) => { if (isCurrentInstance(selectedId, epoch)) setError(e.message) })
  }, [selectedId, tab])

  useEffect(() => {
    if (!selectedId || tab !== 'schedules') return
    const epoch = selectionEpoch.current
    updateInstanceList(selectedId, api.listSchedules, setSchedules)
      .catch((e: Error) => { if (isCurrentInstance(selectedId, epoch)) setError(e.message) })
  }, [selectedId, tab])

  useEffect(() => {
    if (!selectedId || tab !== 'files') return
    const epoch = selectionEpoch.current
    let cancelled = false
    api
      .listFiles(selectedId, filePath)
      .then((value) => { if (!cancelled && isCurrentInstance(selectedId, epoch)) setFiles(value) })
      .catch((e: Error) => { if (!cancelled && isCurrentInstance(selectedId, epoch)) setError(e.message) })
    return () => { cancelled = true }
  }, [selectedId, tab, filePath])

  useEffect(() => {
    if (!selectedId || tab !== 'backups') return
    const epoch = selectionEpoch.current
    updateInstanceList(selectedId, () => api.listBackups(selectedId), setBackups)
      .catch((e: Error) => { if (isCurrentInstance(selectedId, epoch)) setError(e.message) })
  }, [selectedId, tab])

  const beginBusy = (label = '处理中…') => {
    setBusyLabel(label)
    setBusy(true)
    setError(null)
  }

  const endBusy = () => {
    setBusy(false)
  }

  const setBusyState = (v: boolean, label?: string) => {
    if (v) beginBusy(label ?? '处理中…')
    else endBusy()
  }

  const run = async (fn: () => Promise<unknown>, label = '处理中…', refreshAfter = true) => {
    beginBusy(label)
    try {
      await fn()
      if (refreshAfter) await refresh()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      endBusy()
    }
  }

  const sendCmd = async (e: FormEvent) => {
    e.preventDefault()
    if (!selectedId || !cmd.trim() || !can('console') || selected?.status !== 'running' || busy) return
    const epoch = selectionEpoch.current
    await run(async () => {
      await api.sendCommand(selectedId, cmd)
      if (isCurrentInstance(selectedId, epoch)) setCmd('')
    }, '发送命令…', false)
  }

  const openFile = async (path: string, isDir: boolean) => {
    if (!selectedId) return
    const id = selectedId
    const epoch = selectionEpoch.current
    const request = ++fileReadEpoch.current
    setEditOwner(null)
    if (isDir) {
      setFilePath(path)
      setEditPath(null)
      return
    }
    const lower = path.toLowerCase()
    if (
      lower.endsWith('.jar') ||
      lower.endsWith('.zip') ||
      lower.endsWith('.png') ||
      lower.endsWith('.jpg')
    ) {
      setEditPath(null)
      setError(null)
      return
    }
    beginBusy('读取文件…')
    try {
      const file = await api.readFile(id, path)
      if (!isCurrentInstance(id, epoch) || request !== fileReadEpoch.current) return
      setEditPath(file.path)
      setEditContent(file.content)
      setEditOwner(id)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      endBusy()
    }
  }

  const saveFile = async () => {
    if (!selectedId || !editPath || editOwner !== selectedId || selectedIdRef.current !== selectedId) return
    await run(() => api.writeFile(selectedId, editPath, editContent))
  }

  const parentPath = filePath.includes('/')
    ? filePath.split('/').slice(0, -1).join('/')
    : ''

  const selectInstance = (id: string) => {
    setSelectedId(id)
    setTab('console')
    setFilePath('')
    setEditPath(null)
    setView('manager')
    setPluginFocus(null)
    setError(null)
    writeHash({ kind: 'instance', id, tab: 'console' })
  }

  const goTab = (next: Tab) => {
    setTab(next)
    if (selectedId) {
      writeHash({ kind: 'instance', id: selectedId, tab: next })
    }
  }

  const openPlugin = (id: string) => {
    setSelectedId(null)
    setHomeTab('extensions')
    setPluginFocus(id)
    setView('manager')
    writeHash({ kind: 'plugin', id })
  }

  const openEula = (id: string) => {
    if (!can('settings')) {
      setError('请联系管理员为该实例确认 EULA 后再启动')
      return
    }
    setSelectedId(id)
    setView('eula')
    writeHash({ kind: 'eula', id })
  }

  const openCreate = () => {
    setSelectedId(null)
    setError(null)
    setView('create')
    writeHash({ kind: 'create' })
  }

  const startInstance = (inst: Instance) => {
    if (!inst.spec.eula_accepted && inst.spec.core !== 'demo') return openEula(inst.id)
    void run(async () => {
      const report = await api.preflight(inst.id)
      if (report.warnings.length && !window.confirm(
        `启动「${inst.spec.name}」前发现：\n\n- ${report.warnings.join('\n- ')}\n\n仍要继续启动吗？`,
      )) return
      tasks.submit(inst.id, '启动', key => api.startInstance(inst.id, key))
    }, '启动前检查…', false)
  }

  const restartInstance = (inst: Instance) => {
    if (!inst.spec.eula_accepted && inst.spec.core !== 'demo') return openEula(inst.id)
    tasks.submit(inst.id, '重启', key => api.restartInstance(inst.id, key))
  }

  const memUsed = selected?.last_metrics?.memory_mib
  const memTotal = selected?.spec.memory_mib
  const tpsVal = selected?.last_metrics?.tps
  const cpuVal = selected?.last_metrics?.cpu_pct
  const playersCount = selected?.last_metrics?.players
  const playersMax = selected?.last_metrics?.players_max
  const netRx = selected?.last_metrics?.net_rx_bps
  const statusOk = selected?.status === 'running'
  const transition = selected?.status === 'starting' || selected?.status === 'stopping'
  const needsEula = selected && !selected.spec.eula_accepted && selected.spec.core !== 'demo'
  const [wideNav, setWideNav] = useState(false)
  const promoted = (item: InstanceTab) => wideNav && ['files', 'backups', 'settings'].includes(item.id)
  const permitted = MORE_TABS.filter(item => !item.perm || can(item.perm))
  const secondary = permitted.filter(item => !promoted(item))
  const moreTab = secondary.find(item => item.id === tab)
  const focusBackupHour = useRef(false)
  const planeMenu = useRef<HTMLDetailsElement>(null)
  const moreMenu = useRef<HTMLDetailsElement>(null)
  const workspaceRef = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const workspace = workspaceRef.current
    if (!workspace) return
    const observe = new ResizeObserver(([entry]) => setWideNav(entry.contentRect.width >= 720))
    observe.observe(workspace)
    return () => observe.disconnect()
  }, [gate])
  useEffect(() => {
    const workspace = workspaceRef.current
    if (!workspace) return
    workspace.scrollTop = 0
    workspace.querySelector('main')?.scrollTo(0, 0)
    if (focusBackupHour.current) {
      focusBackupHour.current = false
      const input = workspace.querySelector<HTMLInputElement>('#backup-hour')
      input?.focus({ preventScroll: true })
      input?.scrollIntoView({ block: 'center' })
    }
  }, [view, selectedId, tab, homeTab, pluginFocus])
  useEffect(() => {
    const dismiss = (event: Event) => {
      const menu = planeMenu.current?.open ? planeMenu.current : moreMenu.current
      if (menu?.open && event.target instanceof Node && !menu.contains(event.target)) {
        menu.open = false
      }
    }
    const escape = (event: KeyboardEvent) => {
      const menu = planeMenu.current?.open ? planeMenu.current : moreMenu.current
      if (event.key === 'Escape' && menu?.open) {
        menu.open = false
        menu.querySelector('summary')?.focus()
      }
    }
    document.addEventListener('pointerdown', dismiss)
    document.addEventListener('focusin', dismiss)
    document.addEventListener('keydown', escape)
    return () => {
      document.removeEventListener('pointerdown', dismiss)
      document.removeEventListener('focusin', dismiss)
      document.removeEventListener('keydown', escape)
    }
  }, [])


  if (gate !== 'app') {
    return (
      <>
        <BusyOverlay
          active={busy || gate === 'loading'}
          label={gate === 'loading' ? '正在连接控制面…' : busyLabel}
        />
        {gate === 'setup' && (
          <SetupPage
            busy={busy}
            configuredKind={envInfo?.database_kind === 'sqlite' ? undefined : envInfo?.database_kind}
            onBusy={setBusyState}
            onDone={enterSession}
          />
        )}
        {(gate === 'login' || gate === 'offline') && (
          <LoginPage
            hintUsername={adminName !== '管理员' ? adminName : envInfo?.admin_username}
            panelName={panelName}
            busy={busy}
            offline={gate === 'offline'}
            onBusy={setBusyState}
            onRetryHealth={() => {
              setGate('loading')
              boot().catch(() => setGate('offline'))
            }}
            onDone={enterSession}
          />
        )}
        {gate === 'loading' && (
          <div className="auth-gate">
            <header className="topbar">
              <div className="topbar-brand">
                <Wordmark />
                <span className="brand-sub">正在连接控制面…</span>
              </div>
            </header>
          </div>
        )}
      </>
    )
  }

  const terminal = tab === 'console'
  const canStop = statusOk || selected?.status === 'starting'
  const instancePower = selected && (
    <div className="instance-power">
      {!terminal && tasks.pending.has(selected.id) &&
        <button className="link-btn" onClick={() => tasks.setOpen(true)}>查看进行中的任务</button>}
      {can('start') && (terminal || (!transition && !statusOk)) &&
        <button className="btn btn-primary" disabled={instanceBusy || transition || statusOk}
          onClick={() => startInstance(selected)}>
          {needsEula && can('settings') && !statusOk ? '确认 EULA' : '启动'}
        </button>}
      {!terminal && statusOk && can('stop') &&
        <button className="btn btn-ghost" disabled={instanceBusy} onClick={() => restartInstance(selected)}>重启</button>}
      {can('stop') && (terminal || canStop) &&
        <button className="btn btn-ghost stop-instance" disabled={instanceBusy || !canStop}
          onClick={() => tasks.submit(selected.id, '停止', key => api.stopInstance(selected.id, key))}>
          停止
        </button>}
    </div>
  )

  return (
    <div className="app-shell">
      <BusyOverlay
        active={busy}
        label={busyLabel}
        statusHint={
          selected?.status === 'starting'
            ? `正在启动 ${selected.spec.name}…`
            : selected?.status === 'stopping'
              ? `正在停止 ${selected.spec.name}…`
              : null
        }
      />
      <header className="topbar">
        <div
          className="topbar-brand"
          role="button"
          tabIndex={0}
          onClick={() => goHome('overview')}
          onKeyDown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') goHome('overview')
          }}
          title="返回主界面"
        >
          <Wordmark
            title={panelName === 'Cocktail Manager' ? 'Cocktail' : panelName}
          />
        </div>
        <span className="channel-chip">
          {envInfo?.release || envInfo?.version || '—'}
        </span>
        <span
          className={`plane-live${health === 'offline' ? ' offline' : liveDown ? ' replaying' : ''}`}
          title={liveDown ? '实时通道已断开，正在自动重连' : health}
        >
          <span className="dot" aria-hidden />
          {health === 'offline'
            ? '控制面离线'
            : liveDown
              ? '实时重连中'
              : '控制面在线'}
        </span>
        <span className="plane-meta">
          {envInfo?.version ? `v${envInfo.version.replace(/^v/, '')}` : '版本待读取'}
          {' · '}
          {authRequired ? '鉴权已启用' : '鉴权关闭'}
          {' · '}
          Docker {fleet?.docker.available ? '就绪' : '不可用'}
        </span>
        <span className="topbar-grow" />
        <div className="topbar-right">
          <button type="button" className="tc-trigger" aria-expanded={tasks.open}
            aria-controls="task-center" onClick={() => tasks.setOpen(!tasks.open)}>
            任务中心{tasks.running.length > 0 && <b>{tasks.running.length}</b>}
          </button>
          <details ref={planeMenu} className="plane-menu">
            <summary>设置</summary>
            <div className="plane-menu-list">
              {PLANE_LINKS.filter((link) => !link.perm || can(link.perm)).map((link) => (
                <button
                  key={link.tab}
                  type="button"
                  className={
                    !selected &&
                    homeTab === link.tab &&
                    (link.tab !== 'extensions' || !pluginFocus)
                      ? 'is-current'
                      : undefined
                  }
                  onClick={(e) => {
                    goHome(link.tab)
                    closeDetails(e.currentTarget)
                  }}
                >
                  {link.label}
                </button>
              ))}
              {wasmPlugins.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  className={
                    !selected && pluginFocus === p.id ? 'is-current' : undefined
                  }
                  onClick={(e) => {
                    openPlugin(p.id)
                    closeDetails(e.currentTarget)
                  }}
                >
                  {p.label}
                </button>
              ))}
            </div>
          </details>
          <span className="user-name" title={adminName}>{adminName}</span>
          <button
            type="button"
            disabled={logoutState === 'pending'}
            onClick={() => {
              setLogoutState('pending')
              void api.logout().then(leaveSession, () => {
                if (hasSession()) setLogoutState('failed')
              })
            }}
          >
            {logoutState === 'pending' ? '退出中…' : '退出'}
          </button>
        </div>
      </header>

      {logoutState === 'failed' && (
        <div className="live-down-banner" role="alert">
          未能确认退出，当前会话可能仍然有效。请重试退出。
        </div>
      )}
      {liveDown && (
        <div className="live-down-banner" role="status" aria-live="polite">
          <span>
            <i className="fa fa-plug" />{' '}
            {eventsLiveDown
              ? '实时连接已断开，正在重连…（状态与指标可能暂时停止更新）'
              : '日志实时连接已断开，正在重连…'}
          </span>
        </div>
      )}

      {tasks.open && <TaskDrawer selectedId={selected?.id} center={tasks} names={instanceNames} onInstance={selectInstance} />}
      <div className="app-body">
        <InstanceRail
          runningTasks={tasks.running}
          tasks={<TaskPreview center={tasks} names={instanceNames} />}
          instances={instances}
          selectedId={selectedId}
          events={panelEvents}
          names={instanceNames}
          onSelect={selectInstance}
          onCreate={openCreate}
        />

        <div
          ref={workspaceRef}
          className={
            view === 'manager' && selected
              ? 'workspace has-instance'
              : 'workspace'
          }
        >
          {view === 'manager' && selected && (
            <div className="ws-head">
              <div className="who">
                <div className="instance-id">
                  <div className="instance-title">
                    <h1>{selected.spec.name}</h1>
                    <span className="fleet-state" data-state={transition ? 'changing' : selected.status}>
                      {STATUS_LABEL[selected.status]}
                    </span>
                    {selected.reattached && statusOk && <span className="takeover">已接管</span>}
                  </div>
                  <p className="who-sub">
                    {selected.spec.core} {selected.spec.mc_version}
                    {' · '}<span className="mono">:{selected.spec.port}</span>
                    {' · '}{selected.spec.runtime === 'docker' ? 'Docker' : '进程'}
                    {selected.pid ? ` · PID ${selected.pid}` : ''}
                    {` · 节点 ${selected.node_id || selected.spec.node_id || 'local'}`}
                  </p>
                </div>
                {(tab === 'dashboard' || tab === 'control') && instancePower}
              </div>
              {tab !== 'console' && statusOk && <ul className="instance-facts">
                <li>TPS <b>{tpsVal?.toFixed(2) ?? '—'}</b></li>
                <li>玩家 <b>{playersCount ?? '—'}{playersMax != null && '/' + playersMax}</b></li>
                <li>CPU <b>{cpuVal != null ? cpuVal.toFixed(1) + '%' : '—'}</b></li>
                <li>内存 <b>{memUsed != null ? Math.round(memUsed) : '—'}/{memTotal} MiB</b></li>
                {netRx != null && <li>下行 <b>{formatBps(netRx)}</b></li>}
                {selected.health_score != null && <li>健康 <b>{selected.health_score}%</b></li>}
              </ul>}
              <nav className="subnav" aria-label="实例操作">
                <div className="subnav-groups">
                  {[...PRIMARY_TABS, ...permitted.filter(promoted)].map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      className={
                        tab === item.id ? 'subnav-item active' : 'subnav-item'
                      }
                      onClick={() => goTab(item.id)}
                    >
                      {item.label}
                    </button>
                  ))}
                  {secondary.length > 0 && <details
                    ref={moreMenu}
                    onToggle={(event) => {
                      const menu = event.currentTarget
                      if (!menu.open) return
                      const available = window.innerHeight - menu.getBoundingClientRect().bottom - 16
                      if (available < 150) menu.scrollIntoView({ block: 'start' })
                      const space = window.innerHeight - menu.getBoundingClientRect().bottom - 16
                      menu.style.setProperty('--menu-height', Math.max(100, space) + 'px')
                    }}
                    className={
                      moreTab ? 'subnav-more is-current' : 'subnav-more'
                    }
                  >
                    <summary aria-label={moreTab ? '更多，当前为' + moreTab.label : '更多'}>
                      {moreTab?.label ?? '更多'}
                    </summary>
                    <div className="subnav-more-list">
                      {secondary.map((item) => (
                        <button
                          key={item.id}
                          type="button"
                          className={tab === item.id ? 'is-current' : undefined}
                          onClick={(e) => {
                            goTab(item.id)
                            closeDetails(e.currentTarget)
                          }}
                        >
                          {item.label}
                        </button>
                      ))}
                    </div>
                  </details>}
                </div>
              </nav>
            </div>
          )}

        <main
          className={
            view === 'manager' && selected && tab === 'console'
              ? 'main is-console'
              : 'main'
          }
        >
          <div
            className="page-stage"
            key={
              view !== 'manager'
                ? view
                : selected
                  ? `${selected.id}:${tab}`
                  : homeTab
            }
          >
          {view === 'create' && (
            <CreateInstancePage
              submitTask={tasks.submit}
              instances={instances}
              dockerAvailable={fleet?.docker.available ?? false}
              dockerMessage={fleet?.docker.message ?? ''}
              busy={busy}
              onBusy={setBusyState}
              onError={setError}
              onCancel={() => goHome('overview')}
              onCreated={(inst, next) => {
                setInstances(prev => prev.some(i => i.id === inst.id) ? prev : [...prev, inst])
                setSelectedId(inst.id)
                setTab(next)
                setView('manager')
                writeHash({ kind: 'instance', id: inst.id, tab: next })
                refresh().catch(() => undefined)
              }}
            />
          )}

          {view === 'eula' && selected && (
            <EulaPage
              key={selected.id}
              instance={selected}
              busy={busy}
              onBusy={setBusyState}
              onError={setError}
              onCancel={() => goHome('overview')}
              onAccepted={(inst) => {
                setInstances((prev) =>
                  prev.map((i) => (i.id === inst.id ? inst : i)),
                )
                if (selectedIdRef.current !== inst.id) return
                setSetEula(inst.spec.eula_accepted)
                setSettingsSource(prev => prev && { ...prev, eula_accepted: inst.spec.eula_accepted })
                setView('manager')
                setTab('console')
                writeHash({ kind: 'instance', id: inst.id, tab: 'console' })
                refresh().catch(() => undefined)
              }}
            />
          )}

          {view === 'manager' && !selected && (
            <>
              {error && (
                <div className="error-banner" role="alert">
                  <span>
                    <i className="fa fa-exclamation-circle" /> {error}
                  </span>
                  <button
                    type="button"
                    aria-label="关闭"
                    onClick={() => setError(null)}
                  >
                    ×
                  </button>
                </div>
              )}
              {homeTab === 'overview' ? (
                <HomePage
                  pending={tasks.pending}
                  instances={instances}
                  busy={busy}
                  events={panelEvents}
                  onRefresh={() => void run(refresh, '刷新机群…', false)}
                  onEvents={() => goHome('events')}
                  onOpenInstance={selectInstance}
                  onCreate={openCreate}
                  onStart={(id) => {
                    const inst = instances.find((i) => i.id === id)
                    if (inst) startInstance(inst)
                  }}
                  onStop={(id) => {
                    tasks.submit(id, '停止', key => api.stopInstance(id, key))
                  }}
                  onRestart={(id) => {
                    const inst = instances.find(i => i.id === id)
                    if (inst) restartInstance(inst)
                  }}
                  onBulk={(action, selectedIds) => {
                    const names = instances
                      .filter((i) => selectedIds.includes(i.id))
                      .map((i) => i.spec.name)
                    if (action === 'delete') {
                      if (names.length === 0) return
                      const preview = names.slice(0, 5).join('、')
                      if (
                        !confirmDanger({
                          title: `批量删除 ${names.length} 个实例？`,
                          detail: `${preview}${names.length > 5 ? ` 等 ${names.length} 个` : ''}\n将停止并移除实例记录；工作目录、备份与计划任务会保留，但无法通过面板恢复。`,
                        })
                      ) {
                        return
                      }
                    }
                    const verb = { start: '启动', stop: '停止', restart: '重启', delete: '删除' }[action]
                    tasks.submit(selectedIds, '批量' + verb, async () => {
                      const { ok, failed } = await api.fleetBulk(action, selectedIds)
                      if (failed.length) throw new Error(`成功 ${ok.length}，失败 ${failed.length}\n` +
                        failed.map(f => `${instanceNames.get(f.id) ?? f.id} · ${f.error}`).join('\n'))
                      return `已完成 ${ok.length} 个实例`
                    })
                  }}
                />
              ) : homeTab === 'events' ? (
                <div className="page-flow">
                  <div className="page-head">
                    <div>
                      <p className="page-eyebrow">控制面</p>
                      <h2 className="page-title">事件中心</h2>
                    </div>
                    <button
                      type="button"
                      className="btn btn-ghost"
                      onClick={() => goHome('overview')}
                    >
                      返回主界面
                    </button>
                  </div>
                  <div className="card-panel">
                    <EventFeed
                      events={panelEvents}
                      names={
                        new Map(instances.map((i) => [i.id, i.spec.name]))
                      }
                      onOpenInstance={selectInstance}
                    />
                  </div>
                </div>
              ) : homeTab === 'users' ? (
                <UsersPage
                  onBack={() => goHome('overview')}
                  onError={setError}
                />
              ) : homeTab === 'network' ? (
                <GlobalNetworkPage
                  onBack={() => goHome('overview')}
                  onOpenSettings={() => goHome('settings')}
                  onOpenInstance={selectInstance}
                  onError={setError}
                />
              ) : homeTab === 'nodes' ? (
                <NodesPage
                  onBack={() => goHome('overview')}
                  onError={setError}
                />
              ) : homeTab === 'extensions' ? (
                <ExtensionsPage
                  onBack={() => goHome('overview')}
                  onError={setError}
                  focusId={pluginFocus}
                  onOpenPlugin={openPlugin}
                />
              ) : homeTab === 'audit' ? (
                <AuditPage
                  instances={instances}
                  onBack={() => goHome('overview')}
                  onOpenInstance={selectInstance}
                  onError={setError}
                />
              ) : homeTab === 'leaderboard' ? (
                <LeaderboardPage onBack={() => goHome('overview')} onError={setError} />
              ) : homeTab === 'about' ? (
                <AboutPage />
              ) : homeTab === 'community' ? (
                <CommunityPage onBack={() => goHome('overview')} onError={setError} />
              ) : homeTab === 'tutorials' ? (
                <TutorialsPage onBack={() => goHome('overview')} onError={setError} />
              ) : homeTab === 'units' ? (
                <UnitsPage tasks={tasks} onBack={() => goHome('overview')} onError={setError} />
              ) : homeTab === 'settings' ? (
                <HomeSettings
                  tasks={tasks}
                  health={health}
                  env={envInfo}
                  dockerAvailable={fleet?.docker.available ?? false}
                  dockerMessage={fleet?.docker.message ?? ''}
                  instanceCount={instances.length}
                  adminName={adminName}
                  onPanelName={setPanelName}
                  onAdminName={setAdminName}
                  onBack={() => goHome('overview')}
                  busy={busy}
                  onBusy={setBusyState}
                  onError={setError}
                />
              ) : null}
            </>
          )}

          {view === 'manager' && selected && (
            <>
              {error && (
                <div className="error-banner" role="alert">
                  <span>
                    <i className="fa fa-exclamation-circle" /> {error}
                  </span>
                  <button type="button" aria-label="关闭" onClick={() => setError(null)}>
                    ×
                  </button>
                </div>
              )}
              {notice && (
                <div className="notice-banner" role="status">
                  <span>
                    <i className="fa fa-info-circle" /> {notice}
                  </span>
                  <button type="button" aria-label="关闭" onClick={() => setNotice(null)}>
                    ×
                  </button>
                </div>
              )}
              {tab === 'dashboard' && (
                <DashPane
                  selected={selected}
                  events={panelEvents.filter(e => e.instance_id === selected.id)}
                  history={metricHistory}
                  logs={logs}
                  onOpen={goTab}
                />
              )}

              {tab === 'control' && (
                <InstanceControl key={selected.id} instance={selected} busy={instanceBusy} refresh={refresh}
                  onSettings={() => goTab('settings')}
                  onVersion={() => goTab('version')}
                  onEula={() => openEula(selected.id)}
                  onClone={() => tasks.submit(selected.id, '克隆实例', async () => {
                    const next = await api.cloneInstance(selected.id)
                    return `已克隆为「${next.spec.name}」，端口 ${next.spec.port}`
                  })}
                  onDelete={() => {
                    const name = selected.spec.name
                    if (!confirmDanger({
                      title: `删除实例「${name}」？`,
                      detail: '将停止进程并移除实例记录。工作目录、备份与计划任务会保留，但无法通过面板恢复。',
                      requireText: name,
                    })) return
                    void run(async () => {
                      await api.deleteInstance(selected.id)
                      if (selectedIdRef.current === selected.id) goHome()
                    })
                  }}
                />
              )}

              {tab === 'console' && (
                <InstanceConsole key={selected.id} instance={selected} power={instancePower}
                  logs={logs} busy={busy} command={cmd} onCommand={setCmd} onSubmit={sendCmd} />
              )}

              {tab === 'version' && (
                <>
                  <div className="page-head">
                    <div>
                      <p className="page-eyebrow">{selected.spec.name}</p>
                      <h2 className="page-title">版本 / 自定义导入</h2>
                    </div>
                  </div>
                  <div className="card-panel">
                    <p className="meta" style={{ marginBottom: '1rem' }}>
                      当前核心：{selected.spec.core} · 启动命令：{' '}
                      <code>{startupCommand(selected)}</code>
                      {selected.spec.runtime === 'docker'
                        ? ` · 容器镜像 ${selected.spec.docker_image || 'eclipse-temurin:21-jre'}`
                        : ' · 本机进程'}
                    </p>
                    <div className="settings">
                      <label className="upload-btn btn btn-primary">
                        <i className="fa fa-file-archive-o" /> 导入压缩包（7z / zip）
                        <input
                          type="file"
                          accept=".7z,.zip,.tar,.tar.gz,.tgz,.gz,.xz,.bz2,.jar"
                          hidden
                          disabled={
                            instanceBusy ||
                            selected.status === 'running' ||
                            selected.status === 'starting'
                          }
                          onChange={(e) => {
                            const file = e.target.files?.[0]
                            if (!file) return
                            tasks.submit(selected.id, '导入整包 · ' + file.name, async () => {
                              const result = await api.importArchive(
                                selected.id,
                                file,
                                {
                                  core: 'custom',
                                  accept_eula: selected.spec.eula_accepted,
                                },
                              )
                              if (result.startup === 'none') {
                                return '已解压，但未检测到启动命令。请到设置里填写自定义启动命令。'
                              }
                            })
                            e.target.value = ''
                          }}
                        />
                      </label>
                      <p className="meta">
                        内置 7-Zip 解压整包到此实例目录（支持 7z / zip / tar.gz /
                        tar.xz）。解压后自动识别 server.jar、Forge 参数或
                        run.bat / start.sh，核心设为 custom。
                      </p>
                      <label className="upload-btn btn btn-primary">
                        <i className="fa fa-upload" /> 导入自定义 server.jar
                        <input
                          type="file"
                          accept=".jar"
                          hidden
                          disabled={
                            instanceBusy ||
                            selected.status === 'running' ||
                            selected.status === 'starting'
                          }
                          onChange={(e) => {
                            const file = e.target.files?.[0]
                            if (!file) return
                            tasks.submit(selected.id, '导入 JAR · ' + file.name, async () => {
                              await api.installJar(selected.id, file, {
                                path: 'server.jar',
                                core: 'custom',
                                accept_eula: selected.spec.eula_accepted,
                              })
                            })
                            e.target.value = ''
                          }}
                        />
                      </label>
                      <p className="meta">
                        导入 jar 后自动配置：java -jar server.jar nogui，并按设置注入
                        -Xmx/-Xms；容器运行时映射 主机端口→容器 25565。启动命令也可在「设置」中随时改。
                      </p>
                      <hr style={{ margin: '1.25rem 0', borderColor: '#e5eaf0' }} />
                      <label>
                        在线核心
                        <select
                          value={installCore}
                          onChange={(e) => setInstallCore(e.target.value)}
                        >
                          {INSTALLABLE_CORE_GROUPS.map((g) => (
                            <optgroup key={g.label} label={g.label}>
                              {g.items.map((item) => (
                                <option key={item.id} value={item.id}>
                                  {item.label}
                                </option>
                              ))}
                            </optgroup>
                          ))}
                        </select>
                      </label>
                      <label>
                        游戏版本
                        <select
                          value={installVer}
                          onChange={(e) => setInstallVer(e.target.value)}
                        >
                          {coreVersions.map((v) => (
                            <option key={v.id} value={v.id}>
                              {v.label ?? v.id}
                              {v.latest ? ' (latest)' : ''}
                            </option>
                          ))}
                        </select>
                      </label>
                      {coreHasLoaders(installCore) && (
                        <label>
                          {installCore === 'arclight'
                            ? '混合变体（可选）'
                            : '加载器版本（可选）'}
                          <select
                            value={installLoader}
                            onChange={(e) => setInstallLoader(e.target.value)}
                          >
                            <option value="">
                              {installCore === 'arclight'
                                ? '优先 NeoForge，没有则回退'
                                : '最新稳定（默认）'}
                            </option>
                            {installLoaders.map((l) => (
                              <option key={l.id} value={l.id}>
                                {l.label ? `${l.id}（${l.label}）` : l.id}
                                {l.latest ? ' · latest' : ''}
                                {l.recommended && !l.label
                                  ? ' · recommended'
                                  : ''}
                              </option>
                            ))}
                          </select>
                        </label>
                      )}
                      <p className="meta">
                        {installCore === 'forge' ||
                        installCore === 'neoforge' ||
                        installCore === 'quilt'
                          ? '将下载安装器并用托管的 Adoptium Temurin 执行（本机无 Java 时自动补全）。安装后自动写入启动参数（Windows 为 @win_args.txt）。'
                          : installCore === 'arclight'
                            ? '可指定 NeoForge / Forge / Fabric 变体；未选则优先 NeoForge。'
                            : '下载官方构建为 server.jar，并自动配置 java -jar server.jar nogui。'}
                      </p>
                      <button
                        type="button"
                        className="btn btn-primary"
                        disabled={
                          instanceBusy ||
                          !installVer ||
                          selected.status === 'running' ||
                          selected.status === 'starting'
                        }
                        onClick={() =>
                          tasks.submit(selected.id, `安装 ${installCore} ${installVer}`,
                            () =>
                              api.installCore(
                                selected.id,
                                installCore,
                                installVer,
                                installLoader || undefined,
                              ),
                          )
                        }
                      >
                        <i className="fa fa-download" /> 下载并安装（自动配置启动命令）
                      </button>
                    </div>
                  </div>
                </>
              )}

              {tab === 'network' && (
                <NetworkPage
                  instance={selected}
                  history={metricHistory}
                  running={statusOk}
                  onBusy={setBusyState}
                  onError={setError}
                />
              )}

              {tab === 'players' && (
                <div className="instance-page player-page">
                  <section className="card-panel">
                    <div className="section-heading">
                      <h3>在线玩家 <small>{statusOk ? displayPlayers.length : 0}</small></h3>
                      <div className="player-tools">
                        <input type="search" aria-label="搜索在线玩家和历史记录" placeholder="玩家名或 UUID"
                          value={playerQuery} onChange={e => setPlayerQuery(e.target.value)} />
                        <button
                          type="button"
                          className="btn btn-ghost"
                          disabled={busy}
                          onClick={() =>
                            run(async () => {
                              await Promise.all([
                                updateInstanceList(selected.id, () => api.listPlayers(selected.id, { probe: statusOk }), setPlayers),
                                updateInstanceList(selected.id, () => api.listPlayerHistory(selected.id), setPlayerHistory),
                              ])
                            })
                          }
                        >
                          刷新
                        </button>
                      </div>
                    </div>
                    {!statusOk ? <p className="meta">实例{STATUS_LABEL[selected.status]}，暂无在线玩家。</p>
                      : !displayPlayers.some(matchPlayer) ? <p className="meta">{playerQuery.trim() ? '没有匹配的在线玩家' : '暂无在线玩家'}</p>
                      : <div className="player-scroll">
                        <table className="player-table">
                          <thead>
                            <tr>
                              <th>玩家</th>
                              <th>来源</th>
                              <th>在线</th>
                              <th />
                            </tr>
                          </thead>
                          <tbody>
                            {displayPlayers.filter(matchPlayer).map((p) => (
                              <tr key={p.name}>
                                <td>
                                  {p.name}
                                  <div className="meta">{p.uuid ?? ''}</div>
                                </td>
                                <td className="mono">
                                  {p.world ?? 'world'}
                                  {p.ping_ms != null
                                    ? ` · ${p.ping_ms.toFixed(0)}ms`
                                    : ''}
                                </td>
                                <td>{formatDuration(p.session_secs)}</td>
                                <td><div className="player-actions">
                                  {can('players.detail') && <button
                                    type="button"
                                    className="link-btn"
                                    onClick={() => setDetailPlayer(p.name)}
                                  >
                                    详情
                                  </button>}
                                  {(
                                    [
                                      ['kick', '踢出', '会把该玩家踢出当前会话，可重新加入。'],
                                      ['op', 'op', '该玩家将获得服务器管理员权限。'],
                                      ['deop', '撤 op', '将撤销该玩家的管理员权限。'],
                                      ['ban', '封禁', '会按服务端配置封禁该玩家，需手动解封。'],
                                    ] as const
                                  ).filter(([a]) => can('players.' + a)).map(([a, label, hint]) => (
                                    <button
                                      key={a}
                                      type="button"
                                      className="link-btn"
                                      disabled={
                                        busy || !statusOk
                                      }
                                      onClick={() => {
                                        const playerName = p.name
                                        if (
                                          !confirmDanger({
                                            title: `对玩家「${playerName}」执行「${label}」？`,
                                            detail: hint,
                                          })
                                        ) {
                                          return
                                        }
                                        run(async () => {
                                          await api.playerAction(
                                            selected.id,
                                            playerName,
                                            a,
                                          )
                                          await updateInstanceList(selected.id, () => api.listPlayers(selected.id), setPlayers)
                                          if (selectedIdRef.current !== selected.id) return
                                          setNotice(
                                            `已对 ${playerName} 执行：${label}`,
                                          )
                                        }, `${label} ${playerName}…`)
                                      }}
                                    >
                                      {label}
                                    </button>
                                  ))}
                                </div></td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>}
                  </section>
                  {detailPlayer && (
                        <PlayerDetailPanel
                          key={detailPlayer}
                          instanceId={selected.id}
                          player={detailPlayer}
                          running={selected.status === 'running'}
                          onClose={() => setDetailPlayer(null)}
                          onError={setError}
                        />
                      )}
                  <section className="card-panel">
                    <div className="section-heading"><h3>历史玩家 <small>{playerHistory.filter(matchPlayer).length}</small></h3></div>
                    {!playerHistory.some(matchPlayer) ? <p className="meta">{playerQuery.trim() ? '没有匹配的历史玩家' : '暂无历史记录'}</p> :
                      <div className="player-scroll">
                          <table className="player-table">
                            <thead>
                              <tr>
                                <th>玩家</th>
                                <th>UUID</th>
                                <th>首次加入</th>
                                <th>最后在线</th>
                                <th>累计</th>
                              </tr>
                            </thead>
                            <tbody>
                              {playerHistory.filter(matchPlayer).map((p) => (
                                <tr key={p.name}>
                                  <td>{can('players.detail')
                                    ? <button type="button" className="link-btn" onClick={() => setDetailPlayer(p.name)}>{p.name}</button>
                                    : p.name}</td>
                                  <td className="mono">{p.uuid ?? '—'}</td>
                                  <td className="meta">
                                    {p.first_seen
                                      ? new Date(p.first_seen).toLocaleString(
                                          'zh-CN',
                                          { hour12: false },
                                        )
                                      : '—'}
                                  </td>
                                  <td className="meta">
                                    {p.last_seen
                                      ? new Date(p.last_seen).toLocaleString(
                                          'zh-CN',
                                          { hour12: false },
                                        )
                                      : '—'}
                                  </td>
                                  <td>
                                    {formatDuration(p.total_secs)}
                                  </td>
                                </tr>
                              ))}
                            </tbody>
                          </table>
                      </div>}
                  </section>
                </div>
              )}

              {tab === 'automations' && (
                <AutomationsPage
                  instance={selected}
                  busy={busy}
                  onBusy={setBusyState}
                  onError={setError}
                />
              )}

              {tab === 'worlds' && (
                <>
                  <div className="page-head">
                    <div>
                      <p className="page-eyebrow">{selected.spec.name}</p>
                      <h2 className="page-title">世界</h2>
                    </div>
                  </div>
                  <div className="card-panel">
                    <div className="files-toolbar">
                      <input
                        className="form-input"
                        value={importWorldName}
                        onChange={(e) => setImportWorldName(e.target.value)}
                        placeholder="导入世界名"
                        style={{ maxWidth: 140 }}
                      />
                      <label className="upload-btn">
                        导入 zip
                        <input
                          type="file"
                          accept=".zip"
                          hidden
                          disabled={instanceBusy}
                          onChange={(e) => {
                            const file = e.target.files?.[0]
                            if (!file) return
                            tasks.submit(selected.id, '导入世界 · ' + importWorldName, async () => {
                              await api.importWorld(
                                selected.id,
                                importWorldName,
                                file,
                              )
                              await updateInstanceList(selected.id, () => api.listWorlds(selected.id), setWorlds)
                            })
                            e.target.value = ''
                          }}
                        />
                      </label>
                    </div>
                    <ul className="backup-list">
                      {worlds.map((w) => (
                        <li key={w.name} className="backup-row">
                          <div>
                            <strong>{w.name}</strong>
                            <span className="meta">
                              {' '}
                              {(w.size_bytes / 1024 / 1024).toFixed(2)} MiB
                            </span>
                          </div>
                          <div className="actions">
                            <button
                              type="button"
                              className="btn btn-ghost"
                              disabled={instanceBusy}
                              onClick={() =>
                                tasks.submit(selected.id, '导出世界 · ' + w.name, () => api.exportWorld(selected.id, w.name))
                              }
                            >
                              导出
                            </button>
                            <button
                              type="button"
                              className="btn btn-ghost"
                              disabled={instanceBusy}
                              onClick={() =>
                                tasks.submit(selected.id, '下载世界 · ' + w.name, async () => {
                                  const blob = await api.worldDownload(
                                    selected.id,
                                    w.name,
                                  )
                                  const url = URL.createObjectURL(blob)
                                  const a = document.createElement('a')
                                  a.href = url
                                  a.download = `${w.name}.zip`
                                  document.body.appendChild(a)
                                  a.click()
                                  a.remove()
                                  URL.revokeObjectURL(url)
                                })
                              }
                            >
                              下载 zip
                            </button>
                            <label className="upload-btn">
                              上传 zip
                              <input
                                type="file"
                                accept=".zip"
                                hidden
                                disabled={instanceBusy}
                                onChange={(e) => {
                                  const file = e.target.files?.[0]
                                  if (!file) return
                                  tasks.submit(selected.id, '上传世界 · ' + w.name, async () => {
                                    const res = await api.worldUpload(
                                      selected.id,
                                      w.name,
                                      file,
                                    )
                                    await updateInstanceList(selected.id, () => api.listWorlds(selected.id), setWorlds)
                                    return `已导入 ${res.files} 个文件到 ${w.name}`
                                  })
                                  e.target.value = ''
                                }}
                              />
                            </label>
                            <button
                              type="button"
                              className="btn btn-danger"
                              disabled={instanceBusy || selected.status === 'running'}
                              onClick={() => {
                                if (
                                  !confirmDanger({
                                    title: `重置世界「${w.name}」？`,
                                    detail:
                                      '将删除该世界目录下的全部存档（地图、玩家数据、区域文件），且不会自动备份。若需要保留，请先创建备份。',
                                    requireText: w.name,
                                  })
                                ) {
                                  return
                                }
                                tasks.submit(selected.id, '重置世界 · ' + w.name, async () => {
                                  await api.resetWorld(selected.id, w.name)
                                  await updateInstanceList(selected.id, () => api.listWorlds(selected.id), setWorlds)
                                })
                              }}
                            >
                              重置
                            </button>
                          </div>
                        </li>
                      ))}
                      {worlds.length === 0 && (
                        <li className="empty">未检测到世界目录</li>
                      )}
                    </ul>
                  </div>
                </>
              )}

              {tab === 'plugins' && (
                <>
                  <div className="page-head">
                    <div>
                      <p className="page-eyebrow">{selected.spec.name}</p>
                      <h2 className="page-title">插件 / 模组</h2>
                    </div>
                  </div>
                  <div className="card-panel" style={{ marginBottom: '1rem' }}>
                    <PluginStore
                      instanceId={selected.id}
                      busy={instanceBusy}
                      defaultLoader={defaultModrinthLoader(selected.spec.core)}
                      defaultProjectType={defaultModrinthProjectType(
                        selected.spec.core,
                      )}
                      onInstalled={() =>
                        updateInstanceList(selected.id, () => api.listPlugins(selected.id), setPlugins)
                      }
                      install={(fn, label) => tasks.submit(selected.id, label, fn)}
                      run={run}
                    />
                  </div>
                  <div className="card-panel">
                    <div className="store-head" style={{ marginBottom: '0.5rem' }}>
                      <div>
                        <h3 className="card-title">已安装</h3>
                        <p className="store-sub">
                          {plugins.length
                            ? `${plugins.length} 个 jar`
                            : 'plugins/ 与 mods/ 目前为空'}
                        </p>
                      </div>
                      <div className="files-toolbar">
                        <label className="upload-btn">
                          上传插件
                          <input
                            type="file"
                            accept=".jar"
                            hidden
                            disabled={instanceBusy}
                            onChange={(e) => {
                              const file = e.target.files?.[0]
                              if (!file) return
                              tasks.submit(selected.id, `上传插件 ${file.name}`, async () => {
                                await api.uploadFile(
                                  selected.id,
                                  `plugins/${file.name}`,
                                  file,
                                )
                                await updateInstanceList(selected.id, () => api.listPlugins(selected.id), setPlugins)
                              })
                              e.target.value = ''
                            }}
                          />
                        </label>
                        <label className="upload-btn">
                          上传模组
                          <input
                            type="file"
                            accept=".jar"
                            hidden
                            disabled={instanceBusy}
                            onChange={(e) => {
                              const file = e.target.files?.[0]
                              if (!file) return
                              tasks.submit(selected.id, `上传模组 ${file.name}`, async () => {
                                await api.uploadFile(
                                  selected.id,
                                  `mods/${file.name}`,
                                  file,
                                )
                                await updateInstanceList(selected.id, () => api.listPlugins(selected.id), setPlugins)
                              })
                              e.target.value = ''
                            }}
                          />
                        </label>
                      </div>
                    </div>
                    <ul className="plugin-installed">
                      {plugins.map((p) => {
                        const isMod = p.path.startsWith('mods/')
                        return (
                          <li key={p.path} className="plugin-row">
                            <div className="plugin-row-main">
                              <span
                                className={`plugin-kind${isMod ? ' mods' : ''}`}
                              >
                                {isMod ? 'mods' : 'plugins'}
                              </span>
                              <div>
                                <strong>{p.name}</strong>
                                <span className="meta">
                                  {p.enabled ? '启用' : '禁用'} ·{' '}
                                  {(p.size / 1024).toFixed(1)} KiB
                                </span>
                              </div>
                            </div>
                            <button
                              type="button"
                              className="btn btn-ghost"
                              disabled={busy}
                              onClick={() =>
                                run(async () => {
                                  if (p.enabled) {
                                    await api.disablePlugin(selected.id, p.name)
                                  } else {
                                    await api.enablePlugin(selected.id, p.name)
                                  }
                                  await updateInstanceList(selected.id, () => api.listPlugins(selected.id), setPlugins)
                                })
                              }
                            >
                              {p.enabled ? '禁用' : '启用'}
                            </button>
                          </li>
                        )
                      })}
                      {plugins.length === 0 && (
                        <li className="store-empty">
                          <i className="fa fa-puzzle-piece" />
                          <span>还没有安装插件或模组</span>
                        </li>
                      )}
                    </ul>
                  </div>
                </>
              )}

              {tab === 'schedules' && (
                <div className="instance-page">
                  <section className="card-panel">
                    <div className="section-heading"><h3>添加计划任务</h3></div>
                    <div className="settings schedule-fields">
                      <label>
                        类型
                        <select
                          value={schedKind}
                          onChange={(e) =>
                            setSchedKind(
                              e.target.value as
                                | 'backup'
                                | 'restart'
                                | 'command',
                            )
                          }
                        >
                          <option value="backup">定时备份</option>
                          <option value="restart">定时重启</option>
                          <option value="command">定时命令</option>
                        </select>
                      </label>
                      <label>
                        间隔（秒，≥30）
                        <input
                          type="number"
                          min={30}
                          max={366 * 86400}
                          value={schedSecs}
                          onChange={(e) =>
                            setSchedSecs(e.target.value === '' ? '' : Number(e.target.value))
                          }
                        />
                      </label>
                      <div className="interval-options span-full">
                        <span>常用间隔</span>
                        {[[300, '5 分钟'], [1800, '30 分钟'], [3600, '1 小时'], [21600, '6 小时'], [86400, '1 天']].map(([secs, label]) =>
                          <button key={secs} type="button" aria-pressed={schedSecs === secs} onClick={() => setSchedSecs(Number(secs))}>{label}</button>
                        )}
                      </div>
                      {schedKind === 'command' && (
                        <label className="span-full">
                          命令
                          <input
                            value={schedCmd}
                            onChange={(e) => setSchedCmd(e.target.value)}
                          />
                        </label>
                      )}
                      {scheduleError && <p className="error span-full" role="alert">{scheduleError}</p>}
                      <button
                        type="button"
                        className="btn btn-primary"
                        disabled={busy || !!scheduleError}
                        onClick={() =>
                          run(async () => {
                            if (scheduleError || !schedSecs) return
                            await api.createSchedule({
                              instance_id: selected.id,
                              kind: schedKind,
                              every_secs: schedSecs,
                              command:
                                schedKind === 'command' ? schedCmd : undefined,
                            })
                            await updateInstanceList(selected.id, api.listSchedules, setSchedules)
                          })
                        }
                      >
                        <i className="fa fa-plus" /> 添加定时任务
                      </button>
                    </div>
                  </section>
                  <section className="card-panel">
                    <div className="section-heading"><h3>计划任务 <small>{currentSchedules.length}</small></h3></div>
                    {!currentSchedules.length && <p className="meta">此实例还没有间隔任务。每日定点备份可在系统设置中配置。</p>}
                    <ul className="backup-list">
                      {currentSchedules.map((s) => (
                          <li key={s.id} className="backup-row">
                            <div>
                              <strong>
                                {scheduleLabel[s.kind]} · 每 {s.every_secs} 秒
                              </strong>
                              <span className="meta">
                                {' '}
                                {s.enabled ? '下次执行 ' + new Date(s.next_run_at).toLocaleString() : '已停用'}
                                {s.kind === 'command' && <code> · {s.command}</code>}
                              </span>
                            </div>
                            <button
                              type="button"
                              className="btn btn-danger"
                              disabled={busy}
                              onClick={() => {
                                if (
                                  !confirmDanger({
                                    title: `删除计划任务 ${scheduleLabel[s.kind]} / ${s.every_secs}s？`,
                                    detail: '删除后不会再按该周期执行，可重新创建。',
                                  })
                                ) {
                                  return
                                }
                                run(async () => {
                                  await api.deleteSchedule(s.id)
                                  await updateInstanceList(selected.id, api.listSchedules, setSchedules)
                                })
                              }}
                            >
                              删除
                            </button>
                          </li>
                        ))}
                    </ul>
                  </section>
                </div>
              )}

              {tab === 'files' && (
                <>
                  <div className="page-head">
                    <div>
                      <p className="page-eyebrow">{selected.spec.name}</p>
                      <h2 className="page-title">文件</h2>
                    </div>
                  </div>
                  <div className="card-panel">
                    <div className="files-toolbar">
                      <button
                        type="button"
                        className="btn btn-ghost"
                        disabled={!filePath}
                        onClick={() => openFile(parentPath, true)}
                      >
                        上级
                      </button>
                      <label className="upload-btn">
                        上传文件
                        <input
                          type="file"
                          hidden
                          disabled={instanceBusy}
                          onChange={(e) => {
                            const file = e.target.files?.[0]
                            if (!file || !selectedId) return
                            const dest = filePath
                              ? `${filePath}/${file.name}`
                              : file.name
                            tasks.submit(selected.id, `上传 ${file.name}`, async () => {
                              await api.uploadFile(selectedId, dest, file)
                              if (
                                selectedIdRef.current === selectedId && file.name.toLowerCase().endsWith('.jar') &&
                                (!filePath || filePath === '.')
                              ) {
                                const useAsServer =
                                  file.name.toLowerCase() === 'server.jar' ||
                                  window.confirm(
                                    `已上传 ${file.name}。设为启动 jar（java -jar … nogui）？`,
                                  )
                                if (useAsServer) {
                                  await api.setStartupJar(selectedId, dest)
                                }
                              }
                              await updateFiles(selectedId, filePath)
                            })
                            e.target.value = ''
                          }}
                        />
                      </label>
                      <input
                        className="form-input"
                        style={{ maxWidth: 140 }}
                        value={mkdirName}
                        onChange={(e) => setMkdirName(e.target.value)}
                        placeholder="新文件夹名"
                      />
                      <button
                        type="button"
                        className="btn btn-ghost"
                        disabled={busy || !mkdirName.trim()}
                        onClick={() => {
                          if (!selectedId || !mkdirName.trim()) return
                          const dest = filePath
                            ? `${filePath}/${mkdirName.trim()}`
                            : mkdirName.trim()
                          run(async () => {
                            await api.mkdir(selectedId, dest)
                            setMkdirName('')
                            await updateFiles(selectedId, filePath)
                          })
                        }}
                      >
                        新建文件夹
                      </button>
                      <span className="path-label">/{filePath || ''}</span>
                    </div>
                    <div className="files-grid">
                      <ul className="file-list">
                        {files.map((f) => (
                          <li key={f.path} className="file-item">
                            <button
                              type="button"
                              className="file-row"
                              onClick={() => openFile(f.path, f.is_dir)}
                            >
                              <span>
                                <span className="file-kind">
                                  {f.is_dir ? 'DIR' : 'FILE'}
                                </span>{' '}
                                {f.name}
                              </span>
                              {!f.is_dir && (
                                <span className="file-size">
                                  {f.size > 1024 * 1024
                                    ? `${(f.size / 1024 / 1024).toFixed(1)} MiB`
                                    : `${Math.max(1, Math.round(f.size / 1024))} KiB`}
                                </span>
                              )}
                            </button>
                            <div className="file-actions">
                              {!f.is_dir && (
                                <a
                                  className="link-btn"
                                  href={api.downloadUrl(selected.id, f.path)}
                                >
                                  下载
                                </a>
                              )}
                              {!f.is_dir &&
                                f.name.toLowerCase().endsWith('.jar') && (
                                  <button
                                    type="button"
                                    className="link-btn"
                                    disabled={
                                      busy ||
                                      selected.status === 'running' ||
                                      selected.status === 'starting'
                                    }
                                    onClick={() =>
                                      run(() =>
                                        api.setStartupJar(selected.id, f.path),
                                      )
                                    }
                                  >
                                    设为启动
                                  </button>
                                )}
                              <button
                                type="button"
                                className="link-btn danger"
                                disabled={instanceBusy}
                                onClick={() => {
                                  if (
                                    !window.confirm(
                                      `删除 ${f.path}？${f.is_dir ? '（目录将递归删除）' : ''}`,
                                    )
                                  )
                                    return
                                  run(async () => {
                                    await api.deleteFile(selected.id, f.path)
                                    if (selectedIdRef.current === selected.id && editPath === f.path) setEditPath(null)
                                    await updateFiles(selected.id, filePath)
                                  })
                                }}
                              >
                                删除
                              </button>
                            </div>
                          </li>
                        ))}
                      </ul>
                      <div className="editor">
                        {editPath && editOwner === selected.id ? (
                          <>
                            <div className="editor-head">
                              <span>{editPath}</span>
                              <div className="actions">
                                <a
                                  className="link-btn"
                                  href={api.downloadUrl(selected.id, editPath)}
                                >
                                  下载
                                </a>
                                <button
                                  type="button"
                                  className="btn btn-primary"
                                  disabled={busy}
                                  onClick={saveFile}
                                >
                                  保存
                                </button>
                              </div>
                            </div>
                            <textarea
                              value={editContent}
                              onChange={(e) => setEditContent(e.target.value)}
                              spellCheck={false}
                            />
                          </>
                        ) : (
                          <p className="empty" style={{ padding: '1rem' }}>
                            选择文本文件编辑；jar/zip 请用下载或「设为启动」
                          </p>
                        )}
                      </div>
                    </div>
                  </div>
                </>
              )}

              {tab === 'backups' && (
                <div className="instance-page">
                  <section className="card-panel">
                    <div className="section-heading">
                      <h3>本地备份 <small>{backups.length}</small></h3>
                      <button
                        type="button"
                        className="btn btn-primary"
                        disabled={instanceBusy}
                        onClick={() =>
                          tasks.submit(selected.id, '创建备份', async key => {
                            await api.createBackup(selected.id, key)
                            await updateInstanceList(selected.id, () => api.listBackups(selected.id), setBackups)
                          })
                        }
                      >
                        <i className="fa fa-database" /> 立即备份
                      </button>
                    </div>
                    <div className="backup-summary">
                      <span>占用 {formatBytes(backups.reduce((sum, b) => sum + b.size_bytes, 0))}</span>
                      <span>每日备份 {selected.spec.backup_hour == null ? '未开启' : String(selected.spec.backup_hour).padStart(2,'0') + ':00（主机时间）'}</span>
                      <span>保留 {selected.spec.backup_keep ?? 7} 份</span>
                      {can('settings') && <button className="link-btn" onClick={() => { focusBackupHour.current = true; goTab('settings') }}>修改备份计划</button>}
                    </div>
                    <ul className="backup-list">
                      {backups.map((b) => (
                        <li key={b.id} className="backup-row">
                          <div>
                            <strong>{new Date(b.created_at).toLocaleString('zh-CN')} · {formatBytes(b.size_bytes)}</strong>
                            <span className="meta">
                              {' '}
                              {b.id} · {b.path}
                            </span>
                          </div>
                          <div className="actions">
                            <button
                              type="button"
                              className="btn btn-ghost"
                              disabled={instanceBusy}
                              onClick={() =>
                                run(async () => {
                                  const p = await api.previewBackup(
                                    selected.id,
                                    b.id,
                                  )
                                  const lines = [
                                    `备份 ${p.backup_id}`,
                                    `条目 ${p.entries} · 世界 ${(p.world_size_bytes / 1024 / 1024).toFixed(1)} MiB · 插件 ${p.plugin_count}`,
                                    `server.properties: ${p.has_server_properties ? '有' : '无'}`,
                                    `level.dat: ${p.has_level_dat ? '有' : '无'}`,
                                  ]
                                  if (p.warnings.length) {
                                    lines.push('', ...p.warnings.map((w) => `! ${w}`))
                                  }
                                  setNotice(lines.join('\n'))
                                }, '检查备份…')
                              }
                            >
                              检查
                            </button>
                            <button
                              type="button"
                              className="btn btn-ghost"
                              disabled={instanceBusy || selected.status === 'running'}
                              onClick={() => {
                                if (
                                  !window.confirm(
                                    `恢复备份 ${b.id}？当前工作目录会被覆盖。`,
                                  )
                                ) {
                                  return
                                }
                                tasks.submit(selected.id, '恢复备份 · ' + b.id, async () => {
                                  await api.restoreBackup(selected.id, b.id)
                                })
                              }}
                            >
                              恢复
                            </button>
                            <button
                              type="button"
                              className="btn btn-danger"
                              disabled={instanceBusy}
                              onClick={() => {
                                if (
                                  !confirmDanger({
                                    title: `删除备份 ${b.id}？`,
                                    detail: '备份文件会被永久删除，无法恢复。',
                                  })
                                ) {
                                  return
                                }
                                run(async () => {
                                  await api.deleteBackup(selected.id, b.id)
                                  await updateInstanceList(selected.id, () => api.listBackups(selected.id), setBackups)
                                })
                              }}
                            >
                              删除
                            </button>
                          </div>
                        </li>
                      ))}
                      {backups.length === 0 && (
                        <li className="empty">暂无备份。点击「立即备份」保存世界、配置和插件。</li>
                      )}
                    </ul>
                  </section>
                </div>
              )}

              {tab === 'properties' && (
                <>
                  <div className="page-head">
                    <div>
                      <p className="page-eyebrow">{selected.spec.name}</p>
                      <h2 className="page-title">服务端配置</h2>
                    </div>
                  </div>
                  <p className="meta" style={{ marginBottom: '0.75rem' }}>
                    编辑 <code>server.properties</code>
                    。常用项已分组；也可切换「全部键值」或添加自定义项。
                  </p>
                  {propsOwner === selected.id ? <PropertiesPanel
                    key={selected.id}
                    entries={propsEntries}
                    onChange={setPropsEntries}
                    busy={busy}
                    running={selected.status === 'running'}
                    cleanEpoch={propsEpoch}
                    onReload={() =>
                      run(() => loadProperties(selected.id), '加载配置…')
                    }
                    onSave={() =>
                      run(async () => {
                        if (propsOwner !== selected.id || selectedIdRef.current !== selected.id) return
                        const epoch = selectionEpoch.current
                        const request = ++propsReadEpoch.current
                        const list = await api.setProperties(
                          selected.id,
                          propsEntries,
                        )
                        if (!isCurrentInstance(selected.id, epoch) || request !== propsReadEpoch.current) return
                        setPropsEntries(list)
                        setPropsEpoch((n) => n + 1)
                      }, '保存 server.properties…')
                    }
                  /> : <button type="button" className="btn" disabled={busy} onClick={() => run(() => loadProperties(selected.id), '加载配置…')}>加载当前实例配置</button>}
                </>
              )}

              {tab === 'settings' && (
                <>
                  <div className="page-head">
                    <div>
                      <p className="page-eyebrow">{selected.spec.name}</p>
                      <h2 className="page-title">系统设置</h2>
                    </div>
                  </div>
                  <div className="card-panel">
                    <form
                      className="settings instance-settings"
                      onChange={() => setSettingsDirty(true)}
                      onSubmit={(e) => {
                        e.preventDefault()
                        if (!settingsSource) return
                        const base = settingsSource
                        const epoch = selectionEpoch.current
                        run(async () => {
                          // Send only edits. A background install can change the startup command
                          // while this form is open, and writing port/EULA also rewrites files.
                          const patch: UpdateInstanceBody = {}
                          if (setNameVal !== base.name) patch.name = setNameVal.trim()
                          if (setMem !== base.memory_mib) patch.memory_mib = setMem
                          if (setPort !== base.port) patch.port = setPort
                          if (setAuto !== base.auto_restart) patch.auto_restart = setAuto
                          if (setEula !== base.eula_accepted) patch.eula_accepted = setEula
                          if (setRuntime !== (base.runtime ?? 'process')) patch.runtime = setRuntime
                          if (setRuntime === 'docker') {
                            if (setImage !== base.docker_image) patch.docker_image = setImage.trim()
                            if (setCpu !== (base.cpu_limit ?? 1) || base.runtime !== 'docker') patch.cpu_limit = setCpu
                          }
                          if (setCommand !== (base.command ?? '')) patch.command = setCommand.trim()
                          if (setArgs !== formatArgs(base.args ?? [])) patch.args = parseArgs(setArgs)
                          if (setGroup !== (base.group || 'default')) patch.group = setGroup
                          if (setTags !== (base.tags ?? []).join(',')) {
                            patch.tags = setTags.split(',').map(t => t.trim()).filter(Boolean)
                          }
                          if (setBackupKeep !== (base.backup_keep ?? 7)) patch.backup_keep = setBackupKeep
                          if (setBackupHour !== (base.backup_hour ?? '')) {
                            patch.backup_hour = setBackupHour === '' ? null : setBackupHour
                          }
                          if (setJavaMajor !== (base.java_major ?? 0)) patch.java_major = setJavaMajor
                          if (!Object.keys(patch).length) {
                            setSettingsDirty(false)
                            setSettingsSource(undefined)
                            setNotice('设置没有变化')
                            return
                          }
                          const updated = await api.updateInstance(selected.id, patch)
                          if (!isCurrentInstance(selected.id, epoch)) return
                          setInstances(prev => prev.map(i => i.id === updated.id ? updated : i))
                          setSettingsDirty(false)
                          setSettingsSource(undefined)
                          setNotice('设置已保存')
                          await refresh()
                        }, '保存设置…', false)
                      }}
                    >
                      <fieldset className="field-group">
                        <legend>基本信息</legend>
                        <label>
                          名称
                          <input
                            required
                            value={setNameVal}
                            onChange={(e) => setSetNameVal(e.target.value)}
                          />
                        </label>
                        <label>
                          分组
                          <input
                            value={setGroup}
                            onChange={(e) => setSetGroup(e.target.value)}
                          />
                        </label>
                        <label>
                          标签（逗号分隔）
                          <input
                            value={setTags}
                            onChange={(e) => setSetTags(e.target.value)}
                          />
                        </label>
                        <label className="check">
                          <input
                            type="checkbox"
                            checked={setAuto}
                            onChange={(e) => setSetAuto(e.target.checked)}
                          />
                          崩溃自动重启
                        </label>
                      </fieldset>
                      <fieldset className="field-group">
                        <legend>运行环境</legend>
                        <label>
                          运行时
                          <select
                            value={setRuntime}
                            onChange={(e) =>
                              setSetRuntime(
                                e.target.value as 'process' | 'docker',
                              )
                            }
                          >
                            <option value="process">本机进程</option>
                            <option value="docker">Docker 容器</option>
                          </select>
                        </label>
                        <label>
                          Java 版本
                          <select
                            value={setJavaMajor}
                            onChange={(e) => {
                              const v = Number(e.target.value)
                              setSetJavaMajor(v)
                              const major =
                                v ||
                                recommendedJavaMajor(
                                  selected.spec.mc_version || undefined,
                                )
                              if (
                                setRuntime === 'docker' &&
                                (!setImage.trim() ||
                                  setImage.startsWith('eclipse-temurin:'))
                              ) {
                                setSetImage(`eclipse-temurin:${major}-jre`)
                              }
                            }}
                          >
                            <option value={0}>
                              自动（推荐{' '}
                              {recommendedJavaMajor(
                                selected.spec.mc_version || undefined,
                              )}
                              {selected.spec.mc_version
                                ? ` · ${selected.spec.mc_version}`
                                : ''}
                              ）
                            </option>
                            {JAVA_MAJORS.map((m) => (
                              <option key={m} value={m}>
                                Java {m}
                              </option>
                            ))}
                          </select>
                        </label>
                        {setRuntime === 'docker' && (
                          <>
                            <label>
                              镜像
                              <input
                                required value={setImage}
                                onChange={(e) => setSetImage(e.target.value)}
                                placeholder="eclipse-temurin:21-jre"
                              />
                            </label>
                            <label>
                              CPU 限制
                              <input
                                type="number"
                                min={0.1}
                                step={0.1}
                                required value={setCpu}
                                onChange={(e) =>
                                  setSetCpu(Number(e.target.value))
                                }
                              />
                            </label>
                          </>
                        )}
                        <label>
                          内存上限 (MiB)
                          <input
                            type="number"
                            min={256}
                            required
                            value={setMem}
                            onChange={(e) => setSetMem(Number(e.target.value))}
                          />
                        </label>
                        <label>
                          服务端口{setRuntime === 'docker' ? '（映射到容器 25565）' : ''}
                          <input
                            type="number"
                            min={1}
                            max={65535}
                            required
                            value={setPort}
                            onChange={(e) => setSetPort(Number(e.target.value))}
                          />
                        </label>
                        {setRuntime === 'process' && <p className="meta">使用 java 命令时，实例从托管缓存复制独立的 JRE 到 runtime/jre。</p>}
                      </fieldset>
                      <fieldset className="field-group">
                        <legend>启动方式</legend>
                        <label>
                          启动命令
                          <input
                            value={setCommand}
                            onChange={(e) => setSetCommand(e.target.value)}
                            placeholder="java"
                          />
                        </label>
                        <label className="check">
                          <input
                            type="checkbox"
                            checked={setEula}
                            onChange={(e) => {
                              if (e.target.checked && !selected.spec.eula_accepted) {
                                openEula(selected.id)
                                return
                              }
                              setSetEula(e.target.checked)
                            }}
                          />
                          已同意 Mojang EULA
                          {!selected.spec.eula_accepted && (
                            <button
                              type="button"
                              className="link-btn"
                              onClick={() => openEula(selected.id)}
                            >
                              打开协议页
                            </button>
                          )}
                        </label>
                        <label className="span-full">
                          启动参数（含空格的参数用双引号包裹）
                          <input
                            value={setArgs}
                            onChange={(e) => setSetArgs(e.target.value)}
                            placeholder="-jar server.jar nogui"
                          />
                        </label>
                        <p className="meta">
                          预览：{setCommand || '尚未配置启动命令'} {setArgs}
                        </p>
                      </fieldset>
                      <fieldset className="field-group">
                        <legend>备份计划</legend>
                        <label>
                          每日备份时刻（主机时间 0–23，留空关闭）
                          <input
                            type="number"
                            min={0}
                            max={23}
                            id="backup-hour"
                            value={setBackupHour}
                            onChange={(e) =>
                              setSetBackupHour(
                                e.target.value === ''
                                  ? ''
                                  : Number(e.target.value),
                              )
                            }
                            placeholder="例如 3"
                          />
                        </label>
                        <label>
                          保留份数
                          <input
                            type="number"
                            min={1}
                            max={90}
                            required
                            value={setBackupKeep}
                            onChange={(e) =>
                              setSetBackupKeep(Number(e.target.value))
                            }
                          />
                        </label>
                      </fieldset>
                      {settingsDirty && <div className="save-bar">
                        <span role="status">有未保存的更改</span>
                        <button type="button" className="btn btn-ghost" disabled={busy || !settingsDirty}
                          onClick={() => { setSettingsDirty(false); setSettingsSource(undefined) }}>撤销更改</button>
                        <button type="submit" className="btn btn-primary" disabled={busy || !settingsDirty}>保存设置</button>
                      </div>}
                    </form>
                  </div>
                  <details className="advanced-settings">
                    <summary>高级设置 · 节点与 YAML 配置</summary>
                      <p className="meta">
                        工作目录：{selected.spec.workdir}
                        {' · '}独占文件根
                        {selected.spec.runtime !== 'docker'
                          ? ' · 独立 JRE runtime/jre'
                          : ''}
                      </p>
                      <p className="meta">
                        节点：{selected.node_id ?? selected.spec.node_id ?? 'local'}
                        {selected.desired_running ?? selected.spec.desired_running
                          ? ' · 期望运行'
                          : ' · 期望停止'}
                        {selected.generation != null
                          ? ` · gen ${selected.generation}`
                          : ''}
                      </p>
                  <SpecYamlPanel
                    instanceId={selected.id}
                    busy={instanceBusy}
                    onBusy={setBusyState}
                    onError={setError}
                  />
                  </details>
                </>
              )}
            </>
          )}
          {error && view !== 'manager' && (
            <div className="error-banner" role="alert">
              <span>
                <i className="fa fa-exclamation-circle" /> {error}
              </span>
              <button type="button" aria-label="关闭" onClick={() => setError(null)}>
                ×
              </button>
            </div>
          )}
          </div>
        </main>
        </div>
      </div>
    </div>
  )
}
