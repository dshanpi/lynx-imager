import { open } from '@tauri-apps/plugin-dialog';
import { useEffect, useRef, useState } from 'react';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand, subscribeEvent } from '../../Platform/IPC';
import type {
  A1Action,
  A1Export,
  A1Inspection,
  A1Preview,
  A1Record,
  A1Selection,
} from '../../Platform/IPC/contracts/Workbench';
import { formatErrorMessage } from '../../Utils';
import './A1Partitions.css';

type Device = { key: string; loader: boolean };
type Progress = { stage: string; done: number; total: number };
const modes = [
  ['both', '系统和启动分区', 'p2 → p1'],
  ['p2', '仅系统分区', 'p2'],
  ['p1', '仅启动分区', 'p1'],
] as const;
function size(sectors: number) {
  const mib = sectors / 2048;
  return mib >= 1024 ? Number((mib / 1024).toFixed(2)) + ' GiB' : Number(mib.toFixed(2)) + ' MiB';
}
function label(selection: A1Selection) {
  return modes.find(([value]) => value === selection)?.[2];
}

function Partitions({
  info,
  selection,
  restore,
}: {
  info: A1Inspection;
  selection: A1Selection | null;
  restore: boolean;
}) {
  const { table } = info;
  return (
    <div className="a1-table">
      <div className="a1-row">
        <span>分区</span>
        <span>文件系统</span>
        <span>起始 LBA</span>
        <span>容量</span>
        <span>操作</span>
      </div>
      {table.partitions.map((p) => {
        const name = 'p' + p.index;
        const selected =
          (table.compatible || restore) &&
          (name === 'p1' || name === 'p2') &&
          (selection === 'both' || selection === name);
        return (
          <div className="a1-row" key={name} data-write={selected}>
            <strong>
              {name} {p.name}
            </strong>
            <span>{p.fs}</span>
            <span>{p.start}</span>
            <span>{size(p.end - p.start)}</span>
            <strong>{selected ? (restore ? '恢复' : '写入') : '保留'}</strong>
          </div>
        );
      })}
      {(table.compatible || restore) && (
        <div className="a1-lock">
          <LynxIcon name="info" size={16} />
          保留原分区表、32 MiB 引导区、32 MiB 间隙及整个 p3 数据盘
        </div>
      )}
    </div>
  );
}

function Report({ record, expected }: { record: A1Record; expected?: Record<string, string> }) {
  const checked = Object.entries(record.journal.verified);
  return (
    <>
      <div className="a1-path">
        备份位置 <span>{record.path}</span>
      </div>
      <details>
        <summary>查看 SHA-256 校验明细</summary>
        {Object.entries(record.backup.hashes).map(([name, value]) => (
          <div className="a1-digests" key={name}>
            <strong>{name}</strong>
            <code>原始　{value}</code>
            {expected && <code>预期　{expected[name]}</code>}
            {!!checked.length && <code>读回　{record.journal.verified[name]}</code>}
          </div>
        ))}
      </details>
    </>
  );
}

