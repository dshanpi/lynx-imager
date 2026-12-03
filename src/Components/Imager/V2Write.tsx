import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { save } from '@tauri-apps/plugin-dialog';
import { writeTextFile } from '@tauri-apps/plugin-fs';
import { LynxIcon, type LynxIconName } from '../../CoreUI/LynxIcon/LynxIcon';
import { CopyFeedbackButton } from '../../CoreUI/CopyFeedbackButton';
import { emmcEraseReminderKey, writeReminderKey } from '../../Settings/settingsStore';
import { formatErrorMessage } from '../../Utils';
import { formatLinuxBytes } from '../Workbench/linuxWorkbenchModel';
import { ended, stateName, type useBasicTask } from './BasicTask';
import { copyVerifiedText } from './imagerAIControls';
import { BootEvidence, useBootEvidence } from './BootEvidence';
import {
  failureEvidence,
  physicalPlan,
  physicalReadback,
  positive,
  type BootScope,
} from './writeEvidence';
import './V2Write.css';

export interface V2WriteSnapshot {
  board: string;
  chip: string;
  vendor: string;
  storage: string;
  route: string;
  imagePath: string;
  imageSize: number;
  imageSha256: string;
  loaderPath?: string;
  loaderSha256?: string;
  device: string;
  deviceId?: number;
  candidateId?: string;
  targetDetails?: Array<[string, string]>;
  eraseEmmcUserArea?: boolean;
  usb: string;
  port?: string;
  mode: string;
  verify: string;
  postAction: string;
}
type Task = ReturnType<typeof useBasicTask>;
interface Props {
  snapshot: V2WriteSnapshot;
  task?: Task;
  busy: boolean;
  preparation?: string;
  confirmBlocker?: string;
  devicePicker?: ReactNode;
  reviewTarget?: object | null;
  saveRecipe?: ReactNode;
  onStart: (confirmed: true) => void;
  onBack: () => void;
  onRetry: () => void;
  onSwitchPlatform: () => void;
  onOpenRecords?: () => void;
}
const stages: Array<[string, LynxIconName]> = [
  ['准备', 'list-check'],
  ['擦除', 'broom'],
  ['写入', 'download'],
  ['校验', 'shield'],
  ['结束动作', 'stop'],
];
const basename = (path: string) => path.split(/[\\/]/).pop() || path;
const size = (bytes?: number | null) => (bytes == null ? '—' : formatLinuxBytes(bytes));
function duration(seconds: number) {
  const s = Math.max(0, Math.floor(seconds));
  return s >= 3600
    ? `${Math.floor(s / 3600)} 时 ${Math.floor((s % 3600) / 60)} 分`
    : s >= 60
      ? `${Math.floor(s / 60)} 分 ${s % 60} 秒`
      : `${s} 秒`;
}
const time = (s: number | null) => (s == null ? '未报告' : new Date(s * 1000).toLocaleString());
const good = positive;
function evidence(value?: string | null, success = '已完成', unknown = '未报告') {
  if (good(value)) return { label: success, tone: 'good' };
  if (value === 'failed') return { label: '失败', tone: 'bad' };
  if (value === 'running') return { label: '进行中', tone: 'live' };
  if (!value || value === 'not_verified' || value === 'pending')
    return { label: unknown, tone: 'wait' };
  return { label: stateName(value), tone: 'neutral' };
}
function stageIndex(phase: string) {
  if (/post_flash|reboot|poweroff/.test(phase)) return 4;
  if (/verify|verifying|readback/.test(phase)) return 3;
  if (/write|writing/.test(phase)) return 2;
  if (/eras/.test(phase)) return 1;
  if (/preflight|prepar|query|metadata|bootstrap|reconnect|loader|probe|backup/.test(phase))
    return 0;
  return -1;
}
function phaseLabel(task: Task) {
  const phase = task.details.phase || task.phase;
  const labels: Record<string, string> = {
    spinor_preflight_blocked: 'SPI NOR 预检',
    spinor_physical_verify: 'SPI NOR 物理回读',
    spinor_write_complete: 'SPI NOR 写入完成',
    spinor_awaiting_boot: '等待启动验证',
    spinor_awaiting_acceptance: '等待验收',
    raw_mbr_verify: 'MBR 校验',
    mbr_write: '写入 MBR',
    emmc_boot0_preflight: 'eMMC 引导区预检',
    emmc_boot0_write: '写入 eMMC 引导区',
    emmc_boot0_verify: '校验 eMMC 引导区',
    post_flash_action: '结束动作',
    complete: '完成',
    query_device: '读取设备信息',
    reconnecting: '等待设备重新连接',
    rk_loader: '下发 Loader',
  };
  return (
    labels[phase] ??
    (stageIndex(phase) >= 0 ? stages[stageIndex(phase)][0] : phase || stateName(task.status))
  );
}

