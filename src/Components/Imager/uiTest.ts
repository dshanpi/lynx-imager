// Compiled out of production by Vite. Only the dedicated Windows test host
// registers the two IPC operations. Report committed React state, never secrets.
import { useLayoutEffect } from 'react';
import { invokeCommand } from '../../Platform/IPC';
import type { StationSnapshot, UiTestRequest, UiTestView } from '../../Platform/IPC/contracts/Station';
import type { A1McpTask } from '../../Platform/IPC/contracts/Workbench';

export const uiTesting = import.meta.env.VITE_LYNX_UI_TEST === '1';

type Service = {
  data?: StationSnapshot;
  pending: boolean;
  error: string | null;
  toggle: (enabled: boolean) => Promise<void>;
};
let page = 'home';
let navigate: () => void;
let activityError = false;
let service: Service | undefined;
let task: A1McpTask | null = null;
let taskError = false;
let started = false;
let notify: (() => void) | undefined;

export function useTestNavigation(current: string, openMcp: () => void, error: string) {
  useLayoutEffect(() => {
    if (!uiTesting) return;
    page = current;
    navigate = openMcp;
    activityError = !!error;
    if (!started) {
      started = true;
      void pump();
    }
    notify?.();
  });
}

export function useTestMcp(
  data: StationSnapshot | undefined, pending: boolean, readError: string,
  actionError: string, toggle: Service['toggle']
) {
  useLayoutEffect(() => {
    if (!uiTesting) return;
    service = { data, pending, toggle, error: readError ? 'STATION_READ_FAILED' :
      actionError ? 'MCP_ACTION_FAILED' : null };
    notify?.();
    return () => { service = undefined; };
  });
}

export function useTestTask(current: A1McpTask | null, error: string) {
  useLayoutEffect(() => {
    if (!uiTesting) return;
    task = current;
    taskError = !!error;
    notify?.();
    return () => { task = null; taskError = false; };
  }, [current, error]);
}

function snapshot(failure?: string): UiTestView {
  const data = service?.data;
  const reserved = task && ['RUNNING', 'IDLE', 'AWAITING_CONFIRMATION'].includes(task.status);
  return {
    ready: page === 'home' || (page === 'ai' && !!data),
    page: page === 'ai' ? 'mcp' : 'home',
    error: failure || service?.error || (taskError ? 'A1_TASK_READ_FAILED' :
      activityError ? 'ACTIVITY_READ_FAILED' : null),
    busy: !!service?.pending || !!reserved || !!data?.busy.length,
    endpoint: data?.endpoint ?? null,
    lan: !!(data?.lanEnabled || data?.lanEndpoint),
    task_status: task?.status ?? null,
    ports: Object.entries(data?.ports ?? {}).map(([port, p]) => ({
      port, product: p.selected, physical: p.physical ?? '', enabled: p.enabled,
      authorized: p.enabled && p.agentFlash && !!p.routes[p.selected],
      busy: !!data?.busy.includes(port) || !!data?.reservedPorts.includes(port) ||
        (!!reserved && task?.target.port === port),
    })),
  };
}

// Resolve on a committed render. A successful invoke alone does not prove that
// the page has received the new station snapshot.
function until(done: () => boolean) {
  return new Promise<void>((resolve, reject) => {
    const timer = window.setTimeout(() => { notify = undefined; reject(); }, 12000);
    notify = () => {
      if (!done()) return;
      clearTimeout(timer);
      notify = undefined;
      resolve();
    };
    notify();
  });
}

async function dispatch(cmd: UiTestRequest['cmd']): Promise<UiTestView> {
  if (cmd === 'open_mcp') {
    navigate();
    await until(() => page === 'ai' && !!(service?.data || service?.error));
  } else if (cmd === 'start_mcp' || cmd === 'stop_mcp') {
    const enable = cmd === 'start_mcp';
    if (page !== 'ai' || !service?.data) return snapshot('OPEN_MCP_FIRST');
    if (service.pending || service.error === 'STATION_READ_FAILED') return snapshot('MCP_UNAVAILABLE');
    if (!!service.data.endpoint !== enable) {
      await service.toggle(enable);
      await until(() => !!service && !service.pending &&
        (!!service.error || !!service.data?.endpoint === enable));
    }
  }
  return snapshot();
}

async function pump() {
  for (;;) {
    const req = await invokeCommand('ui_test_next');
    if (!req) return;
    const view = await dispatch(req.cmd).catch(() => snapshot('UI_ACTION_TIMEOUT'));
    await invokeCommand('ui_test_report', { id: req.id, view });
  }
}
