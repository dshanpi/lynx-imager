import { useEffect, useRef, useState, type Ref } from 'react';
import { AnimatePresence, motion, useIsPresent, useReducedMotion } from 'framer-motion';
import { LynxIcon, type LynxIconName } from '../../CoreUI';
import { invokeCommand } from '../../Platform/IPC';
import type { StationFilter, StationJob } from '../../Platform/IPC/contracts/Station';
import { formatErrorMessage } from '../../Utils';
import { jobLabel, jobPercent } from './useStationActivity';
import './StationHistory.css';

const pageSize = 20;
const dayFormat = new Intl.DateTimeFormat('zh-CN', {
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
});
const clockFormat = new Intl.DateTimeFormat('zh-CN', { timeStyle: 'medium', hour12: false });
const sources: Record<string, string> = {
  factory: '批量烧录',
  manual: '已绑定端口',
  agent: 'Agent / MCP',
};
const states: Record<string, { label: string; icon: LynxIconName }> = {
  running: { label: '烧录中', icon: 'task' },
  success: { label: '烧录成功', icon: 'check' },
  failed: { label: '烧录失败', icon: 'error' },
  interrupted: { label: '已中断', icon: 'warning' },
};
const exactFields = [
  ['batch', '批次', '输入完整批次号'],
  ['port', '端口', '例如 工位 01'],
  ['product', '产品', '输入完整产品名'],
] as const;

// Motion Prompt #1-053 · MIT License (c) 2026 Shohei Ohtaki · https://showheyohtaki.github.io/motion-prompt/#072
const rowExit = {
  duration: 0.3,
  ease: (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2),
};
const rowEntry = {
  delay: 0.1,
  duration: 0.35,
  ease: (t: number) => 1 - (1 - t) ** 3,
};

function fullTime(seconds: number) {
  const date = new Date(seconds * 1000);
  return dayFormat.format(date) + ' ' + clockFormat.format(date);
}

function duration(seconds: number) {
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  return [hours && hours + ' 小时', minutes && minutes + ' 分', (seconds % 60) + ' 秒']
    .filter(Boolean)
    .join(' ');
}

function RecordRow({ job }: { job: StationJob }) {
  const status = states[job.status] ?? { label: jobLabel(job), icon: 'info' as const };
  const started = new Date(job.started * 1000);
  const elapsed = job.finished == null ? null : Math.max(0, job.finished - job.started);
  const running = job.status === 'running';
  const percent = running ? jobPercent(job) : null;
  return (
    <details className="history-record">
      <summary className="history-row">
        <span className="history-outcome">
          <span className="history-badge" data-status={job.status}>
            <LynxIcon name={status.icon} size={16} />
            {status.label}
          </span>
          {running && (
            <span className="history-running">
              <small title={jobLabel(job)}>{jobLabel(job)}</small>
              {percent !== null && (
                <span className="history-progress">
                  <progress aria-label={job.port + ' 烧录进度'} value={percent} max={100} />
                  <span>{percent}%</span>
                </span>
              )}
            </span>
          )}
        </span>
        <span className="history-pair">
          <strong title={job.product}>{job.product || '未记录产品'}</strong>
          <small title={job.port}>{job.port || '未记录端口'}</small>
        </span>
        <span className="history-pair history-origin">
          <span>{sources[job.actor] ?? job.actor}</span>
          {job.batch && <small title={job.batch}>{job.batch}</small>}
        </span>
        <time className="history-pair history-time" dateTime={started.toISOString()}>
          <span>{dayFormat.format(started)}</span>
          <small>{clockFormat.format(started)}</small>
        </time>
        <LynxIcon className="history-chevron" name="chevron-down" size={16} />
      </summary>
      <div className="history-details">
        {job.detail && (
          <div className="history-note" data-status={job.status}>
            <h3>{job.status === 'failed' ? '失败原因' : running ? '当前阶段' : '任务说明'}</h3>
            <p>{job.detail}</p>
          </div>
        )}
        <dl className="history-details-grid">
          <div className="history-wide">
            <dt>镜像路径</dt>
            <dd>
              <code>{job.image || '—'}</code>
            </dd>
          </div>
          {job.sha && (
            <div className="history-wide">
              <dt>SHA-256</dt>
              <dd>
                <code>{job.sha}</code>
              </dd>
            </div>
          )}
          <div>
            <dt>开始时间</dt>
            <dd>{fullTime(job.started)}</dd>
          </div>
          {job.finished != null && elapsed !== null && (
            <div>
              <dt>结束时间 / 耗时</dt>
              <dd>
                {fullTime(job.finished)} · {duration(elapsed)}
              </dd>
            </div>
          )}
          <div>
            <dt>任务 ID</dt>
            <dd>
              <code>{job.id}</code>
            </dd>
          </div>
          {job.batch && (
            <div>
              <dt>批次</dt>
              <dd>
                <code>{job.batch}</code>
              </dd>
            </div>
          )}
        </dl>
      </div>
    </details>
  );
}

