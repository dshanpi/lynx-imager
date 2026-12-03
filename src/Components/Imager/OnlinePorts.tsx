import { useEffect, useState } from 'react';
import { invokeCommand } from '../../Platform/IPC';
import type { OnlinePort } from '../../Platform/IPC/contracts/Station';
import { manufacturers } from './targetCatalog';
import { watchUsbDevices } from './watchUsbDevices';

export function OnlinePorts() {
  const [ports, setPorts] = useState<OnlinePort[]>([]);
  const [status, setStatus] = useState('正在检测烧录端口…');
  useEffect(() => {
    const watcher = watchUsbDevices(async (isCurrent) => {
      try {
        const rows = await invokeCommand('station_online_ports', {});
        if (!isCurrent()) return;
        setPorts(
          rows.sort((a, b) => a.location.localeCompare(b.location, 'en', { numeric: true }))
        );
        setStatus(rows.length ? '' : '暂无在线烧录端口');
      } catch {
        if (!isCurrent()) return;
        setPorts([]);
        setStatus('暂时无法检测烧录端口');
      }
    });
    window.addEventListener('focus', watcher.refresh);
    return () => {
      window.removeEventListener('focus', watcher.refresh);
      watcher.stop();
    };
  }, []);

  return (
    <section className="studio-online-ports" aria-label="在线烧录端口" aria-live="polite">
      {status ? (
        <small>{status}</small>
      ) : (
        <>
          <h2>
            在线烧录端口 <span>{ports.length}</span>
          </h2>
          <ul>
            {ports.map((port) => {
              const usb = 'USB 端口 ' + port.location;
              const vendor = manufacturers.find((m) => m.id === port.vendor)?.name;
              const detail = port.model
                ? '配置 · ' + port.model
                : vendor
                  ? vendor + '烧录设备'
                  : 'USB 存储设备';
              const label = port.name && port.name !== usb ? port.name + ' · ' + usb : usb;
              return (
                <li key={port.physical} title={[label, detail, port.physical].join('\n')}>
                  <strong>{label}</strong>
                  <small>{detail}</small>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </section>
  );
}
