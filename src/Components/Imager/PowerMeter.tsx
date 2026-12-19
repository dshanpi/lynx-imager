import { useEffect, useState } from 'react';
import { invokeCommand } from '../../Platform/IPC';
import type {
  DebugBoard,
  StationPowerSample,
  StationSnapshot,
} from '../../Platform/IPC/contracts/Station';
import { formatErrorMessage } from '../../Utils';

interface Readings {
  key: string;
  rows: StationPowerSample[];
  error?: string;
}

export function usePowerMeter(data: StationSnapshot, paused: boolean) {
  const [enabled, setEnabled] = useState(false);
  const [readings, setReadings] = useState<Readings>();
  const bindings = Object.entries(data.ports).flatMap(([name, port]) =>
    port.enabled
      ? (port.boards?.[port.selected] ?? [])
          .filter((b) => b.power)
          .map((b) => [name, port.selected, b.id, b.power?.controllerId, b.power?.gpio])
      : []
  );
  const available = data.powerControlEnabled && bindings.length > 0;
  const active = enabled && available;
  // Station snapshots are replaced periodically. Restart only for actual wiring changes.
  const key = active && !paused ? JSON.stringify(bindings) : '';
  useEffect(() => {
    if (!available) setEnabled(false);
  }, [available]);
  useEffect(() => {
    setReadings(undefined);
    if (!key) return;
    let disposed = false;
    let running = false;
    let timer = 0;
    async function poll() {
      if (disposed || running || document.hidden) return;
      running = true;
      try {
        const rows = await invokeCommand('station_power_samples');
        if (!disposed && !document.hidden) setReadings({ key, rows });
      } catch (e) {
        if (!disposed && !document.hidden)
          setReadings({ key, rows: [], error: formatErrorMessage(e) });
      } finally {
        running = false;
        if (!disposed && !document.hidden) timer = window.setTimeout(poll, 1000);
      }
    }
    function visibility() {
      clearTimeout(timer);
      setReadings(undefined);
      if (!document.hidden) void poll();
    }
    document.addEventListener('visibilitychange', visibility);
    void poll();
    return () => {
      disposed = true;
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', visibility);
    };
  }, [key]);
  return {
    active,
    available,
    setEnabled,
    forBoard(board: DebugBoard) {
      if (!active || !board.power) return null;
      if (!key || readings?.key !== key) return { label: paused ? '已暂停' : '检测中…' };
      const row = readings.rows.find(
        (r) =>
          r.board === board.id &&
          r.controllerId === board.power?.controllerId &&
          r.gpio === board.power?.gpio
      );
      const sample = row?.sample;
      if (
        sample?.status === 'ok' &&
        sample.currentA != null &&
        sample.busVoltageV != null &&
        sample.powerW != null &&
        sample.relayGpio === board.power.gpio
      ) {
        return {
          label: (sample.currentA * 1000).toFixed(1) + ' mA',
          voltage: sample.busVoltageV.toFixed(3) + ' V',
          power: sample.powerW.toFixed(3) + ' W',
        };
      }
      const error = readings.error || row?.error;
      if (error) {
        const label = error.includes('离线')
          ? '已离线'
          : /忙|暂停|HARDWARE|CH347_OWNER/.test(error)
            ? '已暂停'
            : '读取失败';
        return { label, error };
      }
      if (!sample) return { label: '已暂停' };
      switch (sample.errorCode) {
        case 'INA226_SHUNT_OVER_RANGE':
          return { label: '超量程', error: '分流电压超出可用量程' };
        case 'INA226_CONFIGURATION_INVALID':
          return { label: '模式异常', error: 'INA226 未开启连续采样' };
        case 'INA226_IDENTITY_MISMATCH':
          return { label: '型号不符', error: '传感器型号与 INA226 不符' };
        default:
          return { label: '无读数', error: '无法读取 INA226，请检查检测板和接线' };
      }
    },
  };
}

export type PowerMeter = ReturnType<typeof usePowerMeter>;
export type PowerReading = ReturnType<PowerMeter['forBoard']>;

export function PowerDetails({ reading, enable }: { reading: PowerReading; enable: () => void }) {
  if (!reading)
    return (
      <button type="button" onClick={enable}>
        开启电压电流检测
      </button>
    );
  if (!reading.voltage) return <p className="port-meter-note">{reading.error || reading.label}</p>;
  return (
    <dl className="port-meter-values" aria-label="实时电源数据">
      <div>
        <dt>电流</dt>
        <dd>{reading.label}</dd>
      </div>
      <div>
        <dt>电压</dt>
        <dd>{reading.voltage}</dd>
      </div>
      <div>
        <dt>功率</dt>
        <dd>{reading.power}</dd>
      </div>
    </dl>
  );
}
