import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand, type WorkbenchDevice } from '../../Platform/IPC';
import { watchUsbDevices } from './watchUsbDevices';
import type { WorkbenchFlasherDevice } from '../../Platform/IPC/contracts/Workbench';
import { formatErrorMessage } from '../../Utils';
import { EMPTY_LINUX_DEVICE, LINUX_CHIP_VENDORS } from '../Workbench/linuxWorkbenchModel';
import { deviceSignature, leftUsbTarget, portLabel, sameUsb, uniqueUsbTarget } from './BasicPlan';
import { DriverSetup } from './DriverSetup';
import './V2Interface.css';

export interface V2InterfaceProps {
  board: {
    id: string;
    name: string;
    chipVendor: WorkbenchDevice['chipVendor'];
    storage: string;
    mode: string;
    needsLoader: boolean;
    loaderLabel?: string;
  };
  boardName: string;
  routeLabel: string;
  vendorTarget?: ReactNode;
  fixedDeviceId?: number | null;
  initialDevice?: WorkbenchDevice;
  initialUsb?: WorkbenchFlasherDevice;
  onTargetChange: (profile: WorkbenchDevice | null, usb: WorkbenchFlasherDevice | null) => void;
  onOpenPorts: () => void;
  onDetected?: (count: number | null) => void;
  active?: boolean;
  busy?: boolean;
}

const usbId = (usb: WorkbenchFlasherDevice) =>
  [usb.vid, usb.pid].map((n) => n.toString(16).padStart(4, '0')).join(':');
const modeLabel = (mode: string) =>
  ({ 'fel/fes': 'FEL / FES', loader: 'Loader', maskrom: 'Maskrom' })[mode.toLowerCase()] ?? mode;
const scannerPath = (profile: WorkbenchDevice) =>
  profile.flasherPath?.trim() ? profile.flasherPath : '';
const matches = (
  profile: WorkbenchDevice,
  usb: WorkbenchFlasherDevice,
  found: WorkbenchFlasherDevice[]
) => {
  if (!profile.usbBinding || profile.id == null) return false;
  try {
    return uniqueUsbTarget(profile.usbBinding, profile.flasherKind, found).key === usb.key;
  } catch {
    return false;
  }
};

interface UsbOption {
  usb: WorkbenchFlasherDevice;
  profile: WorkbenchDevice;
  selectable: boolean;
}

const modeOk = (vendor: WorkbenchDevice['chipVendor'], usb: WorkbenchFlasherDevice) =>
  vendor !== 'rockchip' || ['loader', 'maskrom'].includes(usb.mode.toLowerCase());

