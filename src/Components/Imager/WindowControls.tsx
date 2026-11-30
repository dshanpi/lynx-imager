import { useEffect, useState } from 'react';
import { isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow, type Window as TauriWindow } from '@tauri-apps/api/window';
import {
  Dismiss16Regular,
  Square16Regular,
  SquareMultiple16Regular,
  Subtract16Regular,
} from '@fluentui/react-icons';

export function useCustomWindow() {
  const [appWindow, setAppWindow] = useState<TauriWindow | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    const current = getCurrentWindow();
    void current.isDecorated().then(
      (decorated) => {
        if (active && !decorated) setAppWindow(current);
      },
      (error) => console.warn('Unable to read window decorations:', error)
    );
    return () => {
      active = false;
    };
  }, []);
  return appWindow;
}

export function WindowControls({
  appWindow,
  onError,
}: {
  appWindow: TauriWindow;
  onError: (error: unknown) => void;
}) {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    let revision = 0;
    function syncMaximized() {
      const request = ++revision;
      void appWindow.isMaximized().then(
        (value) => {
          if (request === revision) setMaximized(value);
        },
        (error) => console.warn('Unable to read window size state:', error)
      );
    }
    window.addEventListener('resize', syncMaximized);
    syncMaximized();
    return () => {
      revision++;
      window.removeEventListener('resize', syncMaximized);
    };
  }, [appWindow]);

  const maximizeLabel = maximized ? '还原窗口' : '最大化窗口';
  return (
    <div className="studio-window-controls" role="group" aria-label="窗口控制">
      <button
        type="button"
        aria-label="最小化窗口"
        title="最小化窗口"
        onClick={() => void appWindow.minimize().catch(onError)}
      >
        <Subtract16Regular />
      </button>
      <button
        type="button"
        aria-label={maximizeLabel}
        title={maximizeLabel}
        onClick={() => void appWindow.toggleMaximize().catch(onError)}
      >
        {maximized ? <SquareMultiple16Regular /> : <Square16Regular />}
      </button>
      <button
        type="button"
        className="studio-window-close"
        aria-label="关闭软件"
        title="关闭软件"
        onClick={() => void appWindow.close().catch(onError)}
      >
        <Dismiss16Regular />
      </button>
    </div>
  );
}
