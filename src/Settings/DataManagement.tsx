import { useLayoutEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { StationClearScope } from '../Platform/IPC/contracts/Station';

export type MaintenanceAction = 'defaults' | StationClearScope;
const actions = ['defaults', 'history', 'ports', 'all'] as const;

export function DataManagement({
  busy,
  onConfirm,
}: {
  busy: boolean;
  onConfirm: (action: MaintenanceAction) => void;
}) {
  const { t } = useTranslation();
  const [selected, select] = useState<MaintenanceAction | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    if (!selected) return;
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, [selected]);

  return (
    <div className="settings-section settings-maintenance">
      {actions.map((action) => (
        <div className="settings-item" key={action}>
          <div className="settings-label settings-cloud-sync-label">
            <strong>{t(`settings.maintenance.${action}`)}</strong>
            <small>{t(`settings.maintenance.${action}Hint`)}</small>
          </div>
          <button
            type="button"
            className="settings-btn settings-btn-secondary"
            data-testid={`settings-maintenance-${action}`}
            disabled={busy}
            aria-label={t(`settings.maintenance.${action}`)}
            onClick={() => select(action)}
          >
            {t(
              action === 'defaults' ? 'settings.maintenance.restore' : 'settings.maintenance.clear'
            )}
          </button>
        </div>
      ))}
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
