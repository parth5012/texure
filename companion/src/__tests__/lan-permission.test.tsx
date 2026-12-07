import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { render, screen, act } from '@testing-library/react';
import { StatusDashboard } from '../components/StatusDashboard';
import { CompanionProvider } from '../context/CompanionContext';
import { mockBackend } from '../lib/mock-backend';

describe('StatusDashboard LAN Permission Denied Banner', () => {
  beforeEach(() => {
    mockBackend.reset();
  });

  afterEach(() => {
    vi.restoreAllMocks();
    mockBackend.stopMockTicker();
  });

  it('does not show LAN permission banner by default', async () => {
    await act(async () => {
      render(
        <CompanionProvider>
          <StatusDashboard />
        </CompanionProvider>
      );
    });

    expect(
      screen.queryByTestId('lan-permission-denied-banner')
    ).not.toBeInTheDocument();
  });

  it('surfaces LAN_PERMISSION_DENIED and permission hint when lan_permission_denied is true', async () => {
    await act(async () => {
      render(
        <CompanionProvider>
          <StatusDashboard />
        </CompanionProvider>
      );
    });

    await act(async () => {
      (mockBackend as unknown as { emit: (e: string, p: unknown) => void }).emit(
        'device_state_changed',
        {
          shizukuStatus: 'AUTHORIZED',
          tunnelState: 'CONNECTED',
          appStatus: 'FOREGROUND',
          vitals: { batteryPercent: 90, screenOn: true, networkType: 'WIFI', latencyMs: 12 },
          pairing: null,
          paired: true,
          battery_warning: false,
          lan_permission_denied: true,
          lan_permission_hint:
            'grant ACCESS_LOCAL_NETWORK (Android 17+) or NEARBY_WIFI_DEVICES (Android 13-16) in Settings, or use companion tunnel',
        }
      );
    });

    const banner = await screen.findByTestId('lan-permission-denied-banner');
    expect(banner).toHaveAttribute('role', 'alert');
    expect(banner).toHaveTextContent(/LAN_PERMISSION_DENIED/);
    expect(banner).toHaveTextContent(/ACCESS_LOCAL_NETWORK/);
    expect(banner).toHaveTextContent(/NEARBY_WIFI_DEVICES/);
  });
});
