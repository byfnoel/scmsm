export type OperatingMode = "simulation" | "hardware";

export interface User {
  email: string;
  role: string;
}

export interface EnvironmentPoint {
  temperature_c: number;
  humidity_percent: number;
  recorded_at: string;
}

export interface Overview {
  active_devices: number;
  motion_events_today: number;
  active_alerts: number;
  latest_environment: EnvironmentPoint | null;
}

export interface Device {
  device_id: string;
  mode: OperatingMode;
  connected: boolean;
  sensors: string;
  last_seen: string;
  motion_count: number;
  last_motion: string | null;
}

export interface MotionEvent {
  detected: boolean;
  event_count: number;
  mode: OperatingMode;
  recorded_at: string;
}

export interface RecentEvent {
  id: number;
  device_id: string;
  event_type: string;
  mode: OperatingMode;
  payload: string;
  occurred_at: string;
}

export interface Alert {
  id: number;
  device_id: string;
  kind: string;
  severity: "warning" | "critical";
  message: string;
  active: boolean;
  created_at: string;
  resolved_at: string | null;
}

export interface AlertConfig {
  temperature_warning_c: number;
  temperature_critical_c: number;
  humidity_warning_percent: number;
  humidity_critical_percent: number;
  unexpected_motion_enabled: boolean;
  telemetry_timeout_seconds: number;
}

export async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, {
    ...init,
    credentials: "same-origin",
    headers: {
      ...(init?.body ? { "Content-Type": "application/json" } : {}),
      ...init?.headers,
    },
  });

  if (!response.ok) {
    const message = await response.text();
    throw new Error(
      response.status === 401
        ? "Unauthorized"
        : message || `Request failed (${response.status})`,
    );
  }

  if (response.status === 204) {
    return undefined as T;
  }

  return response.json() as Promise<T>;
}
