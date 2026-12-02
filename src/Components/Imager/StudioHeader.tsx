import type { ReactNode } from 'react';
import { LynxIcon } from '../../CoreUI/LynxIcon/LynxIcon';
import { ImagerBrand } from './ImagerIdentity';

export function StudioHeader({
  windowControls,
  settingsOpen = false,
  disabled = false,
  onSettings,
}: {
  windowControls: ReactNode;
  settingsOpen?: boolean;
  disabled?: boolean;
  onSettings: () => void;
}) {
  return (
    <header className="studio-header" data-tauri-drag-region={windowControls ? '' : undefined}>
      <ImagerBrand dragRegion={!!windowControls} />
      {windowControls && <div className="studio-title-drag" data-tauri-drag-region="" />}
      <button
        type="button"
        className={'studio-gear' + (settingsOpen ? ' current' : '')}
        title="设置"
        aria-label="设置"
        aria-pressed={settingsOpen}
        disabled={disabled}
        onClick={onSettings}
      >
        <LynxIcon name="settings" size={20} />
      </button>
      {windowControls}
    </header>
  );
}
