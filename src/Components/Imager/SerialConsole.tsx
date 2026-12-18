import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand } from '../../Platform/IPC';
import type {
  ConsoleAction,
  ConsoleOutput,
  ConsoleSession,
  ResolvedSerialPort,
  SerialAccess,
} from '../../Platform/IPC/Commands';
import type { StationSnapshot } from '../../Platform/IPC/contracts/Station';
import { formatErrorMessage } from '../../Utils';
import { debugBoardLabel, stationPortLabel } from './stationPortLabel';
import './SerialConsole.css';

const speeds = [
  9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600, 1000000, 1500000, 2000000, 3000000,
];
const accessNames = { off: '关闭', read: '只读', readWrite: '可收发' } as const;
const endings = { CRLF: '\r\n', LF: '\n', CR: '\r', 无换行: '' };
const maxText = 128 * 1024;
// Strip ANSI color / cursor escapes, including sequences split across reads.
const terminalCodes = new RegExp(String.fromCharCode(27) + '\\[[0-?]*[ -/]*[@-~]', 'g');
// Keep only display cutoffs across workspace navigation. Never cache serial text here.
const cleared = new Map<string, number>();

function deviceLabel(device: ResolvedSerialPort | undefined, station?: StationSnapshot) {
  if (!device) return '';
  for (const [owner, port] of Object.entries(station?.ports ?? {})) {
    const boards = port.boards?.[port.selected] ?? [];
    const board = boards.find(
      ({ serial: id }) =>
        id &&
        id.port === device.name &&
        id.vid === device.vid &&
        id.pid === device.pid &&
        (!id.serialNumber || id.serialNumber === device.serialNumber) &&
        (id.interfaceNumber == null || id.interfaceNumber === device.interfaceNumber)
    );
    if (board) {
      return [
        stationPortLabel(owner),
        port.selected,
        boards.length > 1 && debugBoardLabel(board.name),
      ]
        .filter(Boolean)
        .join(' · ');
    }
  }
  return device.description || device.manufacturer || '本机串口';
}

function describe(error: unknown) {
  const message = formatErrorMessage(error);
  if (/PORT_BUSY|already open/.test(message)) return '串口已被占用，请先关闭其他串口连接。';
  if (message.includes('PORT_GONE')) return '串口已离线，请检查接线并刷新。';
  return message.replace(/^SERIAL_[A-Z_]+ · /, '');
}

function deviceInfo(device: ResolvedSerialPort | undefined) {
  if (!device) return '';
  const hex = (n: number) => n.toString(16).toUpperCase().padStart(4, '0');
  return [
    device.description,
    device.manufacturer,
    device.vid || device.pid ? 'VID ' + hex(device.vid) + ' · PID ' + hex(device.pid) : '',
    device.interfaceNumber == null ? '' : 'USB 接口 ' + device.interfaceNumber,
    '8N1 · 无流控',
  ]
    .filter(Boolean)
    .join('\n');
}

function emptyBuffer(sessionId = '', cursor = 0) {
  return { sessionId, cursor, decoder: new TextDecoder(), text: '' };
}

function append(log: ReturnType<typeof emptyBuffer>, page: ConsoleOutput) {
  if (page.lost) {
    log.decoder = new TextDecoder();
    log.text += '\n[较早的输出已超出缓存]\n';
  }
  for (const { source, data } of page.frames) {
    const bytes = Uint8Array.from(data);
    if (source === 'rx') {
      log.text += log.decoder.decode(bytes, { stream: true });
    } else {
      const line = new TextDecoder().decode(bytes).replace(/[\r\n]+$/, '');
      log.text += '\n[' + (source === 'agent' ? 'Agent' : '本机') + ' 发送] ' + line + '\n';
    }
  }
  log.cursor = page.nextCursor;
  if (page.frames.length) log.text = log.text.replace(terminalCodes, '').slice(-maxText);
}

function count(value: number) {
  return value < 1024
    ? value + ' B'
    : value < 1048576
      ? (value / 1024).toFixed(1) + ' KiB'
      : (value / 1048576).toFixed(1) + ' MiB';
}

interface Props {
  station?: StationSnapshot;
  stationError: string;
  onOpenMcp: () => void;
}

