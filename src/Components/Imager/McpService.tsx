import { useRef, useState } from 'react';
import { LynxIcon } from '../../CoreUI';
import { CopyFeedbackButton } from '../../CoreUI/CopyFeedbackButton';
import { invokeCommand } from '../../Platform/IPC';
import type { StationSnapshot, StationJob } from '../../Platform/IPC/contracts/Station';
import { formatErrorMessage } from '../../Utils';
import { copyVerifiedText } from './imagerAIControls';
import { defaultMcpPort, mcpConnectionText, mcpPortNumber, mcpPortText } from './mcpConnection';
import { McpTokenField } from './McpTokenField';
import { McpPartitionTask } from './McpPartitionTask';
import { uiTesting, useTestMcp } from './uiTest';
import { jobLabel, jobPercent, type useStationActivity } from './useStationActivity';
import './McpService.css';

type Activity = ReturnType<typeof useStationActivity>;
type FeedProps = { activity: Activity; onHistory: () => void; onPorts: () => void };

type ServiceProps = FeedProps & {
  data?: StationSnapshot;
  readError: string;
  actionError: string;
  busy: boolean;
  run: (fn: () => Promise<unknown>) => Promise<void>;
  onSetLanAccess: (enabled: boolean) => Promise<void>;
  port: string | undefined;
  onPortChange: (port: string) => void;
};

