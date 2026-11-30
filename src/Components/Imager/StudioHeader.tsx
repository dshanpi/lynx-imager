import { useRef, type ReactNode } from 'react';
import { LynxIcon } from '../../CoreUI/LynxIcon/LynxIcon';
import { ImagerBrand } from './ImagerIdentity';

export function StudioHeader({
  children,
  windowControls,
  settingsOpen = false,
  disabled = false,
  onSettings,
}: {
  children: ReactNode;
  windowControls: ReactNode;
  settingsOpen?: boolean;
  disabled?: boolean;
  onSettings: () => void;
}) {
  const menu = useRef<HTMLDetailsElement>(null);
  function closeMenu() {
    if (menu.current) menu.current.open = false;
  }

  return (
    <header className="studio-header" data-tauri-drag-region={windowControls ? '' : undefined}>
      <ImagerBrand dragRegion={!!windowControls} />
      {windowControls && <div className="studio-title-drag" data-tauri-drag-region="" />}
      <details
        ref={menu}
        className="studio-menu"
        onBlur={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget as Node | null)) closeMenu();
        }}
        onKeyDown={(event) => {
          if (event.key === 'Escape' && event.currentTarget.open) {
            event.preventDefault();
            closeMenu();
            event.currentTarget.querySelector('summary')?.focus();
          }
        }}
      >
        <summary className="studio-pill">
          <LynxIcon name="workbench" size={16} />
          导航
        </summary>
        <nav aria-label="切换工作区" className="studio-flyout" onClick={closeMenu}>
          {children}
        </nav>
      </details>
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
