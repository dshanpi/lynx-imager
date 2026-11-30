import { useCallback, useEffect, useRef, useState } from 'react';
import { invokeCommand, subscribeEvent } from '../../Platform/IPC';
import type { StationActivity, StationJob } from '../../Platform/IPC/contracts/Station';
import { formatErrorMessage } from '../../Utils';
import { stateName } from './BasicTask';

export function jobLabel(job: StationJob) {
  if (job.status === 'running') return job.phase ? stateName(job.phase) : '已接单，准备中';
  return (
    (
      { success: '烧录完成', failed: '烧录失败', interrupted: '任务中断' } as Record<string, string>
    )[job.status] ?? stateName(job.status)
  );
}

export function jobPercent(job: StationJob) {
  return typeof job.progress === 'number' && Number.isFinite(job.progress)
    ? Math.max(0, Math.min(100, Math.round(job.progress)))
    : null;
}

export function useStationActivity() {
  const [data, setData] = useState<StationActivity | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const sync = useRef<() => void>(() => {});
  const refresh = useCallback(() => sync.current(), []);
  useEffect(() => {
    let alive = true,
      pending = false,
      reading = false,
      wakeScheduled = false;
    let timer: ReturnType<typeof setTimeout>, noticeTimer: ReturnType<typeof setTimeout>;
    let previous: StationActivity | null = null;
    function announce(text: string) {
      clearTimeout(noticeTimer);
      setNotice(text);
      noticeTimer = setTimeout(() => {
        if (alive) setNotice('');
      }, 7500);
    }
    async function read() {
      if (!alive) return;
      if (reading) {
        pending = true;
        return;
      }
      wakeScheduled = false;
      reading = true;
      pending = false;
      try {
        const current = await invokeCommand('station_activity', {});
        if (!alive) return;
        if (previous) {
          const before = new Map(previous.jobs.map((j) => [j.id, j.status]));
          const changed = current.jobs.filter((j) => before.get(j.id) !== j.status);
          if (changed.length) {
            announce(
              changed
                .map(
                  (j) =>
                    'MCP · ' +
                    j.port +
                    ' · ' +
                    (j.finished == null ? '已接收烧录任务' : jobLabel(j))
                )
                .join(' / ')
            );
          } else if (
            current.lastRejection &&
            (current.lastRejection.at !== previous.lastRejection?.at ||
              current.lastRejection.reason !== previous.lastRejection?.reason ||
              current.lastRejection.port !== previous.lastRejection?.port)
          ) {
            announce(
              'MCP 请求被拒绝 · ' +
                current.lastRejection.port +
                ' · ' +
                current.lastRejection.reason
            );
          } else if (
            current.lastClient &&
            (current.lastClient.at !== previous.lastClient?.at ||
              current.lastClient.name !== previous.lastClient?.name)
          ) {
            announce('MCP 客户端已接入 · ' + current.lastClient.name);
          }
        }
        previous = current;
        setData(current);
        setError('');
      } catch (e) {
        if (alive) setError(formatErrorMessage(e));
      } finally {
        reading = false;
        if (alive)
          timer = setTimeout(
            read,
            pending ? 100 : previous?.jobs.some((j) => j.finished == null) ? 1000 : 4000
          );
      }
    }
    function wake() {
      if (!alive || wakeScheduled) return;
      if (reading) {
        pending = true;
        return;
      }
      clearTimeout(timer);
      wakeScheduled = true;
      timer = setTimeout(read, 80);
    }
    // Subscribe before the first read and reconcile periodically even if an event is missed.
    const off = subscribeEvent('station-activity-changed', wake).catch(() => () => {});
    sync.current = wake;
    void read();
    window.addEventListener('focus', wake);
    return () => {
      alive = false;
      clearTimeout(timer);
      clearTimeout(noticeTimer);
      sync.current = () => {};
      window.removeEventListener('focus', wake);
      void off.then((unlisten) => unlisten());
    };
  }, []);
  return { data, error, notice, refresh };
}
