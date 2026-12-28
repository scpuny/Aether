<script setup>
import { ref, computed, onMounted, onUnmounted, watch, nextTick } from 'vue'
import { invoke, listen, isMockMode } from './api'

const tasks = ref([])
const settings = ref({
  download_dir: '',
  max_concurrent_tasks: 4,
  max_connections_per_task: 8,
  speed_limit_bps: 0,
  auto_capture_browser: true,
  theme: 'light'
})
const appInfo = ref(null)
const view = ref('dashboard')
const search = ref('')
const speedHistory = ref(Array(48).fill(0))
const netRxHistory = ref(Array(48).fill(0))
const netTxHistory = ref(Array(48).fill(0))
const showNetRx = ref(true)
const showNetTx = ref(true)
const totalSpeed = ref(0)
const netRxSpeed = ref(0)
const netTxSpeed = ref(0)
const showNewModal = ref(false)
const detailTask = ref(null)
const toasts = ref([])
const maximized = ref(false)
let unlisten = null
let unlistenWindowState = null
let unlistenUpdate = null
let unlistenUpdateProgress = null

const newUrls = ref('')
const newFilename = ref('')
const newReferer = ref('')
const probeInfo = ref(null)
const newDir = ref('')
const newConnections = ref(8)
const checksumAlgo = ref('')
const checksumValue = ref('')
const submitting = ref(false)
const browserReport = ref(null)
const browserInstalled = ref(false)
const settingsTab = ref('download')
const updateCheck = ref(null)
const updateDismissed = ref(false)
const updateBusy = ref(false)
const updateProgress = ref(null)

const navItems = [
  { key: 'dashboard', label: '仪表盘', icon: 'gauge', group: 'overview' },
  { key: 'running', label: '下载中', icon: 'download', group: 'tasks' },
  { key: 'completed', label: '已完成', icon: 'check', group: 'tasks' },
  { key: 'paused', label: '已暂停', icon: 'pause', group: 'tasks' },
  { key: 'failed', label: '失败与取消', icon: 'alert', group: 'tasks' }
]

const taskFilters = [
  { key: 'all', label: '全部' },
  { key: 'running', label: '下载中' },
  { key: 'completed', label: '已完成' },
  { key: 'paused', label: '已暂停' },
  { key: 'failed', label: '失败与取消' }
]

const settingsMenu = [
  { key: 'download', label: '下载与目录', icon: 'folder', desc: '目录、并发与限速' },
  { key: 'browser', label: '浏览器插件', icon: 'puzzle', desc: '自动捕获浏览器下载' },
  { key: 'protocols', label: '协议支持', icon: 'bolt', desc: '多协议与校验管线' },
  { key: 'update', label: '软件自动更新', icon: 'download', desc: 'GitHub Releases OTA' },
  { key: 'about', label: '关于与运行环境', icon: 'settings', desc: '版本与本地 IPC' }
]

const overviewNav = computed(() => navItems.filter((i) => i.group === 'overview'))
const taskNav = computed(() => navItems.filter((i) => i.group === 'tasks'))
const isDashboard = computed(() => view.value === 'dashboard')
const isTaskView = computed(() => view.value !== 'dashboard' && view.value !== 'settings')
const platform = computed(() => appInfo.value?.os || 'linux')
const isMac = computed(() => platform.value === 'macos')
// macOS 无边框透明窗口：圆角与细描边用内联样式强制生效，避免 WebKit 缓存/层叠导致直角或深黑边
const macShellStyle = computed(() => (isMac.value && !maximized.value
  ? { borderRadius: '13px', border: '1px solid rgba(120, 140, 190, 0.18)' }
  : null))
const isWindows = computed(() => platform.value === 'windows')
const progressStageText = computed(() => ({
  checking: '检查更新包…',
  downloading: '下载更新包…',
  installing: '正在安装…',
  done: '安装完成，正在重启…'
}[updateProgress.value?.stage] || '准备中…'))
const progressLabel = computed(() =>
  progressStageText.value + (updateProgress.value?.percent != null ? ` ${updateProgress.value.percent}%` : '')
)

const counts = computed(() => ({
  all: tasks.value.length,
  running: tasks.value.filter((t) => t.status === 'running' || t.status === 'queued').length,
  completed: tasks.value.filter((t) => t.status === 'completed').length,
  paused: tasks.value.filter((t) => t.status === 'paused').length,
  failed: tasks.value.filter((t) => t.status === 'failed' || t.status === 'cancelled').length
}))

const filteredTasks = computed(() => {
  const q = search.value.trim().toLowerCase()
  return tasks.value.filter((t) => {
    if (view.value === 'running' && !['running', 'queued'].includes(t.status)) return false
    if (view.value === 'completed' && t.status !== 'completed') return false
    if (view.value === 'paused' && t.status !== 'paused') return false
    if (view.value === 'failed' && !['failed', 'cancelled'].includes(t.status)) return false
    if (q && !`${t.filename} ${t.url} ${t.protocol}`.toLowerCase().includes(q)) return false
    return true
  })
})

const stats = computed(() => {
  const running = tasks.value.filter((t) => t.status === 'running' || t.status === 'queued').length
  const completed = tasks.value.filter((t) => t.status === 'completed').length
  const downloaded = tasks.value.reduce((sum, t) => sum + (t.downloaded_bytes || 0), 0)
  return { running, completed, downloaded, speed: totalSpeed.value }
})

const detectedProtocol = computed(() => {
  const first = newUrls.value.trim().split('\n')[0] || ''
  if (first.startsWith('sftp://')) return 'SFTP'
  if (first.startsWith('ftps://')) return 'FTPS'
  if (first.startsWith('ftp://')) return 'FTP'
  if (first.startsWith('wss://')) return 'WSS'
  if (first.startsWith('ws://')) return 'WS'
  if (first.startsWith('magnet:?')) return 'MAGNET'
  if (first.startsWith('https://')) return 'HTTPS'
  if (first.startsWith('http://')) return 'HTTP'
  return 'AUTO'
})

const viewTitles = {
  dashboard: ['仪表盘', '全局运行状态、实时吞吐与引擎概览'],
  all: ['全部任务', '管理所有下载任务与断点续传状态'],
  running: ['下载中', '实时查看并发分片与传输速度'],
  completed: ['已完成', '已校验并保存至本地的文件'],
  paused: ['已暂停', '可随时恢复，进度不会丢失'],
  failed: ['失败与取消', '查看错误详情并一键重试'],
  settings: ['偏好设置', '下载引擎、限速与浏览器集成']
}

function toast(message, type = 'info') {
  const id = Date.now() + Math.random()
  toasts.value.push({ id, message, type })
  setTimeout(() => {
    toasts.value = toasts.value.filter((t) => t.id !== id)
  }, 3600)
}

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let v = Number(bytes)
  let i = 0
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++ }
  if (i > 0) {
    // Round before rendering so 1023.995 KB rolls up to 1.00 MB (never 1024.00 KB).
    v = Number(v.toFixed(2))
    if (v >= 1024 && i < units.length - 1) { v /= 1024; i++ }
  }
  return `${i === 0 ? Math.round(v) : v.toFixed(2)} ${units[i]}`
}

function formatAxis(bytes) {
  if (!bytes || bytes <= 0) return '0'
  const units = ['B', 'KB', 'MB', 'GB']
  let v = Number(bytes)
  let i = 0
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++ }
  const txt = i === 0 ? String(Math.round(v)) : (v >= 100 || Number.isInteger(v) ? String(Math.round(v)) : v.toFixed(1).replace(/\.0$/, ''))
  return `${txt} ${units[i]}`
}