export function SerialConsole({ station, stationError, onOpenMcp }: Props) {
  const [devices, setDevices] = useState<ResolvedSerialPort[]>([]);
  const [sessions, setSessions] = useState<ConsoleSession[]>([]);
  const [chosen, choose] = useState('');
  const [speedsByPort, setSpeeds] = useState<Record<string, number>>({});
  const [scan, setScan] = useState(0);
  const [scanning, setScanning] = useState(true);
  const [busy, setBusy] = useState(false);
  const [revision, refresh] = useState(0);
  const [error, setError] = useState('');
  const [scanError, setScanError] = useState('');
  const [viewError, setViewError] = useState('');
  const [paused, pause] = useState(false);
  const [draft, setDraft] = useState('');
  const [ending, setEnding] = useState<keyof typeof endings>('CRLF');
  const [display, setDisplay] = useState({ sessionId: '', text: '' });
  const buffer = useRef(emptyBuffer());
  const screen = useRef<HTMLPreElement>(null);
  const follow = useRef(true);

  const names = Array.from(
    new Set([...devices.map((d) => d.name), ...sessions.map((s) => s.port)])
  ).sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  const port = names.includes(chosen) ? chosen : sessions[0]?.port || names[0] || '';
  const device = devices.find((d) => d.name === port);
  const session = sessions.find((s) => s.port === port);
  const online = !!session?.connected;
  const access = online ? session.access : 'off';
  const logText = session && display.sessionId === session.sessionId ? display.text : '';
  const mcp = !!station?.endpoint && !stationError;
  const lan = !!station?.lanEnabled;
  const alert = error || viewError || scanError || stationError;

  useEffect(() => {
    let active = true;
    setScanning(true);
    invokeCommand('serial_list_ports')
      .then((items) => {
        if (!active) return;
        setDevices(items);
        setScanError('');
      })
      .catch((e) => {
        if (active) setScanError(describe(e));
      })
      .finally(() => {
        if (active) setScanning(false);
      });
    return () => {
      active = false;
    };
  }, [scan]);

  // Poll only the visible console. Background sessions continue receiving in Rust.
  useEffect(() => {
    let current = true;
    let timer = 0;
    async function poll() {
      let delay = 400;
      const previous = buffer.current;
      try {
        const { sessions: open, output } = await invokeCommand('serial_console_view', {
          port: paused ? null : port || null,
          sessionId: previous.sessionId || null,
          cursor: previous.cursor,
        });
        if (!current || previous !== buffer.current) return;
        setViewError('');
        for (const key of cleared.keys()) {
          if (!open.some((s) => s.sessionId === key)) cleared.delete(key);
        }
        setSessions(open);
        if (output) {
          const changed = previous.sessionId !== output.sessionId;
          const log = changed
            ? emptyBuffer(output.sessionId, cleared.get(output.sessionId))
            : previous;
          buffer.current = log;
          if (!changed || !log.cursor) append(log, output);
          if (changed || output.frames.length || output.lost) {
            setDisplay({ sessionId: log.sessionId, text: log.text });
          }
          delay = output.hasMore || changed ? 5 : 120;
        }
      } catch (e) {
        if (current) setViewError(describe(e));
        delay = 1200;
      } finally {
        if (current) timer = window.setTimeout(poll, delay);
      }
    }
    void poll();
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [port, paused, revision]);

  useLayoutEffect(() => {
    if (screen.current && follow.current) screen.current.scrollTop = screen.current.scrollHeight;
  }, [logText]);

  function select(name: string) {
    if (name === port) return;
    setError('');
    setDraft('');
    pause(false);
    follow.current = true;
    choose(name);
  }

  async function act(action: ConsoleAction) {
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      await invokeCommand('serial_console_action', { action });
      if (action.kind === 'send') setDraft('');
      if (action.kind === 'open' || action.kind === 'close') {
        if (action.kind === 'close') cleared.delete(action.sessionId);
        choose(port);
        pause(false);
        setDraft('');
        follow.current = true;
        buffer.current = emptyBuffer();
        setDisplay({ sessionId: '', text: '' });
      }
    } catch (e) {
      setError(describe(e));
    } finally {
      refresh((n) => n + 1);
      setBusy(false);
    }
  }

  function clear() {
    if (!session) return;
    cleared.set(session.sessionId, session.endCursor);
    buffer.current = emptyBuffer(session.sessionId, session.endCursor);
    setDisplay({ sessionId: session.sessionId, text: '' });
    follow.current = true;
  }

  const target = { port, sessionId: session?.sessionId ?? '' };
  const speed = session?.baudRate ?? speedsByPort[port] ?? 115200;
  const sendText = draft + endings[ending];
  const allowed = online && !busy && !!sendText && !viewError;
  const label = deviceLabel(device, station);

  return (
    <section className="uart-page" aria-label="串口管理">
      <header className="uart-title">
        <h1>串口管理</h1>
        <button onClick={onOpenMcp} className="uart-mcp">
          <i className={mcp ? 'is-online' : ''} />
          {stationError ? 'MCP 状态未知' : mcp ? 'MCP 已启动' : 'MCP 未启动'}
          <LynxIcon name="chevron-right" size={16} />
        </button>
      </header>
      {alert && <p role="alert">{alert}</p>}
      <div className="uart-body">
        <section className="uart-devices" aria-label="本机串口">
          <header>
            <h2>
              本机串口 <small>{names.length}</small>
            </h2>
            <button
              onClick={() => {
                setError('');
                setScan((n) => n + 1);
              }}
              disabled={scanning || busy}
              aria-label="刷新串口"
              title="刷新串口"
            >
              <LynxIcon name="refresh" size={20} />
            </button>
          </header>
          <div className="uart-list">
            {names.map((name) => {
              const item = sessions.find((s) => s.port === name);
              const detail = deviceLabel(
                devices.find((d) => d.name === name),
                station
              );
              return (
                <button
                  key={name}
                  aria-pressed={name === port}
                  disabled={busy}
                  onClick={() => select(name)}
                >
                  <span>
                    <i className={item?.connected ? 'is-online' : ''} />
                    {name}
                    {item && (
                      <small>
                        {!item.connected
                          ? '已断开'
                          : item.access === 'off'
                            ? '已打开'
                            : accessNames[item.access]}
                      </small>
                    )}
                  </span>
                  <small title={detail}>{detail || '设备已离线'}</small>
                </button>
              );
            })}
            {!names.length && (
              <p>{scanning ? '正在查找串口…' : '未发现串口，请连接设备后刷新。'}</p>
            )}
          </div>
        </section>
        <div className="uart-detail">
          <div className="uart-connect">
            <div>
              <strong title={deviceInfo(device)}>{port || '等待连接'}</strong>
              <small title={label}>{label || '串口未连接'}</small>
            </div>
            <label>
              波特率
              <select
                value={speed}
                disabled={!!session || busy || !device}
                onChange={(e) => {
                  const value = Number(e.target.value);
                  setSpeeds((prev) => ({ ...prev, [port]: value }));
                }}
              >
                {speeds.map((rate) => (
                  <option key={rate}>{rate}</option>
                ))}
              </select>
            </label>
            <button
              className={session ? '' : 'primary'}
              disabled={busy || (!device && !session)}
              onClick={() => {
                if (session) void act({ kind: 'close', ...target });
                else if (device) void act({ kind: 'open', device, baudRate: speed });
              }}
            >
              <LynxIcon name={session ? 'disconnect' : 'plug'} size={20} />
              {session ? '关闭串口' : '打开串口'}
            </button>
          </div>
          <div className="uart-share">
            <div>
              <h2>
                <LynxIcon name="agent" size={20} />
                Agent 共享
              </h2>
              <small>
                {!online
                  ? '打开串口后可单独授权'
                  : !mcp
                    ? '请先在 MCP 接口启动服务'
                    : (lan ? '含局域网已授权客户端' : '仅限本机 MCP 客户端') +
                      (access === 'readWrite'
                        ? '，可发送命令'
                        : access === 'read'
                          ? '，仅查看新输出'
                          : '，关闭串口后失效')}
              </small>
            </div>
            <div role="group" aria-label="Agent 共享权限">
              {(Object.keys(accessNames) as SerialAccess[]).map((mode) => (
                <button
                  key={mode}
                  aria-pressed={mode === access}
                  title={
                    mode === 'readWrite' ? '允许 Agent 发送串口命令，可能改变设备状态' : undefined
                  }
                  disabled={busy || !online || (mode !== 'off' && (!mcp || !!viewError))}
                  onClick={() =>
                    mode !== access && void act({ kind: 'share', ...target, access: mode, lan })
                  }
                >
                  {accessNames[mode]}
                </button>
              ))}
            </div>
          </div>
          <section className="uart-terminal" aria-label="串口输出">
            <header>
              <h2>
                <LynxIcon name="terminal" size={20} />
                串口输出
              </h2>
              <small>
                RX {count(session?.rx ?? 0)}
                {' · '}TX {count(session?.tx ?? 0)}
              </small>
              <button
                disabled={!session}
                onClick={() => {
                  follow.current = true;
                  pause(!paused);
                }}
              >
                <LynxIcon name={paused ? 'play' : 'pause'} size={16} />
                {paused ? '继续' : '暂停'}
              </button>
              <button onClick={clear} disabled={!session} title="仅清空本机显示">
                <LynxIcon name="broom" size={16} />
                清屏
              </button>
            </header>
            <pre
              ref={screen}
              tabIndex={0}
              aria-label="串口日志"
              onScroll={(e) => {
                const el = e.currentTarget;
                follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 18;
              }}
            >
              {logText || (
                <span>
                  {!session
                    ? '打开串口后，设备输出将显示在这里。'
                    : !online
                      ? '串口已断开'
                      : paused
                        ? '显示已暂停'
                        : '等待设备输出…'}
                </span>
              )}
            </pre>
            {session && (!online || paused) && (
              <div role="status">
                {online
                  ? '显示已暂停，后台仍在接收'
                  : '连接已断开，共享已停止。请关闭串口后重新连接。'}
              </div>
            )}
          </section>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              if (allowed) void act({ kind: 'send', ...target, text: sendText });
            }}
          >
            <input
              aria-label="发送内容"
              value={draft}
              disabled={!online}
              readOnly={busy}
              autoComplete="off"
              spellCheck={false}
              maxLength={4096}
              onChange={(e) => setDraft(e.target.value)}
              placeholder="输入命令，按 Enter 发送"
            />
            <select
              aria-label="行尾"
              disabled={!online || busy}
              value={ending}
              onChange={(e) => setEnding(e.target.value as keyof typeof endings)}
            >
              {Object.keys(endings).map((name) => (
                <option key={name}>{name}</option>
              ))}
            </select>
            <button className="primary" disabled={!allowed}>
              发送
            </button>
          </form>
        </div>
      </div>
    </section>
  );
}
