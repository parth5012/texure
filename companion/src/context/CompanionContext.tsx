import React, { createContext, useContext, useEffect, useState, useCallback, useRef } from 'react';
import { DeviceState, LogEntry, PairingConfig, LogLevel } from '../types';
import { invokeCommand, listenEvent, isTauri } from '../lib/tauri-bridge';
import { mockBackend } from '../lib/mock-backend';

interface CompanionContextType {
  state: DeviceState;
  logs: LogEntry[];
  isBrowserMock: boolean;
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  refreshState: () => Promise<void>;
  pairDevice: (config: PairingConfig) => Promise<boolean>;
  wakeScreen: () => Promise<void>;
  dismissKeyguard: () => Promise<void>;
  coldStartApp: (pkg?: string) => Promise<void>;
  forceStopApp: (pkg?: string) => Promise<void>;
  reconnectTunnel: () => Promise<void>;
  clearLogs: () => Promise<void>;
  exportLogs: () => Promise<string>;
  updateMockState: (patch: Partial<DeviceState>) => void;
  addLog: (level: LogLevel, message: string, source?: string) => void;
  batteryWarningActive: boolean;
  batteryWarningDismissed: boolean;
  dismissBatteryWarning: () => void;
}

const isBatteryWarningActive = (s: Pick<DeviceState, 'appStatus' | 'batteryWarning'>): boolean =>
  s.appStatus === 'STOPPED' || s.batteryWarning === true;

type RawDeviceState = DeviceState & {
  battery_warning?: boolean;
  battery_warning_reason?: string;
  lan_permission_denied?: boolean;
  lan_permission_hint?: string;
};

const normalizeState = (s: RawDeviceState): DeviceState => ({
  ...s,
  vitals: {
    batteryPercent: s?.vitals?.batteryPercent ?? 100,
    screenOn: s?.vitals?.screenOn ?? true,
    networkType: s?.vitals?.networkType ?? 'WIFI',
    latencyMs: s?.vitals?.latencyMs ?? 0,
  },
  batteryWarning: s?.batteryWarning ?? s?.battery_warning ?? false,
  batteryWarningReason: s?.batteryWarningReason ?? s?.battery_warning_reason,
  lanPermissionDenied: s?.lanPermissionDenied ?? s?.lan_permission_denied ?? false,
  lanPermissionHint: s?.lanPermissionHint ?? s?.lan_permission_hint,
});

const defaultState: DeviceState = {
  shizukuStatus: 'AUTHORIZED',
  tunnelState: 'CONNECTED',
  appStatus: 'FOREGROUND',
  vitals: {
    batteryPercent: 88,
    screenOn: true,
    networkType: 'WIFI',
    latencyMs: 14,
  },
  pairing: null,
  paired: false,
  batteryWarning: false,
  lanPermissionDenied: false,
};

const CompanionContext = createContext<CompanionContextType | null>(null);

