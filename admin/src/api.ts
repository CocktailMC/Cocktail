export type InstanceStatus =
  | 'created'
  | 'starting'
  | 'running'
  | 'stopping'
  | 'stopped'
  | 'crashed'

export type InstanceSpec = {
  name: string
  workdir: string
  command?: string | null
  args: string[]
  memory_mib: number
  core: string
  port: number
  auto_restart: boolean
  eula_accepted: boolean
  webhook_url?: string | null
  runtime?: 'process' | 'docker'
  docker_image?: string | null
  cpu_limit?: number | null
  tags?: string[]
  group?: string | null
  node_id?: string
  desired_running?: boolean
  backup_keep?: number
  backup_hour?: number | null
  java_major?: number | null
  mc_version?: string | null
}

export function formatBps(n?: number | null): string {
  if (n == null || !Number.isFinite(n)) return '—'
  const abs = Math.abs(n)
  if (abs < 1024) return `${abs.toFixed(0)} B/s`
  if (abs < 1024 * 1024) return `${(n / 1024).toFixed(1)} KiB/s`
  return `${(n / (1024 * 1024)).toFixed(2)} MiB/s`
}

export function formatBytes(n?: number | null): string {
  if (n == null || !Number.isFinite(n)) return '—'
  const abs = Math.abs(n)
  if (abs < 1024) return `${abs.toFixed(0)} B`
  if (abs < 1024 * 1024) return `${(n / 1024).toFixed(1)} KiB`
  if (abs < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(2)} MiB`
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GiB`
}

export type DownloadProgress = {
  id: string
  label: string
  phase: string
  received: number
  total?: number | null
  pct?: number | null
}

export type NetPeer = {
  ip: string
  connections: number
  scope?: string
  ipv6?: boolean
}

export type MetricSample = {
  ts: string
  cpu_pct: number
  memory_mib: number
  tps: number | null
  mspt?: number | null
  players: number
  players_max?: number | null
  entities?: number | null
  chunks?: number | null
  gc_count?: number | null
  heap_used_mib?: number | null
  heap_max_mib?: number | null
  net_rx_bps?: number
  net_tx_bps?: number
  net_connections?: number
  net_unique_ips?: number
  net_listen?: string | null
  net_peers?: NetPeer[]
  net_syn_recv?: number
  net_time_wait?: number
  net_fin_wait?: number
  net_udp?: number
  net_rx_pps?: number
  net_tx_pps?: number
  net_rx_bytes?: number
  net_tx_bytes?: number
  net_session_rx?: number
  net_session_tx?: number
  net_peak_rx_bps?: number
  net_peak_tx_bps?: number
  net_drops?: number
  net_errors?: number
  net_rtt_ms?: number | null
  net_ping_online?: number | null
  net_ping_max?: number | null
  net_ping_version?: string | null
  net_source?: string | null
  net_alerts?: string[]
}

export type Instance = {
  id: string
  spec: InstanceSpec
  status: InstanceStatus
  created_at: string
  updated_at: string
  last_metrics: MetricSample | null
  last_players?: string[]
  pid?: number | null
  reattached?: boolean
  node_id?: string
  desired_running?: boolean
  generation?: number
  docker_container?: string | null
  health_score?: number
  health_reasons?: string[]
}

export type LogLine = {
  ts: string
  stream: string
  line: string
}

export type ImportArchiveResult = {
  instance: Instance
  archive: string
  flattened: boolean
  startup: string
  command_preview: string
  extracted_files: number
}

export type CreateInstanceBody = {
  name: string
  core?: string
  memory_mib?: number
  port?: number
  auto_restart?: boolean
  eula_accepted?: boolean
  command?: string
  args?: string[]
  workdir?: string
  runtime?: 'process' | 'docker'
  docker_image?: string
  cpu_limit?: number
  tags?: string[]
  group?: string
  node_id?: string
  backup_keep?: number
  backup_hour?: number | null
  java_major?: number
}

export type UpdateInstanceBody = {
  name?: string
  memory_mib?: number
  port?: number
  auto_restart?: boolean
  eula_accepted?: boolean
  command?: string
  args?: string[]
  core?: string
  webhook_url?: string
  runtime?: 'process' | 'docker'
  docker_image?: string
  cpu_limit?: number
  tags?: string[]
  group?: string
  backup_keep?: number
  backup_hour?: number | null
  java_major?: number
}

export type FileEntry = {
  name: string
  path: string
  is_dir: boolean
  size: number
}

export type FileContent = {
  path: string
  content: string
}

export type BackupInfo = {
  id: string
  created_at: string
  path: string
  size_bytes: number
}

export type PropertyEntry = { key: string; value: string }

export type PluginInfo = {
  name: string
  path: string
  size: number
  enabled: boolean
}

export type Schedule = {
  id: string
  instance_id: string
  kind: 'backup' | 'restart' | 'command'
  every_secs: number
  command?: string | null
  enabled: boolean
  next_run_at: string
}

export type CoreVersion = {
  id: string
  core: string
  latest: boolean
  label?: string | null
}

export type CoreLoader = {
  id: string
  latest: boolean
  recommended: boolean
  label?: string | null
}

export type ModrinthHit = {
  project_id: string
  slug: string
  title: string
  description: string
  author: string
  project_type: string
  downloads: number
  icon_url?: string | null
  categories: string[]
  versions: string[]
}

export type ModrinthVersion = {
  id: string
  name: string
  version_number: string
  version_type: string
  game_versions: string[]
  loaders: string[]
  date_published: string
  downloads: number
  primary_filename: string
  primary_url: string
  primary_size: number
}

export type HangarHit = {
  id: number
  slug: string
  owner: string
  name: string
  description: string
  downloads: number
  avatar_url?: string | null
  category: string
  platforms: string[]
}

export type HangarVersion = {
  id: number
  name: string
  platform: string
  downloads: number
  filename: string
  download_url: string
  size: number
  game_versions: string[]
}

export type SpigetHit = {
  id: number
  name: string
  tag: string
  downloads: number
  external: boolean
  premium: boolean
  file_type: string
  author: string
  icon_url?: string | null
  tested_versions: string[]
}

export type SpigetVersion = {
  id: number
  name: string
  downloads: number
  release_date: number
}

export type PlayerInfo = {
  name: string
  uuid?: string | null
  online?: boolean
  ping_ms?: number | null
  world?: string | null
  session_secs?: number
  total_secs?: number
  first_seen?: string | null
  last_seen?: string | null
  ip?: string | null
}

export type PanelEvent = {
  id: string
  at: string
  level: string
  instance_id?: string | null
  title: string
  detail: string
}

