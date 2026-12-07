import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { render, screen, fireEvent, waitFor, within, act } from '@testing-library/react';
import { StatusDashboard } from '../components/StatusDashboard';
import { CompanionProvider, useCompanion } from '../context/CompanionContext';
import { mockBackend } from '../lib/mock-backend';
import type { DeviceState } from '../types';

describe('StatusDashboard MIUI Battery Warning Banner', () => {
  beforeEach(() => {
    mockBackend.reset();
  });

  afterEach(() => {
    vi.restoreAllMocks();
    mockBackend.stopMockTicker();
  });

  const renderAndSettle = async () => {
    await act(async () => {
      render(
        <CompanionProvider>
          <StatusDashboard />
        </CompanionProvider>
      );
    });

    expect(screen.getByTestId('app-badge-foreground')).toBeInTheDocument();
  };

  it('does not automatically show the MIUI battery warning banner when appStatus is FOREGROUND', async () => {
    await renderAndSettle();

    expect(
      screen.queryByTestId('miui-battery-warning-banner')
    ).not.toBeInTheDocument();
  });

  it('renders the non-blocking, guidance-only MIUI checklist and runbook link when appStatus transitions to STOPPED', async () => {
    await renderAndSettle();

    await act(async () => {
      await mockBackend.invoke('set_mock_state', {
        patch: { appStatus: 'STOPPED' },
      });
    });

    const banner = await screen.findByTestId('miui-battery-warning-banner');
    expect(screen.getByTestId('app-badge-stopped')).toBeInTheDocument();

    const scoped = within(banner);
    expect(scoped.getByText(/MIUI \/ HyperOS Battery/i)).toBeInTheDocument();
    expect(scoped.getAllByText(/guidance only/i).length).toBeGreaterThan(0);
    expect(scoped.getAllByText(/No restrictions/i).length).toBeGreaterThan(0);
    expect(scoped.getByText(/Autostart ON/i)).toBeInTheDocument();
    expect(scoped.getByText(/lock|pin/i)).toBeInTheDocument();

    const runbookLink = scoped.getByRole('link');
    expect(runbookLink).toHaveAttribute(
      'href',
      expect.stringContaining('runbook-device.md')
    );
    expect(scoped.getByRole('button', { name: /dismiss/i })).toBeInTheDocument();

    // Non-blocking: no modal dialog overlay and dashboard controls remain interactive
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.getByTestId('dashboard-refresh-btn')).toBeEnabled();
    expect(screen.getByRole('button', { name: /Reconnect/i })).toBeEnabled();
  });

  it('dismisses the banner for the current incident and resurfaces after FOREGROUND recovery and a subsequent STOPPED transition', async () => {
    await renderAndSettle();

    await act(async () => {
      await mockBackend.invoke('set_mock_state', {
        patch: { appStatus: 'STOPPED' },
      });
    });

    const banner = await screen.findByTestId('miui-battery-warning-banner');

    fireEvent.click(within(banner).getByRole('button', { name: /dismiss/i }));

    await waitFor(() => {
      expect(
        screen.queryByTestId('miui-battery-warning-banner')
      ).not.toBeInTheDocument();
    });

    await act(async () => {
      await mockBackend.invoke('set_mock_state', {
        patch: { appStatus: 'FOREGROUND' },
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId('app-badge-foreground')).toBeInTheDocument();
    });
    expect(
      screen.queryByTestId('miui-battery-warning-banner')
    ).not.toBeInTheDocument();

    await act(async () => {
      await mockBackend.invoke('set_mock_state', {
        patch: { appStatus: 'STOPPED' },
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId('app-badge-stopped')).toBeInTheDocument();
      expect(
        screen.getByTestId('miui-battery-warning-banner')
      ).toBeInTheDocument();
    });
  });

  it('clears dismissal on batched recovery+stop updates and announces incidents in a polite live region', async () => {
    await renderAndSettle();

    const liveRegion = screen.getByRole('status');
    expect(liveRegion).toHaveTextContent('');

    // Manual checklist open does not emit an incident live-region announcement
    fireEvent.click(screen.getByTestId('battery-checklist-btn'));
    expect(screen.getByTestId('miui-battery-warning-banner')).toBeInTheDocument();
    expect(liveRegion).toHaveTextContent('');
    fireEvent.click(within(screen.getByTestId('miui-battery-warning-banner')).getByRole('button', { name: /dismiss/i }));

    await act(async () => {
      await mockBackend.invoke('set_mock_state', {
        patch: { appStatus: 'STOPPED' },
      });
    });
    expect(liveRegion).toHaveTextContent(/MIUI \/ HyperOS Battery Warning/i);
    fireEvent.click(within(screen.getByTestId('miui-battery-warning-banner')).getByRole('button', { name: /dismiss/i }));
    expect(screen.queryByTestId('miui-battery-warning-banner')).not.toBeInTheDocument();
    expect(liveRegion).toHaveTextContent('');

    // Batched recovery + subsequent STOPPED within a single act() must still resurface banner
    await act(async () => {
      await mockBackend.invoke('set_mock_state', {
        patch: { appStatus: 'FOREGROUND' },
      });
      await mockBackend.invoke('set_mock_state', {
        patch: { appStatus: 'STOPPED' },
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId('miui-battery-warning-banner')).toBeInTheDocument();
    });
  });

  it('normalizes snake_case battery_warning and battery_warning_reason payloads', async () => {
    await renderAndSettle();

    await act(async () => {
      (mockBackend as unknown as { emit: (e: string, p: unknown) => void }).emit(
        'device_state_changed',
        {
          shizukuStatus: 'AUTHORIZED',
          tunnelState: 'CONNECTED',
          appStatus: 'BACKGROUND',
          vitals: { batteryPercent: 80, screenOn: true, networkType: 'WIFI', latencyMs: 12 },
          pairing: null,
          paired: true,
          battery_warning: true,
          battery_warning_reason: 'fgs_stopped',
        }
      );
    });

    const banner = await screen.findByTestId('miui-battery-warning-banner');
    expect(banner).toHaveTextContent('fgs_stopped');
  });

  it('discards stale out-of-order get_device_state responses so they cannot clobber newer state or dismissal', async () => {
    const makeDeferred = <T,>() => {
      let resolve!: (val: T) => void;
      const promise = new Promise<T>((res) => {
        resolve = res;
      });
      return { promise, resolve };
    };

    const baseState: DeviceState = {
      shizukuStatus: 'AUTHORIZED',
      tunnelState: 'CONNECTED',
      appStatus: 'FOREGROUND',
      vitals: { batteryPercent: 90, screenOn: true, networkType: 'WIFI', latencyMs: 10 },
      pairing: null,
      paired: true,
      batteryWarning: false,
    };

    const d1 = makeDeferred<DeviceState>();
    const d2 = makeDeferred<DeviceState>();
    const d3 = makeDeferred<DeviceState>();
    const d4 = makeDeferred<DeviceState>();
    const queue = [d1, d2, d3, d4];

    const origInvoke = mockBackend.invoke.bind(mockBackend);
    vi.spyOn(mockBackend, 'invoke').mockImplementation((cmd, args) => {
      if (cmd === 'get_device_state') {
        const next = queue.shift();
        if (next) return next.promise as Promise<never>;
      }
      return origInvoke(cmd, args);
    });

    let triggerRefresh!: () => Promise<void>;
    const RefreshProbe = () => {
      const { refreshState } = useCompanion();
      triggerRefresh = refreshState;
      return null;
    };

    render(
      <CompanionProvider>
        <RefreshProbe />
        <StatusDashboard />
      </CompanionProvider>
    );

    // 1. Resolve initial mount (d1) as FOREGROUND
    await act(async () => {
      d1.resolve(baseState);
      await d1.promise;
    });
    expect(screen.getByTestId('app-badge-foreground')).toBeInTheDocument();

    // 2. Start slow poll d2 (will resolve stale FOREGROUND), then newer poll d3 (resolves STOPPED first)
    let p2!: Promise<void>;
    let p3!: Promise<void>;
    await act(async () => {
      p2 = triggerRefresh();
      p3 = triggerRefresh();
      d3.resolve({
        ...baseState,
        appStatus: 'STOPPED',
        batteryWarning: true,
        batteryWarningReason: 'fgs_stopped',
      });
      await p3;
    });
    expect(screen.getByTestId('app-badge-stopped')).toBeInTheDocument();
    expect(screen.getByTestId('miui-battery-warning-banner')).toBeInTheDocument();

    // Dismiss the active incident, then let stale d2 (FOREGROUND) resolve out-of-order:
    // it must NOT flip appStatus back to FOREGROUND or clear dismissal.
    fireEvent.click(
      within(screen.getByTestId('miui-battery-warning-banner')).getByRole('button', { name: /dismiss/i })
    );
    expect(screen.queryByTestId('miui-battery-warning-banner')).not.toBeInTheDocument();

    await act(async () => {
      d2.resolve(baseState);
      await p2;
    });
    expect(screen.getByTestId('app-badge-stopped')).toBeInTheDocument();
    expect(screen.queryByTestId('miui-battery-warning-banner')).not.toBeInTheDocument();

    // 3. Start slow poll d4 (stale STOPPED), then push newer device_state_changed FOREGROUND recovery,
    // then resolve d4: stale STOPPED must NOT re-trigger the warning banner.
    let p4!: Promise<void>;
    await act(async () => {
      p4 = triggerRefresh();
      (mockBackend as unknown as { emit: (e: string, p: unknown) => void }).emit(
        'device_state_changed',
        baseState
      );
    });
    expect(screen.getByTestId('app-badge-foreground')).toBeInTheDocument();

    await act(async () => {
      d4.resolve({
        ...baseState,
        appStatus: 'STOPPED',
        batteryWarning: true,
        batteryWarningReason: 'fgs_stopped',
      });
      await p4;
    });
    expect(screen.getByTestId('app-badge-foreground')).toBeInTheDocument();
    expect(screen.queryByTestId('miui-battery-warning-banner')).not.toBeInTheDocument();
  });
});