function HistoryListItem({
  job,
  reducedMotion,
  ref,
}: {
  job: StationJob;
  reducedMotion: boolean;
  ref?: Ref<HTMLLIElement>;
}) {
  const present = useIsPresent();
  return (
    <motion.li
      ref={ref}
      inert={!present}
      layout={reducedMotion ? false : 'position'}
      initial={reducedMotion ? false : { opacity: 0, x: -60 }}
      animate={{ opacity: 1, x: 0, transition: reducedMotion ? { duration: 0 } : rowEntry }}
      exit={{
        opacity: 0,
        x: reducedMotion ? 0 : -60,
        transition: reducedMotion ? { duration: 0 } : rowExit,
      }}
      transition={{ layout: rowExit }}
    >
      <RecordRow job={job} />
    </motion.li>
  );
}

function HistoryList({ rows, reducedMotion }: { rows: StationJob[]; reducedMotion: boolean }) {
  const present = useIsPresent();
  return (
    <div className="history-layer" inert={!present}>
      <div className="history-row history-column-headings" aria-hidden="true">
        <span>状态</span>
        <span>产品 / 端口</span>
        <span>来源 / 批次</span>
        <span>开始时间</span>
      </div>
      <ul className="history-records" aria-label="烧录任务">
        <AnimatePresence mode="popLayout" propagate>
          {rows.map((job) => (
            <HistoryListItem key={job.id} job={job} reducedMotion={reducedMotion} />
          ))}
        </AnimatePresence>
      </ul>
    </div>
  );
}

function HistoryEmpty({
  title,
  description,
  action,
  onAction,
  pending,
  reducedMotion,
}: {
  title: string;
  description: string;
  action: string;
  onAction: () => void;
  pending: boolean;
  reducedMotion: boolean;
}) {
  const present = useIsPresent();
  return (
    <motion.div
      className="history-layer history-empty"
      inert={!present}
      initial={reducedMotion ? false : { opacity: 0, y: 8 }}
      animate={{
        opacity: 1,
        y: 0,
        transition: reducedMotion
          ? { duration: 0 }
          : { delay: 0.3, duration: 0.35, ease: 'linear' },
      }}
      exit={{
        opacity: 0,
        y: reducedMotion ? 0 : 8,
        transition: { duration: reducedMotion ? 0 : 0.2, ease: 'linear' },
      }}
    >
      <svg
        className="history-empty-tray"
        width="56"
        height="42"
        viewBox="0 0 56 42"
        fill="none"
        stroke="currentColor"
        strokeWidth="2.6"
        strokeLinejoin="round"
        aria-hidden="true"
      >
        <path d="M2 20 10 2h36l8 18v20H2Z" />
        <path d="M2 20h17l3 7h12l3-7h17" />
      </svg>
      <div className="history-empty-copy" role="status">
        <strong>{title}</strong>
        <p>{description}</p>
      </div>
      <button type="button" className="history-empty-action" disabled={pending} onClick={onAction}>
        {action}
      </button>
    </motion.div>
  );
}

type ResultPage = { filter: StationFilter; rows: StationJob[]; error: string };

function hasFilters(filter: StationFilter) {
  return Boolean(
    filter.query?.trim() ||
    filter.actor ||
    filter.status ||
    exactFields.some(([key]) => filter[key]?.trim())
  );
}