export type Automation = {
  id: string
  instance_id?: string | null
  name: string
  enabled: boolean
  condition: string
  threshold: number
  duration_secs: number
  actions: string[]
  last_fired?: string | null
  created_at: string
}

export type PanelUser = {
  id: number
  username: string
  role: string
  created_at: string
}

export type DockerImage = {
  repo_tag: string
  id: string
  size: string
}

export type JavaImageType = 'jre' | 'jdk'

export type InstalledJava = {
  id: string
  vendor: string
  major: number
  image_type: JavaImageType
  release_name: string
  java_bin: string
  java_home: string
  size_bytes: number
}

export type JavaInventory = {
  os: string
  arch: string
  adoptium_os: string
  adoptium_arch: string
  system: { java_bin: string; major: number; version: string } | null
  installed: InstalledJava[]
  available_lts: number[]
  recommended_major: number
}

export type EnsureJavaResult = {
  java_bin: string
  java_home?: string | null
  major: number
  source: string
}

export function formatDuration(secs?: number | null): string {
  if (secs == null || !Number.isFinite(secs) || secs <= 0) return '—'
  const s = Math.floor(secs)
  const h = Math.floor(s / 3600)
  const m = Math.floor((s % 3600) / 60)
  const r = s % 60
  if (h > 0) return `${h}h${m}m`
  if (m > 0) return `${m}m${r}s`
  return `${r}s`
}

export type WorldInfo = {
  name: string
  path: string
  size_bytes: number
}

export type PreflightReport = {
  instance_id: string
  warnings: string[]
  free_bytes?: number | null
  used_bytes: number
  port_busy: boolean
}

export type VersionCompare = {
  current?: string | null
  latest?: string | null
  behind: boolean
  note: string
}

export type RestorePreview = {
  backup_id: string
  size_bytes: number
  created_at: string
  entries: number
  world_size_bytes: number
  plugin_count: number
  has_server_properties: boolean
  has_level_dat: boolean
  warnings: string[]
}

// ---------------------------------------------------------------------------
// 通用 Unit / Job 平台（控制面 P3a）：后端已落地，管理端只读控制台
// ---------------------------------------------------------------------------

export type UnitStateView = {
  active_state: string
  sub_state: string
  healthy: boolean | null
  observed_at: string | null
  last_error: string | null
}

export type UnitInstanceView = {
  replica: number
  node_id: string | null
  active_state: string
  sub_state: string
  healthy: boolean | null
  invocation_id: string | null
  pid: number | null
  observed_at: string | null
}

export type UnitView = {
  id: string
  kind: string
  driver: string
  name: string
  desired: string
  generation: number
  node_id: string | null
  labels: Record<string, string>
  spec: unknown
  created_at: string
  updated_at: string
  state: UnitStateView | null
  instances: UnitInstanceView[]
}

export type UnitActionDef = {
  name: string
  description?: string
  schema?: unknown
}

export type UnitDriverDef = {
  id: string
  kinds: string[]
  schema?: unknown
}

export type UnitTemplateDef = {
  id: string
  name: string
  kind: string
  driver: string
  description?: string
  spec: unknown
}

/** 后端可能返回字符串行数组或 `{ lines: [...] }`，由页面统一归一化。 */
export type UnitLogsResponse = string[] | { lines?: string[] }

export type JobState =
  | 'queued'
  | 'blocked'
  | 'ready'
  | 'leased'
  | 'dispatched'
  | 'running'
  | 'cancelling'
  | 'succeeded'
  | 'failed'
  | 'timed_out'
  | 'cancelled'
  | 'unknown'
  | 'superseded'

export type JobView = {
  id: string
  unit: string
  action: string
  generation: number
  parent?: string | null
  replica?: number | null
  state: JobState
  blocked_reason?: string | null
  priority: number
  node?: string | null
  allocation?: string | null
  idempotency_key: string
  attempts: number
  max_attempts: number
  created_at: string
  started_at?: string | null
  finished_at?: string | null
  /** 后端后续补充的截止时间；旧版本没有该字段。 */
  deadline_at?: string | null
  error?: string | null
  result?: string | null
  actor?: string | null
  actor_role?: string | null
}

export type JobEventView = {
  seq: number
  at: string
  kind: string
  data: string | null
}

export type JobDetail = {
  job: JobView
  events: JobEventView[]
}

// 旧版本把 token 存在 localStorage 并通过 Authorization 认证；现在认证改由
// 后端下发的 HttpOnly `cocktail_token` Cookie 承担（fetch / WebSocket 同源自动
// 携带）。localStorage 只保留 CSRF token、权限快照、过期时间与登录标记。
const LEGACY_TOKEN_KEY = 'cocktail_api_token'
const SESSION_KEY = 'cocktail_session'
const CSRF_KEY = 'cocktail_csrf_token'
const PERM_KEY = 'cocktail_permissions'
const EXPIRES_KEY = 'cocktail_session_expires'

// 仅存在于当前页面内存中：登录/初始化响应里的 token 字段仍会返回（兼容脚本与
// 机器调用），如果后端尚未下发 Set-Cookie，可在本页生命周期内用它兜底发
// Authorization。刷新页面后内存清空，认证完全依赖 Cookie。
let memoryToken = ''

export function getToken(): string {
  return memoryToken
}

export function getCsrf(): string {
  return localStorage.getItem(CSRF_KEY) ?? ''
}

export function hasSession(): boolean {
  return localStorage.getItem(SESSION_KEY) === '1'
}

export function setSession(session: AuthSession) {
  localStorage.removeItem(LEGACY_TOKEN_KEY)
  memoryToken = session.token || ''
  if (session.csrf_token) localStorage.setItem(CSRF_KEY, session.csrf_token)
  if (session.permissions) {
    localStorage.setItem(PERM_KEY, JSON.stringify(session.permissions))
  }
  if (session.expires_at) localStorage.setItem(EXPIRES_KEY, session.expires_at)
  localStorage.setItem(SESSION_KEY, '1')
  // 认证 Cookie 由后端以 HttpOnly 下发，前端不再写同名非 HttpOnly Cookie。
}

export function setToken(token: string) {
  if (token) memoryToken = token
  else clearSession()
}

export function clearSession() {
  memoryToken = ''
  localStorage.removeItem(LEGACY_TOKEN_KEY)
  localStorage.removeItem(SESSION_KEY)
  localStorage.removeItem(CSRF_KEY)
  localStorage.removeItem(PERM_KEY)
  localStorage.removeItem(EXPIRES_KEY)
  // 清理旧版本留下的非 HttpOnly Cookie；HttpOnly Cookie 由服务端 logout 清除。
  document.cookie = 'cocktail_token=; Path=/; Max-Age=0; SameSite=Lax'
}