export const CompanionProvider: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const [state, setState] = useState<DeviceState>(defaultState);
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [batteryWarningDismissed, setBatteryWarningDismissed] = useState<boolean>(false);
  const stateGenerationRef = useRef(0);
  const mountedRef = useRef(true);
  const isBrowserMock = !isTauri();

  const batteryWarningActive = isBatteryWarningActive(state);

  const applyDeviceState = useCallback((raw: RawDeviceState) => {
    const normalized = normalizeState(raw);
    if (!isBatteryWarningActive(normalized)) {
      setBatteryWarningDismissed(false);
    }
    setState(normalized);
  }, []);

  const dismissBatteryWarning = useCallback(() => {
    setBatteryWarningDismissed(true);
  }, []);

  const refreshState = useCallback(async () => {
    const reqGen = ++stateGenerationRef.current;
    try {
      const devState = await invokeCommand<RawDeviceState>('get_device_state');
      if (!mountedRef.current || reqGen !== stateGenerationRef.current) {
        return;
      }
      applyDeviceState(devState);
    } catch (err) {
      if (mountedRef.current) {
        console.error('Failed to get device state:', err);
      }
    }
  }, [applyDeviceState]);

  const refreshLogs = useCallback(async () => {
    try {
      const logEntries = await invokeCommand<LogEntry[]>('get_logs');
      setLogs(logEntries);
    } catch (err) {
      console.error('Failed to get logs:', err);
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    refreshState();
    refreshLogs();

    const unlistenState = listenEvent<RawDeviceState>('device_state_changed', (updatedState) => {
      stateGenerationRef.current += 1;
      applyDeviceState(updatedState);
    });

    const unlistenTunnelState = isTauri()
      ? listenEvent('tunnel_state_changed', () => {
          refreshState();
        })
      : () => {};

    const pollId = isTauri() ? setInterval(refreshState, 5000) : null;

    const unlistenLog = listenEvent<LogEntry>('tauri://event/log', (entry) => {
      setLogs((prev) => [...prev.slice(-499), entry]);
    });

    const unlistenClear = listenEvent('logs_cleared', () => {
      setLogs([]);
    });

    return () => {
      mountedRef.current = false;
      unlistenState();
      unlistenTunnelState();
      if (pollId !== null) clearInterval(pollId);
      unlistenLog();
      unlistenClear();
    };
  }, [refreshState, refreshLogs, applyDeviceState]);

  const pairDevice = useCallback(async (config: PairingConfig) => {
    try {
      await invokeCommand('pair_device', { config });
      await refreshState();
      return true;
    } catch (err) {
      console.error('Pairing failed:', err);
      return false;
    }
  }, [refreshState]);

  const wakeScreen = useCallback(async () => {
    await invokeCommand('wake_screen');
    await refreshState();
  }, [refreshState]);

  const dismissKeyguard = useCallback(async () => {
    await invokeCommand('dismiss_keyguard');
    await refreshState();
  }, [refreshState]);

  const coldStartApp = useCallback(async (pkg = 'com.example.target') => {
    await invokeCommand('cold_start_app', { package: pkg });
    await refreshState();
  }, [refreshState]);

  const forceStopApp = useCallback(async (pkg = 'com.example.target') => {
    await invokeCommand('force_stop_app', { package: pkg });
    await refreshState();
  }, [refreshState]);

  const reconnectTunnel = useCallback(async () => {
    await invokeCommand('reconnect_tunnel');
    await refreshState();
  }, [refreshState]);

  const clearLogs = useCallback(async () => {
    await invokeCommand('clear_logs');
    setLogs([]);
  }, []);

  const exportLogs = useCallback(async () => {
    return await invokeCommand<string>('export_logs');
  }, []);

  const updateMockState = useCallback((patch: Partial<DeviceState>) => {
    mockBackend.invoke('set_mock_state', { patch });
  }, []);

  const addLog = useCallback((level: LogLevel, message: string, source?: string) => {
    mockBackend.addLog(level, message, source);
  }, []);

  const contextValue = React.useMemo<CompanionContextType>(
    () => ({
      state,
      logs,
      isBrowserMock,
      invoke: invokeCommand,
      refreshState,
      pairDevice,
      wakeScreen,
      dismissKeyguard,
      coldStartApp,
      forceStopApp,
      reconnectTunnel,
      clearLogs,
      exportLogs,
      updateMockState,
      addLog,
      batteryWarningActive,
      batteryWarningDismissed,
      dismissBatteryWarning,
    }),
    [
      state,
      logs,
      isBrowserMock,
      refreshState,
      pairDevice,
      wakeScreen,
      dismissKeyguard,
      coldStartApp,
      forceStopApp,
      reconnectTunnel,
      clearLogs,
      exportLogs,
      updateMockState,
      addLog,
      batteryWarningActive,
      batteryWarningDismissed,
      dismissBatteryWarning,
    ]
  );

  return (
    <CompanionContext.Provider value={contextValue}>
      {children}
    </CompanionContext.Provider>
  );
};

export const useCompanion = () => {
  const context = useContext(CompanionContext);
  if (!context) {
    throw new Error('useCompanion must be used within a CompanionProvider');
  }
  return context;
};