export function A1Partitions() {
  const dialog = useRef<HTMLDialogElement>(null);
  const ticket = useRef('');
  const busy = useRef(false);
  const [devices, setDevices] = useState<Device[]>([]);
  const [key, setKey] = useState('');
  const [info, setInfo] = useState<A1Inspection>();
  const [preview, setPreview] = useState<A1Preview>();
  const [result, setResult] = useState<A1Record>();
  const [exported, setExported] = useState<A1Export>();
  const [selection, setSelection] = useState<A1Selection>('both');
  const [path, setPath] = useState('');
  const [error, setError] = useState('');
  const [working, setWorking] = useState('');
  const [progress, setProgress] = useState<Progress>();
  const [confirmation, setConfirmation] = useState('');
  const [ack, setAck] = useState(false);
  const [stopping, setStopping] = useState(false);
  function release() {
    const token = ticket.current;
    ticket.current = '';
    if (token) void invokeCommand('imager_a1_cancel', { token }).catch(() => {});
  }
  useEffect(() => {
    const off = subscribeEvent('imager-a1-progress', (v) => {
      if (busy.current) setProgress(v);
    }).catch(() => () => {});
    return () => {
      release();
      void off.then((stop) => stop());
    };
  }, []);
  async function run(name: string, op: () => Promise<void>) {
    if (busy.current) return;
    busy.current = true;
    setWorking(name);
    setProgress(undefined);
    setError('');
    setStopping(false);
    try {
      await op();
    } catch (e) {
      release();
      setError(formatErrorMessage(e));
    } finally {
      busy.current = false;
      setWorking('');
      if (!dialog.current?.open) release();
      if (dialog.current) dialog.current.querySelector('.emmc-body')?.scrollTo(0, 0);
    }
  }
  function scan() {
    void run('检测下载设备', async () => {
      release();
      setInfo(undefined);
      setDevices([]);
      setPreview(undefined);
      setResult(undefined);
      setExported(undefined);
      setConfirmation('');
      setAck(false);
      setKey('');
      setPath('');
      setSelection('both');
      setDevices(
        (await invokeCommand('imager_usb_targets', {})).filter(
          (d) => d.vendor === 'rockchip' && d.pid === 0x350e
        )
      );
    });
  }
  function inspect(device: Device) {
    void run('读取 eMMC 分区', async () => {
      const data = await invokeCommand('imager_a1_inspect', { key: device.key });
      ticket.current = data.token;
      setInfo(data);
      setKey(device.key);
    });
  }
  function prepare(request: A1Action) {
    void run(request.action === 'restore' ? '核对恢复备份' : '核对镜像和备份分区', async () => {
      const data = await invokeCommand('imager_a1_prepare', { token: ticket.current, request });
      ticket.current = data.token;
      if (data.plan.selection) setPreview(data);
      else setResult(data.plan.record);
    });
  }
  function exportPartition(partition: number) {
    void run('备份分区 p' + partition, async () => {
      setExported(await invokeCommand('imager_a1_export', { token: ticket.current, partition }));
      ticket.current = '';
    });
  }
  function execute() {
    if (info?.read_only || !preview?.token || !ack || confirmation !== 'A1 ' + key) return;
    void run('执行分区计划', async () => {
      const data = await invokeCommand('imager_a1_execute', {
        token: ticket.current,
        digest: preview.digest,
        confirmation,
        acknowledged: ack,
      });
      ticket.current = '';
      setResult(data);
    });
  }
  async function choose() {
    try {
      const file = await open({
        multiple: false,
        directory: false,
        filters: [{ name: 'A1 · IMG / IMG.GZ', extensions: ['img', 'gz'] }],
      });
      if (file) setPath(file);
    } catch (e) {
      setError(formatErrorMessage(e));
    }
  }
  const backups =
    info?.records.filter(
      (r) =>
        r.backup.identity === info.identity &&
        ['UPDATED', 'NEEDS_RECOVERY'].includes(r.journal.status)
    ) ?? [];
  const pending = backups.find((r) => r.journal.status === 'NEEDS_RECOVERY');
  const restore = preview?.plan.restore ?? false;
  const scope = preview?.plan.selection ?? selection;
  const canPrepare = info?.table.compatible && !pending;
  const finished = !!error || !!result || !!exported;
  const title = error
    ? '操作未完成'
    : exported
      ? '分区备份已校验'
      : result
        ? {
            BACKED_UP: '备份已校验',
            RESTORED: '分区已恢复',
            UPDATED: '写入和读回校验完成',
            NEEDS_RECOVERY: '等待恢复',
          }[result.journal.status]
        : working ||
          (preview
            ? info?.read_only
              ? '只读预览 · 备份已校验'
              : restore
                ? '确认恢复分区'
                : '确认分区升级'
            : info
              ? '核对分区与镜像'
              : '选择下载设备');
  return (
    <div className="emmc-maintenance a1-maintenance">
      <button
        className="emmc-launch a1-launch"
        type="button"
        onClick={() => {
          dialog.current?.showModal();
          scan();
        }}
      >
        <LynxIcon name="database" size={16} /> A1 分区升级 <span>保留数据盘</span>
      </button>
      <dialog
        className="emmc-dialog a1-dialog"
        ref={dialog}
        aria-labelledby="a1-heading"
        onCancel={(e) => {
          if (busy.current) e.preventDefault();
        }}
        onClose={release}
      >
        <header className="emmc-head">
          <div className="emmc-symbol">
            <LynxIcon name="database" size={24} />
          </div>
          <div>
            <h2 id="a1-heading">{title}</h2>
            <p>DshanPi A1 · RK3576 · OpenWrt {key && ' · USB ' + key + ' · Loader'}</p>
          </div>
          <span className="a1-badge">联调版</span>
        </header>
        <div className="emmc-body" aria-live="polite">
          {working ? (
            <>
              <div className="emmc-section-title">
                <strong>{progress?.stage ?? '正在准备'}</strong>
                {progress && <span>{Math.floor((100 * progress.done) / progress.total)}%</span>}
              </div>
              <progress max={progress?.total || 1} value={progress?.done} />
              <p className="emmc-hint">完整读取 p3 可能耗时较长。请保持供电与 USB 连接。</p>
            </>
          ) : error ? (
            <>
              <p role="alert" className="a1-risk">
                {error}
              </p>
              {preview && <Report record={preview.plan.record} expected={preview.plan.expected} />}
            </>
          ) : exported ? (
            <>
              <p className="a1-lock">
                已保存 p{exported.partition} · {size(exported.bytes / 512)}，没有写入设备。
              </p>
              <div className="a1-path">
                备份位置<span>{exported.path}</span>
              </div>
              <div className="a1-digests">
                <code>SHA-256　{exported.sha256}</code>
              </div>
            </>
          ) : result ? (
            <>
              <p className="a1-lock">
                {result.journal.status === 'BACKED_UP'
                  ? '没有写入设备。'
                  : '已逐分区核对 SHA-256，保护区未改变。设备停留在 Loader，尚未验证系统启动及业务数据。'}
              </p>
              <Report record={result} expected={preview?.plan.expected} />
            </>
          ) : !info ? (
            <>
              <p className="emmc-hint">
                仅连接一块已进入 Loader 的 A1。请先在原系统导出配置和业务数据。
              </p>
              {!devices.length && <p className="emmc-empty">未检测到 RK3576 下载设备</p>}
              {devices.length > 1 && (
                <p className="a1-risk">检测到多台 RK3576，请断开其他设备后重新检测。</p>
              )}
              {devices.map((d) => (
                <button
                  className="emmc-port"
                  type="button"
                  disabled={!d.key.split(':')[1] || devices.length !== 1}
                  key={d.key}
                  onClick={() => inspect(d)}
                >
                  <LynxIcon name="board" size={20} />
                  <strong>USB {d.key}</strong>
                  <span>{d.key.split(':')[1] ? '核验 Loader 并读取分区' : '端口不可用'}</span>
                </button>
              ))}
            </>
          ) : (
            <>
              <div className="emmc-section-title">
                <h3>eMMC · {size(info.table.sectors)}</h3>
                <span>
                  {info.table.scheme} · {info.table.sector_bytes} B / 扇区
                </span>
              </div>
              {info.read_only && (
                <p className="a1-lock">只读连接 · 可以预览和备份，不能写入或恢复。</p>
              )}
              <Partitions
                info={info}
                selection={preview ? scope : canPrepare ? selection : null}
                restore={restore}
              />
              {!preview && (
                <>
                  {info.export_allowed && !!info.table.partitions.length && (
                    <details className="a1-recover">
                      <summary>单独备份分区到电脑</summary>
                      <p className="emmc-hint">
                        仅读取所选分区，导出文件不能代替升级前的恢复备份。
                      </p>
                      <div className="a1-path">
                        <span>{info.directory}</span>
                      </div>
                      {info.table.partitions.map((p) => (
                        <div className="emmc-section-title" key={p.index}>
                          <span>
                            p{p.index} {p.name} · {size(p.end - p.start)}
                          </span>
                          <button
                            className="emmc-secondary"
                            type="button"
                            onClick={() => exportPartition(p.index)}
                          >
                            备份 p{p.index}
                          </button>
                        </div>
                      ))}
                    </details>
                  )}
                  {!info.read_only && !!backups.length && (
                    <details open={!!pending} className="a1-recover">
                      <summary>{pending ? '上次写入中断，请先恢复' : '从原始备份恢复'}</summary>
                      {(pending ? [pending] : backups).map((r) => (
                        <div className="emmc-section-title" key={r.backup.id}>
                          <span>
                            {new Date(r.backup.created * 1000).toLocaleString()} ·{' '}
                            {r.journal.touched.join('、')} · USB {r.backup.key}
                          </span>
                          <button
                            className="emmc-secondary"
                            type="button"
                            disabled={r.backup.key !== key}
                            onClick={() => prepare({ action: 'restore', id: r.backup.id })}
                          >
                            核对备份
                          </button>
                        </div>
                      ))}
                    </details>
                  )}
                  {!info.table.compatible && (
                    <p className="a1-risk">仅可查看。{info.table.reason}</p>
                  )}
                  {canPrepare && (
                    <>
                      <div className="a1-modes">
                        {modes.map(([value, name, id]) => (
                          <button
                            type="button"
                            key={value}
                            aria-pressed={selection === value}
                            onClick={() => setSelection(value)}
                          >
                            {name}
                            <small>{id}</small>
                          </button>
                        ))}
                      </div>
                      <div className="a1-file">
                        <span title={path}>
                          {path.split(/[\\/]/).pop() || '请选择带签名清单的 .img 或 .img.gz'}
                        </span>
                        <button
                          type="button"
                          className="emmc-secondary"
                          onClick={() => void choose()}
                        >
                          {path ? '重新选择' : '选择镜像'}
                        </button>
                      </div>
                      <div className="a1-path">
                        自动备份引导区、间隙和 p1、p2，完整校验 p3。请预留 4.4 GiB。
                        <span>{info.directory}</span>
                      </div>
                    </>
                  )}
                </>
              )}
              {preview && (
                <>
                  <strong>
                    {restore
                      ? '恢复原始分区'
                      : (info.read_only ? '预览 ' : '写入 ') + path.split(/[\\/]/).pop()}{' '}
                    · {label(scope)}
                  </strong>
                  <Report record={preview.plan.record} expected={preview.plan.expected} />
                </>
              )}
              {(canPrepare || preview) && (
                <p className="a1-risk">
                  {scope !== 'p1'
                    ? 'p2 包含可写配置层，写入会覆盖网络、账号和应用配置。'
                    : '单独更新 p1 前，请确认内核与系统兼容。'}
                  {!restore && ' 新固件尚未通过实板启动验证。'}
                </p>
              )}
              {preview && !info.read_only && (
                <div className="a1-confirm">
                  <label>
                    <input
                      type="checkbox"
                      checked={ack}
                      onChange={(e) => setAck(e.target.checked)}
                    />
                    已核对 A1 板型、引导版本和物理端口，已另存配置和业务数据
                  </label>
                  <label>
                    输入 <strong>A1 {key}</strong> 确认目标
                    <input
                      type="text"
                      autoComplete="off"
                      value={confirmation}
                      onChange={(e) => setConfirmation(e.target.value)}
                    />
                  </label>
                </div>
              )}
              <details>
                <summary>设备指纹与分区表</summary>
                <div className="a1-digests">
                  <p>未读取硬件 CID。请人工核对实体板和引导版本。</p>
                  <code>连接方式　{info.transport}</code>
                  <code>存储指纹　{info.identity}</code>
                  <code>MBR　{info.table.mbr_sha256}</code>
                  {info.table.partitions
                    .filter((p) => p.uuid)
                    .map((p) => (
                      <code key={p.index}>
                        p{p.index} UUID　{p.uuid}
                      </code>
                    ))}
                  {preview && (
                    <>
                      <code>计划　{preview.digest}</code>
                      {!restore && <code>镜像　{preview.plan.source_sha256}</code>}
                    </>
                  )}
                </div>
              </details>
            </>
          )}
        </div>
        <footer className="emmc-actions">
          {working ? (
            ticket.current ? (
              <button
                type="button"
                className="emmc-secondary"
                disabled={stopping}
                onClick={() => {
                  setStopping(true);
                  void invokeCommand('imager_a1_cancel', { token: ticket.current }).catch(() =>
                    setStopping(false)
                  );
                }}
              >
                {stopping ? '正在停止…' : preview ? '中止并保留备份' : '停止'}
              </button>
            ) : (
              <span>请稍候…</span>
            )
          ) : (
            <>
              <button
                type="button"
                className="emmc-secondary"
                onClick={() => dialog.current?.close()}
              >
                {preview && !info?.read_only && !finished ? '取消' : '关闭'}
              </button>
              {finished || !info || (preview && info.read_only) || (!canPrepare && !preview) ? (
                <button type="button" className="a1-primary" onClick={scan}>
                  重新检测
                </button>
              ) : preview ? (
                <button
                  type="button"
                  className="emmc-destructive"
                  disabled={!ack || confirmation !== 'A1 ' + key}
                  onClick={execute}
                >
                  {restore ? '确认恢复' : '确认写入'}
                </button>
              ) : (
                <>
                  <button
                    type="button"
                    className="emmc-secondary"
                    onClick={() => prepare({ action: 'backup' })}
                  >
                    仅备份系统
                  </button>
                  <button
                    type="button"
                    className="a1-primary"
                    disabled={!path}
                    onClick={() => prepare({ action: 'update', path, selection })}
                  >
                    备份并预览
                  </button>
                </>
              )}
            </>
          )}
        </footer>
      </dialog>
    </div>
  );
}