function maskUrl(raw) {
  if (!raw) return ''
  try {
    const u = new URL(raw)
    if (u.username || u.password) {
      u.username = '***'
      u.password = ''
      return u.toString()
    }
  } catch (_) { /* non-URL string */ }
  return raw
}

function pct(task) {
  if (!task.total_bytes || task.total_bytes <= 0) return 0
  return Math.min(100, Math.round((task.downloaded_bytes / task.total_bytes) * 100))
}

function eta(task) {
  if (task.status !== 'running' || !task.speed_bps || !task.total_bytes) return ''
  const remain = task.total_bytes - task.downloaded_bytes
  if (remain <= 0) return ''
  const s = Math.round(remain / task.speed_bps)
  const pad = (n) => String(n).padStart(2, '0')
  return `${pad(Math.floor(s / 3600))}:${pad(Math.floor((s % 3600) / 60))}:${pad(s % 60)}`
}

const statusText = { queued: '排队中', running: '下载中', paused: '已暂停', completed: '已完成', failed: '失败', cancelled: '已取消' }

function applyTheme(theme) {
  document.documentElement.setAttribute('data-theme', theme)
}

async function windowAction(action) {
  if (isMockMode) return
  try {
    const state = await invoke('window_action', { action })
    if (typeof state === 'boolean') maximized.value = state
  } catch (e) {
    toast(`窗口操作失败：${e}`, 'error')
  }
}

async function load() {
  try {
    const [list, cfg, info, extInstalled] = await Promise.all([
      invoke('list_tasks'),
      invoke('get_settings'),
      invoke('get_app_info'),
      invoke('get_browser_integration_status')
    ])
    tasks.value = list || []
    settings.value = cfg || settings.value
    appInfo.value = info
    browserInstalled.value = Boolean(extInstalled)
    newDir.value = settings.value.download_dir
    newConnections.value = settings.value.max_connections_per_task
    applyTheme(settings.value.theme)
  } catch (e) {
    toast(`加载失败：${e}`, 'error')
  }
}

async function saveSettings(patch, silent = false) {
  const next = { ...settings.value, ...patch }
  settings.value = next
  applyTheme(next.theme)
  try {
    settings.value = await invoke('update_settings', { settings: next })
    if (!silent) toast('设置已保存', 'success')
  } catch (e) {
    toast(`保存设置失败：${e}`, 'error')
  }
}

async function chooseDownloadDir() {
  if (isMockMode) {
    toast('预览模式使用演示目录，请在桌面端选择本地文件夹', 'error')
    return
  }
  try {
    const picked = await invoke('pick_directory', { current: newDir.value || undefined })
    if (!picked) return
    newDir.value = picked
    await saveSettings({ download_dir: picked })
  } catch (e) {
    toast(`选择目录失败：${e}`, 'error')
  }
}

async function refreshUpdate() {
  updateBusy.value = true
  try {
    updateCheck.value = await invoke('check_for_updates')
    updateDismissed.value = false
    if (updateCheck.value?.update) {
      toast(`发现新版本 v${updateCheck.value.update.version}`, 'success')
    } else {
      toast('当前已是最新版本', 'success')
    }
  } catch (e) {
    toast(`检查更新失败：${e}`, 'error')
  } finally {
    updateBusy.value = false
  }
}

async function startUpdate() {
  const info = updateCheck.value?.update
  if (!info) return
  if (isMockMode) {
    toast('预览模式不执行真实安装，请在桌面端点击更新', 'error')
    return
  }
  updateBusy.value = true
  updateProgress.value = {
    stage: 'downloading',
    downloaded: 0,
    total: info.size || null,
    percent: 0
  }
  try {
    await invoke('install_update', { info })
  } catch (e) {
    toast(`更新失败：${e}`, 'error')
    updateProgress.value = null
  } finally {
    updateBusy.value = false
  }
}

async function submitNewTask() {
  const urls = newUrls.value
    .split('\n')
    .map((s) => s.trim())
    .filter(Boolean)
  if (!urls.length) {
    toast('请输入至少一个下载链接', 'error')
    return
  }
  submitting.value = true
  let ok = 0
  for (const url of urls) {
    try {
      const req = {
        url,
        filename: urls.length === 1 && newFilename.value.trim() ? newFilename.value.trim() : null,
        save_path: null,
        connections: newConnections.value,
        checksum: checksumAlgo.value && checksumValue.value.trim()
          ? { algo: checksumAlgo.value, expected: checksumValue.value.trim() }
          : null,
        source: null,
        referrer: newReferer.value.trim() || null,
        headers: null,
        start_immediately: true
      }
      const task = await invoke('add_task', { req })
      if (task) ok++
    } catch (e) {
      toast(`${url.slice(0, 56)}…：${e}`, 'error')
    }
  }
  submitting.value = false
  if (ok > 0) {
    toast(`已创建 ${ok} 个下载任务`, 'success')
    newUrls.value = ''
    newFilename.value = ''
    newReferer.value = ''
    probeInfo.value = null
    checksumValue.value = ''
    showNewModal.value = false
    view.value = 'running'
  }
}

async function probeFirstUrl() {
  const first = newUrls.value.trim().split('\n')[0]?.trim()
  if (!first) {
    toast('请先输入下载链接', 'error')
    return
  }
  try {
    const info = await invoke('probe_url', { url: first, referrer: newReferer.value.trim() || null })
    probeInfo.value = info
    if (!newFilename.value.trim() && info.filename) newFilename.value = info.filename
    toast(`探测成功：${info.total_bytes ? formatBytes(info.total_bytes) : '未知大小'}`, 'success')
  } catch (e) {
    probeInfo.value = null
    toast(`探测失败：${e}`, 'error')
  }
}

async function runCommand(command, id, extra = {}) {
  try {
    await invoke(command, { id, ...extra })
  } catch (e) {
    toast(`操作失败：${e}`, 'error')
  }
}

async function installBrowser() {
  try {
    const report = await invoke('install_browser_integration')
    browserReport.value = report
    browserInstalled.value = Boolean(report.extension_installed)
    if (report.extension_installed) {
      toast('浏览器集成与扩展均已就绪', 'success')
    } else {
      // Extension is already bundled with the installer; only Chrome's manual
      // "Load unpacked" step remains. Copy the path and open the manager so the
      // user can paste it directly instead of hunting for files.
      try { await navigator.clipboard.writeText(report.extension_dir) } catch (_) {}
      toast('扩展目录已复制，请在浏览器扩展管理页粘贴加载', 'success')
      await invoke('open_browser_extensions_page')
    }
  } catch (e) {
    toast(`安装失败：${e}`, 'error')
  }
}

async function openBrowserExtensions() {
  try {
    await invoke('open_browser_extensions_page')
  } catch (e) {
    toast(`打开失败：${e}`, 'error')
  }
}

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text)
    toast('已复制到剪贴板', 'success')
  } catch {
    toast('复制失败', 'error')
  }
}

