import { stationPortLabel } from './stationPortLabel';
import { useEffect, useState } from 'react';
import { invokeCommand } from '../../Platform/IPC';
import type { ResolvedSerialPort } from '../../Platform/IPC/Commands';
import { formatErrorMessage } from '../../Utils';
import type { PanelProps } from './StationPanel';

export function SerialBindingForm({
  name,
  data,
  busy,
  run,
  onClose,
}: PanelProps & { name: string; onClose: () => void }) {
  const [rows, setRows] = useState<ResolvedSerialPort[]>([]);
  const [selected, setSelected] = useState('');
  const [revision, setRevision] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const port = data.ports[name];

  useEffect(() => {
    let active = true;
    setLoading(true);
    setSelected('');
    setError('');
    setRows([]);
    invokeCommand('serial_list_ports')
      .then((result) => {
        if (active) setRows(result);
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
  }, [revision]);

  const owners = new Map(
    Object.entries(data.ports).flatMap(([owner, p]) =>
      p.serial && owner !== name ? [[p.serial.port, owner] as const] : []
    )
  );
  const choice = rows.find((row) => row.name === selected && !owners.has(row.name));
  function save(row: ResolvedSerialPort | null) {
    void run(
      async () => {
        await invokeCommand('station_bind_serial', {
          name,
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
      <label className="port-field">
        调试串口
        <select
          value={selected}
          disabled={loading || !rows.length}
          onChange={(e) => setSelected(e.target.value)}
        >
          <option value="">
            {loading ? '正在检测…' : error ? '检测失败' : rows.length ? '选择串口' : '未检测到串口'}
          </option>
          {rows.map((row) => (
            <option key={row.name} value={row.name} disabled={owners.has(row.name)}>
              {[row.name, row.description, owners.get(row.name)].filter(Boolean).join(' · ')}
            </option>
          ))}
        </select>
      </label>
      <button type="button" disabled={loading} onClick={() => setRevision((v) => v + 1)}>
        刷新
      </button>
      {port.serial && (
        <button type="button" onClick={() => save(null)}>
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
      {error && (
        <p className="station-error" role="alert">
          {error}
        </p>
      )}
    </fieldset>
  );
}
