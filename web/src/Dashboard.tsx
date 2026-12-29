import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from 'react'
import { api, type Alert, type AlertConfig, type Device, type EnvironmentPoint, type MotionEvent, type Overview, type RecentEvent } from './api'
import './Dashboard.css'

const EnvironmentCharts = lazy(() => import('./EnvironmentCharts'))

type DashboardProps = {
  email: string
  onLogout: () => void
}

type DashboardData = {
  overview: Overview | null
  devices: Device[]
  history: EnvironmentPoint[]
  motion: MotionEvent[]
  events: RecentEvent[]
  alerts: Alert[]
}

type Sensors = {
  pir?: boolean
  dht11?: boolean
  simulation_running?: boolean
}

const emptyData: DashboardData = {
  overview: null,
  devices: [],
  history: [],
  motion: [],
  events: [],
  alerts: [],
}

const formatTime = (value: string | null | undefined) => {
  if (!value) return 'No readings yet'
  return new Date(value).toLocaleString()
}

function parseSensors(value: string): Sensors {
  try {
    return JSON.parse(value) as Sensors
  } catch {
    return {}
  }
}

function eventSummary(event: RecentEvent) {
  try {
    const payload = JSON.parse(event.payload) as {
      detected?: boolean
      temperature_c?: number | null
      humidity_percent?: number | null
      connected?: boolean
    }
    if (event.event_type === 'motion') {
      return payload.detected ? 'PIR detected movement' : 'Movement stopped'
    }
    if (event.event_type === 'environment') {
      if (payload.temperature_c == null || payload.humidity_percent == null) {
        return 'DHT11 reading unavailable'
      }
      return `${payload.temperature_c.toFixed(1)} °C · ${payload.humidity_percent.toFixed(1)}% RH`
    }
    if (event.event_type === 'status') {
      return payload.connected ? 'Device is online' : 'Device disconnected'
    }
    return event.event_type
  } catch {
    return 'Telemetry received'
  }
}