export function StationHistory({
  initialActor,
  onOpenRecords,
  onOpenWizard,
}: {
  initialActor?: string;
  onOpenRecords: () => void;
  onOpenWizard: () => void;
}) {
  const [filter, setFilter] = useState<StationFilter>({ actor: initialActor || undefined });
  const [result, setResult] = useState<ResultPage>();
  const [revision, refresh] = useState(0);
  const results = useRef<HTMLElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const reducedMotion = useReducedMotion() === true;
  useEffect(() => {
    let active = true;
    let timer = window.setTimeout(poll, 180);
    async function poll() {
      try {
        const rows = await invokeCommand('station_jobs', {
          filter: {
            ...filter,
            query: filter.query?.trim() || undefined,
            batch: filter.batch?.trim() || undefined,
            port: filter.port?.trim() || undefined,
            product: filter.product?.trim() || undefined,
            limit: pageSize + 1,
          },
        });
        if (active) setResult({ filter, rows, error: '' });
      } catch (error) {
        if (active)
          setResult((previous) => ({
            filter,
            rows: previous?.filter === filter ? previous.rows : [],
            error: formatErrorMessage(error),
          }));
      }
      if (active) timer = window.setTimeout(poll, 2000);
    }
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [filter, revision]);

  const page = result?.filter === filter ? result : undefined;
  const rows = result?.rows.slice(0, pageSize) ?? [];
  const offset = result?.filter.offset ?? 0;
  const filtering = hasFilters(filter);
  const resultFiltered = !!result && hasFilters(result.filter);
  const empty = !!result && !result.error && rows.length === 0;
  function clearFilters() {
    search.current?.focus();
    setFilter({});
  }
  function update(
    field: 'query' | 'actor' | 'status' | (typeof exactFields)[number][0],
    value: string
  ) {
    setFilter((previous) => ({ ...previous, [field]: value || undefined, offset: 0 }));
  }
  function changePage(next: number) {
    setFilter((previous) => ({ ...previous, offset: next }));
    results.current?.scrollIntoView({ block: 'start' });
  }

  return (
    <section className="station-panel station-history" aria-label="烧录记录">
      <header className="station-heading">
        <div>
          <h1>烧录记录</h1>
          <p>查看批量烧录、已绑定端口和 Agent 的任务进度与结果。</p>
        </div>
        <button type="button" className="history-wizard-link" onClick={onOpenRecords}>
          <LynxIcon name="history" size={16} />
          查看向导任务记录
          <LynxIcon name="chevron-right" size={16} />
        </button>
      </header>

      <div className="history-filters" role="group" aria-label="筛选烧录记录">
        <div className="history-toolbar">
          <label className="history-search">
            <LynxIcon name="search" size={20} />
            <input
              ref={search}
              type="search"
              aria-label="搜索烧录记录"
              placeholder="搜索产品、端口、批次、任务 ID 或镜像"
              value={filter.query ?? ''}
              onChange={(event) => update('query', event.target.value)}
            />
          </label>
          <select
            aria-label="来源"
            data-active={Boolean(filter.actor)}
            value={filter.actor ?? ''}
            onChange={(event) => update('actor', event.target.value)}
          >
            <option value="">全部来源</option>
            {Object.entries(sources).map(([value, label]) => (
              <option key={value} value={value}>
                {label}
              </option>
            ))}
          </select>
          <select
            aria-label="状态"
            data-active={Boolean(filter.status)}
            value={filter.status ?? ''}
            onChange={(event) => update('status', event.target.value)}
          >
            <option value="">全部状态</option>
            {Object.entries(states).map(([value, state]) => (
              <option key={value} value={value}>
                {state.label}
              </option>
            ))}
          </select>
          <button
            type="button"
            className="history-refresh"
            aria-label="刷新记录"
            title="刷新记录"
            onClick={() => refresh((value) => value + 1)}
          >
            <LynxIcon name="refresh" size={16} />
          </button>
        </div>
        <div className="history-refinements">
          <details>
            <summary>
              <LynxIcon name="chevron-right" size={16} /> 精确筛选
            </summary>
            <div className="history-exact-fields">
              {exactFields.map(([key, label, placeholder]) => (
                <label key={key}>
                  {label}
                  <input
                    placeholder={placeholder}
                    value={filter[key] ?? ''}
                    onChange={(event) => update(key, event.target.value)}
                  />
                </label>
              ))}
            </div>
          </details>
          {filtering && !(page && empty && resultFiltered && !offset) && (
            <button type="button" className="history-reset" onClick={clearFilters}>
              清除筛选
            </button>
          )}
        </div>
      </div>

      <section ref={results} className="history-results" aria-label="任务列表" aria-busy={!page}>
        {result?.error && (
          <div className="history-read-error" role="alert">
            <LynxIcon name="warning" size={20} />
            <div>
              <strong>无法读取烧录记录</strong>
              <p>{result.error}</p>
            </div>
            <button type="button" onClick={() => refresh((value) => value + 1)}>
              重试
            </button>
          </div>
        )}
        <div className="history-stage">
          {!result && (
            <div className="history-loading" role="status">
              正在读取烧录记录…
            </div>
          )}
          <AnimatePresence initial={false}>
            {rows.length > 0 && (
              <HistoryList key="records" rows={rows} reducedMotion={reducedMotion} />
            )}
            {empty && (
              <HistoryEmpty
                key="empty"
                title={offset ? '本页暂无记录' : resultFiltered ? '没有匹配的记录' : '暂无烧录记录'}
                description={
                  offset
                    ? '返回上一页继续查看。'
                    : resultFiltered
                      ? '清除筛选后可查看全部烧录记录。'
                      : '开始烧录后，可以在这里或向导任务记录中查看结果。'
                }
                action={offset ? '上一页' : resultFiltered ? '清除筛选' : '打开烧录向导'}
                onAction={
                  offset
                    ? () => changePage(Math.max(0, offset - pageSize))
                    : resultFiltered
                      ? clearFilters
                      : onOpenWizard
                }
                pending={!page}
                reducedMotion={reducedMotion}
              />
            )}
          </AnimatePresence>
        </div>
        {!empty && (rows.length > 0 || offset > 0) && (
          <footer className="history-pagination">
            <span>
              第 {Math.floor(offset / pageSize) + 1} 页
              {rows.length > 0 && ' · 第 ' + (offset + 1) + '–' + (offset + rows.length) + ' 条'}
            </span>
            <div>
              <button
                type="button"
                disabled={!page || !offset}
                onClick={() => changePage(Math.max(0, offset - pageSize))}
              >
                <LynxIcon name="chevron-left" size={16} /> 上一页
              </button>
              <button
                type="button"
                disabled={!page || page.rows.length <= pageSize}
                onClick={() => changePage(offset + pageSize)}
              >
                下一页 <LynxIcon name="chevron-right" size={16} />
              </button>
            </div>
          </footer>
        )}
      </section>
    </section>
  );
}
