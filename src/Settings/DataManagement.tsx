import { useLayoutEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { StationClearScope } from '../Platform/IPC/contracts/Station';

export type MaintenanceAction = 'defaults' | StationClearScope;
const actions = ['defaults', 'history', 'ports', 'all'] as const;
const actionButtons = {
  defaults: 'restore',
  history: 'clear',
  ports: 'unbind',
  all: 'clearAll',
} as const;

export function DataManagement({
  busy,
  onConfirm,
  savedDays,
  intervalInput,
  onIntervalChange,
  onSaveInterval,
}: {
  busy: boolean;
  onConfirm: (action: MaintenanceAction) => void;
  savedDays: number | null | undefined;
  intervalInput: string;
  onIntervalChange: (value: string) => void;
  onSaveInterval: (days: number | null) => void;
}) {
  const { t } = useTranslation();
  const [selected, select] = useState<MaintenanceAction | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const days = intervalInput === '' ? null : Number(intervalInput);
  const valid =
    days === null || (/^\d+$/.test(intervalInput) && Number.isSafeInteger(days) && days > 0);
  useLayoutEffect(() => {
    if (!selected) return;
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, [selected]);

  return (
    <div className="settings-section settings-maintenance">
      <div className="maintenance-list">
        <form
          className="settings-item cleanup-schedule"
          onSubmit={(event) => {
            event.preventDefault();
            if (savedDays !== undefined && valid && days !== savedDays) onSaveInterval(days);
          }}
        >
          <label htmlFor="cleanup-interval" className="maintenance-label">
            <strong id="cleanup-interval-title">{t('settings.maintenance.schedule')}</strong>
            <small id="cleanup-interval-hint">{t('settings.maintenance.scheduleHint')}</small>
          </label>
          <div className="cleanup-schedule-controls">
            <input
              id="cleanup-interval"
              type="text"
              inputMode="numeric"
              placeholder={t('settings.maintenance.scheduleOff')}
              aria-labelledby="cleanup-interval-title"
              aria-describedby="cleanup-interval-hint"
              aria-invalid={!valid}
              value={intervalInput}
              disabled={savedDays === undefined}
              onChange={(event) => onIntervalChange(event.target.value)}
            />
            {intervalInput && <span>{t('settings.maintenance.days')}</span>}
            <button
              type="submit"
              className="settings-btn settings-btn-secondary"
              disabled={savedDays === undefined || !valid || days === savedDays}
            >
              {t('settings.save')}
            </button>
          </div>
          {!valid && <small role="alert">{t('settings.maintenance.invalidDays')}</small>}
        </form>
        {actions.map((action) => (
          <div className="settings-item" key={action}>
            <div className="maintenance-label">
              <strong>{t(`settings.maintenance.${action}`)}</strong>
              <small id={`maintenance-${action}-summary`}>
                {t(`settings.maintenance.${action}Summary`)}
              </small>
            </div>
            <button
              type="button"
              className="settings-btn settings-btn-secondary"
              data-testid={`settings-maintenance-${action}`}
              disabled={busy}
              aria-describedby={`maintenance-${action}-summary`}
              onClick={() => select(action)}
            >
              {t(`settings.maintenance.${actionButtons[action]}`)}
            </button>
          </div>
        ))}
      </div>
      {busy && <p role="status">{t('settings.maintenance.busy')}</p>}
      {selected && (
        <dialog
          ref={dialog}
          className="saved-platform-dialog settings-maintenance-dialog"
          aria-labelledby="maintenance-title"
          aria-describedby="maintenance-scope"
          onKeyDown={(event) => event.stopPropagation()}
          onCancel={() => select(null)}
        >
          <h2 id="maintenance-title">{t(`settings.maintenance.${selected}`)}</h2>
          <p id="maintenance-scope">
            {t(`settings.maintenance.${selected}Hint`)}{' '}
            {selected !== 'defaults' && t('settings.maintenance.irreversible')}
          </p>
          <footer>
            <button
              type="button"
              autoFocus
              className="settings-btn settings-btn-secondary"
              onClick={() => select(null)}
            >
              {t('settings.cancel')}
            </button>
            <button
              type="button"
              className="settings-btn settings-btn-primary"
              data-destructive={selected !== 'defaults' || undefined}
              onClick={() => {
                select(null);
                onConfirm(selected);
              }}
            >
              {t(
                selected === 'defaults'
                  ? 'settings.maintenance.confirmRestore'
                  : 'settings.maintenance.confirmClear'
              )}
            </button>
          </footer>
        </dialog>
      )}
    </div>
  );
}