function Dashboard({ email, onLogout }: DashboardProps) {
  const [data, setData] = useState<DashboardData>(emptyData)
  const [config, setConfig] = useState<AlertConfig | null>(null)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(true)
  const [savingConfig, setSavingConfig] = useState(false)
  const [simulationRunning, setSimulationRunning] = useState(true)
  const [anomalyRate, setAnomalyRate] = useState(0.03)
  const [notice, setNotice] = useState('')

  const refresh = useCallback(async () => {
    const [overview, devices, history, motion, events, alerts, alertConfig] =
      await Promise.all([
        api<Overview>('/api/overview'),
        api<Device[]>('/api/devices'),
        api<EnvironmentPoint[]>('/api/environment/history?hours=24'),
        api<MotionEvent[]>('/api/motion'),
        api<RecentEvent[]>('/api/events'),
        api<Alert[]>('/api/alerts?active=true'),
        api<AlertConfig>('/api/alerts/config'),
      ])
    setData({ overview, devices, history, motion, events, alerts })
    setConfig((current) => current ?? alertConfig)
    if (devices[0]?.mode === 'simulation') {
      const currentSensors = parseSensors(devices[0].sensors)
      setSimulationRunning(currentSensors.simulation_running ?? true)
    }
    setError('')
    setLoading(false)
  }, [])

  useEffect(() => {
    let active = true
    const reload = () => {
      void refresh().catch((cause: Error) => {
        if (active) {
          setError(cause.message)
          setLoading(false)
        }
      })
    }
    reload()

    const socketProtocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
    const socket = new WebSocket(`${socketProtocol}//${window.location.host}/api/ws`)
    socket.onmessage = reload
    socket.onerror = () => socket.close()
    const fallbackRefresh = window.setInterval(reload, 10_000)

    return () => {
      active = false
      window.clearInterval(fallbackRefresh)
      socket.close()
    }
  }, [refresh])

  const device = data.devices[0]
  const sensors = device ? parseSensors(device.sensors) : {}
  const latestEnvironment = data.overview?.latest_environment
  const latestMotion = data.motion[0]
  const lastDetectedMotion = data.motion.find((event) => event.detected)
  const chartData = useMemo(
    () =>
      [...data.history]
        .reverse()
        .map((point) => ({
          ...point,
          time: new Date(point.recorded_at).toLocaleTimeString([], {
            hour: '2-digit',
            minute: '2-digit',
          }),
        })),
    [data.history],
  )

  const sendSimulationCommand = async (running: boolean) => {
    if (!device) return
    setNotice('')
    try {
      await api<void>('/api/simulation', {
        method: 'POST',
        body: JSON.stringify({
          device_id: device.device_id,
          running,
          anomaly_rate: anomalyRate,
        }),
      })
      setSimulationRunning(running)
      setNotice(running ? 'Test feed resumed.' : 'Test feed paused.')
    } catch (cause) {
      setNotice(`Test control failed: ${(cause as Error).message}`)
    }
  }

  const changeMode = async (mode: 'simulation' | 'hardware') => {
    if (!device) return
    setNotice('')
    try {
      await api<void>('/api/device/mode', {
        method: 'POST',
        body: JSON.stringify({ device_id: device.device_id, mode }),
      })
      setNotice(`Requested ${mode === 'simulation' ? 'test' : 'real hardware'} mode.`)
    } catch (cause) {
      setNotice(`Mode change failed: ${(cause as Error).message}`)
    }
  }

  const saveConfig = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!config) return
    setSavingConfig(true)
    setNotice('')
    try {
      const saved = await api<AlertConfig>('/api/alerts/config', {
        method: 'POST',
        body: JSON.stringify(config),
      })
      setConfig(saved)
      setNotice('Alert thresholds saved.')
      await refresh()
    } catch (cause) {
      setNotice(`Could not save alert thresholds: ${(cause as Error).message}`)
    } finally {
      setSavingConfig(false)
    }
  }

  const resolveAlert = async (id: number) => {
    try {
      await api<void>(`/api/alerts/${id}/resolve`, { method: 'POST' })
      await refresh()
    } catch (cause) {
      setNotice(`Could not resolve alert: ${(cause as Error).message}`)
    }
  }

  const updateConfig = <K extends keyof AlertConfig>(key: K, value: AlertConfig[K]) => {
    setConfig((current) => current && { ...current, [key]: value })
  }

  return (
    <main className="dashboard">
      <aside className="sidebar">
        <div className="dashboard-brand">
          <span className="brand-icon">S</span>
          SCMSM
        </div>

        <div className="sidebar-section">
          <span className="sidebar-label">MONITORING</span>
          <a className="sidebar-link active" href="#overview">Overview</a>
          <a className="sidebar-link" href="#devices">Devices</a>
          <a className="sidebar-link" href="#events">Events & alerts</a>
        </div>

        <div className="sidebar-bottom">
          <span className="sidebar-label">ACCOUNT</span>
          <div className="admin-profile">
            <div className="avatar">A</div>
            <div>
              <strong>Administrator</strong>
              <small>{email}</small>
            </div>
          </div>
          <button className="sidebar-link logout" onClick={onLogout}>Sign out</button>
        </div>
      </aside>

      <section className="dashboard-content" id="overview">
        <header className="dashboard-header">
          <div>
            <span className="eyebrow">SCMSM PLATFORM</span>
            <h1>Overview</h1>
            <p>Monitor goods and connected IoT devices.</p>
          </div>
          <div className="header-status">
            <span className={`system-status ${device?.connected ? 'online' : 'offline'}`}>
              <span className="status-dot" />
              {device?.connected ? 'Device connected' : 'Waiting for telemetry'}
            </span>
            <span className={`mode-label ${device?.mode === 'hardware' ? 'real' : ''}`}>
              {device?.mode === 'hardware' ? 'REAL HARDWARE' : 'TEST MODE'}
            </span>
          </div>
        </header>

        {error && <div className="dashboard-error" role="alert">Dashboard data unavailable: {error}</div>}
        {notice && <div className="dashboard-notice" role="status">{notice}</div>}

        <div className="stats-grid">
          <div className="stat-card">
            <span>Active IoT devices</span>
            <strong>{data.overview?.active_devices ?? '—'}</strong>
            <small>{device?.device_id ?? 'No device reporting'}</small>
          </div>
          <div className="stat-card">
            <span>Motion events today</span>
            <strong>{data.overview?.motion_events_today ?? '—'}</strong>
            <small>{device?.motion_count ?? 0} total device events</small>
          </div>
          <div className="stat-card">
            <span>Active alerts</span>
            <strong>{data.overview?.active_alerts ?? '—'}</strong>
            <small>Warning and critical alerts</small>
          </div>
        </div>

        <div className="monitoring-grid environment-grid">
          <section className="panel environment-panel">
            <div className="panel-heading">
              <div>
                <h2>Environmental monitoring</h2>
                <p>DHT11 temperature and relative humidity</p>
              </div>
              <span className="panel-tag">DHT11</span>
            </div>
            <div className="environment-current">
              <div>
                <span>Temperature</span>
                <strong>{latestEnvironment ? `${latestEnvironment.temperature_c.toFixed(1)} °C` : '—'}</strong>
              </div>
              <div>
                <span>Humidity</span>
                <strong>{latestEnvironment ? `${latestEnvironment.humidity_percent.toFixed(1)}%` : '—'}</strong>
              </div>
            </div>
            <Suspense fallback={<div className="chart-empty">Loading charts…</div>}>
              <EnvironmentCharts data={chartData} loading={loading} />
            </Suspense>
            <div className="chart-legend">
              <span><i className="legend-temperature" />Temperature °C</span>
              <span><i className="legend-humidity" />Humidity % RH</span>
            </div>
          </section>
        </div>

        <div className="monitoring-grid secondary-grid">
          <section className="panel motion-panel">
            <div className="panel-heading">
              <div>
                <h2>Motion monitoring</h2>
                <p>HC-SR501 PIR sensor</p>
              </div>
              <span className={`motion-state ${latestMotion?.detected ? 'motion-active' : ''}`}>
                {latestMotion?.detected ? 'MOTION DETECTED' : 'NO MOTION'}
              </span>
            </div>
            <div className="motion-summary">
              <div><span>Total events</span><strong>{device?.motion_count ?? 0}</strong></div>
              <div><span>Last detected</span><strong>{formatTime(lastDetectedMotion?.recorded_at ?? device?.last_motion)}</strong></div>
            </div>
            <h3>Recent motion events</h3>
            <div className="compact-list">
              {data.motion.slice(0, 6).map((event, index) => (
                <div className="compact-row" key={`${event.recorded_at}-${index}`}>
                  <span className={`event-indicator ${event.detected ? 'detected' : ''}`} />
                  <span>{event.detected ? 'Movement detected' : 'Movement stopped'}</span>
                  <time>{formatTime(event.recorded_at)}</time>
                </div>
              ))}
              {!data.motion.length && <p className="empty-copy">Waiting for PIR motion events.</p>}
            </div>
          </section>

          <section className="panel" id="events">
            <div className="panel-heading">
              <div>
                <h2>Alerts</h2>
                <p>Threshold and connectivity monitoring</p>
              </div>
              <span className="panel-tag">{data.alerts.length} ACTIVE</span>
            </div>
            <div className="alert-list">
              {data.alerts.map((alert) => (
                <article className={`alert-card ${alert.severity}`} key={alert.id}>
                  <span className="severity-label">{alert.severity}</span>
                  <div>
                    <strong>{alert.message}</strong>
                    <small>{alert.device_id} · {formatTime(alert.created_at)}</small>
                  </div>
                  <button onClick={() => void resolveAlert(alert.id)}>Resolve</button>
                </article>
              ))}
              {!data.alerts.length && <p className="empty-copy">No active alerts.</p>}
            </div>
            <form className="threshold-form" onSubmit={(event) => void saveConfig(event)}>
              <h3>Alert thresholds</h3>
              {config && (
                <div className="threshold-grid">
                  <label>
                    Temp warning °C
                    <input type="number" min="0" max="50" step="0.5" value={config.temperature_warning_c} onChange={(event) => updateConfig('temperature_warning_c', Number(event.target.value))} />
                  </label>
                  <label>
                    Temp critical °C
                    <input type="number" min="0" max="50" step="0.5" value={config.temperature_critical_c} onChange={(event) => updateConfig('temperature_critical_c', Number(event.target.value))} />
                  </label>
                  <label>
                    Humidity warning %
                    <input type="number" min="20" max="90" step="1" value={config.humidity_warning_percent} onChange={(event) => updateConfig('humidity_warning_percent', Number(event.target.value))} />
                  </label>
                  <label>
                    Humidity critical %
                    <input type="number" min="20" max="90" step="1" value={config.humidity_critical_percent} onChange={(event) => updateConfig('humidity_critical_percent', Number(event.target.value))} />
                  </label>
                  <label>
                    Telemetry timeout seconds
                    <input type="number" min="15" max="3600" step="15" value={config.telemetry_timeout_seconds} onChange={(event) => updateConfig('telemetry_timeout_seconds', Number(event.target.value))} />
                  </label>
                </div>
              )}
              {config && (
                <label className="checkbox-label">
                  <input type="checkbox" checked={config.unexpected_motion_enabled} onChange={(event) => updateConfig('unexpected_motion_enabled', event.target.checked)} />
                  Alert on every motion detection
                </label>
              )}
              <button className="small-action" type="submit" disabled={!config || savingConfig}>
                {savingConfig ? 'Saving…' : 'Save thresholds'}
              </button>
            </form>
          </section>
        </div>

        <section className="panel device-panel" id="devices">
          <div className="panel-heading">
            <div>
              <h2>Device monitoring</h2>
              <p>PIR motion and DHT11 temperature/humidity sensors</p>
            </div>
          </div>
          {device ? (
            <div className="device-row">
              <span className={`device-indicator ${device.connected ? 'connected' : ''}`} />
              <strong>{device.device_id}</strong>
              <span className={`device-connection ${device.connected ? 'connected-text' : ''}`}>
                {device.connected ? 'Connected' : 'Offline'}
              </span>
              <span>Last communication: {formatTime(device.last_seen)}</span>
              <span className="sensor-pills">
                <span className={sensors.pir ? 'sensor-online' : ''}>PIR {sensors.pir ? 'available' : 'unavailable'}</span>
                <span className={sensors.dht11 ? 'sensor-online' : ''}>DHT11 {sensors.dht11 ? 'available' : 'unavailable'}</span>
              </span>
              <div className="device-controls">
                <label>
                  Mode
                  <select value={device.mode} onChange={(event) => void changeMode(event.target.value as 'simulation' | 'hardware')}>
                    <option value="simulation">Test mode</option>
                    <option value="hardware">Real hardware</option>
                  </select>
                </label>
                {device.mode === 'simulation' && (
                  <>
                    <label className="anomaly-control">
                      Test abnormal readings: {(anomalyRate * 100).toFixed(0)}%
                      <input type="range" min="0" max="0.25" step="0.01" value={anomalyRate} onChange={(event) => setAnomalyRate(Number(event.target.value))} />
                    </label>
                    <button className="small-action" onClick={() => void sendSimulationCommand(!simulationRunning)}>
                      {simulationRunning ? 'Pause test feed' : 'Resume test feed'}
                    </button>
                  </>
                )}
              </div>
            </div>
          ) : (
            <div className="empty-device">{loading ? 'Loading device status…' : 'No IoT devices have reported yet.'}</div>
          )}
        </section>

        <section className="panel recent-events-panel">
          <div className="panel-heading">
            <div>
              <h2>Recent events</h2>
              <p>Live telemetry and device activity</p>
            </div>
          </div>
          <div className="compact-list">
            {data.events.slice(0, 8).map((event) => (
              <div className="compact-row" key={event.id}>
                <span className="event-type">{event.event_type}</span>
                <span>{eventSummary(event)}</span>
                <small>{event.mode === 'hardware' ? 'REAL' : 'TEST'}</small>
                <time>{formatTime(event.occurred_at)}</time>
              </div>
            ))}
            {!data.events.length && <p className="empty-copy">No telemetry events received yet.</p>}
          </div>
        </section>
      </section>
    </main>
  )
}

export default Dashboard