function AgentConnection({
  endpoint,
  lanEndpoint,
  token,
  waiting,
  busy,
  run,
}: {
  endpoint: string | null;
  lanEndpoint: string | null;
  token: string | null;
  waiting: string;
  busy: boolean;
  run: ServiceProps['run'];
}) {
  const [copyError, setCopyError] = useState('');
  const [resetCount, setResetCount] = useState(0);
  const [resetDone, setResetDone] = useState(false);
  const resetDialog = useRef<HTMLDialogElement>(null);
  const address = lanEndpoint ?? endpoint;
  function resetToken() {
    resetDialog.current?.close();
    setResetDone(false);
    void run(async () => {
      await invokeCommand('station_mcp_reset_token');
      setCopyError('');
      setResetCount((count) => count + 1);
      setResetDone(true);
    });
  }
  function copy(value: string) {
    setCopyError('');
    return copyVerifiedText(Promise.resolve(value));
  }
  const showCopyError = (error: unknown) => setCopyError(formatErrorMessage(error));
  return (
    <section className="mcp-card mcp-connection" aria-labelledby="mcp-agent-title">
      <header className="mcp-card-head">
        <h2 id="mcp-agent-title">
          <LynxIcon name="terminal" />
          Agent 接入
        </h2>
        <span>Streamable HTTP</span>
      </header>
      <label htmlFor="mcp-endpoint">{lanEndpoint ? '局域网连接地址' : '连接地址'}</label>
      <div className="mcp-credential">
        <input id="mcp-endpoint" readOnly value={address ?? ''} placeholder={waiting} />
        <CopyFeedbackButton
          key={address}
          iconOnly
          label="复制地址"
          announcement="已复制地址"
          disabled={!address}
          onCopy={() => copy(address ?? '')}
          onError={showCopyError}
        />
      </div>
      {lanEndpoint && endpoint && (
        <>
          <label htmlFor="mcp-loopback">本机连接地址</label>
          <div className="mcp-credential">
            <input id="mcp-loopback" readOnly value={endpoint} />
            <CopyFeedbackButton
              iconOnly
              label="复制本机地址"
              announcement="已复制本机地址"
              onCopy={() => copy(endpoint)}
              onError={showCopyError}
            />
          </div>
        </>
      )}
      <label htmlFor="mcp-token">Bearer 令牌</label>
      <McpTokenField key={resetCount} id="mcp-token" token={token} placeholder={endpoint ? '令牌不可用' : waiting}>
        <CopyFeedbackButton
          iconOnly
          label="复制令牌"
          announcement="已复制令牌"
          disabled={busy || !token}
          onCopy={() => copy(token ?? '')}
          onError={showCopyError}
        />
      </McpTokenField>
      <div className="mcp-connection-actions">
        <CopyFeedbackButton
          key={address + '-' + resetCount}
          className="mcp-copy-connection"
          label="复制地址和令牌"
          announcement="已复制地址和令牌"
          disabled={busy || !address || !token}
          onCopy={() => copy(mcpConnectionText(address ?? '', token ?? ''))}
          onError={showCopyError}
        />
        {!uiTesting && (
          <button type="button" disabled={busy} aria-haspopup="dialog" onClick={() => resetDialog.current?.showModal()}>
            <LynxIcon name="refresh" size={16} />
            重置令牌
          </button>
        )}
      </div>
      {!uiTesting && (
        <dialog ref={resetDialog} className="saved-platform-dialog mcp-reset-dialog"
          aria-labelledby="mcp-reset-title" aria-describedby="mcp-reset-description"
          onKeyDown={(event) => event.stopPropagation()}>
          <h2 id="mcp-reset-title">重置 MCP 令牌？</h2>
          <p id="mcp-reset-description">
            旧令牌将立即失效，所有 Agent 都需更新令牌后重新连接。已共享的串口需重新授权。
          </p>
          <footer>
            <button type="button" onClick={() => resetDialog.current?.close()}>取消</button>
            <button type="button" className="mcp-confirm-reset" disabled={busy} onClick={resetToken}>确认重置</button>
          </footer>
        </dialog>
      )}
      {resetDone && !busy && (
        <p className="mcp-reset-result" role="status">
          {endpoint ? '令牌已重置，请更新 Agent 连接。' : '令牌已重置，启动服务后可复制。'}
        </p>
      )}
      <details className="mcp-help">
        <summary>Agent 调用说明</summary>
        <p>
          在客户端填写连接地址，并将请求头设为 <code>Authorization: Bearer &lt;令牌&gt;</code>。
        </p>
        {!uiTesting && <p>令牌保存在系统凭据库，重启后可继续使用。如有泄露，请重置令牌。</p>}
        <p>
            用 <code>lynx_ports</code> 查配置，再用 <code>lynx_detect</code> 按 product 列出在线设备。
            选定一台后，把 product 和该设备的 target 交给 <code>lynx_flash</code>。用 <code>lynx_job</code> 查询进度。
        </p>
        <p>RK3576 A1 保数据升级请依次调用 <code>lynx_inspect</code>、<code>lynx_plan</code>、<code>lynx_backup</code>、<code>lynx_write</code>。写入或恢复需在本页确认。用 <code>lynx_verify</code> 查看读回结果。</p>
        {!uiTesting && (
          <p>开启「电源控制」后，<code>lynx_power_read</code> 可读取已授权板子的电流、电压和功率。用 <code>lynx_ports</code> 查找 port、product 和 board 可指定一块板。仅授权读取时，<code>lynx_power</code> 无法切换电源。</p>
        )}
        {!uiTesting && (
          <p>在端口管理中开启「允许 Agent 修改串口」后，先用 <code>lynx_serial_ports</code> 核对调试板和串口，再用 <code>lynx_bind_serial</code> 保存绑定。</p>
        )}
        {!uiTesting && (
          <p>在「串口管理」打开并共享串口。用 <code>lynx_serial_sessions</code> 查看共享会话，<code>lynx_serial_read</code> 读取输出。选择「可收发」后，Agent 还可用 <code>lynx_serial_write</code> 发送命令。</p>
        )}
        <p>
          开发板还没进入下载模式时，调用 <code>lynx_boot_mode_guide</code>{' '}
          查询对应芯片的串口和按键步骤。
        </p>
      </details>
      {copyError && (
        <p className="feed-error" role="alert">
          {copyError}
        </p>
      )}
    </section>
  );
}

