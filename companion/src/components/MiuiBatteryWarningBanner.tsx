import React from 'react';
import { AlertTriangle, ShieldAlert, ExternalLink, X } from 'lucide-react';

export const MIUI_RUNBOOK_URL =
  'https://github.com/parth5012/texure/blob/main/docs/runbook-device.md#a2-battery-hardening-miui-kills-non-exempt-background-services';

export interface MiuiBatteryWarningBannerProps {
  /** True when an active STOPPED / batteryWarning incident triggered the banner. */
  isIncident: boolean;
  batteryWarningReason?: string;
  onDismiss: () => void;
}

export const MiuiBatteryWarningBanner: React.FC<MiuiBatteryWarningBannerProps> = ({
  isIncident,
  batteryWarningReason,
  onDismiss,
}) => {
  const heading = isIncident
    ? 'MIUI / HyperOS Battery Warning — Foreground Service Stopped'
    : 'MIUI / HyperOS Battery & Autostart Checklist';

  return (
    <div
      id="miui-battery-warning-banner"
      data-testid="miui-battery-warning-banner"
      role="region"
      aria-label="MIUI / HyperOS Battery Warning"
      className={`rounded-2xl border p-5 shadow-xs transition-all duration-200 ${
        isIncident
          ? 'bg-amber-50/95 dark:bg-amber-950/30 border-amber-300/90 dark:border-amber-500/40'
          : 'glass-panel border-slate-300 dark:border-zinc-700'
      }`}
    >
      <div className="flex items-start justify-between gap-4">
        <div className="flex items-start space-x-3.5 min-w-0">
          <div
            className={`p-2 rounded-xl border shrink-0 mt-0.5 ${
              isIncident
                ? 'bg-amber-500/15 text-amber-700 dark:text-amber-300 border-amber-400/40'
                : 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-600 dark:text-indigo-400 border-indigo-200/60 dark:border-indigo-800/40'
            }`}
          >
            {isIncident ? (
              <AlertTriangle className="w-4 h-4" aria-hidden="true" />
            ) : (
              <ShieldAlert className="w-4 h-4" aria-hidden="true" />
            )}
          </div>

          <div className="min-w-0 space-y-2.5">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="text-sm font-semibold text-slate-900 dark:text-zinc-100 tracking-tight">
                {heading}
              </h3>
              {isIncident && batteryWarningReason && (
                <span className="px-2 py-0.5 rounded-full text-[11px] font-mono font-semibold bg-amber-500/15 text-amber-800 dark:text-amber-300 border border-amber-400/40">
                  {batteryWarningReason}
                </span>
              )}
            </div>

            <p className="text-xs text-slate-700 dark:text-zinc-300 leading-relaxed">
              MIUI/HyperOS kills background debug services unless exemptions are enabled (guidance
              only — Texure never modifies device settings or runs ADB at runtime):
            </p>

            <ol className="list-decimal list-inside space-y-1 text-xs text-slate-800 dark:text-zinc-200 font-medium">
              <li>
                Security app → Battery → App battery saver → {'<target app>'} → No restrictions
              </li>
              <li>
                Settings → App management → {'<target app>'} → Battery saver → No restrictions +
                Autostart ON
              </li>
              <li>Recents → long-press app card → Lock (pin) in memory</li>
            </ol>

            <div className="pt-1">
              <a
                href={MIUI_RUNBOOK_URL}
                target="_blank"
                rel="noopener noreferrer"
                className="inline-flex items-center space-x-1.5 text-xs font-semibold text-indigo-700 dark:text-indigo-400 hover:underline"
              >
                <span>Full MIUI checklist (docs/runbook-device.md)</span>
                <ExternalLink className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
              </a>
            </div>
          </div>
        </div>

        <button
          type="button"
          onClick={onDismiss}
          className="inline-flex items-center space-x-1 px-2.5 py-1.5 rounded-lg bg-white/80 dark:bg-zinc-900/80 hover:bg-white dark:hover:bg-zinc-800 border border-slate-300 dark:border-zinc-700 text-slate-700 dark:text-zinc-200 text-xs font-medium transition shadow-xs shrink-0"
        >
          <X className="w-3.5 h-3.5" aria-hidden="true" />
          <span>Dismiss</span>
        </button>
      </div>
    </div>
  );
};