function onEngineEvent({ payload }) {
  if (!payload || !payload.type) return
  switch (payload.type) {
    case 'task_created':
      if (!tasks.value.some((t) => t.id === payload.task.id)) {
        tasks.value = [payload.task, ...tasks.value]
      }
      break
    case 'task_updated': {
      const idx = tasks.value.findIndex((t) => t.id === payload.task.id)
      if (idx >= 0) {
        const next = [...tasks.value]
        next[idx] = payload.task
        tasks.value = next
        if (detailTask.value?.id === payload.task.id) detailTask.value = payload.task
      } else {
        tasks.value = [payload.task, ...tasks.value]
      }
      break
    }
    case 'task_removed':
      tasks.value = tasks.value.filter((t) => t.id !== payload.id)
      if (detailTask.value?.id === payload.id) detailTask.value = null
      break
    case 'settings_changed':
      settings.value = payload.settings
      applyTheme(payload.settings.theme)
      break
    case 'speed_sample':
      totalSpeed.value = payload.total_speed_bps || 0
      netRxSpeed.value = payload.net_rx_bps || 0
      netTxSpeed.value = payload.net_tx_bps || 0
      speedHistory.value = [...speedHistory.value.slice(1), totalSpeed.value]
      netRxHistory.value = [...netRxHistory.value.slice(1), netRxSpeed.value]
      netTxHistory.value = [...netTxHistory.value.slice(1), netTxSpeed.value]
      break
  }
}

const chartStage = ref(null)
const chartWidth = ref(900)
const chartExpanded = ref(false)
let chartObserver = null

function niceCeil(v) {
  if (!v || v <= 0) return 1024 * 1024
  const exp = Math.floor(Math.log10(v))
  const base = Math.pow(10, exp)
  const frac = v / base
  const nice = frac <= 1 ? 1 : frac <= 2 ? 2 : frac <= 2.5 ? 2.5 : frac <= 5 ? 5 : 10
  return nice * base
}

function buildSeries(data, max, pad, pw, ph, baseY) {
  const pts = data.map((v, i) => [
    pad.l + (i / (data.length - 1)) * pw,
    baseY - Math.min(1, v / max) * ph
  ])
  let line = `M${pts[0][0].toFixed(1)},${pts[0][1].toFixed(1)}`
  for (let i = 1; i < pts.length; i++) {
    const [x0, y0] = pts[i - 1]
    const [x1, y1] = pts[i]
    const cx = ((x0 + x1) / 2).toFixed(1)
    line += ` C${cx},${y0.toFixed(1)} ${cx},${y1.toFixed(1)} ${x1.toFixed(1)},${y1.toFixed(1)}`
  }
  return { line, last: pts[pts.length - 1] }
}

const chartPath = computed(() => {
  const data = speedHistory.value
  const rx = showNetRx.value ? netRxHistory.value : null
  const tx = showNetTx.value ? netTxHistory.value : null
  const W = chartWidth.value
  const H = chartExpanded.value ? 260 : 168
  const pad = { l: 58, r: 16, t: 12, b: 28 }
  const pw = Math.max(10, W - pad.l - pad.r)
  const ph = H - pad.t - pad.b
  const max = niceCeil(Math.max(...data, ...(rx || [0]), ...(tx || [0]), 0))
  const baseY = pad.t + ph

  const yTicks = [0, 0.25, 0.5, 0.75, 1].map((r) => ({
    y: baseY - ph * r,
    label: formatAxis(max * r)
  }))
  const xTicks = [0, 1 / 3, 2 / 3, 1].map((r) => ({
    x: pad.l + pw * r,
    label: r === 1 ? '现在' : `-${Math.round(24 * (1 - r))}s`
  }))

  const aether = buildSeries(data, max, pad, pw, ph, baseY)
  const area = `${aether.line} L${aether.last[0].toFixed(1)},${baseY} L${pad.l.toFixed(1)},${baseY} Z`
  const rxSeries = rx ? buildSeries(rx, max, pad, pw, ph, baseY) : null
  const txSeries = tx ? buildSeries(tx, max, pad, pw, ph, baseY) : null
  return {
    W, H, pad, max, baseY, yTicks, xTicks,
    line: aether.line, area, last: aether.last,
    netRxLine: rxSeries?.line || '', netRxLast: rxSeries?.last || null,
    netTxLine: txSeries?.line || '', netTxLast: txSeries?.last || null
  }
})

const statCards = computed(() => [
  { label: '进行中的任务', tag: 'ACTIVE', value: stats.value.running, unit: '', tone: 'blue', icon: 'download', ratio: Math.min(100, stats.value.running * 25) },
  { label: '已完成下载', tag: 'DONE', value: stats.value.completed, unit: '', tone: 'green', icon: 'check', ratio: Math.min(100, stats.value.completed * 25) },
  { label: '当前总速度', tag: 'RATE', value: formatBytes(stats.value.speed), unit: '/s', tone: 'purple', icon: 'bolt', ratio: Math.min(100, (stats.value.speed / (32 * 1048576)) * 100) },
  { label: '累计传输数据量', tag: 'TOTAL', value: formatBytes(stats.value.downloaded), unit: '', tone: 'cyan', icon: 'layers', ratio: 100 }
])

function bindChartObserver() {
  if (!chartStage.value) return
  if (chartObserver) chartObserver.disconnect()
  chartWidth.value = chartStage.value.clientWidth || 900
  chartObserver = new ResizeObserver((entries) => {
    if (entries[0]) chartWidth.value = Math.max(320, entries[0].contentRect.width)
  })
  chartObserver.observe(chartStage.value)
}

watch(isDashboard, (visible) => {
  if (visible) nextTick(bindChartObserver)
})

onMounted(async () => {
  await load()
  unlisten = await listen('engine-event', onEngineEvent)
  unlistenWindowState = await listen('window-state', ({ payload }) => {
    if (payload && typeof payload.maximized === 'boolean') maximized.value = payload.maximized
  })
  unlistenUpdate = await listen('update-available', ({ payload }) => {
    if (payload) updateCheck.value = payload
  })
  unlistenUpdateProgress = await listen('update-progress', ({ payload }) => {
    if (payload) updateProgress.value = payload
  })
  if (isMockMode) updateCheck.value = await invoke('check_for_updates')
  await nextTick()
  bindChartObserver()
})
onUnmounted(() => {
  if (unlisten) unlisten()
  if (unlistenWindowState) unlistenWindowState()
  if (unlistenUpdate) unlistenUpdate()
  if (unlistenUpdateProgress) unlistenUpdateProgress()
  if (chartObserver) chartObserver.disconnect()
})
</script>

