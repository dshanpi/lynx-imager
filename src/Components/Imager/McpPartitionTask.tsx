import { useEffect, useState } from 'react';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand } from '../../Platform/IPC';
import type { A1McpTask } from '../../Platform/IPC/contracts/Workbench';
import { formatErrorMessage } from '../../Utils';
import { useTestTask } from './uiTest';

export function McpPartitionTask() {
  const [task, setTask] = useState<A1McpTask | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let disposed = false;
    let timer: number;
    async function refresh() {
      try {
        const current = await invokeCommand('imager_a1_mcp_task');
        if (!disposed) {
          setTask(current);
          setError('');
        }
      } catch (e) {
        if (!disposed) {
          setTask(null);
          setError(formatErrorMessage(e));
        }
      }
      if (!disposed) timer = window.setTimeout(refresh, 1000);
    }
    void refresh();
    return () => {
      disposed = true;
      window.clearTimeout(timer);
    };
  }, []);
  useTestTask(task, error);
  if (error) return <p className="feed-error" role="alert">{error}</p>;
  if (!task) return null;
  const card = <TaskCard key={task.job_id} task={task} />;
  return task.transport === 'linux-ram' && task.status === 'AWAITING_CONFIRMATION'
    ? <div className="mcp-ram-review" role="dialog" aria-modal="true" aria-label="A1 本机确认">{card}</div>
    : card;
}