export function McpService({
  data,
  readError,
  actionError,
  busy,
  run,
  onSetLanAccess,
  port,
  onPortChange,
  activity,
  onPorts,
  onHistory,
}: ServiceProps) {
  const [pendingState, setPendingState] = useState('');
  const [pendingLan, setPendingLan] = useState<boolean | null>(null);
  const [lanActionError, setLanActionError] = useState('');
  const endpoint = readError ? null : (data?.endpoint ?? null);
  const lanEndpoint = readError ? null : (data?.lanEndpoint ?? null);
  const lanEnabled = pendingLan ?? data?.lanEnabled ?? false;
  const lanError = readError ? null : data?.lanError;
  const startupPort = data?.mcpStartupPort ?? null;
  const portText = mcpPortText(endpoint, port ?? String(startupPort ?? data?.mcpManualPort ?? defaultMcpPort));
  const portNumber = mcpPortNumber(portText);
  const state = readError
    ? '状态未知'
    : pendingState || (!data ? '读取中' : endpoint ? '监听中' : '未启动');
  const waiting = readError ? '暂时无法读取连接信息' : !data ? '正在读取…' : '启动服务后可用';
  const client = activity.data?.lastClient;

  async function setLanEnabled(enabled: boolean) {
    setPendingLan(enabled);
    setLanActionError('');
    try {
      await onSetLanAccess(enabled);
    } catch (e) {
      setLanActionError(formatErrorMessage(e));
    } finally {
      setPendingLan(null);
    }
  }

  async function setServiceEnabled(enable: boolean) {
    if (portNumber === null) return;
    setPendingState(enable ? '正在启动…' : '正在停止…');
    try {
      await run(() => invokeCommand('station_mcp', { enable, port: uiTesting && enable ? 0 : portNumber }));
    } finally {
      setPendingState('');
    }
  }

  useTestMcp(data, busy || !!pendingState, readError, actionError, setServiceEnabled);
  return (
    <section className="station-panel mcp-service" aria-labelledby="mcp-service-title">
      <header className="station-heading">
        <h1 id="mcp-service-title">MCP 烧录接口</h1>
        <label
          className="mcp-startup-control"
          title={startupPort === null ? undefined : `启动时监听端口 ${startupPort}`}
        >
          随软件启动
          <input
            className="mcp-switch"
            type="checkbox"
            role="switch"
            checked={startupPort !== null}
            disabled={busy || !data || !!readError || (startupPort === null && portNumber === null)}
            onChange={(e) => {
              const nextPort = e.target.checked ? portNumber : null;
              void run(() => invokeCommand('station_mcp_startup', { port: nextPort }));
            }}
          />
        </label>
      </header>
      {endpoint && <McpPartitionTask />}
      <div className="mcp-dashboard">
        <section className="mcp-card mcp-listener" aria-labelledby="mcp-listener-title">
          <header className="mcp-card-head">
            <h2 id="mcp-listener-title">
              <LynxIcon name="desktop" />
              MCP 服务
            </h2>
            <span
              id="mcp-service-state"
              className="service-state"
              role="status"
              data-error={!!readError}
              data-on={!!endpoint}
            >
              {state}
            </span>
          </header>
          <label htmlFor="mcp-port">监听端口</label>
          <div className="mcp-listen-actions">
            <div className="mcp-local-address">
              <span>127.0.0.1</span>
              <b>:</b>
              <input
                type="number"
                id="mcp-port"
                min={1}
                max={65535}
                value={portText}
                disabled={!!endpoint || busy || !data || !!readError}
                onChange={(e) => onPortChange(e.target.value)}
              />
            </div>
            <button
              type="button"
              className="mcp-service-toggle"
              data-on={!!endpoint}
              aria-describedby="mcp-service-state"
              aria-busy={!!pendingState || undefined}
              disabled={busy || !!pendingState || !data || !!readError || portNumber === null}
              onClick={() => void setServiceEnabled(!endpoint)}
            >
              <span className="mcp-service-toggle-icon" aria-hidden="true">
                <LynxIcon name="play" size={16} />
                <LynxIcon name="stop" size={16} />
              </span>
              {pendingState || (endpoint ? '停止 MCP 服务' : '启动 MCP 服务')}
            </button>
          </div>
          {!endpoint && portNumber === null && (
            <p className="mcp-port-error" role="status">
              请输入 1 到 65535 之间的整数。
            </p>
          )}
          {data?.mcpStartupError && (
            <p className="feed-error" role="alert">
              MCP 服务自动启动失败：{data.mcpStartupError}
            </p>
          )}
          <label className="mcp-setting-control">
            <span>
              <strong>局域网访问</strong>
              <small id="mcp-lan-description">
                {lanEndpoint
                  ? '同一 IPv4 子网的 Agent 可通过局域网地址连接。'
                  : lanEnabled && !endpoint
                    ? '启动服务后开放局域网连接。'
                    : '允许同一 IPv4 子网的 Agent 连接。'}
              </small>
            </span>
            <input
              className="mcp-switch"
              type="checkbox"
              role="switch"
              aria-label="局域网访问"
              aria-describedby="mcp-lan-description"
              checked={lanEnabled}
              disabled={busy || pendingLan !== null || !data || !!readError}
              onChange={(e) => void setLanEnabled(e.target.checked)}
            />
          </label>
          {lanActionError && <p className="feed-error" role="alert">{lanActionError}</p>}
          {lanError && (
            <div className="mcp-lan-error">
              <p className="feed-error" role="alert">
                {lanError}
              </p>
              <button type="button" disabled={busy || pendingLan !== null} onClick={() => void setLanEnabled(true)}>
                重试局域网监听
              </button>
            </div>
          )}
          <dl className="mcp-facts">
            <dt>烧录授权</dt>
            <dd>
              <button onClick={onPorts} className="mcp-port-link">
                {activity.data && !activity.error
                  ? activity.data.authorizedProducts
                    ? `${activity.data.authorizedProducts} 个配置 · ${activity.data.authorizedPorts} 个固定口`
                    : `${activity.data.authorizedPorts} 个已授权`
                  : '管理端口'}
                <LynxIcon name="chevron-right" size={16} />
              </button>
            </dd>
            <dt>最近接入</dt>
            <dd title={client ? new Date(client.at * 1000).toLocaleString() : undefined}>
              {activity.error || !activity.data ? '—' : client ? client.name : '暂无客户端'}
              {client && !activity.error && <time>{clock(client.at)}</time>}
            </dd>
          </dl>
          {(readError || actionError) && (
            <p className="feed-error" role="alert">
              {readError || actionError}
            </p>
          )}
        </section>
        <AgentConnection
          key={endpoint ?? 'offline'}
          endpoint={endpoint}
          lanEndpoint={lanEndpoint}
          token={endpoint ? (data?.token ?? null) : null}
          waiting={waiting}
          busy={busy || !!pendingState || pendingLan !== null || !data || !!readError}
          run={run}
        />
        <ActivityFeed activity={activity} onHistory={onHistory} onPorts={onPorts} />
      </div>
    </section>
  );
}

