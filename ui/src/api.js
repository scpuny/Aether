export const isTauri = typeof window !== 'undefined' && Boolean(window.__TAURI_INTERNALS__)
export const isMockMode = !isTauri

let tauriModules = null
function loadTauriModules() {
  if (!tauriModules) {
    tauriModules = Promise.all([
      import('@tauri-apps/api/core'),
      import('@tauri-apps/api/event')
    ])
  }
  return tauriModules
}

const mockListeners = new Set()
const now = () => new Date().toISOString()

const mockSettings = {
  download_dir: '/home/yangbo/AetherDownloads',
  max_concurrent_tasks: 4,
  max_connections_per_task: 8,
  speed_limit_bps: 0,
  auto_capture_browser: true,
  theme: 'light'
}

let mockTasks = [
  {
    id: 'demo-1',
    url: 'https://releases.example.com/aether/aether-0.1.0-linux-x86_64.tar.gz',
    protocol: 'https',
    filename: 'aether-0.1.0-linux-x86_64.tar.gz',
    save_path: '/home/yangbo/AetherDownloads/aether-0.1.0-linux-x86_64.tar.gz',
    total_bytes: 184549376,
    downloaded_bytes: 112394240,
    status: 'running',
    connections: 8,
    speed_bps: 4_820_000,
    checksum: { algo: 'sha256', expected: '7f83b1657ff1fc53...' },
    source: 'browser:chrome',
    error: null,
    retries: 0,
    created_at: now(),
    started_at: now(),
    completed_at: null
  },
  {
    id: 'demo-2',
    url: 'sftp://assets.internal.team:22/datasets/q4-report.xlsx',
    protocol: 'sftp',
    filename: 'q4-report.xlsx',
    save_path: '/home/yangbo/AetherDownloads/q4-report.xlsx',
    total_bytes: 24_117_248,
    downloaded_bytes: 8_421_888,
    status: 'running',
    connections: 1,
    speed_bps: 1_240_000,
    checksum: null,
    source: null,
    error: null,
    retries: 0,
    created_at: now(),
    started_at: now(),
    completed_at: null
  },
  {
    id: 'demo-3',
    url: 'ftp://ftp.example.org/pub/archive/design-kit.zip',
    protocol: 'ftp',
    filename: 'design-kit.zip',
    save_path: '/home/yangbo/AetherDownloads/design-kit.zip',
    total_bytes: 67_108_864,
    downloaded_bytes: 67_108_864,
    status: 'completed',
    connections: 1,
    speed_bps: 0,
    checksum: null,
    source: null,
    error: null,
    retries: 0,
    created_at: now(),
    started_at: now(),
    completed_at: now()
  },
  {
    id: 'demo-4',
    url: 'https://cdn.example.net/media/4k-keynote.mp4',
    protocol: 'https',
    filename: '4k-keynote.mp4',
    save_path: '/home/yangbo/AetherDownloads/4k-keynote.mp4',
    total_bytes: 524_288_000,
    downloaded_bytes: 134_217_728,
    status: 'paused',
    connections: 8,
    speed_bps: 0,
    checksum: null,
    source: 'browser:edge',
    error: null,
    retries: 0,
    created_at: now(),
    started_at: now(),
    completed_at: null
  }
]

function mockEmit(event) {
  for (const cb of mockListeners) cb(event)
}

if (isMockMode) {
  setInterval(() => {
    let total = 0
    mockTasks = mockTasks.map((t) => {
      if (t.status !== 'running') return t
      const speed = Math.round((800_000 + Math.random() * 4_200_000) / 1000) * 1000
      const next = Math.min(t.total_bytes || t.downloaded_bytes + speed * 0.5, t.downloaded_bytes + speed * 0.5)
      total += speed
      return { ...t, downloaded_bytes: next, speed_bps: speed, status: next >= (t.total_bytes || Infinity) ? 'completed' : 'running' }
    })
    mockEmit({
      type: 'speed_sample',
      total_speed_bps: total,
      net_rx_bps: Math.round(total * 1.8 + 120_000),
      net_tx_bps: Math.round(80_000 + Math.random() * 300_000)
    })
    for (const t of mockTasks) {
      if (t.status === 'running') mockEmit({ type: 'task_updated', task: t })
    }
  }, 500)
}