export function getPermissions(): string[] {
  try {
    const raw = localStorage.getItem(PERM_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw)
    return Array.isArray(parsed) ? (parsed as string[]) : []
  } catch {
    return []
  }
}

export function can(perm: string): boolean {
  return getPermissions().includes(perm)
}

export function sessionExpiresAt(): string {
  return localStorage.getItem(EXPIRES_KEY) ?? ''
}

export function sessionExpired(): boolean {
  const at = sessionExpiresAt()
  if (!at) return false
  const t = Date.parse(at)
  if (!Number.isFinite(t)) return false
  return t <= Date.now()
}

let onUnauthorized: (() => void) | null = null

export function setUnauthorizedHandler(fn: (() => void) | null) {
  onUnauthorized = fn
}

function authHeaders(method: string | undefined, extra?: HeadersInit): HeadersInit {
  const headers: Record<string, string> = {
    ...(extra as Record<string, string>),
  }
  // 优先 Cookie（同源 fetch 自动携带）；仅在本次登录响应拿到 token 且后端
  // 尚未下发 Cookie 的过渡期用内存 token 兼容 Authorization。
  if (memoryToken) headers.Authorization = `Bearer ${memoryToken}`
  const m = (method ?? 'GET').toUpperCase()
  if (m !== 'GET' && m !== 'HEAD' && m !== 'OPTIONS') {
    const csrf = getCsrf()
    if (csrf) headers['X-Cocktail-CSRF'] = csrf
  }
  return headers
}

async function handleFailure(res: Response): Promise<never> {
  let message = res.statusText
  try {
    const body = (await res.json()) as { error?: string }
    if (body.error) message = body.error
  } catch {
    if (res.status === 401) message = '未授权：请登录'
  }
  if (res.status === 401) {
    clearSession()
    if (onUnauthorized) onUnauthorized()
  }
  throw new Error(message)
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, {
    ...init,
    headers: authHeaders(init?.method, init?.headers),
  })
  if (!res.ok) await handleFailure(res)
  if (res.status === 204) return undefined as T
  return res.json() as Promise<T>
}

async function requestText(path: string, init?: RequestInit): Promise<string> {
  const res = await fetch(path, {
    ...init,
    headers: authHeaders(init?.method, init?.headers),
  })
  if (!res.ok) await handleFailure(res)
  return res.text()
}

export type AuthSession = {
  token: string
  csrf_token: string
  username: string
  panel_name: string
  role: string
  permissions: string[]
  expires_at: string
}

export type MeInfo = {
  username: string
  role: string
  panel_name: string
  created_at: string
  permissions?: string[]
}

export type AuditEntry = {
  at: string
  action: string
  instance_id?: string | null
  detail?: unknown
  actor: string
}

export type AuditList = {
  items: AuditEntry[]
  total: number
  limit: number
  offset: number
}

export type PanelSettings = {
  panel_name: string
  webhook_url?: string | null
  env_webhook_set: boolean
  env_api_token_set: boolean
  admin_username: string
  admin_created_at: string
  bind: string
  db_path: string
  database_redundant?: boolean
  database_endpoint?: 'local' | 'primary' | 'standby'
  plugin_host?: string
  qq_app_id?: string
  qq_app_secret_set?: boolean
  qq_group_openid?: string
  qq_user_openid?: string
  qq_sandbox?: boolean
  qq_alerts?: boolean
  qq_status_secs?: number
  net_alert_rx_mbps?: number
  qq_ready?: boolean
}

export type HostNicRow = {
  name: string
  rx_bytes: number
  tx_bytes: number
  rx_bps: number
  tx_bps: number
  drops: number
  errors: number
}

export type HostInstanceNet = {
  id: string
  name: string
  status: string
  port: number
  rx_bps: number
  tx_bps: number
  connections: number
  unique_ips: number
  alerts: string[]
}

export type HostNetSample = {
  ts: string
  rx_bps: number
  tx_bps: number
  rx_pps: number
  tx_pps: number
  rx_bytes: number
  tx_bytes: number
  peak_rx_bps: number
  peak_tx_bps: number
  drops: number
  errors: number
  tcp_estab: number
  syn_recv: number
  time_wait: number
  nics: HostNicRow[]
  instances: HostInstanceNet[]
  alerts: string[]
}

export type HostNetworkResponse = {
  live: HostNetSample | null
  history: HostNetSample[]
}

export type NetopsRule = {
  id: string
  cidr: string
  verdict: string
  proto: string
  port?: number | null
  instance_id?: string | null
  ttl_secs: number
  expires_at?: string | null
  comment?: string | null
  game_ban: boolean
  created_at: string
  applied: boolean
  apply_error?: string | null
}

export type NetopsStatus = {
  backend: string
  privileged: boolean
  nft: boolean
  iptables: boolean
  conntrack: boolean
  ss: boolean
  game_ports: number[]
  hint: string
  rules: NetopsRule[]
}

export type NodeNicStat = {
  name: string
  rx_bytes: number
  tx_bytes: number
  rx_pkts: number
  tx_pkts: number
}

export type NodeInfo = {
  id: string
  name: string
  kind: string
  hostname?: string | null
  os?: string | null
  arch?: string | null
  last_seen?: string | null
  created_at: string
  online: boolean
  cpu_pct?: number
  memory_mib?: number
  rx_bps?: number
  tx_bps?: number
  instance_count?: number
  protocol_version?: number
  last_seq?: number
  nics?: NodeNicStat[]
  tcp_estab?: number
  tcp_syn_recv?: number
  tcp_time_wait?: number
}

export type CreatedNode = {
  node: NodeInfo
  token: string
}

export type BoardEntry = {
  rank: number
  name: string
  uuid?: string | null
  total_secs: number
  hours: number
  first_seen: string
  last_seen: string
  instances: number
  avatar: string
}

export type GeoHint = {
  ip: string
  country: string
  city: string
  asn: string
}

export type ProfileView = {
  name: string
  uuid?: string | null
  avatar: string
  total_secs: number
  hours: number
  sessions: number
  instances: string[]
  first_seen?: string | null
  last_seen?: string | null
  ips: string[]
  risk_score: number
  ban_count: number
  action_count: number
  geo: GeoHint[]
}

export type BanRow = {
  id: string
  target: string
  target_kind: string
  reason: string
  banned_by: string
  banned_at: string
  expires_at?: string | null
  instances: string[]
  active: boolean
  source: string
}