const clock = (stamp: number) =>
  new Date(stamp * 1000).toLocaleTimeString([], {
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

function ActivityRow({ job }: { job: StationJob }) {
  const running = job.status === 'running';
  const percent = jobPercent(job);
  const success = job.status === 'success';
  return (
    <details className="agent-job" data-status={job.status}>
      <summary>
        <span className="job-icon">
          <LynxIcon name={running ? 'plug' : success ? 'check-circle' : 'error'} size={20} />
        </span>
        <span className="job-info">
          <strong>
            {job.port} <i>/</i> {job.product}
          </strong>
          <small title={job.image}>{fileName(job.image)}</small>
        </span>
        <span className="job-phase">
          {jobLabel(job)} {running && percent !== null && <b>{percent}%</b>}
          {running && (
            <progress aria-label={job.port + ' 烧录进度'} max={100} value={percent ?? undefined} />
          )}
        </span>
        <time>{clock(job.finished ?? job.started)}</time>
        <LynxIcon name="chevron-down" size={16} />
      </summary>
      {job.detail && <p className="job-detail">{job.detail}</p>}
      <dl>
        <dt>任务 ID</dt>
        <dd>{job.id}</dd>
        <dt>镜像路径</dt>
        <dd>{job.image}</dd>
        {job.sha && (
          <>
            <dt>SHA-256</dt>
            <dd>{job.sha}</dd>
          </>
        )}
        <dt>开始时间</dt>
        <dd>{new Date(job.started * 1000).toLocaleString()}</dd>
        {job.finished != null && (
          <>
            <dt>结束时间</dt>
            <dd>{new Date(job.finished * 1000).toLocaleString()}</dd>
          </>
        )}
      </dl>
    </details>
  );
}

function ActivityFeed({ activity, onHistory, onPorts }: FeedProps) {
  const { data, error, refresh: onRefresh } = activity;
  const active = data?.jobs.filter((j) => j.finished === null) ?? [];
  const recent = data?.jobs.filter((j) => j.finished !== null) ?? [];
  const ready = Boolean(data?.endpoint);
  return (
    <section className="agent-feed" data-executing={active.length > 0} aria-label="MCP 烧录活动">
      <header>
        <h2 id="mcp-activity-title">MCP 烧录活动</h2>
        <button onClick={onHistory}>
          烧录记录 <LynxIcon name="chevron-right" size={16} />
        </button>
      </header>
      {error && (
        <p className="feed-error" role="alert">
          状态同步失败 · {error} <button onClick={onRefresh}>重试</button>
        </p>
      )}
      {data?.lastRejection && (
        <p className="rejected-request">
          <LynxIcon name="warning" size={16} />
          <span>
            最近拒绝的请求 · {data.lastRejection.port} · {data.lastRejection.reason}
          </span>
          <time>{clock(data.lastRejection.at)}</time>
        </p>
      )}
      {active.length > 0 ? (
        <div className="active-jobs">
          <h3>
            <i />
            执行中 <span>{active.length}</span>
          </h3>
          <div className="active-job-grid">
            {active.map((j) => (
              <ActivityRow key={j.id} job={j} />
            ))}
          </div>
        </div>
      ) : (
        !error && (
          <div className="feed-empty">
            <span className="feed-idle-icon">
              <LynxIcon name="flow" size={24} />
            </span>
            <div>
              <strong>
                {!data
                  ? '正在读取任务…'
                  : ready
                    ? '等待 Agent 提交烧录任务'
                    : '当前没有 MCP 烧录任务'}
              </strong>
              <p>
                {!data
                  ? '正在同步本机烧录记录。'
                  : !data.authorizedPorts && !data.authorizedProducts
                    ? '在「端口管理」中授权后，Agent 即可使用对应的烧录端口。'
                    : ready
                      ? '收到任务后，这里会显示目标端口、烧录阶段和进度。'
                      : '启动本机服务后可接收 Agent 任务。'}
              </p>
            </div>
            {data && !data.authorizedPorts && !data.authorizedProducts && (
              <button className="idle-ports" onClick={onPorts}>
                管理端口 <LynxIcon name="chevron-right" size={16} />
              </button>
            )}
          </div>
        )
      )}
      {recent.length > 0 && (
        <div className="recent-jobs">
          <h3>最近结果</h3>
          {recent.map((j) => (
            <ActivityRow key={j.id} job={j} />
          ))}
        </div>
      )}
    </section>
  );
}