function TaskCard({ task }: { task: A1McpTask }) {
  const [confirmation, setConfirmation] = useState('');
  const [ack, setAck] = useState(false);
  const [remember, setRemember] = useState(false);
  const [waiting, setWaiting] = useState(false);
  const [error, setError] = useState('');
  const approve = task.status === 'AWAITING_CONFIRMATION';
  const ram = task.transport === 'linux-ram';
  const early = ram && task.operation === 'preauthorize';
  const action = task.operation === 'restore' ? '恢复' : '写入';
  const canRemember = ram && task.operation === 'write' && task.authorization?.can_remember === true;
  const target = task.confirmation_text ?? 'A1 ' + task.key;
  const ready = ack && confirmation === target && !!task.confirmation_sha256 &&
    (!early || task.authorization?.can_remember === true);
  const seconds = Math.max(0, (task.expires_at || 0) - Math.floor(Date.now() / 1000));
  const finished = !['RUNNING', 'IDLE', 'AWAITING_CONFIRMATION'].includes(task.status);

  async function decide(allow: boolean) {
    if (waiting || (allow && (!ready || !approve))) return;
    setWaiting(true);
    setError('');
    try {
      if (allow) {
        await invokeCommand('imager_a1_mcp_decide', {
          id: task.job_id,
          digest: task.confirmation_sha256!,
          confirmation,
          acknowledged: ack,
          ...(early || (canRemember && remember) ? { remember: true } : {}),
        });
      } else {
        await invokeCommand('imager_a1_mcp_cancel', { id: task.job_id });
      }
    } catch (e) {
      setError(formatErrorMessage(e));
    } finally {
      setWaiting(false);
    }
  }

  return (
    <section className="mcp-card mcp-partition" aria-label="A1 分区任务">
      <header className="mcp-card-head">
        <h2><LynxIcon name="database" />{early ? '提前授权 A1 保数据升级' : 'A1 分区任务'}</h2>
        <span>{approve ? '等待本机确认 · ' + seconds + ' 秒' : task.stage}</span>
      </header>
      <strong>{task.target.port} · {task.target.product} · {ram
        ? ['USB 8 授权', task.pairing?.serial_port, 'Linux RAM 维护'].filter(Boolean).join(' · ')
        : 'USB ' + task.key}</strong>
      {task.status === 'RUNNING' && !!task.total_bytes && (
        <progress aria-label="分区任务阶段进度" max={task.total_bytes} value={task.done_bytes ?? 0} />
      )}
      {approve && task.ranges && (
        <>
          {early && (
            <div className="mcp-remember-a1">
              <strong>本次只保存授权，不写入设备</strong>
              <p>确认后立即生效。此板后续使用同一密钥签名的合规镜像升级时，不再弹窗。升级前仍会备份系统，写后完整校验五个区域。</p>
              <p>仅限当前端口和配置。恢复仍需确认，可在「管理 A1 升级授权」中撤销。</p>
              {task.authorization?.reason === 'scope_mismatch' && <p className="feed-error">确认后将替换之前记住的授权。</p>}
            </div>
          )}
          <p>
            {early ? '允许升级时写入' : action} <b>{task.ranges.write.map((r) => r.name).join(' → ')}</b>
            {' · 保留 '}{task.ranges.protect.map((r) => ({ boot: '引导区', gap: '间隙' }[r.name] ?? r.name)).join('、')}
          </p>
          {task.ranges.write.some((r) => r.name === 'p2') && (
            <p className="feed-error">p2 上的系统和可写配置将被覆盖。请先另存重要配置和业务数据。</p>
          )}
          {ram && task.pairing && (
            <p>设备 CID 摘要　<code>{task.pairing.cid_sha256}</code><br />
              MBR 摘要　<code>{task.pairing.mbr_sha256}</code><br />
              {early ? <>签名密钥 SHA-256　<code>{task.authorization?.key_spki_sha256}</code></>
                : <>备份编号　<code>{task.backup_id}</code></>}</p>
          )}
          {!early && <p>备份文件夹　{task.backup_path}</p>}
          {task.image && <p>镜像　{task.image}</p>}
          {task.source_sha256 && <p>镜像 SHA-256　<code>{task.source_sha256}</code></p>}
          {canRemember && (
            <div className="mcp-remember-a1">
              <label>
                <input type="checkbox" checked={remember} disabled={waiting}
                  onChange={(e) => { if (e.nativeEvent.isTrusted) setRemember(e.target.checked); }} />
                <strong>记住这块 A1 的保数据升级授权</strong>
              </label>
              <p>本次校验成功后生效。以后同一端口、设备和签名密钥的合规镜像可直接覆盖 p2、p1，包括系统配置。保留 p3，恢复仍需确认。</p>
              <details>
                <summary>签名密钥与撤销方式</summary>
                <p>Ed25519 SPKI SHA-256　<code>{task.authorization?.key_spki_sha256}</code></p>
                <p>退出维护会话后，打开联调目录中的「管理 A1 升级授权」查看或撤销。</p>
              </details>
              {task.authorization?.reason === 'scope_mismatch' && <p className="feed-error">勾选后将替换之前记住的授权。</p>}
            </div>
          )}
          {task.authorization?.reason === 'invalid_record' && (
            <p className="feed-error">本机授权记录不可用。本次仅允许单次确认，请在授权管理中撤销旧记录。</p>
          )}
          <label className="mcp-partition-ack">
            <input type="checkbox" checked={ack} onChange={(e) => {
              if (!ram || e.nativeEvent.isTrusted) setAck(e.target.checked);
            }} />
            {early ? '已核对设备和密钥，允许记住这块 A1 的升级授权' : '已核对 A1 板型、引导版本和物理端口，已另存配置和业务数据'}
          </label>
          <label className="mcp-partition-target">
            输入 <strong>{target}</strong> 确认目标
            <input autoComplete="off" spellCheck={false} value={confirmation} onChange={(e) => setConfirmation(e.target.value)} />
          </label>
        </>
      )}
      {(error || task.error) && <p className="feed-error" role="alert">{error || task.error}</p>}
      <div className="mcp-listen-actions">
        <button type="button" disabled={waiting} onClick={() => void decide(false)}>
          {finished ? '关闭' : approve ? '拒绝' : task.status === 'IDLE' ? '释放设备' : '停止任务'}
        </button>
        {approve && (
          <button type="button" className="mcp-service-toggle" disabled={!ready || waiting || !seconds}
            onClick={(e) => { if (!ram || e.nativeEvent.isTrusted) void decide(true); }}>{early ? '确认并记住授权' : '确认' + action}</button>
        )}
      </div>
    </section>
  );
}