export type TicketRow = {
  id: string
  kind: string
  state: string
  player: string
  instance_id: string
  subject: string
  body: string
  created_at: string
  updated_at: string
  handler?: string | null
  resolution: string
  notes: { at: string; by: string; text: string }[]
}

export type ActionRow = {
  id: string
  at: string
  actor: string
  instance_id: string
  action: string
  target: string
  detail: string
  result: string
}

export type TutorialProgress = {
  watched_secs: number
  completed: boolean
  updated_at: string
}

export type TutorialView = {
  id: string
  title: string
  summary: string
  chapter: string
  order: number
  duration_secs: number
  url?: string | null
  embedded: boolean
  local: boolean
  tags: string[]
  progress: TutorialProgress
  percent: number
  completed: boolean
}

export type WatchSummary = {
  total: number
  completed: number
  percent: number
  next?: string | null
}

export type TutorialListResponse = {
  tutorials: TutorialView[]
  summary: WatchSummary
}

export type UpdateStatus = {
  current: string
  latest?: string | null
  update_available: boolean
  latest_is_stable: boolean
  checked_at: string
  source: string
  notes_url: string
  error?: string | null
}

export type ReleaseRow = {
  tag: string
  name: string
  published_at: string
  prerelease: boolean
  html_url: string
  notes: string
}

export type UpdateResponse = {
  status: UpdateStatus
  channels: Record<string, number>
  releases: ReleaseRow[]
}

export type DatabaseKind = 'postgresql' | 'sqlite' | 'mysql'
export type DatabaseConfig = {
  kind: DatabaseKind
  primary_url?: string
  standby_url?: string
}

export type HealthInfo = {
  name: string
  version: string
  release: string
  status: string
  auth_required: boolean
  setup_required?: boolean
  database_kind?: DatabaseKind
  database_redundant?: boolean
  database_endpoint?: 'local' | 'primary' | 'standby'
  panel_name?: string
  admin_username?: string | null
  os?: string
  arch?: string
  family?: string
  hostname?: string
  distro_id?: string
  distro_name?: string
  distro_version?: string
  kernel?: string
  wsl?: boolean
  plugin_host?: string
  plugin_host_ok?: boolean
  plugins?: number
}

export type PluginUiField = {
  name: string
  type?: string
  label?: string
  from?: string
}

export type PluginUiView = {
  id?: string
  type?: string
  title?: string
  path?: string
  method?: string
  language?: string
  rows?: string
  columns?: { key: string; label: string }[]
  fields?: PluginUiField[]
  actions?: { label: string; path: string; method?: string }[]
  rowActions?: {
    label: string
    path: string
    method?: string
    bodyKey?: string
    primary?: boolean
  }[]
  submit?: { path: string; method?: string; bodyKey?: string; label?: string }
}

export type ExtensionInfo = {
  id: string
  name: string
  version: string
  description?: string
  permissions?: string[]
  ui?: {
    label?: string
    icon?: string
    path?: string
    nav?: boolean
    views?: PluginUiView[]
  } | null
  enabled: boolean
  running: boolean
  error?: string | null
  directory?: string
  runtime?: string
}

export type ExtensionsList = {
  host: string
  online: boolean
  error?: string | null
  items: ExtensionInfo[]
}

