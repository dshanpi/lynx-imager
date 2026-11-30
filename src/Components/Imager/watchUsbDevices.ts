import { subscribeUsbHotplug } from '../../Platform/IPC/Events';
import type { EventPayload } from '../../Platform/IPC/Commands';

/** Re-enumerate with the vendor tool after hotplug and while a driver is settling. */
export function watchUsbDevices(
  probe: (isCurrent: () => boolean) => Promise<void>,
  changed?: (event: EventPayload<'usb-hotplug'>) => void
) {
  let stopped = false;
  let running = false;
  let revision = 0;
  let timer: number;
  let release: (() => void) | undefined;
  function schedule(delay: number) {
    window.clearTimeout(timer);
    timer = window.setTimeout(scan, delay);
  }
  async function scan() {
    if (stopped || running) return;
    const started = revision;
    running = true;
    try {
      await probe(() => !stopped && revision === started);
    } finally {
      running = false;
      if (!stopped) schedule(revision === started ? 3000 : 160);
    }
  }
  function request(delay: number) {
    revision++;
    if (!running && !stopped) schedule(delay);
  }
  void subscribeUsbHotplug((event) => {
    if (stopped) return;
    changed?.(event);
    request(160);
  })
    .then((unlisten) => {
      if (stopped) unlisten();
      else release = unlisten;
    })
    .catch(() => {
      /* Periodic enumeration also covers drivers without notifications. */
    });
  void scan();
  return {
    refresh: () => request(0),
    stop() {
      stopped = true;
      window.clearTimeout(timer);
      release?.();
    },
  };
}
