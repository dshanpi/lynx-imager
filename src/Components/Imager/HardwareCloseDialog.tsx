import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { invokeCommand, subscribeEvent } from '../../Platform/IPC';
import { formatErrorMessage } from '../../Utils';

export function HardwareCloseDialog() {
  const dialog = useRef<HTMLDialogElement>(null);
  const [requestId, setRequestId] = useState<number | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    let active = true;
    const subscription = subscribeEvent('hardware-close-blocked', (id) => {
      if (active) setRequestId(id);
    });
    return () => {
      active = false;
      void subscription.then((unlisten) => unlisten());
    };
  }, []);

  useLayoutEffect(() => {
    const element = dialog.current;
    if (requestId === null || !element) return;
    element.showModal();
    return () => element.close();
  }, [requestId]);

  async function respond(force: boolean) {
    if (requestId === null || submitting) return;
    setSubmitting(true);
    setError('');
    try {
      await invokeCommand('resolve_hardware_close', { requestId, force });
      if (!force) setRequestId((current) => (current === requestId ? null : current));
    } catch (cause) {
      setError(formatErrorMessage(cause));
    } finally {
      setSubmitting(false);
    }
  }

  if (requestId === null) return null;
  return (
    <dialog
      ref={dialog}
      className="saved-platform-dialog settings-maintenance-dialog"
      aria-labelledby="hardware-close-title"
      aria-describedby="hardware-close-warning"
      onKeyDown={(event) => event.stopPropagation()}
      onCancel={(event) => {
        event.preventDefault();
        void respond(false);
      }}
    >
      <h2 id="hardware-close-title">硬件任务正在运行，要退出吗？</h2>
      <p id="hardware-close-warning">强制退出会中断任务。正在烧录的设备可能需要重新烧录。</p>
      {error && <p role="alert">{error}</p>}
      <footer>
        <button
          type="button"
          className="settings-btn settings-btn-secondary"
          disabled={submitting}
          onClick={() => void respond(false)}
        >
          取消
        </button>
        <button
          type="button"
          className="settings-btn"
          data-destructive
          disabled={submitting}
          onClick={() => void respond(true)}
        >
          强制退出
        </button>
      </footer>
    </dialog>
  );
}