export const api = {
  leaderboard: (opts?: { instance?: string; limit?: number }) => {
    const params = new URLSearchParams()
    if (opts?.instance) params.set('instance', opts.instance)
    if (opts?.limit) params.set('limit', String(opts.limit))
    const q = params.toString()
    return request<{ entries: BoardEntry[]; total: number }>(
      `/api/v1/leaderboard${q ? `?${q}` : ''}`,
    )
  },
  playerProfile: (name: string) =>
    request<ProfileView>(`/api/v1/profiles/${encodeURIComponent(name)}`),

  listBans: (opts?: { instance?: string; all?: boolean; limit?: number }) => {
    const params = new URLSearchParams()
    if (opts?.instance) params.set('instance', opts.instance)
    if (opts?.all) params.set('all', 'true')
    if (opts?.limit) params.set('limit', String(opts.limit))
    const q = params.toString()
    return request<{ bans: BanRow[]; active: number }>(
      `/api/v1/bans${q ? `?${q}` : ''}`,
    )
  },
  createBan: (body: {
    target: string
    reason: string
    kind?: string
    hours?: number
    expires_at?: string
    instances?: string[]
  }) =>
    request<BanRow>('/api/v1/bans', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  liftBan: (id: string) =>
    request<void>(`/api/v1/bans/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  listTickets: (opts?: { open?: boolean; player?: string; limit?: number }) => {
    const params = new URLSearchParams()
    if (opts?.open) params.set('open', 'true')
    if (opts?.player) params.set('player', opts.player)
    if (opts?.limit) params.set('limit', String(opts.limit))
    const q = params.toString()
    return request<{ tickets: TicketRow[]; open: number; total: number }>(
      `/api/v1/tickets${q ? `?${q}` : ''}`,
    )
  },
  createTicket: (body: {
    kind: string
    player: string
    instance_id?: string
    subject: string
    body: string
  }) =>
    request<TicketRow>('/api/v1/tickets', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  claimTicket: (id: string) =>
    request<void>(`/api/v1/tickets/${encodeURIComponent(id)}/claim`, {
      method: 'POST',
    }),
  approveTicket: (id: string, note?: string) =>
    request<void>(`/api/v1/tickets/${encodeURIComponent(id)}/approve`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ note }),
    }),
  rejectTicket: (id: string, note?: string) =>
    request<void>(`/api/v1/tickets/${encodeURIComponent(id)}/reject`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ note }),
    }),
  listPlayerActions: (opts?: { target?: string; actor?: string; limit?: number }) => {
    const params = new URLSearchParams()
    if (opts?.target) params.set('target', opts.target)
    if (opts?.actor) params.set('actor', opts.actor)
    if (opts?.limit) params.set('limit', String(opts.limit))
    const q = params.toString()
    return request<ActionRow[]>(`/api/v1/player-actions${q ? `?${q}` : ''}`)
  },

  listTutorials: (q?: string) =>
    request<TutorialListResponse>(
      `/api/v1/tutorials${q ? `?q=${encodeURIComponent(q)}` : ''}`,
    ),
  myTutorials: () => request<TutorialListResponse>('/api/v1/tutorials/mine'),
  reportTutorialProgress: (id: string, position_secs: number, duration_secs: number) =>
    request<{ id: string; percent: number; completed: boolean }>(
      `/api/v1/tutorials/${encodeURIComponent(id)}/progress`,
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ position_secs, duration_secs }),
      },
    ),

  updateStatus: (opts?: { channel?: string; force?: boolean }) => {
    const params = new URLSearchParams()
    if (opts?.channel) params.set('channel', opts.channel)
    if (opts?.force) params.set('force', 'true')
    const q = params.toString()
    return request<UpdateResponse>(`/api/v1/update/status${q ? `?${q}` : ''}`)
  },

  health: () => request<HealthInfo>('/api/v1/health'),
  setup: (body: { username: string; password: string; panel_name?: string; database?: DatabaseConfig }) =>
    request<AuthSession>('/api/v1/setup', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  testDatabase: (database: DatabaseConfig) =>
    request<{ ok: boolean }>('/api/v1/setup/database/test', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(database),
    }),
  login: (body: { username: string; password: string; totp_code?: number }) =>
    request<AuthSession>('/api/v1/auth/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  logout: () =>
    request<void>('/api/v1/auth/logout', { method: 'POST' }).catch(() => undefined),
  me: () => request<MeInfo>('/api/v1/auth/me'),
  getSettings: () => request<PanelSettings>('/api/v1/settings'),
  updateSettings: (body: {
    panel_name?: string
    webhook_url?: string
    username?: string
    qq_app_id?: string
    qq_app_secret?: string
    qq_group_openid?: string
    qq_user_openid?: string
    qq_sandbox?: boolean
    qq_alerts?: boolean
    qq_status_secs?: number
    net_alert_rx_mbps?: number
  }) =>
    request<PanelSettings>('/api/v1/settings', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  hostNetwork: () => request<HostNetworkResponse>('/api/v1/network'),
  netops: () => request<NetopsStatus>('/api/v1/netops'),
  createNetop: (body: {
    cidr: string
    verdict?: string
    proto?: string
    port?: number
    instance_id?: string
    ttl_secs?: number
    comment?: string
    firewall?: boolean
    drop_conns?: boolean
    game_ban?: boolean
  }) =>
    request<NetopsRule>('/api/v1/netops', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  deleteNetop: (id: string) =>
    request<void>(`/api/v1/netops/${id}`, { method: 'DELETE' }),
  kickNetops: (body: { cidr: string; port?: number }) =>
    request<{ ok: boolean }>('/api/v1/netops/kick', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  resyncNetops: () =>
    request<NetopsStatus>('/api/v1/netops/resync', { method: 'POST' }),
  testQqBot: (message?: string) =>
    request<{ ok: boolean }>('/api/v1/qqbot/test', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ message: message || undefined }),
    }),
  changePassword: (body: { current_password: string; new_password: string }) =>
    request<AuthSession | void>('/api/v1/auth/password', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  listAudit: (params?: {
    limit?: number
    offset?: number
    action?: string
    instance_id?: string
    actor?: string
    q?: string
  }) => {
    const q = new URLSearchParams()
    if (params?.limit != null) q.set('limit', String(params.limit))
    if (params?.offset != null) q.set('offset', String(params.offset))
    if (params?.action) q.set('action', params.action)
    if (params?.instance_id) q.set('instance_id', params.instance_id)
    if (params?.actor) q.set('actor', params.actor)
    if (params?.q) q.set('q', params.q)
    const qs = q.toString()
    return request<AuditList>(`/api/v1/audit${qs ? `?${qs}` : ''}`)
  },
  listNodes: () => request<NodeInfo[]>('/api/v1/nodes'),
  createNode: (name: string) =>
    request<CreatedNode>('/api/v1/nodes', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name }),
    }),
  deleteNode: (id: string) =>
    request<void>(`/api/v1/nodes/${id}`, { method: 'DELETE' }),
  getInstanceSpec: (id: string) => requestText(`/api/v1/instances/${id}/spec`),
  applyInstanceSpec: (id: string, yaml: string) =>
    request<Instance>(`/api/v1/instances/${id}/spec`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/yaml' },
      body: yaml,
    }),
  listExtensions: () => request<ExtensionsList>('/api/v1/extensions'),
  reloadExtensions: () =>
    request<{ ok?: boolean; plugins?: number }>('/api/v1/extensions/reload', {
      method: 'POST',
    }),
  setExtensionEnabled: (id: string, enabled: boolean) =>
    request<{ ok?: boolean }>(`/api/v1/extensions/${id}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ enabled }),
    }),
  extensionGet: (pluginId: string, path: string) => {
    const p = path.startsWith('/') ? path : `/${path}`
    return request<unknown>(`/api/v1/ext/${pluginId}${p}`)
  },
  extensionPost: (pluginId: string, path: string, body: unknown) => {
    const p = path.startsWith('/') ? path : `/${path}`
    return request<unknown>(`/api/v1/ext/${pluginId}${p}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    })
  },
  extensionText: (pluginId: string, path: string) => {
    const p = path.startsWith('/') ? path : `/${path}`
    return requestText(`/api/v1/ext/${pluginId}${p}`)
  },
  listInstances: () => request<Instance[]>('/api/v1/instances'),
  recentLogs: (id: string) =>
    request<LogLine[]>(`/api/v1/instances/${id}/logs`),
  createInstance: (body: CreateInstanceBody) =>
    request<Instance>('/api/v1/instances', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  updateInstance: (id: string, body: UpdateInstanceBody) =>
    request<Instance>(`/api/v1/instances/${id}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  acceptEula: (id: string, accepted = true) =>
    request<Instance>(`/api/v1/instances/${id}/eula`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ accepted }),
    }),
  startInstance: (id: string, key?: string) =>
    request<Instance>(`/api/v1/instances/${id}/start`, { method: 'POST', headers: key ? { 'Idempotency-Key': key } : undefined }),
  stopInstance: (id: string, key?: string) =>
    request<Instance>(`/api/v1/instances/${id}/stop`, { method: 'POST', headers: key ? { 'Idempotency-Key': key } : undefined }),
  restartInstance: (id: string, key?: string) =>
    request<Instance>(`/api/v1/instances/${id}/restart`, { method: 'POST', headers: key ? { 'Idempotency-Key': key } : undefined }),
  deleteInstance: (id: string) =>
    request<void>(`/api/v1/instances/${id}`, { method: 'DELETE' }),
  sendCommand: (id: string, command: string) =>
    request<void>(`/api/v1/instances/${id}/command`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ command }),
    }),
  listFiles: (id: string, path = '') =>
    request<FileEntry[]>(
      `/api/v1/instances/${id}/files?path=${encodeURIComponent(path)}`,
    ),
  readFile: (id: string, path: string) =>
    request<FileContent>(
      `/api/v1/instances/${id}/files/content?path=${encodeURIComponent(path)}`,
    ),
  writeFile: (id: string, path: string, content: string) =>
    request<FileContent>(`/api/v1/instances/${id}/files/content`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ path, content }),
    }),
  deleteFile: (id: string, path: string) =>
    request<void>(
      `/api/v1/instances/${id}/files/content?path=${encodeURIComponent(path)}`,
      { method: 'DELETE' },
    ),
  uploadFile: async (id: string, path: string, file: File) => {
    const fd = new FormData()
    fd.append('file', file)
    const res = await fetch(
      `/api/v1/instances/${id}/files/upload?path=${encodeURIComponent(path)}`,
      { method: 'POST', headers: authHeaders('POST'), body: fd },
    )
    if (!res.ok) await handleFailure(res)
    return res.json() as Promise<FileEntry>
  },
  mkdir: (id: string, path: string) =>
    request<FileEntry>(`/api/v1/instances/${id}/files/mkdir`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ path }),
    }),
  installJar: async (
    id: string,
    file: File,
    opts?: { path?: string; core?: string; accept_eula?: boolean },
  ) => {
    const fd = new FormData()
    fd.append('file', file)
    const path = opts?.path ?? 'server.jar'
    const core = opts?.core ?? 'custom'
    const accept = opts?.accept_eula ?? true
    const qs = new URLSearchParams({
      path,
      core,
      accept_eula: String(accept),
    })
    const res = await fetch(`/api/v1/instances/${id}/install-jar?${qs}`, {
      method: 'POST',
      headers: authHeaders('POST'),
      body: fd,
    })
    if (!res.ok) await handleFailure(res)
    return res.json() as Promise<Instance>
  },
  importArchive: async (
    id: string,
    file: File,
    opts?: {
      core?: string
      accept_eula?: boolean
      command?: string
      args?: string
    },
  ) => {
    const fd = new FormData()
    fd.append('file', file, file.name)
    const qs = new URLSearchParams({
      filename: file.name,
      core: opts?.core ?? 'custom',
      accept_eula: String(opts?.accept_eula ?? true),
    })
    if (opts?.command?.trim()) qs.set('command', opts.command.trim())
    if (opts?.args?.trim()) qs.set('args', opts.args.trim())
    const res = await fetch(`/api/v1/instances/${id}/import-archive?${qs}`, {
      method: 'POST',
      headers: authHeaders('POST'),
      body: fd,
    })
    if (!res.ok) await handleFailure(res)
    return res.json() as Promise<ImportArchiveResult>
  },
  setStartupJar: (id: string, path: string) =>
    request<Instance>(`/api/v1/instances/${id}/startup-jar`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ path }),
    }),
  downloadUrl: (id: string, path: string) => {
    const token = getToken()
    const q = token ? `&token=${encodeURIComponent(token)}` : ''
    return `/api/v1/instances/${id}/files/download?path=${encodeURIComponent(path)}${q}`
  },
  listBackups: (id: string) =>
    request<BackupInfo[]>(`/api/v1/instances/${id}/backups`),
  createBackup: (id: string, key?: string) =>
    request<BackupInfo>(`/api/v1/instances/${id}/backups`, { method: 'POST', headers: key ? { 'Idempotency-Key': key } : undefined }),
  deleteBackup: (id: string, backupId: string) =>
    request<void>(`/api/v1/instances/${id}/backups/${backupId}`, {
      method: 'DELETE',
    }),
  restoreBackup: (id: string, backupId: string) =>
    request<void>(`/api/v1/instances/${id}/backups/${backupId}/restore`, {
      method: 'POST',
    }),
  previewBackup: (id: string, backupId: string) =>
    request<RestorePreview>(
      `/api/v1/instances/${id}/backups/${backupId}/preview`,
    ),
  cloneInstance: (
    id: string,
    body?: {
      name?: string
      port?: number
      copy_data?: boolean
      skip_logs?: boolean
      node_id?: string
    },
  ) =>
    request<Instance>(`/api/v1/instances/${id}/clone`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body ?? {}),
    }),
  preflight: (id: string) =>
    request<PreflightReport>(`/api/v1/instances/${id}/preflight`),
  versionCompare: (id: string) =>
    request<VersionCompare>(`/api/v1/instances/${id}/version-compare`),
  rescanVersion: (id: string) =>
    request<string | null>(`/api/v1/instances/${id}/version-rescan`, {
      method: 'POST',
    }),
  getProperties: (id: string) =>
    request<PropertyEntry[]>(`/api/v1/instances/${id}/properties`),
  setProperties: (id: string, entries: PropertyEntry[]) =>
    request<PropertyEntry[]>(`/api/v1/instances/${id}/properties`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ entries }),
    }),
  listPlugins: (id: string) =>
    request<PluginInfo[]>(`/api/v1/instances/${id}/plugins`),
  enablePlugin: (id: string, name: string) =>
    request<PluginInfo>(
      `/api/v1/instances/${id}/plugins/${encodeURIComponent(name)}/enable`,
      { method: 'POST' },
    ),
  disablePlugin: (id: string, name: string) =>
    request<PluginInfo>(
      `/api/v1/instances/${id}/plugins/${encodeURIComponent(name)}/disable`,
      { method: 'POST' },
    ),
  listSchedules: () => request<Schedule[]>('/api/v1/schedules'),
  createSchedule: (body: {
    instance_id: string
    kind: 'backup' | 'restart' | 'command'
    every_secs: number
    command?: string
  }) =>
    request<Schedule>('/api/v1/schedules', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  deleteSchedule: (id: string) =>
    request<void>(`/api/v1/schedules/${id}`, { method: 'DELETE' }),
  fleetSummary: () =>
    request<{
      total: number
      running: number
      stopped: number
      starting: number
      crashed: number
      by_group: { group: string; count: number }[]
      by_runtime: { runtime: string; count: number }[]
      docker: { available: boolean; version?: string; message: string }
    }>('/api/v1/fleet/summary'),
  fleetBulk: (action: string, ids: string[]) =>
    request<{ ok: string[]; failed: { id: string; error: string }[] }>(
      '/api/v1/fleet/bulk',
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ action, ids }),
      },
    ),
  dockerStatus: () =>
    request<{ available: boolean; version?: string; message: string }>(
      '/api/v1/docker/status',
    ),
  dockerImages: () => request<DockerImage[]>('/api/v1/docker/images'),
  javaInventory: () => request<JavaInventory>('/api/v1/java'),
  installJava: (major: number, image_type: JavaImageType = 'jre') =>
    request<InstalledJava>('/api/v1/java/install', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ major, image_type }),
    }),
  ensureJava: (body?: {
    major?: number
    image_type?: JavaImageType
    managed?: boolean
  }) =>
    request<EnsureJavaResult>('/api/v1/java/ensure', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body ?? {}),
    }),
  deleteJava: (id: string) =>
    request<void>(`/api/v1/java/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  listCoreVersions: (core: string) =>
    request<CoreVersion[]>(`/api/v1/cores/${core}/versions`),
  listCoreLoaders: (core: string, version: string) =>
    request<CoreLoader[]>(
      `/api/v1/cores/${encodeURIComponent(core)}/versions/${encodeURIComponent(version)}/loaders`,
    ),
  installCore: (id: string, core: string, version: string, loader?: string) =>
    request<Instance>(`/api/v1/instances/${id}/install`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        core,
        version,
        loader: loader || undefined,
      }),
    }),
  listMetrics: (id: string) =>
    request<MetricSample[]>(`/api/v1/instances/${id}/metrics`),
  listPlayers: (id: string, opts?: { probe?: boolean }) => {
    const q = opts?.probe ? '?probe=true' : ''
    return request<PlayerInfo[]>(`/api/v1/instances/${id}/players${q}`)
  },
  listPlayerHistory: (id: string) =>
    request<PlayerInfo[]>(`/api/v1/instances/${id}/players/history`),
  playerAction: (
    id: string,
    name: string,
    action:
      | 'kick'
      | 'ban'
      | 'pardon'
      | 'op'
      | 'deop'
      | 'whitelist'
      | 'unwhitelist',
    reason?: string,
  ) =>
    request<void>(
      `/api/v1/instances/${id}/players/${encodeURIComponent(name)}/${action}`,
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ reason }),
      },
    ),
  listWorlds: (id: string) =>
    request<WorldInfo[]>(`/api/v1/instances/${id}/worlds`),
  resetWorld: (id: string, world: string) =>
    request<void>(
      `/api/v1/instances/${id}/worlds/${encodeURIComponent(world)}/reset`,
      { method: 'POST' },
    ),
  exportWorld: (id: string, world: string) =>
    request<BackupInfo>(
      `/api/v1/instances/${id}/worlds/${encodeURIComponent(world)}/export`,
      { method: 'POST' },
    ),
  importWorld: async (id: string, world: string, file: File) => {
    const fd = new FormData()
    fd.append('file', file)
    const res = await fetch(
      `/api/v1/instances/${id}/worlds/${encodeURIComponent(world)}/import`,
      { method: 'POST', headers: authHeaders('POST'), body: fd },
    )
    if (!res.ok) await handleFailure(res)
  },
  worldDownloadUrl: (id: string, world: string) => {
    const token = getToken()
    const q = token ? `?token=${encodeURIComponent(token)}` : ''
    return `/api/v1/instances/${id}/worlds/${encodeURIComponent(world)}/download${q}`
  },
  worldDownload: async (id: string, world: string) => {
    const res = await fetch(
      `/api/v1/instances/${id}/worlds/${encodeURIComponent(world)}/download`,
      { headers: authHeaders('GET') },
    )
    if (!res.ok) await handleFailure(res)
    return res.blob()
  },
  worldUpload: async (id: string, world: string, file: File) => {
    const fd = new FormData()
    fd.append('file', file)
    const res = await fetch(
      `/api/v1/instances/${id}/worlds/${encodeURIComponent(world)}/upload`,
      { method: 'POST', headers: authHeaders('POST'), body: fd },
    )
    if (!res.ok) await handleFailure(res)
    return res.json() as Promise<{ ok: boolean; files: number }>
  },
  modrinthSearch: (params: {
    query?: string
    project_type?: string
    game_version?: string
    loader?: string
    limit?: number
    offset?: number
  }) => {
    const q = new URLSearchParams()
    if (params.query) q.set('query', params.query)
    if (params.project_type) q.set('project_type', params.project_type)
    if (params.game_version) q.set('game_version', params.game_version)
    if (params.loader) q.set('loader', params.loader)
    if (params.limit != null) q.set('limit', String(params.limit))
    if (params.offset != null) q.set('offset', String(params.offset))
    return request<{
      hits: ModrinthHit[]
      offset: number
      limit: number
      total_hits: number
    }>(`/api/v1/modrinth/search?${q}`)
  },
  modrinthVersions: (
    idOrSlug: string,
    params?: { game_version?: string; loader?: string },
  ) => {
    const q = new URLSearchParams()
    if (params?.game_version) q.set('game_version', params.game_version)
    if (params?.loader) q.set('loader', params.loader)
    const qs = q.toString()
    return request<ModrinthVersion[]>(
      `/api/v1/modrinth/projects/${encodeURIComponent(idOrSlug)}/versions${qs ? `?${qs}` : ''}`,
    )
  },
  modrinthInstall: (
    id: string,
    body: {
      project_id: string
      version_id?: string
      target?: string
      game_version?: string
      loader?: string
      project_type?: string
    },
  ) =>
    request<{
      path: string
      filename: string
      size: number
      project_id: string
      version_id: string
      version_number: string
      target: string
    }>(`/api/v1/instances/${id}/modrinth/install`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  hangarSearch: (params: {
    query?: string
    platform?: string
    limit?: number
    offset?: number
  }) => {
    const q = new URLSearchParams()
    if (params.query) q.set('query', params.query)
    if (params.platform) q.set('platform', params.platform)
    if (params.limit != null) q.set('limit', String(params.limit))
    if (params.offset != null) q.set('offset', String(params.offset))
    return request<{
      hits: HangarHit[]
      total_hits: number
      limit: number
      offset: number
    }>(`/api/v1/hangar/search?${q}`)
  },
  hangarVersions: (slug: string, platform = 'PAPER') => {
    const q = new URLSearchParams({ platform, limit: '25' })
    return request<HangarVersion[]>(
      `/api/v1/hangar/projects/${encodeURIComponent(slug)}/versions?${q}`,
    )
  },
  hangarInstall: (
    id: string,
    body: { slug: string; version?: string; platform?: string },
  ) =>
    request<{
      path: string
      filename: string
      size: number
      slug: string
      version: string
      platform: string
    }>(`/api/v1/instances/${id}/hangar/install`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  spigetSearch: (params: { query?: string; size?: number; page?: number }) => {
    const q = new URLSearchParams()
    if (params.query) q.set('query', params.query)
    if (params.size != null) q.set('size', String(params.size))
    if (params.page != null) q.set('page', String(params.page))
    return request<{ hits: SpigetHit[] }>(`/api/v1/spiget/search?${q}`)
  },
  spigetVersions: (resourceId: number) =>
    request<SpigetVersion[]>(`/api/v1/spiget/resources/${resourceId}/versions`),
  spigetInstall: (
    id: string,
    body: { resource_id: number; version_id?: number },
  ) =>
    request<{
      path: string
      filename: string
      size: number
      resource_id: number
      version_id?: number | null
      version_name: string
    }>(`/api/v1/instances/${id}/spiget/install`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  listEvents: () => request<PanelEvent[]>('/api/v1/events'),

  // ---- 通用 Unit / Job 控制台（只读为主，操作复用后端既有权限）----
  listUnits: (kind?: string) =>
    request<UnitView[]>(
      `/api/v1/system/units${kind ? `?kind=${encodeURIComponent(kind)}` : ''}`,
    ),
  getUnit: (id: string) =>
    request<UnitView>(`/api/v1/system/units/${encodeURIComponent(id)}`),
  activateUnit: (id: string, key?: string) =>
    request<UnitView>(`/api/v1/system/units/${encodeURIComponent(id)}/activate`, {
      method: 'POST',
      headers: key ? { 'Idempotency-Key': key } : undefined,
    }),
  deactivateUnit: (id: string, key?: string) =>
    request<UnitView>(`/api/v1/system/units/${encodeURIComponent(id)}/deactivate`, {
      method: 'POST',
      headers: key ? { 'Idempotency-Key': key } : undefined,
    }),
  listUnitActions: (id: string) =>
    request<UnitActionDef[]>(
      `/api/v1/system/units/${encodeURIComponent(id)}/actions`,
    ),
  invokeUnitAction: (id: string, action: string, params: Record<string, unknown>) =>
    request<unknown>(
      `/api/v1/system/units/${encodeURIComponent(id)}/actions/${encodeURIComponent(action)}`,
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(params),
      },
    ),
  listUnitLogs: (id: string, tail = 200) =>
    request<UnitLogsResponse>(
      `/api/v1/system/units/${encodeURIComponent(id)}/logs?tail=${tail}`,
    ),
  listUnitTemplates: () => request<UnitTemplateDef[]>('/api/v1/system/unit-templates'),
  listUnitDrivers: () => request<UnitDriverDef[]>('/api/v1/system/unit-drivers'),

  listJobs: (opts?: { unit?: string; state?: string; limit?: number }) => {
    const params = new URLSearchParams()
    if (opts?.unit) params.set('unit', opts.unit)
    if (opts?.state) params.set('state', opts.state)
    if (opts?.limit != null) params.set('limit', String(opts.limit))
    const q = params.toString()
    return request<JobView[]>(`/api/v1/system/jobs${q ? `?${q}` : ''}`)
  },
  getJob: (id: string) =>
    request<JobDetail>(`/api/v1/system/jobs/${encodeURIComponent(id)}`),
  cancelJob: (id: string) =>
    request<JobView>(`/api/v1/system/jobs/${encodeURIComponent(id)}/cancel`, {
      method: 'POST',
    }),
  listAutomations: (instanceId?: string) => {
    const q = instanceId
      ? `?instance_id=${encodeURIComponent(instanceId)}`
      : ''
    return request<Automation[]>(`/api/v1/automations${q}`)
  },
  createAutomation: (body: {
    instance_id?: string | null
    name: string
    condition: string
    threshold?: number
    duration_secs?: number
    actions: string[]
    enabled?: boolean
  }) =>
    request<Automation>('/api/v1/automations', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  deleteAutomation: (id: string) =>
    request<void>(`/api/v1/automations/${id}`, { method: 'DELETE' }),

  rconExec: (id: string, command: string) =>
    request<{ ok: boolean; response: string }>(`/api/v1/instances/${id}/rcon/exec`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ command }),
    }),
  rconStatus: (id: string) =>
    request<{ enabled: boolean; port?: number; host?: string }>(`/api/v1/instances/${id}/rcon/status`),
  rconSetup: (id: string, body: { enable: boolean; password?: string; port?: number }) =>
    request<{ ok: boolean; enabled: boolean; port: number }>(`/api/v1/instances/${id}/rcon/setup`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  playerDetail: (id: string, name: string) =>
    request<{
      info: PlayerInfo
      rcon_capabilities: string[]
      whitelist: string[]
      ops: string[]
      banned_players: string[]
      banned_ips: string[]
    }>(`/api/v1/instances/${id}/players/${encodeURIComponent(name)}/detail`),
  playerRconAction: (id: string, name: string, command: string) =>
    request<{ ok: boolean; response: string }>(`/api/v1/instances/${id}/players/${encodeURIComponent(name)}/rcon`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ command }),
    }),
  totpSetup: () =>
    request<{ secret: string; otpauth_url: string }>('/api/v1/auth/2fa/setup', { method: 'POST' }),
  totpVerify: (code: number) =>
    request<{ ok: boolean }>('/api/v1/auth/2fa/verify', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ code }),
    }),
  totpStatus: () =>
    request<{ enabled: boolean }>('/api/v1/auth/2fa/status'),
  totpDisable: (password: string, code: number) =>
    request<{ ok: boolean }>('/api/v1/auth/2fa/disable', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ password, code }),
    }),

  listUsers: () => request<PanelUser[]>('/api/v1/users'),
  createUser: (body: { username: string; password: string; role: string }) =>
    request<void>('/api/v1/users', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  deleteUser: (id: number) =>
    request<void>(`/api/v1/users/${id}`, { method: 'DELETE' }),
  updateUser: (id: number, body: { role?: string; password?: string }) =>
    request<void>(`/api/v1/users/${id}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
}

export function eventsWsUrl(): string {
  const proto = location.protocol === 'https:' ? 'wss' : 'ws'
  // 认证优先用同源 Cookie；仅当本次页面会话刚登录、后端还未下发 Cookie 时，
  // 用内存中的 token 作为 WS 握手的兼容参数（不落 localStorage）。
  const q = memoryToken ? `?token=${encodeURIComponent(memoryToken)}` : ''
  return `${proto}://${location.host}/api/v1/events/ws${q}`
}

export function logsWsUrl(id: string): string {
  const proto = location.protocol === 'https:' ? 'wss' : 'ws'
  const q = memoryToken ? `?token=${encodeURIComponent(memoryToken)}` : ''
  return `${proto}://${location.host}/api/v1/instances/${id}/logs/ws${q}`
}