<template>
  <svg style="display:none" aria-hidden="true">
    <symbol id="i-plus" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></symbol>
    <symbol id="i-search" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></symbol>
    <symbol id="i-layers" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="m12 3 9 5-9 5-9-5 9-5Z"/><path d="m3 13 9 5 9-5"/><path d="m3 17 9 5 9-5"/></symbol>
    <symbol id="i-download" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v12m0 0 4-4m-4 4-4-4"/><path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2"/></symbol>
    <symbol id="i-check" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="m8 12 3 3 5-6"/></symbol>
    <symbol id="i-pause" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="5" width="4" height="14" rx="1.2"/><rect x="14" y="5" width="4" height="14" rx="1.2"/></symbol>
    <symbol id="i-play" viewBox="0 0 24 24" fill="currentColor"><path d="M7 5.5a1 1 0 0 1 1.5-.87l10 6.5a1 1 0 0 1 0 1.74l-10 6.5A1 1 0 0 1 7 18.5v-13Z"/></symbol>
    <symbol id="i-trash" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2M6 7l1 13a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-13"/><path d="M10 11v6M14 11v6"/></symbol>
    <symbol id="i-settings" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .34 1.88l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.7 1.7 0 0 0-1.88-.34 1.7 1.7 0 0 0-1.03 1.56V21a2 2 0 1 1-4 0v-.09a1.7 1.7 0 0 0-1.03-1.56 1.7 1.7 0 0 0-1.88.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.7 1.7 0 0 0 .34-1.88 1.7 1.7 0 0 0-1.56-1.03H3a2 2 0 1 1 0-4h.09A1.7 1.7 0 0 0 4.65 9.4a1.7 1.7 0 0 0-.34-1.88l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.7 1.7 0 0 0 1.88.34H9a1.7 1.7 0 0 0 1-1.56V3a2 2 0 1 1 4 0v.09a1.7 1.7 0 0 0 1 1.56 1.7 1.7 0 0 0 1.88-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.7 1.7 0 0 0-.34 1.88V9a1.7 1.7 0 0 0 1.56 1H21a2 2 0 1 1 0 4h-.09a1.7 1.7 0 0 0-1.51 1Z"/></symbol>
    <symbol id="i-alert" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 9v4m0 4h.01"/><path d="M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z"/></symbol>
    <symbol id="i-close" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M18 6 6 18M6 6l12 12"/></symbol>
    <symbol id="i-refresh" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-2.6-6.4"/><path d="M21 3v6h-6"/></symbol>
    <symbol id="i-folder" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z"/></symbol>
    <symbol id="i-open" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6M20 4l-9 9"/><path d="M19 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h5"/></symbol>
    <symbol id="i-copy" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1"/></symbol>
    <symbol id="i-bolt" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round"><path d="M13 2 4 14h7l-1 8 10-12h-7l1-8Z"/></symbol>
    <symbol id="i-puzzle" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round"><path d="M19 13v-1a2 2 0 0 0-2-2h-1a2 2 0 1 1 0-4h1V4a1 1 0 0 0-1-1h-3v1a2 2 0 1 1-4 0V3H6a1 1 0 0 0-1 1v4h1a2 2 0 1 1 0 4H5v6a1 1 0 0 0 1 1h6v-1a2 2 0 1 1 4 0v1h3a1 1 0 0 0 1-1v-4h-1Z"/></symbol>
    <symbol id="i-moon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8Z"/></symbol>
    <symbol id="i-sun" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M4.9 4.9l1.4 1.4m11.4 11.4 1.4 1.4M2 12h2m16 0h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></symbol>
    <symbol id="i-expand" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/></symbol>
    <symbol id="i-collapse" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/></symbol>
    <symbol id="i-gauge" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 18a9 9 0 1 1 15 0"/><path d="M12 14l4.2-4.2"/><circle cx="12" cy="14" r="1.5" fill="currentColor" stroke="none"/></symbol>
    <symbol id="i-win-min" viewBox="0 0 12 12"><path d="M2 6h8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></symbol>
    <symbol id="i-win-max" viewBox="0 0 12 12"><rect x="2.5" y="2.5" width="7" height="7" rx="0.6" fill="none" stroke="currentColor" stroke-width="1.2"/></symbol>
    <symbol id="i-win-restore" viewBox="0 0 12 12"><path d="M3.5 4.5V3.2c0-.4.3-.7.7-.7h4.6c.4 0 .7.3.7.7v4.6c0 .4-.3.7-.7.7H8.5" fill="none" stroke="currentColor" stroke-width="1.1"/><rect x="2.2" y="4.5" width="6" height="6" rx="0.5" fill="none" stroke="currentColor" stroke-width="1.1"/></symbol>
    <symbol id="i-win-close" viewBox="0 0 12 12"><path d="M2.5 2.5l7 7m0-7-7 7" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></symbol>
    <symbol id="i-logo" viewBox="64 56 384 400">
      <mask id="i-logo-cut">
        <rect x="0" y="0" width="512" height="512" fill="#fff"/>
        <rect x="168" y="166" width="176" height="56" rx="6" fill="#000"/>
      </mask>
      <g fill="currentColor" mask="url(#i-logo-cut)">
        <rect x="76" y="196" width="360" height="88" rx="16"/>
        <circle cx="148" cy="196" r="72"/>
        <circle cx="364" cy="196" r="72"/>
        <circle cx="256" cy="162" r="98"/>
        <path d="M226 300 H286 V356 H342 Q350 356 344 363 L262 445 Q256 451 250 445 L168 363 Q162 356 170 356 H226 Z"/>
        <rect x="76" y="300" width="56" height="148" rx="8"/>
        <rect x="380" y="300" width="56" height="148" rx="8"/>
      </g>
    </symbol>
  </svg>

  <div class="app-shell" :class="['platform-' + platform, { maximized }]" :style="macShellStyle">
    <div class="titlebar" data-tauri-drag-region>
      <div class="titlebar-left" data-tauri-drag-region>
        <div v-if="isMac" class="traffic-lights" data-tauri-drag-region="false" @dblclick.stop>
          <button class="tl-btn tl-close" title="关闭" @click.stop="windowAction('close')"></button>
          <button class="tl-btn tl-min" title="最小化" @click.stop="windowAction('minimize')"></button>
          <button class="tl-btn tl-max" title="最大化" @click.stop="windowAction('toggle_maximize')"></button>
        </div>
        <div class="titlebar-brand" data-tauri-drag-region="deep">
          <svg><use href="#i-logo"/></svg>
          <span>Aether</span>
          <span class="titlebar-sep">·</span>
          <span class="titlebar-sub">{{ viewTitles[view][0] }}</span>
        </div>
      </div>
      <div v-if="!isMac" class="window-controls" @dblclick.stop>
        <button class="wc-btn" title="最小化" @click.stop="windowAction('minimize')"><svg><use href="#i-win-min"/></svg></button>
        <button class="wc-btn" :title="maximized ? '还原' : '最大化'" @click.stop="windowAction('toggle_maximize')">
          <svg><use :href="maximized ? '#i-win-restore' : '#i-win-max'"/></svg>
        </button>
        <button class="wc-btn wc-close" title="关闭" @click.stop="windowAction('close')"><svg><use href="#i-win-close"/></svg></button>
      </div>
    </div>

    <div class="app-body">
    <aside class="sidebar">
      <div class="brand">
        <div class="brand-mark"><svg width="24" height="24"><use href="#i-logo"/></svg></div>
        <div>
          <div class="brand-title">Aether</div>
          <div class="brand-sub">Multi-Protocol</div>
        </div>
      </div>

      <div class="nav-group">
        <div class="nav-label">概览</div>
        <button v-for="item in overviewNav" :key="item.key" class="nav-item" :class="{ active: view === item.key }" @click="view = item.key">
          <svg><use :href="'#i-' + item.icon"/></svg>
          <span>{{ item.label }}</span>
        </button>
      </div>

      <div class="nav-group">
        <div class="nav-label" :class="{ focused: view === 'all' }">任务</div>
        <button v-for="item in taskNav" :key="item.key" class="nav-item" :class="{ active: view === item.key }" @click="view = item.key">
          <svg><use :href="'#i-' + item.icon"/></svg>
          <span>{{ item.label }}</span>
          <span class="nav-badge num">{{ counts[item.key] }}</span>
        </button>
      </div>

      <div class="nav-group">
        <div class="nav-label">系统</div>
        <button class="nav-item" :class="{ active: view === 'settings' }" @click="view = 'settings'">
          <svg><use href="#i-settings"/></svg><span>偏好设置</span>
        </button>
      </div>

      <div class="sidebar-footer">
        <div class="engine-pill">
          <span class="pulse-dot" :class="{ mock: isMockMode }"></span>
          <span>{{ isMockMode ? '预览模式 · 演示数据' : 'Rust 引擎运行中' }}</span>
        </div>
      </div>
    </aside>

    <main class="main-area">
      <header class="topbar">
        <div class="topbar-left">
          <div class="page-title">{{ viewTitles[view][0] }}</div>
          <div class="page-subtitle">{{ viewTitles[view][1] }}</div>
        </div>
        <div class="topbar-right">
          <div v-if="isTaskView" class="search-box">
            <svg><use href="#i-search"/></svg>
            <input v-model="search" placeholder="搜索文件名、链接或协议…" />
          </div>
          <button class="btn-icon" :title="settings.theme === 'dark' ? '切换浅色' : '切换深色'" @click="saveSettings({ theme: settings.theme === 'dark' ? 'light' : 'dark' }, true)">
            <svg><use :href="settings.theme === 'dark' ? '#i-sun' : '#i-moon'"/></svg>
          </button>
          <button class="btn btn-primary" @click="showNewModal = true">
            <svg><use href="#i-plus"/></svg> 新建任务
          </button>
        </div>
      </header>

      <div class="content-scroll">
        <template v-if="isDashboard">
          <section v-if="updateCheck?.update && !updateDismissed" class="update-banner">
            <div class="update-banner-icon"><svg><use href="#i-download"/></svg></div>
            <div class="update-banner-text">
              <div class="update-banner-title">发现新版本 v{{ updateCheck.update.version }}</div>
              <div class="update-banner-sub">当前 v{{ updateCheck.update.current_version }} · {{ updateCheck.update.asset_name }} · {{ updateCheck.update.channel === 'official' ? '已签名校验' : 'GitHub SHA-256 校验' }}</div>
            </div>
            <div class="update-banner-actions">
              <button class="btn btn-primary btn-sm" :disabled="updateBusy" @click="startUpdate">立即更新</button>
              <button class="btn btn-secondary btn-sm" @click="view = 'settings'; updateDismissed = true">查看详情</button>
              <button class="btn-icon" title="忽略此提示" @click="updateDismissed = true"><svg><use href="#i-close"/></svg></button>
            </div>
            <div v-if="updateProgress" class="update-progress update-banner-progress">
              <div class="update-progress-bar"><div class="update-progress-fill" :style="{ width: (updateProgress.percent || 0) + '%' }"></div></div>
              <div class="update-progress-meta num"><span>{{ progressStageText }}</span><span class="fixed-metric">{{ formatBytes(updateProgress.downloaded) }} / {{ updateProgress.total ? formatBytes(updateProgress.total) : '未知大小' }}</span></div>
            </div>
          </section>

          <section class="stats-grid">
            <div v-for="c in statCards" :key="c.tag" class="stat-card" :class="'stat-' + c.tone">
              <div class="stat-card-glow"></div>
              <div class="stat-body">
                <div class="stat-icon"><svg><use :href="'#i-' + c.icon"/></svg></div>
                <div class="stat-info">
                  <div class="stat-label">{{ c.label }}</div>
                  <div class="stat-value num">{{ c.value }}<span v-if="c.unit" class="stat-unit">{{ c.unit }}</span></div>
                </div>
              </div>
              <div class="stat-bar"><i :style="{ width: c.ratio + '%' }"></i></div>
            </div>
          </section>

          <section class="speed-card">
            <div class="speed-header">
              <div>
                <span class="speed-title">实时吞吐与本机网速曲线</span>
                <span class="speed-sub">500ms 采样 · 24s 窗口 · 同轴对比</span>
              </div>
              <div class="speed-header-right">
                <span class="speed-current num fixed-metric">{{ formatBytes(totalSpeed) }}<small>/s</small></span>
                <span class="speed-peak num fixed-metric">峰值 {{ formatBytes(chartPath.max) }}/s</span>
                <button class="btn-icon" :title="chartExpanded ? '收起图表' : '展开图表'" @click="chartExpanded = !chartExpanded">
                  <svg><use :href="chartExpanded ? '#i-collapse' : '#i-expand'"/></svg>
                </button>
              </div>
            </div>
            <div ref="chartStage" class="chart-stage" :class="{ expanded: chartExpanded }">
              <svg class="chart-svg" :viewBox="`0 0 ${chartPath.W} ${chartPath.H}`" :width="chartPath.W" :height="chartPath.H">
                <defs>
                  <linearGradient id="velocity" x1="0" x2="0" y1="0" y2="1">
                    <stop offset="0%" stop-color="#4f6ef7" stop-opacity="0.32"/>
                    <stop offset="100%" stop-color="#8b5cf6" stop-opacity="0.01"/>
                  </linearGradient>
                  <linearGradient id="stroke" x1="0" x2="1">
                    <stop offset="0%" stop-color="#4f6ef7"/>
                    <stop offset="60%" stop-color="#8b5cf6"/>
                    <stop offset="100%" stop-color="#38bdf8"/>
                  </linearGradient>
                </defs>
                <line v-for="(t, i) in chartPath.yTicks" :key="'gy'+i"
                  :x1="chartPath.pad.l" :x2="chartPath.W - chartPath.pad.r" :y1="t.y" :y2="t.y"
                  :class="i === 0 ? 'chart-axis-line' : 'chart-grid-line'"/>
                <line v-for="(t, i) in chartPath.xTicks" :key="'gx'+i"
                  :x1="t.x" :x2="t.x" :y1="chartPath.pad.t" :y2="chartPath.baseY" class="chart-grid-line"/>
                <text v-for="(t, i) in chartPath.yTicks" :key="'ty'+i"
                  :x="chartPath.pad.l - 9" :y="t.y + 3.5" text-anchor="end" class="chart-axis-text">{{ t.label }}</text>
                <text v-for="(t, i) in chartPath.xTicks" :key="'tx'+i"
                  :x="t.x" :y="chartPath.H - 6"
                  :text-anchor="i === 0 ? 'start' : (i === 3 ? 'end' : 'middle')" class="chart-axis-text">{{ t.label }}</text>
                <path :d="chartPath.area" fill="url(#velocity)"/>
                <path :d="chartPath.line" fill="none" stroke="url(#stroke)" stroke-width="2.5" stroke-linecap="round"/>
                <path v-if="chartPath.netRxLine" :d="chartPath.netRxLine" fill="none" stroke="var(--success)"
                  stroke-width="2" stroke-linecap="round" stroke-opacity="0.92"/>
                <path v-if="chartPath.netTxLine" :d="chartPath.netTxLine" fill="none" stroke="var(--warning)"
                  stroke-width="1.8" stroke-dasharray="5 4" stroke-linecap="round" stroke-opacity="0.92"/>
                <circle v-if="totalSpeed > 0" :cx="chartPath.last[0]" :cy="chartPath.last[1]" r="4" class="chart-dot"/>
                <circle v-if="showNetRx && chartPath.netRxLast" :cx="chartPath.netRxLast[0]" :cy="chartPath.netRxLast[1]" r="3" class="chart-dot-rx"/>
                <circle v-if="showNetTx && chartPath.netTxLast" :cx="chartPath.netTxLast[0]" :cy="chartPath.netTxLast[1]" r="3" class="chart-dot-tx"/>
              </svg>
            </div>
            <div class="chart-legend">
              <span class="legend-item"><i class="lg-swatch aether"></i>Aether 下载 <b class="num fixed-metric">{{ formatBytes(totalSpeed) }}/s</b></span>
              <button class="legend-item" :class="{ muted: !showNetRx }" title="点击显示或隐藏本机下载曲线" @click="showNetRx = !showNetRx">
                <i class="lg-swatch rx"></i>本机下载 <b class="num fixed-metric">{{ formatBytes(netRxSpeed) }}/s</b>
              </button>
              <button class="legend-item" :class="{ muted: !showNetTx }" title="点击显示或隐藏本机上传曲线" @click="showNetTx = !showNetTx">
                <i class="lg-swatch tx"></i>本机上传 <b class="num fixed-metric">{{ formatBytes(netTxSpeed) }}/s</b>
              </button>
            </div>
          </section>

          <section class="overview-card">
            <div class="overview-head">
              <div class="overview-title"><svg><use href="#i-bolt"/></svg> 引擎概览</div>
              <div class="overview-sub">Aether v{{ appInfo?.version || '0.1.0' }} · {{ appInfo?.os }} / {{ appInfo?.arch }}</div>
            </div>
            <div class="overview-grid">
              <div class="ov-item">
                <div class="ov-label">运行状态</div>
                <div class="ov-value"><span class="pulse-dot" :class="{ mock: isMockMode }"></span>{{ isMockMode ? '预览模式' : 'Rust 引擎运行中' }}</div>
                <div class="ov-desc">本地 IPC 127.0.0.1:{{ appInfo?.ipc?.port }} · Token 鉴权</div>
              </div>
              <div class="ov-item">
                <div class="ov-label">默认保存目录</div>
                <div class="ov-value ov-path" :title="newDir || settings.download_dir">{{ newDir || settings.download_dir || '尚未选择目录' }}</div>
                <div class="ov-desc">在偏好设置中通过系统对话框选择</div>
              </div>
              <div class="ov-item">
                <div class="ov-label">并发与限速</div>
                <div class="ov-value num">{{ settings.max_concurrent_tasks }} 任务 · {{ settings.max_connections_per_task }} 连接</div>
                <div class="ov-desc">{{ settings.speed_limit_bps ? '全局限速 ' + formatBytes(settings.speed_limit_bps) + '/s' : '全局不限速' }}</div>
              </div>
              <div class="ov-item">
                <div class="ov-label">协议支持</div>
                <div class="ov-value num">7 种协议 + Magnet 预留</div>
                <div class="ov-desc">HTTP / HTTPS / FTP / FTPS / SFTP / WS / WSS</div>
              </div>
            </div>
            <div class="overview-actions">
              <button class="btn btn-secondary btn-sm" @click="showNewModal = true"><svg><use href="#i-plus"/></svg> 新建任务</button>
              <button class="btn btn-secondary btn-sm" @click="view = 'running'"><svg><use href="#i-download"/></svg> 查看任务 <span class="action-badge num">{{ counts.all }}</span></button>
              <button class="btn btn-secondary btn-sm" @click="view = 'settings'"><svg><use href="#i-settings"/></svg> 偏好设置</button>
            </div>
          </section>
        </template>

        <template v-else-if="isTaskView">
          <div class="list-toolbar">
            <div class="filter-tabs">
              <button v-for="item in taskFilters" :key="item.key" class="filter-tab" :class="{ active: view === item.key }" @click="view = item.key">
                {{ item.label }} <span class="tab-count num">{{ counts[item.key] }}</span>
              </button>
            </div>
            <div class="toolbar-actions">
              <button class="btn btn-secondary btn-sm" @click="invoke('pause_all')"><svg><use href="#i-pause"/></svg> 全部暂停</button>
              <button class="btn btn-secondary btn-sm" @click="invoke('resume_all')"><svg><use href="#i-play"/></svg> 全部继续</button>
              <button class="btn btn-secondary btn-sm" @click="invoke('clear_completed')"><svg><use href="#i-trash"/></svg> 清理记录</button>
            </div>
          </div>

          <div v-if="!filteredTasks.length" class="empty-state">
            <div class="empty-icon"><svg><use href="#i-download"/></svg></div>
            <div class="empty-title">这里还没有任务</div>
            <div>点击右上角「新建任务」，或让浏览器插件自动捕获下载链接</div>
          </div>

          <div v-else class="task-list">
            <div v-for="task in filteredTasks" :key="task.id" class="task-row" @dblclick="detailTask = task">
              <div class="task-icon" :class="task.protocol">{{ (task.protocol || 'http').toUpperCase().slice(0, 4) }}</div>
              <div class="task-main">
                <div class="task-title-line">
                  <span class="task-name" :title="task.filename">{{ task.filename }}</span>
                  <span class="proto-badge">{{ task.protocol.toUpperCase() }}</span>
                  <span v-if="task.source" class="proto-badge">{{ task.source }}</span>
                </div>
                <div class="task-url" :title="maskUrl(task.url)">{{ maskUrl(task.url) }}</div>
                <div class="progress-line">
                  <div class="progress-track">
                    <div class="progress-fill" :class="task.status" :style="{ width: pct(task) + '%' }"></div>
                  </div>
                  <span class="progress-pct num">{{ pct(task) }}%</span>
                </div>
                <div v-if="task.error" class="task-error">{{ task.error }}</div>
              </div>
              <div class="task-meta">
                <div class="status-line">
                  <span class="status-dot" :class="task.status"></span>
                  <span>{{ statusText[task.status] || task.status }}</span>
                </div>
                <div class="task-speed num fixed-metric">{{ formatBytes(task.downloaded_bytes) }} / {{ task.total_bytes ? formatBytes(task.total_bytes) : '未知大小' }}</div>
                <div class="task-speed num fixed-metric">{{ task.status === 'running' ? formatBytes(task.speed_bps) + '/s' + (eta(task) ? ' · 剩余 ' + eta(task) : '') : (task.connections || 1) + ' 连接' }}</div>
              </div>
              <div class="task-actions">
                <button v-if="task.status === 'running' || task.status === 'queued'" class="btn-icon" title="暂停" @click.stop="runCommand('pause_task', task.id)"><svg><use href="#i-pause"/></svg></button>
                <button v-else-if="task.status === 'paused' || task.status === 'failed' || task.status === 'cancelled'" class="btn-icon" title="继续" @click.stop="runCommand('resume_task', task.id)"><svg><use href="#i-play"/></svg></button>
                <button v-if="task.status === 'failed'" class="btn-icon" title="重试" @click.stop="runCommand('retry_task', task.id)"><svg><use href="#i-refresh"/></svg></button>
                <button v-if="task.status === 'completed'" class="btn-icon" title="打开文件" @click.stop="invoke('open_file', { path: task.save_path })"><svg><use href="#i-open"/></svg></button>
                <button class="btn-icon" title="详细信息" @click.stop="detailTask = task"><svg><use href="#i-layers"/></svg></button>
                <button class="btn-icon danger" title="移除任务" @click.stop="runCommand('remove_task', task.id, { delete_file: false })"><svg><use href="#i-trash"/></svg></button>
              </div>
            </div>
          </div>
        </template>

        <template v-else>
          <div class="settings-layout">
            <aside class="settings-menu">
              <div class="settings-menu-title">偏好设置</div>
              <button v-for="item in settingsMenu" :key="item.key" class="settings-menu-item"
                :class="{ active: settingsTab === item.key }" @click="settingsTab = item.key">
                <svg><use :href="'#i-' + item.icon"/></svg>
                <span class="settings-menu-text">
                  <span class="settings-menu-label">{{ item.label }}</span>
                  <span class="settings-menu-desc">{{ item.desc }}</span>
                </span>
                <i v-if="item.key === 'update' && updateCheck?.update" class="menu-dot" title="发现新版本"></i>
                <i v-else-if="item.key === 'browser' && !browserInstalled" class="menu-tag">待安装</i>
              </button>
            </aside>

            <div class="settings-panels">
              <div v-if="settingsTab === 'download'" class="settings-card">
                <div class="card-title"><svg><use href="#i-folder"/></svg> 下载目录与并发</div>
                <div class="setting-row">
                  <div class="setting-info"><div class="setting-name">默认保存目录</div><div class="setting-desc">点击「浏览」通过系统对话框选择，所有新任务将保存至此</div></div>
                </div>
                <div class="dir-picker">
                  <div class="dir-value" :title="newDir">
                    <svg><use href="#i-folder"/></svg>
                    <span>{{ newDir || '尚未选择目录' }}</span>
                  </div>
                  <button class="btn btn-secondary btn-sm" @click="chooseDownloadDir"><svg><use href="#i-folder"/></svg> 浏览…</button>
                  <button class="btn-icon" title="打开目录" :disabled="!newDir" @click="invoke('open_file', { path: newDir })"><svg><use href="#i-open"/></svg></button>
                </div>
                <div class="setting-row" style="margin-top: 12px">
                  <div class="setting-info"><div class="setting-name">同时下载任务数</div><div class="setting-desc">超出数量的任务自动排队</div></div>
                  <div class="setting-control stepper">
                    <button @click="saveSettings({ max_concurrent_tasks: Math.max(1, settings.max_concurrent_tasks - 1) })">−</button>
                    <span class="num">{{ settings.max_concurrent_tasks }}</span>
                    <button @click="saveSettings({ max_concurrent_tasks: Math.min(16, settings.max_concurrent_tasks + 1) })">+</button>
                  </div>
                </div>
                <div class="setting-row">
                  <div class="setting-info"><div class="setting-name">单任务最大连接数</div><div class="setting-desc">HTTP/HTTPS 支持多分片并发与断点续传</div></div>
                  <div class="setting-control stepper">
                    <button @click="saveSettings({ max_connections_per_task: Math.max(1, settings.max_connections_per_task - 1) })">−</button>
                    <span class="num">{{ settings.max_connections_per_task }}</span>
                    <button @click="saveSettings({ max_connections_per_task: Math.min(32, settings.max_connections_per_task + 1) })">+</button>
                  </div>
                </div>
                <div class="setting-row">
                  <div class="setting-info"><div class="setting-name">全局限速</div><div class="setting-desc">0 表示不限速，令牌桶精确控制</div></div>
                  <div class="setting-control">
                    <input class="input num" style="width: 88px" type="number" min="0" :value="Math.round(settings.speed_limit_bps / 1048576)" @change="saveSettings({ speed_limit_bps: Number($event.target.value) * 1048576 })" />
                    <span style="font-size: 11.5px; color: var(--text-muted)">MB/s</span>
                  </div>
                </div>
              </div>

              <div v-else-if="settingsTab === 'browser'" class="settings-card">
                <div class="card-title">
                  <svg><use href="#i-puzzle"/></svg> 浏览器插件集成
                  <span class="status-pill" :class="browserInstalled ? 'ok' : 'pending'">{{ browserInstalled ? '扩展已安装' : '扩展未安装' }}</span>
                </div>
                <div class="setting-row">
                  <div class="setting-info"><div class="setting-name">自动捕获浏览器下载</div><div class="setting-desc">由扩展通过 Native Messaging 提交至本引擎</div></div>
                  <div class="setting-control">
                    <div class="switch" :class="{ on: settings.auto_capture_browser }" @click="saveSettings({ auto_capture_browser: !settings.auto_capture_browser })"></div>
                  </div>
                </div>
                <p class="hint">扩展已随安装包内置，无需单独下载。点击「安装浏览器集成」将自动注册 Native Messaging Host、复制扩展到稳定目录并打开扩展管理页；开启「开发者模式」后点击「加载已解压的扩展程序」，粘贴已复制的目录即可（Chrome 出于安全策略不允许第三方桌面程序静默加载未打包扩展）。</p>
                <div class="update-actions">
                  <button class="btn btn-primary btn-sm" @click="installBrowser"><svg><use href="#i-bolt"/></svg> 安装浏览器集成</button>
                  <button class="btn btn-secondary btn-sm" @click="openBrowserExtensions"><svg><use href="#i-open"/></svg> 打开扩展管理页</button>
                </div>
                <div v-if="browserReport" class="browser-setup">
                  <div class="setting-name" style="margin-bottom: 8px">扩展目录与已注册浏览器</div>
                  <div class="path-row">
                    <code class="code-chip path-value" :title="browserReport.extension_dir">{{ browserReport.extension_dir }}</code>
                    <button class="btn-icon" title="复制扩展目录" @click="copyText(browserReport.extension_dir)"><svg><use href="#i-copy"/></svg></button>
                    <button class="btn-icon" title="打开扩展目录" @click="invoke('open_file', { path: browserReport.extension_dir })"><svg><use href="#i-open"/></svg></button>
                  </div>
                  <div class="browser-list">
                    <span v-for="b in browserReport.installed_browsers" :key="b" class="browser-chip">{{ b }}</span>
                  </div>
                  <div class="hint">Native Host：<code class="code-chip">{{ browserReport.native_host_path }}</code><br/>Chrome 扩展 ID：<code class="code-chip">{{ browserReport.chromium_extension_id }}</code><br/>Firefox 扩展 ID：<code class="code-chip">{{ browserReport.firefox_extension_id }}</code></div>
                </div>
              </div>

              <div v-else-if="settingsTab === 'protocols'" class="settings-card">
                <div class="card-title"><svg><use href="#i-bolt"/></svg> 协议支持</div>
                <div class="browser-list">
                  <span class="browser-chip">HTTP / HTTPS · 多分片</span>
                  <span class="browser-chip">FTP / FTPS · 断点续传</span>
                  <span class="browser-chip">SFTP · 密钥/密码</span>
                  <span class="browser-chip">WS / WSS · 流式落盘</span>
                  <span class="browser-chip">Magnet · 扩展接口</span>
                </div>
                <p class="hint">所有协议共用统一的限速、暂停/恢复、SQLite 持久化与 SHA-256 / SHA-512 / MD5 校验管线。</p>
              </div>

              <div v-else-if="settingsTab === 'update'" class="settings-card">
                <div class="card-title"><svg><use href="#i-download"/></svg> 软件自动更新</div>
                <div class="detail-grid">
                  <div class="detail-item"><span class="detail-key">当前版本</span><span class="detail-val">Aether v{{ appInfo?.version || '0.1.0' }}</span></div>
                  <div class="detail-item"><span class="detail-key">更新来源</span><span class="detail-val">github.com/scpuny/Aether Releases</span></div>
                  <div class="detail-item"><span class="detail-key">检查时间</span><span class="detail-val">{{ updateCheck?.checked_at ? updateCheck.checked_at.slice(0, 19).replace('T', ' ') : '尚未检查' }}</span></div>
                  <div class="detail-item"><span class="detail-key">状态</span><span class="detail-val">{{ updateProgress ? progressLabel : (updateCheck?.update ? '发现新版本 v' + updateCheck.update.version : '已是最新版本') }}</span></div>
                </div>
                <div v-if="updateCheck?.warning" class="update-warning">{{ updateCheck.warning }}</div>
                <div v-if="updateCheck?.update && !updateProgress" class="update-notes">{{ (updateCheck.update.notes || '').slice(0, 420) || '版本更新已就绪，点击下方按钮安装。' }}</div>
                <div v-if="updateProgress" class="update-progress">
                  <div class="update-progress-bar"><div class="update-progress-fill" :style="{ width: (updateProgress.percent || 0) + '%' }"></div></div>
                  <div class="update-progress-meta num"><span>{{ progressStageText }}</span><span class="fixed-metric">{{ formatBytes(updateProgress.downloaded) }} / {{ updateProgress.total ? formatBytes(updateProgress.total) : '未知大小' }}</span></div>
                </div>
                <div class="update-actions">
                  <button class="btn btn-secondary btn-sm" :disabled="updateBusy" @click="refreshUpdate">检查更新</button>
                  <button v-if="updateCheck?.update" class="btn btn-primary btn-sm" :disabled="updateBusy" @click="startUpdate">下载并安装 v{{ updateCheck.update.version }}</button>
                </div>
              </div>

              <div v-else class="settings-card">
                <div class="card-title"><svg><use href="#i-settings"/></svg> 关于与运行环境</div>
                <div class="detail-grid">
                  <div class="detail-item"><span class="detail-key">版本</span><span class="detail-val">Aether v{{ appInfo?.version || '0.1.0' }}</span></div>
                  <div class="detail-item"><span class="detail-key">平台</span><span class="detail-val">{{ appInfo?.os }} / {{ appInfo?.arch }}</span></div>
                  <div class="detail-item"><span class="detail-key">数据目录</span><span class="detail-val code-chip">{{ appInfo?.data_dir }}</span></div>
                  <div class="detail-item"><span class="detail-key">本地 IPC</span><span class="detail-val">127.0.0.1:{{ appInfo?.ipc?.port }} · Token 鉴权</span></div>
                </div>
              </div>
            </div>
          </div>
        </template>
      </div>
    </main>
    </div>
  </div>

  <!-- New task modal -->
  <div v-if="showNewModal" class="modal-backdrop" @click.self="showNewModal = false">
    <div class="modal">
      <div class="modal-header">
        <div class="modal-title">新建下载任务</div>
        <button class="btn-icon" @click="showNewModal = false"><svg><use href="#i-close"/></svg></button>
      </div>
      <div class="modal-body">
        <div class="form-field">
          <label class="form-label">下载链接（支持每行一个批量创建）</label>
          <textarea v-model="newUrls" class="textarea" placeholder="https://example.com/file.zip&#10;ftp://ftp.example.org/pub/data.tar&#10;sftp://user@host:22/path/to/file"></textarea>
          <div class="hint">支持 HTTP / HTTPS / FTP / FTPS / SFTP / WS / WSS · 当前识别：<span class="protocol-preview">{{ detectedProtocol }}</span>
            <button class="btn btn-secondary btn-sm" style="margin-left: 8px" @click="probeFirstUrl">探测首条链接</button>
          </div>
          <div v-if="probeInfo" class="hint">探测结果：{{ probeInfo.filename }} · {{ probeInfo.total_bytes ? formatBytes(probeInfo.total_bytes) : '未知大小' }} · {{ probeInfo.supports_range ? '支持断点续传' : '不支持分片' }}</div>
        </div>
        <div class="field-row">
          <div class="form-field">
            <label class="form-label">自定义文件名（可选）</label>
            <input v-model="newFilename" class="input" placeholder="留空则自动识别" />
          </div>
          <div class="form-field">
            <label class="form-label">并发连接数</label>
            <input v-model.number="newConnections" class="input num" type="number" min="1" max="32" />
          </div>
        </div>
        <div class="form-field">
          <label class="form-label">Referer（可选，用于防盗链资源）</label>
          <input v-model="newReferer" class="input" placeholder="例如 https://example.com/page" />
        </div>
        <div class="field-row">
          <div class="form-field">
            <label class="form-label">校验算法（可选）</label>
            <select v-model="checksumAlgo" class="select">
              <option value="">不校验</option>
              <option value="sha256">SHA-256</option>
              <option value="sha512">SHA-512</option>
              <option value="md5">MD5</option>
            </select>
          </div>
          <div class="form-field">
            <label class="form-label">期望哈希值</label>
            <input v-model="checksumValue" class="input" placeholder="十六进制哈希" :disabled="!checksumAlgo" />
          </div>
        </div>
        <div class="form-field" style="margin-bottom: 0">
          <label class="checkbox-row">
            <input type="checkbox" :checked="settings.auto_capture_browser" @change="saveSettings({ auto_capture_browser: $event.target.checked })" />
            <span>允许浏览器插件自动捕获下载</span>
          </label>
        </div>
      </div>
      <div class="modal-footer">
        <button class="btn btn-secondary" @click="showNewModal = false">取消</button>
        <button class="btn btn-primary" :disabled="submitting" @click="submitNewTask">
          <svg><use href="#i-plus"/></svg> {{ submitting ? '创建中…' : '开始下载' }}
        </button>
      </div>
    </div>
  </div>

  <!-- Detail drawer -->
  <div v-if="detailTask" class="drawer-backdrop" @click.self="detailTask = null">
    <div class="drawer">
      <div class="modal-header">
        <div class="modal-title">任务详情</div>
        <button class="btn-icon" @click="detailTask = null"><svg><use href="#i-close"/></svg></button>
      </div>
      <div class="modal-body">
        <div class="task-title-line" style="margin-bottom: 14px">
          <div class="task-icon" :class="detailTask.protocol">{{ detailTask.protocol.toUpperCase().slice(0, 4) }}</div>
          <div class="task-name" style="font-size: 15px">{{ detailTask.filename }}</div>
        </div>
        <div class="detail-grid">
          <div class="detail-item"><span class="detail-key">状态</span><span class="detail-val">{{ statusText[detailTask.status] }} · <span class="fixed-metric detail-pct">{{ pct(detailTask) }}%</span></span></div>
          <div class="detail-item"><span class="detail-key">原始链接</span><span class="detail-val">{{ maskUrl(detailTask.url) }} <button class="btn-icon" @click="copyText(maskUrl(detailTask.url))"><svg><use href="#i-copy"/></svg></button></span></div>
          <div class="detail-item"><span class="detail-key">保存路径</span><span class="detail-val code-chip">{{ detailTask.save_path }}</span></div>
          <div class="detail-item"><span class="detail-key">已下载 / 总大小</span><span class="detail-val num fixed-metric">{{ formatBytes(detailTask.downloaded_bytes) }} / {{ detailTask.total_bytes ? formatBytes(detailTask.total_bytes) : '未知' }}</span></div>
          <div class="detail-item"><span class="detail-key">实时速度</span><span class="detail-val num fixed-metric">{{ formatBytes(detailTask.speed_bps) }}/s</span></div>
          <div class="detail-item"><span class="detail-key">连接数 / 重试次数</span><span class="detail-val num">{{ detailTask.connections }} / {{ detailTask.retries }}</span></div>
          <div class="detail-item"><span class="detail-key">来源</span><span class="detail-val">{{ detailTask.source || '手动添加' }}</span></div>
          <div v-if="detailTask.checksum" class="detail-item"><span class="detail-key">校验</span><span class="detail-val">{{ detailTask.checksum.algo }} : {{ detailTask.checksum.expected }}</span></div>
          <div v-if="detailTask.error" class="detail-item"><span class="detail-key">错误信息</span><span class="detail-val" style="color: var(--danger)">{{ detailTask.error }}</span></div>
          <div class="detail-item"><span class="detail-key">创建时间</span><span class="detail-val">{{ new Date(detailTask.created_at).toLocaleString() }}</span></div>
          <div v-if="detailTask.completed_at" class="detail-item"><span class="detail-key">完成时间</span><span class="detail-val">{{ new Date(detailTask.completed_at).toLocaleString() }}</span></div>
        </div>
      </div>
      <div class="modal-footer">
        <button class="btn btn-secondary" @click="invoke('show_in_folder', { path: detailTask.save_path })"><svg><use href="#i-folder"/></svg> 打开所在目录</button>
        <button v-if="detailTask.status === 'completed'" class="btn btn-primary" @click="invoke('open_file', { path: detailTask.save_path })"><svg><use href="#i-open"/></svg> 打开文件</button>
      </div>
    </div>
  </div>

  <div class="toast-stack">
    <div v-for="t in toasts" :key="t.id" class="toast" :class="t.type">{{ t.message }}</div>
  </div>
</template>