function ToolButton({
  icon,
  children,
  primary,
  ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement> & { icon: LynxIconName; primary?: boolean }) {
  return (
    <button {...props} type="button" className={'v2w-button' + (primary ? ' v2w-primary' : '')}>
      <LynxIcon name={icon} size={16} />
      {children}
    </button>
  );
}
function Info({ children }: { children: ReactNode }) {
  return (
    <div className="v2w-info">
      <LynxIcon name="info" size={20} />
      <span>{children}</span>
    </div>
  );
}
function Heading({
  title,
  subtitle,
  icon,
}: {
  title: string;
  subtitle: string;
  icon: LynxIconName;
}) {
  return (
    <header className="v2w-heading">
      <LynxIcon name={icon} size={40} />
      <div>
        <h2>{title}</h2>
        <p>{subtitle}</p>
      </div>
    </header>
  );
}
function Board({ snapshot: s }: { snapshot: V2WriteSnapshot }) {
  return (
    <div className="v2w-board">
      <strong>{s.board}</strong>
      {s.chip !== s.board && <span>{s.chip}</span>}
    </div>
  );
}
type Row = [LynxIconName, string, ReactNode];
function Facts({ rows }: { rows: Row[] }) {
  return (
    <dl className="v2w-facts">
      {rows.map(([icon, label, val]) => (
        <div key={label}>
          <dt>
            <LynxIcon name={icon} size={16} />
            {label}
          </dt>
          <dd>{val}</dd>
        </div>
      ))}
    </dl>
  );
}
function Fingerprint({ value }: { value: string }) {
  const [message, setMessage] = useState('');
  return (
    <span className="v2w-fingerprint">
      <code>{value}</code>
      <CopyFeedbackButton
        iconOnly
        label="复制镜像 SHA-256"
        onCopy={() => {
          setMessage('');
          return copyVerifiedText(Promise.resolve(value));
        }}
        onError={() => setMessage('可选中指纹复制')}
      />
      {message && <small role="alert">{message}</small>}
    </span>
  );
}
function Stages({ task }: { task?: Task }) {
  const current = task ? stageIndex(task.details.phase || task.phase) : -1;
  const statuses = [
    undefined,
    undefined,
    task?.details.writeState,
    task?.details.storageType === 'spinor'
      ? task.details.physicalVerifyState
      : task?.details.verifyState,
    task?.details.postFlashState,
  ];
  return (
    <ol className="v2w-stages" aria-label="烧写阶段">
      {stages.map(([label, icon], i) => {
        const raw = statuses[i];
        const seen = good(raw);
        const active = i === current && (!task || !ended(task.status)) && !seen;
        const failed = raw === 'failed' || (task?.status === 'failed' && i === current && !seen);
        const cls = failed ? 'bad' : seen ? 'good' : active ? 'live' : 'neutral';
        let detail = '等待中';
        if (seen) detail = '完成';
        else if (failed) detail = '失败';
        else if (active) detail = '进行中';
        else if (raw) detail = stateName(raw);
        else if (task && (i < current || ended(task.status))) detail = '未报告';
        return (
          <li key={label} className={'v2w-' + cls}>
            <span className="v2w-stage-icon">
              <LynxIcon name={seen ? 'check' : failed ? 'dismiss' : icon} size={20} />
            </span>
            <strong>{label}</strong>
            {task && <small>{detail}</small>}
          </li>
        );
      })}
    </ol>
  );
}
function skipWriteReminder(key: string, fallback = false) {
  try {
    return localStorage.getItem(key) === '1';
  } catch {
    return fallback;
  }
}

function saveWriteReminder(key: string, skip: boolean) {
  try {
    if (skip) localStorage.setItem(key, '1');
    else localStorage.removeItem(key);
  } catch {
    // The reminder can still be managed for the current review.
  }
}

function WriteReminder({
  eraseTarget,
  onCancel,
  onConfirm,
}: {
  eraseTarget?: string;
  onCancel: () => void;
  onConfirm: (remember: boolean) => void;
}) {
  const modal = useRef<HTMLDialogElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const [remember, setRemember] = useState(false);
  useLayoutEffect(() => {
    const dialog = modal.current;
    if (!dialog) return;
    dialog.showModal();
    cancel.current?.focus();
    return () => {
      if (dialog.open) dialog.close();
    };
  }, []);

  function dismiss(accepted: boolean) {
    const dialog = modal.current;
    if (!dialog?.open || dialog.hasAttribute('data-closing')) return;
    const style = getComputedStyle(dialog);
    dialog.style.setProperty('--reminder-close-opacity', style.opacity);
    dialog.style.setProperty('--reminder-close-scale', style.scale);
    dialog.setAttribute('data-closing', '');
    const finish = () => {
      if (!dialog.open) return;
      dialog.close();
      if (accepted) onConfirm(remember);
      else onCancel();
    };
    const animations = dialog.getAnimations();
    if (animations.length) {
      void Promise.allSettled(animations.map((animation) => animation.finished)).then(finish);
    } else {
      finish();
    }
  }

  return (
    <dialog
      ref={modal}
      className="v2w-write-reminder"
      aria-labelledby="v2w-reminder-title"
      aria-describedby="v2w-reminder-description"
      onCancel={(event) => {
        event.preventDefault();
        dismiss(false);
      }}
    >
      <header>
        <h2 id="v2w-reminder-title">
          <LynxIcon name="warning" size={20} />
          {eraseTarget ? '确认烧录 eMMC？' : '核对设备与备份'}
        </h2>
        <button type="button" aria-label="关闭核对提醒" onClick={() => dismiss(false)}>
          <LynxIcon name="dismiss" size={20} />
        </button>
      </header>
      <p id="v2w-reminder-description">
        {eraseTarget
          ? `将擦除 ${eraseTarget} 的整个 eMMC 用户区并写入镜像。`
          : '烧录将覆盖目标介质写入范围内的数据。请确认设备和镜像已核对，重要数据已备份。'}
      </p>
      <label className="v2w-reminder-choice">
        <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
        记住我的选择，下次不再提示
      </label>
      <footer>
        <button type="button" ref={cancel} className="v2w-button" onClick={() => dismiss(false)}>
          取消
        </button>
        <ToolButton icon="check" primary onClick={() => dismiss(true)}>
          {eraseTarget ? '擦除并烧录' : '确认'}
        </ToolButton>
      </footer>
    </dialog>
  );
}

function Confirm({
  snapshot: s,
  busy,
  confirmBlocker,
  devicePicker,
  reviewTarget,
  saveRecipe,
  onBack,
  onStart,
}: Props) {
  const wholeEmmc =
    s.eraseEmmcUserArea ?? /(?:瑞芯微主线 eMMC 整盘|Rockchip eMMC 完整镜像)/i.test(s.route);
  const reminderKey = wholeEmmc ? emmcEraseReminderKey : writeReminderKey;
  const f101Physical = s.chip.toUpperCase() === 'F101' && /物理|主线.*NOR/i.test(s.route);
  const [scopeReviewed, setScopeReviewed] = useState(true);
  const scroll = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    scroll.current?.querySelector<HTMLElement>('h2[tabindex]')?.focus({ preventScroll: true });
  }, []);
  const [reminder, setReminder] = useState<{ target: typeof reviewTarget } | null>(null);
  const showReminder = reminder !== null && reminder.target === reviewTarget && !confirmBlocker;
  const [skipReminder, setSkipReminder] = useState(() => skipWriteReminder(reminderKey));
  function back() {
    if (busy) return;
    onBack();
    requestAnimationFrame(() => {
      const trigger = document.querySelector<HTMLElement>('#v2-step-3:enabled');
      trigger?.focus({ preventScroll: true });
    });
  }
  const rows: Row[] = [
    ['board', '目标板型', s.board],
    [
      'document',
      '系统镜像',
      <>
        <b>{basename(s.imagePath)}</b>
        {s.imageSha256 && <small>{size(s.imageSize)}</small>}
      </>,
    ],
    ['key', '镜像指纹', s.imageSha256 ? <Fingerprint value={s.imageSha256} /> : '—'],
    [
      'plug',
      '设备与模式',
      <>
        <b>{s.device ? [s.device, s.mode].filter(Boolean).join(' · ') : '待选择'}</b>
        {s.usb && <small>{s.usb}</small>}
      </>,
    ],
    ['list', '烧录路线', s.route],
    ['database', '目标存储', s.storage],
    ['shield', '校验策略', s.verify],
    ['play', '结束动作', s.postAction],
  ];
  if (s.loaderPath)
    rows.splice(5, 0, [
      'download',
      'RAM Loader',
      <>
        <b>{basename(s.loaderPath)}</b>
        {s.loaderSha256 && <small className="v2w-code">{s.loaderSha256}</small>}
      </>,
    ]);
  for (const [label, value] of s.targetDetails ?? []) {
    if (value) rows.push(['list', label, value]);
  }
  if (f101Physical && s.imageSize > 0)
    rows.push([
      'database',
      '计划镜像范围',
      <code key="plan-range">
        0x000000 – 0x{(s.imageSize - 1).toString(16).toUpperCase().padStart(6, '0')}
      </code>,
    ]);
  const plan = [
    '检查设备和镜像，复核本次文件指纹。',
    wholeEmmc
      ? '完整擦除目标 eMMC 用户区。'
      : f101Physical
        ? '读取物理备份，确定目标容量、擦除对齐和写入块。'
        : '按所选路线处理目标存储。',
    '将系统镜像写入选定目标。',
    s.verify,
    s.postAction,
  ];
  return (
    <div
      className="v2w-confirm"
      onKeyDown={(event) => {
        if (
          event.key === 'Escape' &&
          !showReminder &&
          !busy &&
          !(
            event.target instanceof Element &&
            event.target.closest('input, select, textarea, details, dialog')
          )
        ) {
          event.preventDefault();
          back();
        }
      }}
    >
      <div className="v2w-confirm-scroll" ref={scroll}>
        {devicePicker}
        <div className="v2w-layout v2w-confirm-layout">
          <section className="v2w-card v2w-confirm-panel" aria-labelledby="v2w-confirm-title">
            <h2 id="v2w-confirm-title">
              <LynxIcon name="shield" size={24} />
              确认烧录
            </h2>
            <div className="v2w-warning">
              <LynxIcon name="warning" size={40} />
              <div>
                <strong>
                  {wholeEmmc
                    ? '将完整擦除目标 eMMC 用户区'
                    : '将写入' + (s.device ? ' ' + s.device + ' 的 ' : '目标设备的 ') + s.storage}
                </strong>
                <p>
                  {wholeEmmc ? '现有用户区分区和数据将被覆盖。' : '写入范围内的数据将被覆盖。'}
                  请核对设备和镜像，并备份重要数据。
                </p>
              </div>
            </div>
            <Facts rows={rows} />
          </section>
          <section className="v2w-card v2w-confirm-base">
            <Heading title="烧录计划" subtitle="烧录期间请保持供电与 USB 连接。" icon="board" />
            <div className="v2w-ready">
              <LynxIcon name="list-check" size={20} />
              <div>
                <b>烧录前将复核 USB 设备和文件指纹</b>
                <p>提交后，烧录器将检查实际介质。</p>
              </div>
            </div>
            <div className="v2w-plan">
              <ol aria-label="执行计划">
                {stages.map(([name], i) => (
                  <li key={name}>
                    <span>{i + 1}</span>
                    <b>{name}</b>
                    <div>{plan[i]}</div>
                  </li>
                ))}
              </ol>
            </div>
            {saveRecipe}
          </section>
        </div>
      </div>
      <footer className="v2w-confirm-actions">
        {confirmBlocker && (
          <span className="v2w-confirm-status" role="status">
            {confirmBlocker}
          </span>
        )}
        <div className="v2w-confirm-controls">
          <label className="v2w-scope-choice">
            <input
              type="checkbox"
              checked={scopeReviewed}
              disabled={busy}
              onChange={(event) => {
                const checked = event.target.checked;
                setScopeReviewed(checked);
                if (!checked && skipReminder) {
                  saveWriteReminder(reminderKey, false);
                  setSkipReminder(false);
                }
              }}
            />
            我已核对目标设备和烧录范围
          </label>
          <ToolButton icon="arrow-left" onClick={back} disabled={busy}>
            返回选镜像
          </ToolButton>
          <ToolButton
            icon="play"
            primary
            id="v2-confirm-flash"
            disabled={busy || !!confirmBlocker || !scopeReviewed}
            onClick={() => {
              if (skipWriteReminder(reminderKey, skipReminder)) onStart(true);
              else setReminder({ target: reviewTarget });
            }}
          >
            确认烧录
          </ToolButton>
        </div>
      </footer>
      {showReminder && (
        <WriteReminder
          eraseTarget={wholeEmmc ? s.board || s.chip || '目标设备' : undefined}
          onCancel={() => setReminder(null)}
          onConfirm={(remember) => {
            setReminder(null);
            if (remember) {
              saveWriteReminder(reminderKey, true);
              setSkipReminder(true);
            }
            onStart(true);
          }}
        />
      )}
    </div>
  );
}
function Summary({
  snapshot: s,
  task,
  compact = false,
}: {
  snapshot: V2WriteSnapshot;
  task: Task;
  compact?: boolean;
}) {
  const finished = ended(task.status);
  const plan = physicalPlan(task.evidenceLines, s.imageSize);
  const rows: Row[] = compact
    ? [
        ['plug', '目标设备', s.usb],
        ['key', '镜像指纹', <Fingerprint key="image-fingerprint" value={s.imageSha256} />],
        ['list', '烧录路线', s.route],
        ['clock', '执行时间', time(task.startedAt)],
      ]
    : [
        ['plug', '目标端口', s.usb],
        ['plug', '设备模式', s.mode],
        ['document', '镜像文件', basename(s.imagePath)],
        ['archive', '镜像大小', size(s.imageSize)],
        ['key', '镜像指纹', <Fingerprint key="image-fingerprint" value={s.imageSha256} />],
        ['list', '烧录路线', s.route],
        ['database', '目标存储', s.storage],
        ['shield', '校验策略', s.verify],
        ['play', '结束动作', s.postAction],
      ];
  if (plan)
    rows.push(
      ['database', '物理容量', size(plan.capacity)],
      ['list', '对齐写块', plan.blocks + ' × ' + size(plan.alignment) + ' · ' + size(plan.span)],
      ['shield', '末块保留', size(plan.keep)]
    );
  if (finished && !compact)
    rows.push(
      ['clock', '开始时间', time(task.startedAt)],
      ['clock', '完成时间', time(task.finishedAt)],
      [
        'runtime',
        '任务耗时',
        task.startedAt && task.finishedAt ? duration(task.finishedAt - task.startedAt) : '未报告',
      ]
    );
  return (
    <section className="v2w-card v2w-summary">
      <h3>
        <LynxIcon name="list-check" size={20} />
        {compact ? '任务详情' : finished ? '本次任务摘要' : '任务摘要'}
        {!finished && <em>执行中</em>}
        {compact && <em className="v2w-red-pill">需要重新确认</em>}
      </h3>
      {!compact && <Board snapshot={s} />}
      {plan && (
        <div className="v2w-write-range">
          <b>本次物理写块</b>
          <div
            className="v2w-range-track"
            role="img"
            aria-label={'有效载荷 ' + size(s.imageSize) + '，末块保留 ' + size(plan.keep)}
          >
            <span style={{ width: (s.imageSize / plan.span) * 100 + '%' }} />
          </div>
          <small>
            镜像 {size(s.imageSize)} · 保留 {size(plan.keep)}
          </small>
        </div>
      )}
      <Facts rows={rows} />
      {!finished && (
        <Info>
          <b>当前阶段</b>
          <br />
          {phaseLabel(task)}
          {task.details.currentPartition && ' · ' + task.details.currentPartition}
        </Info>
      )}
    </section>
  );
}
function Progress({ task, snapshot }: { task: Task; snapshot: V2WriteSnapshot }) {
  const d = task.details;
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const pct = d.progressPct == null ? null : Math.max(0, Math.min(100, d.progressPct));
  const phase = d.phase || task.phase;
  const action =
    (
      {
        writing: '正在写入系统',
        erasing: '正在擦除目标介质',
        verifying: '正在校验数据',
        preparing: '正在准备烧录',
      } as Record<string, string>
    )[phase] || phaseLabel(task);
  const bytes = d.committedBytes ?? d.writtenBytes;
  const unitLabel = bytes != null ? '已写入容量' : '已传输容量';
  const total = d.totalBytes,
    transferred = d.transferredBytes;
  const eta =
    total != null &&
    transferred != null &&
    transferred <= total &&
    d.bytesPerSecond &&
    d.bytesPerSecond > 0
      ? duration((total - transferred) / d.bytesPerSecond)
      : '—';
  const metrics: Row[] = [
    ['document', '镜像有效载荷', size(snapshot.imageSize)],
    ['runtime', '传输速度', d.bytesPerSecond != null ? size(d.bytesPerSecond) + '/s' : '—'],
    ['database', unitLabel, size(bytes ?? transferred)],
    ['clock', '当前传输剩余', eta],
    ['clock', '已用时间', task.startedAt ? duration(now / 1000 - task.startedAt) : '—'],
  ];
  return (
    <section className="v2w-card v2w-progress">
      <header className="run-heading">
        <div>
          <span className="run-status">
            <i />
            {task.status === 'queued' ? '排队中' : '烧录中'}
          </span>
          <h2>{task.status === 'queued' ? '等待烧录器响应' : action}</h2>
          <p>{[snapshot.board, snapshot.storage, snapshot.port].filter(Boolean).join(' · ')}</p>
        </div>
        {pct !== null ? (
          <strong className="run-percent">
            {Math.round(pct)}
            <small>%</small>
          </strong>
        ) : (
          <small>等待进度上报</small>
        )}
      </header>
      <div className="v2w-progress-line">
        <progress max={100} value={pct ?? undefined} aria-label="任务进度" />
        <div className="run-file">
          <span title={snapshot.imagePath}>
            <LynxIcon name="document" size={16} />
            {basename(snapshot.imagePath)}
          </span>
          {d.currentPartition && <span>当前分区 · {d.currentPartition}</span>}
        </div>
      </div>
      <Stages task={task} />
      <dl className="v2w-metrics">
        {metrics
          .filter(([, , value]) => value !== '—')
          .map(([icon, title, value]) => (
            <div key={title}>
              <LynxIcon name={icon} size={20} />
              <div>
                <dt>{title}</dt>
                <dd>{value}</dd>
              </div>
            </div>
          ))}
      </dl>
    </section>
  );
}
function Logs({
  task,
  onExport,
  compact = false,
}: {
  task: Task;
  onExport: () => void;
  compact?: boolean;
}) {
  const [auto, setAuto] = useState(true),
    [cleared, setCleared] = useState(0),
    [expanded, setExpanded] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const logs = task.logs.slice(Math.max(0, cleared - (task.logVersion - task.logs.length)));
  useEffect(() => {
    if (auto && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [auto, task.logVersion]);
  return (
    <section className={'v2w-card v2w-logs' + (compact ? ' v2w-compact' : '')}>
      <header>
        <h3>
          <LynxIcon name={compact ? 'list-check' : 'settings'} size={20} />
          {compact ? '执行日志摘要' : '执行日志（实时）'}
        </h3>
        {compact ? (
          <button
            type="button"
            aria-expanded={expanded}
            className="v2w-text-button"
            onClick={() => setExpanded((v) => !v)}
          >
            {expanded ? '收起日志' : '展开任务日志'}
          </button>
        ) : (
          <div className="v2w-tools">
            <label>
              <input type="checkbox" checked={auto} onChange={(e) => setAuto(e.target.checked)} />
              自动滚动
            </label>
            <ToolButton
              icon="delete"
              onClick={() => setCleared(task.logVersion)}
              disabled={!logs.length}
              title="清空当前视图，保留原始记录"
            >
              清空
            </ToolButton>
            <ToolButton icon="download" onClick={onExport}>
              导出日志
            </ToolButton>
          </div>
        )}
      </header>
      <div
        className={'v2w-log-body' + (expanded ? ' is-expanded' : '')}
        ref={box}
        tabIndex={0}
        aria-label="当前任务日志"
      >
        {(compact && !expanded ? logs.slice(-9) : logs).map((line, i) => (
          <div
            key={task.logVersion - logs.length + i}
            className={/error|fail|失败|错误/i.test(line) ? 'is-error' : ''}
          >
            {line}
          </div>
        ))}
        {!logs.length && <p>{cleared ? '视图已清空，原始记录仍可导出。' : '等待后端日志…'}</p>}
      </div>
    </section>
  );
}
function Results({
  task,
  storage,
  hashMismatch = false,
}: {
  task: Task;
  storage: string;
  hashMismatch?: boolean;
}) {
  const d = task.details;
  const physical = d.storageType === 'spinor' || /spi\s*nor/i.test(storage);
  const items: Array<[LynxIconName, string, ReturnType<typeof evidence>]> = [
    ['database', '镜像写入', evidence(d.writeState)],
  ];
  if (!physical) items.push(['shield', '后端校验', evidence(d.verifyState, '已通过', '待确认')]);
  if (d.physicalVerifyState || physical)
    items.push([
      'search',
      '物理回读',
      hashMismatch
        ? { label: '指纹不符', tone: 'bad' }
        : evidence(d.physicalVerifyState, '已通过', '待确认'),
    ]);
  items.push(
    [
      'play',
      d.postFlashAction === 'reboot' ? '重启指令' : '结束动作',
      evidence(d.postFlashState, '已执行', '待确认'),
    ],
    ['desktop', '烧录器启动验证', evidence(d.bootVerifyState, '已验证', '未验证')]
  );
  return (
    <ul className="v2w-results">
      {items.map(([icon, name, state]) => (
        <li key={name}>
          <span>
            <LynxIcon name={icon} size={24} />
          </span>
          <strong>{name}</strong>
          <small className={'v2w-label-' + state.tone}>{state.label}</small>
        </li>
      ))}
    </ul>
  );
}
function Success({
  task,
  snapshot,
  scope,
  acceptance,
}: {
  task: Task;
  snapshot: V2WriteSnapshot;
  scope: BootScope | null;
  acceptance: ReturnType<typeof useBootEvidence>;
}) {
  const d = task.details;
  const physical = physicalReadback(d, [...task.evidenceLines, ...task.logs], snapshot.imageSha256);
  const isNor = d.storageType === 'spinor' || /spi\s*nor/i.test(snapshot.storage);
  const verified = isNor ? physical?.matches === true : good(d.verifyState);
  const wrote = good(d.writeState);
  const boot = acceptance.report;
  const bootFailed = boot?.result === 'fail' || d.bootVerifyState === 'failed';
  const bootPassed = boot?.result === 'pass' || good(d.bootVerifyState);
  let title = '任务已结束';
  if (physical?.matches === false) title = '回读指纹与所选镜像不一致';
  else if (bootFailed) title = '任务已结束，启动验收失败';
  else if (wrote && verified) title = bootPassed ? '写入完成，启动已验证' : '烧写完成，启动待验证';
  else if (wrote) title = '镜像写入完成，校验待确认';
  return (
    <section className="v2w-card v2w-success">
      <Heading
        title={title}
        icon={physical?.matches === false ? 'warning' : 'list-check'}
        subtitle={snapshot.device + ' · ' + basename(snapshot.imagePath)}
      />
      <Results task={task} storage={snapshot.storage} hashMismatch={physical?.matches === false} />
      {physical && (
        <Facts
          rows={[
            [
              'database',
              '物理回读范围',
              physical.fullBytes == null ? '后端未报告长度' : size(physical.fullBytes),
            ],
            [
              'key',
              '回读镜像 SHA-256',
              physical.imageHash ? <Fingerprint value={physical.imageHash} /> : '未报告',
            ],
            ['shield', '镜像以外区域', physical.outsidePreserved ? '内容保持一致' : '未报告'],
          ]}
        />
      )}
      {boot ? (
        <div className={'v2w-boot-record' + (bootFailed ? ' is-failed' : '')} role="status">
          <h3>
            <LynxIcon name={boot.result === 'fail' ? 'warning' : 'check'} size={20} />
            {boot.result === 'fail'
              ? '人工启动验收失败'
              : boot.coldBoot
                ? '独立上电验收通过'
                : '人工启动验收通过'}
          </h3>
          <p>
            {boot.operator} · {time(boot.recordedAt)}
          </p>
          <code>{boot.evidence}</code>
        </div>
      ) : (
        <Info>
          {good(d.bootVerifyState)
            ? '烧录器已报告系统启动验证通过。'
            : '启动验收需核对本次目标板上新应用的标识。重启命令执行结果单独记录。'}
        </Info>
      )}
      {acceptance.error && (
        <p role="alert">
          读取启动验收记录失败：{acceptance.error}
          <button type="button" className="v2w-text-button" onClick={acceptance.refresh}>
            重新读取
          </button>
        </p>
      )}
      {scope &&
        !boot &&
        !acceptance.loading &&
        !acceptance.error &&
        physical?.matches !== false && (
          <BootEvidence
            scope={scope}
            candidateId={snapshot.candidateId}
            onSaved={acceptance.refresh}
          />
        )}
    </section>
  );
}

export interface PreflightContext {
  board: string;
  device: string;
  route: string;
  storage: string;
  imagePath: string;
  loaderPath: string;
  usb: string;
  usbId: string;
  mode: string;
}

export function WritePreflightFailure({
  context: s,
  message,
  onReconnect,
}: {
  context: PreflightContext;
  message: string;
  onReconnect: () => void;
}) {
  const disconnected = /已断开|未检测到绑定的 USB/.test(message);
  const fileChanged = /文件|镜像|Loader/i.test(message);
  const rows: Row[] = [
    ['board', '目标开发板', s.board],
    ['plug', '设备名称', s.device],
    ['plug', '上次选定的端口', <code key="usb-port">{s.usb}</code>],
    [
      'key',
      'USB 标识 / 模式',
      <code key="usb-identity">
        {s.usbId} · {s.mode}
      </code>,
    ],
    ['list', '烧录路线', s.route],
    ['database', '目标存储', s.storage],
    [
      'document',
      '系统镜像',
      <span key="image-path" title={s.imagePath}>
        {s.imagePath}
      </span>,
    ],
  ];
  if (s.loaderPath)
    rows.push([
      'document',
      'RAM Loader',
      <span key="loader-path" title={s.loaderPath}>
        {s.loaderPath}
      </span>,
    ]);
  return (
    <section className="v2w-region v2w-preflight-error" aria-label="提交前检查未通过">
      <div className="v2w-preflight-layout">
        <article className="v2w-card v2w-preflight-main">
          <Heading
            title={disconnected ? '预检时失去目标设备' : '提交前检查未通过'}
            subtitle={
              disconnected
                ? '提交前检查未通过，原先选定的 USB 目标已离线。'
                : '本次选择已保留，可根据复核结果重新准备。'
            }
            icon="shield"
          />
          <div className="v2w-preflight-alert" role="alert">
            <LynxIcon name="error" size={24} />
            <div>
              <h3>尚未擦除或写入</h3>
              <p>未提交烧录任务，未执行擦除、写入或重启。</p>
            </div>
          </div>
          <section className="v2w-preflight-stage">
            <h3>执行到哪一步</h3>
            <ol>
              <li>
                <span>选定开发板、镜像与接口</span>
                <b>已选择</b>
              </li>
              <li>
                <span>写前复核</span>
                <b className="v2w-preflight-stopped">未通过</b>
              </li>
              <li>
                <span>擦除、写入与回读</span>
                <b>未执行</b>
              </li>
              <li>
                <span>烧后动作</span>
                <b>未执行</b>
              </li>
            </ol>
          </section>
          <section className="v2w-preflight-recovery">
            <h3>恢复操作</h3>
            <p>
              {fileChanged
                ? '返回「选择系统」重新核对镜像及依赖文件，再检测目标设备。'
                : '检查 USB 下载口和数据线，让开发板进入下载模式。重新检测后，再选择实际接入的物理端口。'}
            </p>
            <button type="button" className="v2w-button v2w-primary" onClick={onReconnect}>
              <LynxIcon name="plug" size={16} />
              重新检测设备
            </button>
          </section>
        </article>
        <aside className="v2w-card v2w-preflight-detail">
          <h3>上次选定的目标</h3>
          <Facts rows={rows} />
          <h3>复核返回信息</h3>
          <code className="v2w-preflight-diagnostic">{message}</code>
        </aside>
      </div>
    </section>
  );
}
function Failure({
  task,
  onRetry,
  onExport,
}: {
  task: Task;
  onRetry: () => void;
  onExport: () => void;
}) {
  const issue = failureEvidence(task);
  return (
    <section className="v2w-card v2w-failure">
      <Heading title="烧写系统" subtitle="查看当前任务的失败阶段和设备状态。" icon="list-check" />
      <div className="v2w-failure-banner" role="alert">
        <div className="v2w-failure-title">
          <span>
            <LynxIcon name="dismiss" size={40} />
          </span>
          <div>
            <h2>{issue.title}</h2>
            <p>{issue.impact}</p>
          </div>
        </div>
        <p>
          <b>最后报告阶段</b> {phaseLabel(task)}
        </p>
        <div className="v2w-failure-error">
          <LynxIcon name="error" size={20} />
          <span>{issue.evidence}</span>
        </div>
      </div>
      <h3>
        <LynxIcon name="wrench" size={24} />
        恢复建议
      </h3>
      <p>{issue.recovery}</p>
      <Facts
        rows={[
          ['database', '镜像写入', evidence(task.details.writeState).label],
          ['shield', '物理回读', evidence(task.details.physicalVerifyState).label],
          ['play', '结束动作', evidence(task.details.postFlashState).label],
        ]}
      />
      <div className="v2w-failure-actions">
        <ToolButton icon="refresh" primary onClick={onRetry}>
          重新检测设备
        </ToolButton>
        <ToolButton icon="download" onClick={onExport}>
          导出诊断记录
        </ToolButton>
        <small>再次写入前需要重新确认。</small>
      </div>
    </section>
  );
}
export function V2Write(props: Props) {
  const { snapshot, task, onRetry, onOpenRecords } = props;
  const [exportStatus, setExportStatus] = useState('');
  const [exporting, setExporting] = useState(false);
  const scope: BootScope | null =
    task?.status === 'success' && snapshot.deviceId != null
      ? { taskId: task.id, deviceId: snapshot.deviceId, imageSha256: snapshot.imageSha256 }
      : null;
  const acceptance = useBootEvidence(scope, snapshot.candidateId);
  async function exportTask(diagnostic = false) {
    if (!task || exporting) return;
    setExporting(true);
    setExportStatus('');
    try {
      const ext = diagnostic ? 'json' : 'txt';
      const dest = await save({
        defaultPath: 'LYNX-' + task.id.replace(/[^\w-]/g, '_') + '.' + ext,
        filters: [{ name: diagnostic ? '诊断记录' : '任务日志', extensions: [ext] }],
      });
      if (!dest) return;
      const digest = JSON.stringify(
        {
          taskId: task.id,
          status: task.status,
          phase: task.phase,
          parameters: snapshot,
          startedAt: task.startedAt,
          finishedAt: task.finishedAt,
          details: task.details,
          error: task.error,
          bootAcceptance: acceptance.report,
          evidenceLines: task.evidenceLines,
          logTail: task.logs,
        },
        null,
        2
      );
      const lines = [
        'LYNX Imager · 任务日志',
        task.id,
        snapshot.device,
        snapshot.usb,
        snapshot.imagePath,
        'SHA-256 ' + snapshot.imageSha256,
        '',
        ...task.logs,
      ];
      if (task.error) lines.push(task.error);
      if (acceptance.report)
        lines.push('人工启动验收 · ' + acceptance.report.operator, acceptance.report.evidence);
      await writeTextFile(dest, diagnostic ? digest : lines.join('\n'));
      setExportStatus('已导出 ' + basename(dest));
    } catch (error) {
      setExportStatus('导出失败：' + formatErrorMessage(error));
    } finally {
      setExporting(false);
    }
  }
  let body;
  if (props.preparation)
    body = (
      <div className="v2w-layout v2w-running">
        <section className="v2w-card v2w-progress" aria-label="烧录准备">
          <header className="run-heading">
            <div>
              <span className="run-status">
                <i />
                烧录准备
              </span>
              <h2 role="status">{props.preparation}</h2>
              <p>{[snapshot.board, snapshot.storage, snapshot.port].filter(Boolean).join(' · ')}</p>
            </div>
          </header>
          <div className="v2w-progress-line">
            <progress aria-label="准备进度" />
            <div className="run-file">
              <span title={snapshot.imagePath}>
                <LynxIcon name="document" size={16} />
                {basename(snapshot.imagePath)}
              </span>
            </div>
          </div>
          <p>检查通过后自动开始烧录，请保持供电与 USB 连接。</p>
        </section>
      </div>
    );
  else if (!task?.id) body = <Confirm {...props} />;
  else if (!ended(task.status))
    body = (
      <div className="v2w-layout v2w-running">
        <Progress task={task} snapshot={snapshot} />
        <p className="run-lock">
          <LynxIcon name="lock" size={16} />
          烧录期间请保持供电与 USB 连接。
        </p>
        <details className="run-detail" key={'parameters-' + task.id}>
          <summary>
            <LynxIcon name="board" size={20} />
            设备与镜像详情
            <LynxIcon name="chevron-down" size={16} />
          </summary>
          <Summary snapshot={snapshot} task={task} />
        </details>
        <details className="run-detail" key={'log-' + task.id}>
          <summary>
            <LynxIcon name="terminal" size={20} />
            执行日志<small>{task.logs.length} 行</small>
            <LynxIcon name="chevron-down" size={16} />
          </summary>
          <Logs task={task} onExport={() => void exportTask()} />
        </details>
      </div>
    );
  else if (task.status === 'success')
    body = (
      <>
        <div className="v2w-layout v2w-done">
          <Success
            key={task.id}
            task={task}
            snapshot={snapshot}
            scope={scope}
            acceptance={acceptance}
          />
          <Summary snapshot={snapshot} task={task} />
        </div>
        <div className="v2w-success-actions" role="group" aria-label="烧录完成操作">
          <ToolButton icon="add" primary onClick={onRetry}>
            烧录另一块板
          </ToolButton>
          <ToolButton icon="board" onClick={props.onSwitchPlatform}>
            切换芯片平台
          </ToolButton>
          {onOpenRecords && (
            <ToolButton icon="document" onClick={onOpenRecords}>
              查看任务报告
            </ToolButton>
          )}
          <ToolButton icon="download" onClick={() => void exportTask()}>
            导出日志
          </ToolButton>
        </div>
      </>
    );
  else
    body = (
      <div className="v2w-layout v2w-failed">
        <Failure task={task} onRetry={onRetry} onExport={() => void exportTask(true)} />
        <div className="v2w-main-stack">
          <Summary snapshot={snapshot} task={task} compact />
          <Logs key={task.id} compact task={task} onExport={() => void exportTask()} />
          <section className="v2w-card v2w-failure-results">
            <h3>
              <LynxIcon name="settings" size={20} />
              任务状态
            </h3>
            <Results task={task} storage={snapshot.storage} />
          </section>
        </div>
      </div>
    );
  return (
    <div className="v2w-region">
      {body}
      {task?.observationError && (
        <p className="v2w-feedback" role="alert">
          读取任务状态遇到问题，正在重读。{task.observationError}
        </p>
      )}
      {exportStatus && (
        <p className="v2w-feedback" role="status">
          {exportStatus}
        </p>
      )}
    </div>
  );
}
