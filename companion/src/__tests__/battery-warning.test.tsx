import { describe, it, expect, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, waitFor, within, act } from '@testing-library/react';
import { StatusDashboard } from '../components/StatusDashboard';
import { CompanionProvider } from '../context/CompanionContext';
import { mockBackend } from '../lib/mock-backend';

describe('StatusDashboard MIUI Battery Warning Banner', () => {
  beforeEach(() => {
    mockBackend.reset();
  });

  afterEach(() => {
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
});
