import { debugBoardLabel, stationPortLabel } from './stationPortLabel';
import type { DebugBoard } from '../../Platform/IPC/contracts/Station';
import { useEffect, useState } from 'react';
import { invokeCommand } from '../../Platform/IPC';
import type { ResolvedSerialPort } from '../../Platform/IPC/Commands';
import { formatErrorMessage } from '../../Utils';
import type { PanelProps } from './StationPanel';
import { LynxIcon } from '../../CoreUI';

export function SerialBindingForm({
  name,
  board,
  product,
  data,
  busy,
  run,
  onClose,
}: PanelProps & { name: string; board: DebugBoard; product: string; onClose: () => void }) {
  const [rows, setRows] = useState<ResolvedSerialPort[]>([]);
  const [selected, setSelected] = useState('');
  const [revision, setRevision] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const port = data.ports[name];
  const boundPort = board.serial?.port;

  useEffect(() => {
    let active = true;
    setLoading(true);
    setSelected('');
    setError('');
    setRows([]);
    invokeCommand('serial_list_ports')
      .then((result) => {
        if (active) {
          setRows(result);
          setSelected(boundPort && result.some((row) => row.name === boundPort) ? boundPort : '');
        }
      })
      .catch((e) => {
        if (active) setError(formatErrorMessage(e));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [revision, boundPort]);

  const owners = new Map<string, string>();
  for (const [owner, port] of Object.entries(data.ports)) {
    for (const [recipe, boards] of Object.entries(port.boards ?? {})) {
      for (const other of boards) {
        if (other.id !== board.id && other.serial) {
          const boardLabel = boards.length > 1 ? debugBoardLabel(other.name) : '';
          owners.set(other.serial.port, [stationPortLabel(owner), recipe, boardLabel].filter(Boolean).join(' / '));
        }
      }
    }
  }
  const choice = rows.find((row) => row.name === selected && !owners.has(row.name));
  function save(row: ResolvedSerialPort | null) {
    void run(
      async () => {
        await invokeCommand('station_bind_serial', {
          name,
          target: { product, board: board.id },
          expected: board.serial,
          physical: port.physical ?? '',
          serial: row && {
            port: row.name,
            vid: row.vid,
            pid: row.pid,
            serialNumber: row.serialNumber,
            interfaceNumber: row.interfaceNumber,
          },
        });
        onClose();
      },
      row ? stationPortLabel(name) + ' 已绑定 ' + row.name : '已解除串口绑定'
    );
  }

  return (
    <fieldset className="port-serial-form" disabled={busy} aria-label={stationPortLabel(name) + ' 的串口绑定'}>
      <div className="port-serial-discovery">
        <label className="port-binding-field">
          调试串口
          <select
            value={selected}
            disabled={loading || !rows.length}
            onChange={(e) => setSelected(e.target.value)}
          >
            <option value="">
              {loading ? '正在检测…' : error ? '检测失败' : boundPort && !rows.some((row) => row.name === boundPort)
                ? boundPort + '（离线）' : rows.length ? '选择串口' : '未检测到串口'}
            </option>
            {rows.map((row) => (
              <option key={row.name} value={row.name} disabled={owners.has(row.name)}>
                {[row.name, row.description, owners.get(row.name)].filter(Boolean).join(' · ')}
              </option>
            ))}
          </select>
        </label>
        <button type="button" disabled={loading} onClick={() => setRevision((v) => v + 1)}>
          <LynxIcon name="refresh" size={16} spin={loading} />刷新
        </button>
      </div>
      {error && <p className="station-error" role="alert">{error}</p>}
      <footer className="port-binding-actions">
        {board.serial && (
          <button type="button" className="port-binding-unbind" onClick={() => save(null)}>
            解除串口绑定
          </button>
        )}
        <button type="button" onClick={onClose}>
          取消
        </button>
        <button
          type="button"
          className="station-primary"
          disabled={!choice}
          onClick={() => choice && save(choice)}
        >
          保存
        </button>
      </footer>
    </fieldset>
  );
}