export async function invoke(command, args = {}) {
  if (isTauri) {
    const [core] = await loadTauriModules()
    return core.invoke(command, args)
  }

  switch (command) {
    case 'list_tasks':
      return JSON.parse(JSON.stringify(mockTasks))
    case 'get_settings':
      return { ...mockSettings }
    case 'update_settings':
      Object.assign(mockSettings, args.settings)
      mockEmit({ type: 'settings_changed', settings: { ...mockSettings } })
      return { ...mockSettings }
    case 'get_app_info':
      return {
        version: '0.1.0',
        os: 'linux',
        arch: 'x86_64',
        data_dir: '/home/yangbo/.config/aether',
        ipc: { port: 45123, token: 'demo-token', pid: 1000, version: '0.1.0' }
      }
    case 'add_task': {
      const req = args.req
      const protocol = req.url.startsWith('ftp') ? 'ftp' : req.url.startsWith('sftp') ? 'sftp' : 'https'
      const task = {
        id: 'demo-' + Date.now(),
        url: req.url,
        protocol,
        filename: req.filename || req.url.split('/').pop() || 'download.bin',
        save_path: `${mockSettings.download_dir}/${req.filename || req.url.split('/').pop() || 'download.bin'}`,
        total_bytes: 32 * 1024 * 1024,
        downloaded_bytes: 0,
        status: 'running',
        connections: req.connections || mockSettings.max_connections_per_task,
        speed_bps: 1_800_000,
        checksum: req.checksum || null,
        source: req.source || null,
        error: null,
        retries: 0,
        created_at: now(),
        started_at: now(),
        completed_at: null
      }
      mockTasks = [task, ...mockTasks]
      mockEmit({ type: 'task_created', task })
      return task
    }
    case 'pause_task':
    case 'resume_task':
    case 'cancel_task':
    case 'retry_task': {
      const statusMap = {
        pause_task: 'paused',
        resume_task: 'running',
        cancel_task: 'cancelled',
        retry_task: 'running'
      }
      mockTasks = mockTasks.map((t) =>
        t.id === args.id ? { ...t, status: statusMap[command], speed_bps: statusMap[command] === 'running' ? t.speed_bps || 2_000_000 : 0, error: null } : t
      )
      const t = mockTasks.find((x) => x.id === args.id)
      if (t) mockEmit({ type: 'task_updated', task: t })
      return null
    }
    case 'remove_task':
      mockTasks = mockTasks.filter((t) => t.id !== args.id)
      mockEmit({ type: 'task_removed', id: args.id })
      return null
    case 'pause_all':
      mockTasks = mockTasks.map((t) => ({ ...t, status: t.status === 'running' ? 'paused' : t.status, speed_bps: 0 }))
      return null
    case 'resume_all':
      mockTasks = mockTasks.map((t) => ({ ...t, status: t.status === 'paused' ? 'running' : t.status }))
      return null
    case 'clear_completed':
      mockTasks = mockTasks.filter((t) => !['completed', 'failed', 'cancelled'].includes(t.status))
      return null
    case 'probe_url':
      return {
        filename: args.url.split('/').pop() || 'download.bin',
        total_bytes: 32 * 1024 * 1024,
        supports_range: true,
        protocol: 'https',
        etag: null,
        last_modified: null
      }
    case 'get_browser_integration_status':
      return false
    case 'open_browser_extensions_page':
      return null
    case 'install_browser_integration':
      return {
        native_host_path: '/usr/local/bin/aether-native-host',
        manifest_path: '/home/yangbo/.config/google-chrome/NativeMessagingHosts/com.aether.downloader.json',
        extension_dir: '/home/yangbo/.local/share/aether/browser-extension',
        extension_installed: false,
        installed_browsers: ['Google Chrome', 'Chromium', 'Microsoft Edge', 'Brave', 'Vivaldi', 'Mozilla Firefox'],
        chromium_extension_id: 'gejbmiiojgaomohidenfmichblbcgaak',
        firefox_extension_id: 'aether-downloader@xhmes.com'
      }
    case 'check_for_updates':
      return {
        update: {
          version: '1.0.9',
          current_version: '0.1.0',
          notes: '预览模式演示更新：多架构原生安装包、浏览器接管与实时仪表盘改进。',
          published_at: '2026-12-28T05:59:46Z',
          asset_name: 'Aether_1.0.9_aarch64.dmg',
          size: 7886383,
          sha256: null,
          signature: null,
          download_url: 'https://github.com/scpuny/Aether/releases/download/v1.0.9/Aether_1.0.9_aarch64.dmg',
          channel: 'github'
        },
        checked_at: now(),
        warning: '预览模式演示数据'
      }
    case 'install_update':
      return null
    case 'pick_directory':
      return null
    default:
      return null
  }
}

export async function listen(eventName, handler) {
  if (isTauri) {
    const [, event] = await loadTauriModules()
    return event.listen(eventName, handler)
  }
  const wrapped = (payload) => handler({ payload })
  mockListeners.add(wrapped)
  return () => mockListeners.delete(wrapped)
}