export function V2Interface({
  board,
  boardName,
  routeLabel,
  vendorTarget,
  fixedDeviceId,
  initialDevice,
  initialUsb,
  onTargetChange,
  onOpenPorts,
  onDetected,
  active = true,
  busy = false,
}: V2InterfaceProps) {
  const platform = LINUX_CHIP_VENDORS.find((p) => p.value === board.chipVendor)!;
  const [options, setOptions] = useState<UsbOption[]>([]);
  const [profiles, setProfiles] = useState<WorkbenchDevice[]>([]);
  const [requestedPath, setRequestedPath] = useState(initialDevice?.flasherPath ?? null);
  const previousUsb = useRef(initialUsb);
  const [probedPath, setProbedPath] = useState('');
  const [picked, setPicked] = useState('');
  const [loading, setLoading] = useState(false);
  const [scanned, setScanned] = useState(false);
  const [help, setHelp] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [driverMessage, setDriverMessage] = useState('');
  const installLock = useRef(false);
  const currentView = useRef(0);
  const scanNow = useRef<(() => void) | null>(null);
  const selection = useRef<UsbOption | null>(null);
  const busyRef = useRef(busy);
  const sequence = useRef(0);
  const callbacks = useRef({ onTargetChange, onDetected });
  useEffect(() => {
    busyRef.current = busy;
    callbacks.current = { onTargetChange, onDetected };
  }, [busy, onTargetChange, onDetected]);
  const allProfiles = useCallback(
    () => invokeCommand('workbench_list_devices', undefined, { timeoutMs: 8000 }),
    []
  );
  const scanDevices = useCallback(
    (path: string) =>
      invokeCommand('workbench_scan_flasher_devices', { kind: platform.flasher, path }),
    [platform.flasher]
  );
  const profilePaths = useCallback(
    (saved: WorkbenchDevice[]) => [
      ...new Set(
        saved
          .filter(
            (p) =>
              p.chipVendor === board.chipVendor &&
              p.flasherKind === platform.flasher &&
              (fixedDeviceId == null || p.id === fixedDeviceId)
          )
          .map(scannerPath)
      ),
    ],
    [board.chipVendor, platform.flasher, fixedDeviceId]
  );
  const selectUsb = useCallback((option: UsbOption | null) => {
    selection.current = option;
    setPicked(option?.usb.key ?? '');
    callbacks.current.onTargetChange(option?.profile ?? null, option?.usb ?? null);
  }, []);
  useEffect(() => {
    const view = ++currentView.current;
    setHelp(false);
    setDriverMessage('');
    setScanned(false);
    setLoading(false);
    setOptions([]);
    selectUsb(null);
    callbacks.current.onDetected?.(null);
    if (!active) return;

    const watcher = watchUsbDevices(
      async (isCurrent) => {
        if (installLock.current || busyRef.current) return;
        const seq = ++sequence.current;
        const current = () => isCurrent() && seq === sequence.current && !busyRef.current;
        setLoading(true);
        try {
          const saved = await allProfiles();
          if (!current()) return;
          const paths = profilePaths(saved);
          if (fixedDeviceId != null && !paths.length)
            throw new Error('绑定的设备配置已变化，请重新选择资源。');
          const path =
            fixedDeviceId == null &&
            requestedPath != null &&
            (requestedPath === '' || paths.includes(requestedPath))
              ? requestedPath
              : paths.length === 1
                ? paths[0]
                : '';
          const devices = await scanDevices(path);
          if (!current()) return;
          const choices = devices.map((usb): UsbOption => {
            const bound = saved.filter(
              (p) =>
                p.chipVendor === board.chipVendor &&
                scannerPath(p) === path &&
                (fixedDeviceId == null || p.id === fixedDeviceId) &&
                matches(p, usb, devices)
            );
            const profile =
              bound.length === 1
                ? bound[0]
                : {
                    ...EMPTY_LINUX_DEVICE,
                    name: boardName,
                    chipVendor: board.chipVendor,
                    flasherKind: platform.flasher,
                    flasherPath: path,
                    usbBinding: usb.key,
                  };
            return {
              usb,
              profile,
              selectable:
                usb.flasherKind === platform.flasher &&
                modeOk(board.chipVendor, usb) &&
                (fixedDeviceId == null || profile.id === fixedDeviceId),
            };
          });
          const previous = selection.current;
          const retained =
            previous &&
            choices.find((choice) => choice.selectable && choice.usb.key === previous.usb.key);
          if (
            previous &&
            (!retained ||
              !sameUsb(retained.usb, previous.usb) ||
              deviceSignature(retained.profile) !== deviceSignature(previous.profile))
          ) {
            // Invalidate the old target's medium and confirmations even if its port key is reused.
            selectUsb(null);
          }
          if (!selection.current) {
            const previousPort = previousUsb.current;
            previousUsb.current = undefined;
            const next =
              retained ??
              (previousPort &&
                choices.find((choice) => choice.selectable && sameUsb(choice.usb, previousPort))) ??
              choices.find((choice) => choice.selectable);
            if (next) selectUsb(next);
          }
          setProfiles(saved);
          setProbedPath(path);
          setOptions(choices);
          setScanned(true);
          callbacks.current.onDetected?.(devices.length);
        } catch {
          if (!current()) return;
          selectUsb(null);
          setOptions([]);
          setScanned(true);
          callbacks.current.onDetected?.(null);
        } finally {
          if (isCurrent()) setLoading(false);
        }
      },
      (event) => {
        const target = selection.current;
        if (target && leftUsbTarget(event, target.usb)) {
          selectUsb(null);
          setOptions((rows) => rows.filter((row) => !sameUsb(row.usb, target.usb)));
        }
      }
    );
    scanNow.current = watcher.refresh;
    return () => {
      currentView.current = view + 1;
      scanNow.current = null;
      watcher.stop();
    };
  }, [
    active,
    allProfiles,
    scanDevices,
    requestedPath,
    profilePaths,
    fixedDeviceId,
    board.id,
    boardName,
    board.chipVendor,
    platform.flasher,
    selectUsb,
  ]);

  async function installDriver(infPath?: string) {
    if (installLock.current || busy) return;
    const view = currentView.current;
    installLock.current = true;
    setInstalling(true);
    setDriverMessage('');
    sequence.current++;
    setOptions([]);
    selectUsb(null);
    setLoading(false);
    setScanned(true);
    callbacks.current.onDetected?.(null);
    try {
      const message = await invokeCommand(
        'imager_install_driver',
        {
          vendor: board.chipVendor,
          infPath,
        },
        { timeoutMs: 600000 }
      );
      if (view === currentView.current) setDriverMessage(message);
    } catch (e) {
      if (view === currentView.current) {
        setDriverMessage(formatErrorMessage(e));
        if (board.chipVendor === 'rockchip') setHelp(true);
      }
    } finally {
      installLock.current = false;
      setInstalling(false);
      scanNow.current?.();
    }
  }
  async function openDriverSetup() {
    if (board.chipVendor === 'rockchip') {
      try {
        const info = await invokeCommand('imager_driver_info', { vendor: 'rockchip' });
        if (info.rockusbAssistant) {
          await installDriver();
          return;
        }
      } catch (e) {
        setDriverMessage(formatErrorMessage(e));
      }
    }
    setHelp(!help);
  }
  if (!active) return null;
  const detecting = !scanned;
  const usb = options.find((option) => option.usb.key === picked)?.usb;
  const rk = board.chipVendor === 'rockchip';
  const customPaths = profilePaths(profiles).filter(Boolean);
  const hasTarget = !!usb;
  const refreshButton = (
    <button
      type="button"
      disabled={loading || busy || installing}
      onClick={() => scanNow.current?.()}
    >
      <LynxIcon name="refresh" size={16} />
      {detecting ? '检测中…' : '重新检测'}
    </button>
  );
  const renderDevices = (
    <section className={'vi-box vi-devices' + (rk ? ' vi-device-rk' : '')} aria-label="检测设备">
      <div className="vi-bar">
        <h3>
          下载设备 <span className="vi-count">{scanned ? options.length : '…'}</span>
        </h3>
        {customPaths.length > 0 && fixedDeviceId == null && (
          <select
            aria-label="检测与烧录使用的工具"
            title={probedPath || '内置烧录工具'}
            style={{ maxWidth: 'min(100%, 28ch)' }}
            disabled={detecting || busy || installing}
            value={probedPath}
            onChange={(e) => {
              selectUsb(null);
              setRequestedPath(e.target.value);
            }}
          >
            <option value="">内置烧录工具</option>
            {customPaths.map((path) => (
              <option key={path} value={path}>
                {path}
              </option>
            ))}
          </select>
        )}
        {options.length > 0 && refreshButton}
        <button
          type="button"
          aria-expanded={help}
          disabled={installing || busy}
          onClick={() => void openDriverSetup()}
        >
          <LynxIcon name="download" size={16} /> 安装驱动
        </button>
      </div>
      <div className="vi-device-list" aria-live="polite">
        {options.map((option) => {
          const { usb: d, profile, selectable } = option;
          return (
            <label key={d.key} className={'vi-device' + (picked === d.key ? ' chosen' : '')}>
              <input
                type="radio"
                name="vi-usb-target"
                checked={picked === d.key}
                onChange={() => selectUsb(option)}
                disabled={busy || installing || !selectable}
              />
              <span className="vi-usb-identity">
                <strong>{profile.id != null ? profile.name : platform.label + ' USB 设备'}</strong>
                <small title={d.key}>{portLabel(d)}</small>
              </span>
              <span className="vi-chip">{modeLabel(d.mode)}</span>
              {!modeOk(board.chipVendor, d) && <small>需要 Maskrom 或 Loader 模式</small>}
            </label>
          );
        })}
        {options.length === 0 && (
          <div className="vi-empty">
            {detecting && !installing ? (
              <LynxIcon className="vi-scan-icon" name="refresh" size={24} />
            ) : (
              <LynxIcon name="plug" size={24} />
            )}
            <strong>
              {installing
                ? '正在处理驱动安装'
                : detecting
                  ? '正在检测 USB 设备'
                  : '未检测到烧录设备'}
            </strong>
            {refreshButton}
          </div>
        )}
      </div>
      {fixedDeviceId != null &&
        options.length > 0 &&
        !options.some((option) => option.profile.id === fixedDeviceId) && (
          <div className="vi-help">
            <p>此镜像已绑定到指定单板。请连接该单板，或在设备设置中核对已保存的 USB 接口。</p>
            <button type="button" onClick={onOpenPorts}>
              查看端口配置
            </button>
          </div>
        )}
      {help && (
        <DriverSetup
          vendor={board.chipVendor}
          mode={board.mode}
          installing={installing}
          onInstall={(infPath) => void installDriver(infPath)}
        />
      )}
      {driverMessage && (
        <p className="vi-help" role="status">
          {driverMessage}
        </p>
      )}
    </section>
  );

  const title = hasTarget
    ? '核对已连接的下载设备'
    : options.length > 1
      ? '选定这次要写入的物理端口'
      : '连接开发板的 USB 下载口';
  return (
    <section className="r3-connect" aria-label="设备连接">
      <header className="r3-heading">
        <h2 tabIndex={-1}>
          <LynxIcon name="plug" size={20} />
          {title}
        </h2>
        <p>
          {options.length > 1
            ? '请核对所选 USB 端口。要烧录其他开发板，可在下方切换设备。'
            : boardName + ' · ' + board.storage + ' · ' + board.mode}
        </p>
      </header>
      <div className="r3-connect-columns">
        {renderDevices}
        <details className="r3-connect-facts">
          <summary>{usb ? '连接详情' : '如何进入下载模式'}</summary>
          {usb ? (
            <dl>
              {[
                ['连接位置', portLabel(usb)],
                ['VID : PID', usbId(usb)],
                ['实际模式', modeLabel(usb.mode)],
                ['目标板型', boardName],
                ['本次路线', routeLabel],
                ['目标存储', board.storage + ' · 配置值'],
              ].map(([label, value]) => (
                <div key={label}>
                  <dt>{label}</dt>
                  <dd>{value}</dd>
                </div>
              ))}
            </dl>
          ) : (
            <ol>
              <li>使用数据线连接开发板的 USB 下载口。</li>
              <li>按板级说明进入 {board.mode} 模式，等待自动识别。</li>
              <li>选择 USB 端口，在下方核对烧录信息。</li>
            </ol>
          )}
          {usb && (
            <details className="vi-port-path">
              <summary>完整 USB 路径</summary>
              <code>{usb.key}</code>
            </details>
          )}
        </details>
      </div>
      {vendorTarget}
    </section>
  );
}
