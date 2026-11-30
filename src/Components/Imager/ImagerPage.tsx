import { LynxIcon } from '../../CoreUI';
import { FirmwareProfileForm } from '../Workbench/FirmwareLifecyclePanel';
import { SaveRecipe } from './StationPanel';
import { HostCardWriter } from './HostCardWriter';
import { V2BoardPicker } from './TargetPicker';
import { isSavablePlatform, type FlashPlatform } from './imagerHistory';
import {
  genericCardReader,
  manufacturers,
  models,
  allwinnerEmmcPreset,
  allwinnerModels,
  rockchipModels,
  profiles,
  type TargetChoice,
} from './targetCatalog';
import { useCallback, useEffect, useEffectEvent, useRef, useState } from 'react';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { open } from '@tauri-apps/plugin-dialog';
import { ArrowRight20Regular, Layer24Regular, UsbPlug24Regular } from '@fluentui/react-icons';
import { invokeCommand, subscribeUsbHotplug, type WorkbenchDevice } from '../../Platform/IPC';
import type { RecentSingleTarget } from '../../Platform/IPC/contracts/Station';
import type {
  StagedFirmware,
  FirmwareConfirmation,
  WorkbenchFlasherDevice,
} from '../../Platform/IPC/contracts/Workbench';
import { formatErrorMessage } from '../../Utils';
import { linuxVendorLabel } from '../Workbench/linuxWorkbenchModel';
import { ended, stateName, useBasicTask } from './BasicTask';
import {
  flashOptions,
  uniqueUsbTarget,
  portLabel,
  sameUsb,
  leftUsbTarget,
  deviceSignature,
  type BasicRoute,
} from './BasicPlan';
import { imagePickerDirectory, V2SystemPicker, type V2ImageSource } from './V2Catalog';
import { V2Interface } from './V2Interface';
import { V2Write, WritePreflightFailure, type PreflightContext } from './V2Write';
import { VendorRoutePanel, VendorTargetPanel } from './VendorRoutePanel';
import { recheckImageEvidence, type ImageReviewEvidence } from './imageReviewEvidence';
import {
  defaultVendorSelection,
  inspectVendorImage,
  vendorNeedsLoader,
  vendorGate,
  vendorFlashOptions,
  type VendorInspection,
  type VendorSelection,
} from './vendorPlan';
import './ImagerPage.css';
import './FlashWorkspace.css';

type BasicStep = 1 | 2 | 3 | 4;
class PreSubmitError extends Error {}
const STEPS = ['芯片厂商', '开发板', '系统镜像', '目标设备'] as const;
type BoardPreset = {
  id: string;
  name: string;
  chipVendor: WorkbenchDevice['chipVendor'];
  chip: string;
  storage: string;
  mode: string;
  route: BasicRoute;
  needsLoader: boolean;
  loaderLabel?: string;
};

const BOARD_PRESETS: BoardPreset[] = [
  {
    id: 't113-pro',
    name: 'T113-Pro',
    chipVendor: 'allwinner',
    chip: '全志 · T113',
    storage: 'SPI NAND',
    mode: 'FEL',
    route: 'vendor',
    needsLoader: false,
  },
  {
    id: 'f101',
    name: 'F101',
    chipVendor: 'allwinner',
    chip: '全志 · F101',
    storage: 'SPI NOR',
    mode: 'FEL',
    route: 'mainline_spinor',
    needsLoader: true,
  },
  ...allwinnerModels.map((model): BoardPreset => ({
    id: allwinnerEmmcPreset(model),
    name: model === 'T153' ? 'T153 Omnigate' : model,
    chipVendor: 'allwinner',
    chip: '全志 · ' + model,
    storage: 'eMMC',
    mode: 'FEL',
    route: 'mainline_emmc',
    needsLoader: true,
  })),
  ...rockchipModels.map((model): BoardPreset => ({
    id: model.toLowerCase(),
    name: model,
    chipVendor: 'rockchip',
    chip: '瑞芯微 · ' + model,
    storage: 'eMMC',
    mode: 'Maskrom / Loader',
    route: 'rockchip_raw_emmc',
    needsLoader: true,
    loaderLabel: 'Rockchip Loader',
  })),
  {
    id: 'nxp-imx6ull',
    name: 'i.MX6ULL',
    chipVendor: 'nxp',
    chip: 'NXP · i.MX6ULL',
    storage: 'eMMC / SD',
    mode: 'SDP / Fastboot',
    route: 'vendor',
    needsLoader: false,
  },

  {
    id: 'nxp-imx',
    name: 'i.MX 系列',
    chipVendor: 'nxp',
    chip: 'NXP · i.MX',
    storage: 'eMMC / SD',
    mode: 'SDP / Fastboot',
    route: 'vendor',
    needsLoader: false,
  },
  {
    id: 'stm32mp157',
    name: 'STM32MP157',
    chipVendor: 'st',
    chip: 'ST · STM32MP157',
    storage: 'eMMC / SD',
    mode: 'USB DFU / DfuSe',
    route: 'vendor',
    needsLoader: false,
  },

  {
    id: 'stm32mp1',
    name: 'STM32MP1 系列',
    chipVendor: 'st',
    chip: 'ST · STM32MP1',
    storage: 'eMMC / SD',
    mode: 'USB DFU / DfuSe',
    route: 'vendor',
    needsLoader: false,
  },
  {
    id: 'canaan-k230',
    name: 'K230 系列',
    chipVendor: 'kendryte',
    chip: 'Canaan · Kendryte K230',
    storage: 'eMMC / SD',
    mode: 'BROM / U-Boot',
    route: 'vendor',
    needsLoader: false,
  },
];

type FileIdentity = { sizeBytes: number; sha256: string };
function platformPreset(choice: TargetChoice | null) {
  if (!choice) return null;
  return choice.medium === 'eMMC' && allwinnerModels.includes(choice.model)
    ? allwinnerEmmcPreset(choice.model)
    : (profiles[choice.model]?.preset ?? null);
}

function platformSelection(choice: TargetChoice | null, presetId: string | null) {
  const vendor = BOARD_PRESETS.find((p) => p.id === presetId)?.chipVendor;
  return !choice?.reader && vendor && vendor !== 'allwinner'
    ? defaultVendorSelection(vendor)
    : null;
}

type Files = { image: FileIdentity; loader: FileIdentity | null };
type Target = { device: WorkbenchDevice; usb: WorkbenchFlasherDevice };
type Preflight = Target & {
  files: Files;
  ticket: FirmwareConfirmation | null;
  publishedFiles?: { imagePath: string; loaderPath: string };
  vendorEvidence: string;
};
interface ImagerPageProps {
  active: boolean;
  initialPlatform: FlashPlatform | null;
  platformOnly: boolean;
  onSavePlatform: (platform: FlashPlatform) => boolean;
  onCancelPlatform: () => void;
  onBusyChange: (busy: boolean) => void;
  onSingleFlash: (target: RecentSingleTarget) => void;
  onOpenPorts: () => void;
  onOpenQuick: () => void;
  onOpenRecords?: () => void;
  onStatusChange?: (status: { target: string; task: string }) => void;
}
const baseName = (path: string) => path.split(/[\\/]/).pop() || path;
function useFingerprint(path: string, revision: number) {
  const [result, setResult] = useState<{
    path: string;
    revision: number;
    value: FileIdentity | null;
    error: string;
  } | null>(null);
  useEffect(() => {
    if (!path) return;
    let current = true;
    invokeCommand('imager_file_identity', { path }, { timeoutMs: 600000 })
      .then((value) => {
        if (current)
          setResult({
            path,
            revision,
            value: value.sizeBytes ? value : null,
            error: value.sizeBytes ? '' : '文件为空，请重新选择。',
          });
      })
      .catch((error) => {
        if (current) setResult({ path, revision, value: null, error: formatErrorMessage(error) });
      });
    return () => {
      current = false;
    };
  }, [path, revision]);
  return result?.path === path && result.revision === revision ? result : null;
}
async function identities(imagePath: string, loaderPath: string): Promise<Files> {
  const [image, loader] = await Promise.all([
    invokeCommand('imager_file_identity', { path: imagePath }, { timeoutMs: 600000 }),
    loaderPath
      ? invokeCommand('imager_file_identity', { path: loaderPath }, { timeoutMs: 600000 })
      : null,
  ]);
  return { image, loader };
}
async function checkTarget(selected: WorkbenchDevice) {
  let device = selected;
  if (selected.id != null && !selected.boardUid?.startsWith('imager-usb:')) {
    const devices = await invokeCommand('workbench_list_devices', undefined);
    const saved = devices.find((d) => d.id === selected.id);
    if (!saved || deviceSignature(saved) !== deviceSignature(selected))
      throw new Error('设备配置已变化，请重新选择端口。');
    device = saved;
  }
  const found = await invokeCommand('workbench_scan_flasher_devices', {
    kind: device.flasherKind,
    path: device.flasherPath,
  });
  const usb = uniqueUsbTarget(device.usbBinding, device.flasherKind, found);
  return { device, usb };
}
async function resolveFlashTarget(device: WorkbenchDevice) {
  if (device.id != null) return device;
  const { name, chipVendor, flasherKind, flasherPath, usbBinding } = device;
  return invokeCommand('imager_resolve_flash_target', {
    name,
    chipVendor,
    flasherKind,
    flasherPath,
    usbBinding,
  });
}

export function ImagerPage({
  active,
  initialPlatform,
  platformOnly,
  onSavePlatform,
  onCancelPlatform,
  onBusyChange,
  onSingleFlash,
  onOpenPorts,
  onOpenQuick,
  onOpenRecords,
  onStatusChange,
}: ImagerPageProps) {
  const [step, setStep] = useState<BasicStep>(initialPlatform ? 2 : 1);
  const [manufacturer, setManufacturer] = useState<string | null>(
    () => models.find((m) => m.name === initialPlatform?.model)?.vendor ?? null
  );
  const [pickerVersion, setPickerVersion] = useState(0);
  const [readerName, setReaderName] = useState('');
  const [choice, setChoice] = useState<TargetChoice | null>(initialPlatform);
  const boardId = platformPreset(choice);
  const [boardVariant, setBoardVariant] = useState(initialPlatform?.boardVariant ?? '');
  const [platformSaveError, setPlatformSaveError] = useState('');
  const [routeOverride, setRouteOverride] = useState<BasicRoute | null>(null);
  const [selection, setSelection] = useState<VendorSelection | null>(() =>
    platformSelection(initialPlatform, boardId)
  );
  const [reviewReady, setReviewReady] = useState(false);
  const reviewEvidence = useRef<ImageReviewEvidence | null>(null);
  const observeReview = useCallback((ready: boolean, evidence?: ImageReviewEvidence) => {
    reviewEvidence.current = ready ? (evidence ?? null) : null;
    setReviewReady(ready);
  }, []);
  const [interfaceRevision, refreshInterface] = useState(0);
  const [source, setSource] = useState<V2ImageSource>('local');
  const [imagePath, setImagePath] = useState('');
  const [loaderPath, setLoaderPath] = useState('');
  const [revision, recheck] = useState(0);
  const [candidate, setCandidate] = useState<StagedFirmware | null>(null);
  const [selected, setSelected] = useState<Target | null>(null);
  const [target, setTarget] = useState<Preflight | null>(null);
  const [taskId, setTaskId] = useState('');
  const [count, setCount] = useState<number | null>(null);
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [failedPreflight, setFailedPreflight] = useState<PreflightContext | null>(null);
  const reviewedContext = useRef<PreflightContext | null>(null);
  const lock = useRef(false);
  const reviewingUsb = useRef<WorkbenchFlasherDevice | null>(null);
  const [watchReady, setWatchReady] = useState(false);
  const [watchError, setWatchError] = useState('');
  const wizardRef = useRef<HTMLElement>(null);
  const preset = BOARD_PRESETS.find((b) => b.id === boardId);
  const routeKey = selection
    ? selection.route === 'rk-emmc'
      ? 'rockchip_raw_emmc'
      : 'vendor'
    : (routeOverride ?? preset?.route);
  const board =
    preset && routeKey
      ? {
          ...preset,
          aliases:
            choice && preset.id === profiles[choice.model]?.preset
              ? profiles[choice.model]?.aliases
              : undefined,
          route: routeKey,
          needsLoader: selection ? vendorNeedsLoader(selection.route) : routeKey !== 'vendor',
          storage: choice?.medium ?? preset.storage,
        }
      : undefined;
  const boardName =
    boardVariant.trim() || (board?.chipVendor === 'allwinner' ? board.name : choice?.model) || '';
  const vendorRoute = choice?.reader ? undefined : selection?.route;
  useEffect(() => {
    if (
      vendorRoute !== 'rk-emmc' ||
      choice?.model !== 'RK3576' ||
      boardVariant !== 'DshanPI-A1' ||
      step !== 2 ||
      loaderPath
    )
      return;
    let current = true;
    invokeCommand('imager_board_loader', { board: boardVariant })
      .then((path) => {
        if (current) setLoaderPath((previous) => previous || path);
      })
      .catch((e) => {
        if (current) setError(formatErrorMessage(e));
      });
    return () => {
      current = false;
    };
  }, [vendorRoute, choice?.model, boardVariant, step, loaderPath]);
  const [inspected, setInspected] = useState<{
    key: string;
    value: VendorInspection | null;
    error: string;
  } | null>(null);
  const inspectionKey = JSON.stringify([vendorRoute, imagePath, revision]);
  useEffect(() => {
    if (!vendorRoute || !imagePath) return;
    let current = true;
    inspectVendorImage(vendorRoute, imagePath)
      .then((value) => {
        if (current) setInspected({ key: inspectionKey, value, error: '' });
      })
      .catch((error) => {
        if (current)
          setInspected({ key: inspectionKey, value: null, error: formatErrorMessage(error) });
      });
    return () => {
      current = false;
    };
  }, [vendorRoute, imagePath, inspectionKey]);
  const inspection = inspected?.key === inspectionKey ? inspected.value : null;
  const inspectionError = inspected?.key === inspectionKey ? inspected.error : '';
  const image = useFingerprint(choice?.reader ? '' : imagePath, revision);
  const loader = useFingerprint(loaderPath, revision);
  const imageValid =
    !!image?.value && (!candidate || candidate.manifest.image.sha256 === image.value.sha256);
  const loaderValid =
    !!loader?.value && (!candidate || candidate.manifest.loader.sha256 === loader.value.sha256);
  const task = useBasicTask(taskId);
  const recordedTask = useRef('');
  const targetMedium = board?.storage;
  useEffect(() => {
    if (
      !taskId ||
      task.id !== taskId ||
      task.status !== 'success' ||
      recordedTask.current === taskId ||
      !target ||
      !targetMedium
    )
      return;
    recordedTask.current = taskId;
    onSingleFlash({
      name: target.device.name,
      binding: target.usb.key,
      kind: target.device.flasherKind,
      finishedAt: task.finishedAt ? task.finishedAt * 1000 : Date.now(),
      locationLabel: portLabel(target.usb),
      model: boardName,
      medium: targetMedium,
      image: target.publishedFiles?.imagePath ?? imagePath,
    });
  }, [
    boardName,
    imagePath,
    onSingleFlash,
    target,
    targetMedium,
    task.finishedAt,
    task.id,
    task.status,
    taskId,
  ]);
  const terminal = !!taskId && task.id === taskId && ended(task.status);
  const running = !!taskId && !terminal;
  const locked = !!busy || running;
  useEffect(() => onBusyChange(locked), [locked, onBusyChange]);
  const statusText = taskId
    ? stateName(task.status)
    : busy || (failedPreflight ? '未提交烧录' : target ? '等待确认' : '就绪');
  const statusTone = terminal
    ? task.status
    : failedPreflight
      ? 'failed'
      : busy || running
        ? 'working'
        : undefined;
  const statusTarget =
    (choice?.reader ? choice.model : selected?.device.name || boardName) || '未选择板子';
  const watchTarget = (active || step === 4) && !choice?.reader && step >= 3 && !taskId;
  // Keep monitoring the confirmed target while the user visits another workspace.
  // A second board can reconnect to the same USB port with the same VID/PID.
  useEffect(() => {
    setWatchReady(false);
    setWatchError('');
    if (!watchTarget) return;
    let current = true;
    let release: (() => void) | undefined;
    void subscribeUsbHotplug((event) => {
      const usb = reviewingUsb.current;
      if (!current || !usb || !leftUsbTarget(event, usb)) return;
      reviewingUsb.current = null;
      setTarget(null);
      setSelected(null);
      setCount(null);
      setStep(3);
      setError('目标 USB 已断开，请重新选择设备并预检。');
      setFailedPreflight(reviewedContext.current);
    })
      .then((stop) => {
        if (!current) stop();
        else {
          release = stop;
          setWatchReady(true);
        }
      })
      .catch((error) => {
        if (current) setWatchError('无法监听设备连接变化：' + formatErrorMessage(error));
      });
    return () => {
      current = false;
      reviewingUsb.current = null;
      release?.();
    };
  }, [watchTarget, interfaceRevision]);
  useEffect(() => {
    onStatusChange?.({ target: statusTarget, task: statusText });
  }, [statusTarget, statusText, onStatusChange]);
  function invalidate() {
    reviewingUsb.current = null;
    reviewedContext.current = null;
    setTarget(null);
    setError('');
    setFailedPreflight(null);
  }
  function clearFiles() {
    setReviewReady(false);
    setImagePath('');
    setLoaderPath('');
    setCandidate(null);
  }
  function chooseHardware(next: TargetChoice | null) {
    if (
      choice?.model === next?.model &&
      choice?.medium === next?.medium &&
      !!choice?.reader === !!next?.reader
    )
      return;
    const id = platformPreset(next);
    setPlatformSaveError('');
    setChoice(next);
    invalidate();
    clearFiles();
    setSelection(platformSelection(next, id));
    setRouteOverride(null);
    setBoardVariant('');
    setSource('local');
    setSelected(null);
    setCount(null);
  }
  function selectVariant(name: string) {
    if (name === boardVariant) return;
    invalidate();
    clearFiles();
    setSelected(null);
    setBoardVariant(name);
  }
  function changeSource(value: V2ImageSource) {
    if (value === source) return;
    invalidate();
    if (value === 'catalog' || source === 'catalog') clearFiles();
    setSelected(null);
    setSource(value);
  }
  const loadImage = useCallback((path: string) => {
    setReviewReady(false);
    setCandidate(null);
    setSource('local');
    setImagePath(path.trim());
    recheck((r) => r + 1);
    setTarget(null);
    setSelected(null);
    setError('');
  }, []);
  const restoreFiles = useCallback(
    (image: string, loader: string) => {
      loadImage(image);
      setLoaderPath(loader);
    },
    [loadImage]
  );
  function loadLoader(path: string) {
    if (candidate) return;
    setLoaderPath(path.trim());
    setReviewReady(false);
    recheck((r) => r + 1);
    invalidate();
  }
  function changeRoute(next: BasicRoute) {
    if (candidate || next === routeKey) return;
    setRouteOverride(next);
    if (source === 'catalog' && next !== 'mainline_spinor') setSource('local');
    clearFiles();
    setSelected(null);
    invalidate();
  }
  function useImageAsLoader(next: BasicRoute) {
    if (candidate || !imagePath) return;
    setRouteOverride(next);
    setLoaderPath(imagePath);
    loadImage('');
  }
  function changeVendor(next: VendorSelection) {
    if (selection?.route !== next.route) {
      clearFiles();
      setSelected(null);
    }
    setSelection(next);
    setTarget(null);
    setError('');
  }
  async function chooseFile(which: 'image' | 'loader') {
    const result = await open({
      multiple: false,
      directory: false,
      defaultPath: imagePickerDirectory((which === 'loader' && loaderPath) || imagePath),
      title: which === 'image' ? '选择本地镜像' : '选择匹配的 RAM Loader',
      filters:
        which === 'image'
          ? [
              {
                name: '系统镜像',
                extensions: ['img', 'bin', 'xz', 'gz', 'wic', 'dfu', 'tsv', 'uuu', 'lst', 'kdimg'],
              },
              { name: '所有文件', extensions: ['*'] },
            ]
          : [{ name: 'RAM Loader', extensions: ['img', 'bin', 'fex'] }],
    });
    if (typeof result === 'string') {
      if (which === 'image') loadImage(result);
      else loadLoader(result);
    }
  }
  const handleFileDrop = useEffectEvent((x: number, y: number, path: string) => {
    const zone = document.elementFromPoint(x, y)?.closest<HTMLElement>('[data-imager-drop]');
    if (!zone || !wizardRef.current?.contains(zone)) return;
    if (zone.dataset.imagerDrop === 'loader') loadLoader(path);
    else if (zone.dataset.imagerDrop === 'image') loadImage(path);
  });
  useEffect(() => {
    if (!active || choice?.reader || step !== 2 || source !== 'local') return;
    let disposed = false;
    let stop: (() => void) | undefined;
    try {
      void getCurrentWebview()
        .onDragDropEvent((e) => {
          if (disposed || lock.current || e.payload.type !== 'drop' || e.payload.paths.length !== 1)
            return;
          handleFileDrop(
            e.payload.position.x / window.devicePixelRatio,
            e.payload.position.y / window.devicePixelRatio,
            e.payload.paths[0]
          );
        })
        .then((f) => {
          if (disposed) f();
          else stop = f;
        })
        .catch(() => {});
    } catch {
      /* The system file chooser is always available in the desktop application. */
    }
    return () => {
      disposed = true;
      stop?.();
    };
  }, [active, choice?.reader, step, source]);
  function selectCandidate(c: StagedFirmware) {
    invalidate();
    setSelected(null);
    setSource('catalog');
    setRouteOverride('mainline_spinor');
    setReviewReady(false);
    setCandidate(c);
    setImagePath(c.imagePath);
    setLoaderPath(c.loaderPath);
    recheck((r) => r + 1);
  }
  const selectTarget = useCallback(
    (device: WorkbenchDevice | null, usb: WorkbenchFlasherDevice | null) => {
      if (lock.current) return;
      setSelection((previous) => {
        const key = usb?.key ?? '';
        if (!previous || previous.targetKey === key) return previous;
        if (previous.route === 'rk-emmc') return { ...previous, targetKey: key };
        if (!previous.targetKey) return previous;
        return { ...previous, targetKey: '', medium: '', alt: '', address: '' };
      });
      setSelected(device && usb ? { device, usb } : null);
      setTarget(null);
      if (device && usb) setError('');
    },
    []
  );
  function back(to: BasicStep) {
    if (locked || taskId || to >= step) return;
    invalidate();
    setSelected(null);
    setCount(null);
    setStep(to);
  }
  async function run(label: string, fn: () => Promise<void>) {
    if (lock.current || running) return;
    lock.current = true;
    setBusy(label);
    setError('');
    setFailedPreflight(null);
    try {
      await fn();
    } catch (e) {
      if (label === '只读预检中' || e instanceof PreSubmitError) {
        reviewingUsb.current = null;
        setFailedPreflight(reviewedContext.current);
        setSelected(null);
        setCount(null);
      }
      setError(formatErrorMessage(e));
    } finally {
      setBusy('');
      lock.current = false;
    }
  }
  const rockchipLocal = board?.chipVendor === 'rockchip' && source === 'local';
  async function inspectFiles(): Promise<Files> {
    if (
      (!rockchipLocal && !reviewReady) ||
      !image?.value ||
      !board ||
      (board.needsLoader && !loader?.value)
    )
      throw new Error('请先核对镜像和所需的 Loader。');
    const fresh = await identities(imagePath, board.needsLoader ? loaderPath : '');
    await recheckImageEvidence(reviewEvidence.current);
    if (
      !fresh.image.sizeBytes ||
      fresh.image.sha256 !== image.value.sha256 ||
      (board.needsLoader && fresh.loader?.sha256 !== loader?.value?.sha256)
    ) {
      recheck((r) => r + 1);
      throw new Error('文件内容已变化，请重新核对镜像与 Loader。');
    }
    if (
      candidate &&
      (candidate.manifest.image.sha256 !== fresh.image.sha256 ||
        candidate.manifest.loader.sha256 !== fresh.loader?.sha256)
    ) {
      throw new Error('文件与发布清单不符，请重新获取资源。');
    }
    return fresh;
  }
  async function checkVendor(targetUsb: WorkbenchFlasherDevice, profile: WorkbenchDevice) {
    if (!selection) return '';
    const fresh = await inspectVendorImage(selection.route, imagePath);
    const reason = vendorGate(selection, fresh, targetUsb, 'target', profile, choice?.medium);
    if (reason) throw new Error(reason);
    const signature = JSON.stringify(fresh);
    if (signature !== JSON.stringify(inspection))
      throw new Error('厂商镜像或依赖文件已变化，请返回选择系统并重新分析。');
    return signature;
  }
  async function preflight() {
    if (!selected || !board || !watchReady) return;
    invalidate();
    const reviewing = selected.usb;
    reviewedContext.current = {
      board: boardName,
      device: selected.device.name,
      route,
      storage: board.storage,
      imagePath,
      loaderPath: board.needsLoader ? loaderPath : '',
      usb: reviewing.key,
      usbId: [reviewing.vid, reviewing.pid].map((v) => v.toString(16).padStart(4, '0')).join(':'),
      mode: reviewing.mode,
    };
    reviewingUsb.current = reviewing;
    const files = await inspectFiles();
    const fresh = await checkTarget(selected.device);
    const vendorEvidence = await checkVendor(fresh.usb, fresh.device);
    if (!sameUsb(selected.usb, fresh.usb)) {
      setSelected(null);
      throw new Error('实际接口已变化，请重新选择设备。');
    }
    if (reviewingUsb.current !== reviewing) throw new Error('目标 USB 连接已变化，请重新选择。');
    fresh.device = await resolveFlashTarget(fresh.device);
    if (fresh.device.id == null) throw new Error('无法准备本次烧录目标。');
    let ticket: FirmwareConfirmation | null = null;
    let publishedFiles: Preflight['publishedFiles'];
    if (candidate) {
      const bound = await invokeCommand(
        'workbench_firmware_download',
        {
          deviceId: fresh.device.id,
          request: {
            releaseId: candidate.releaseId,
            indexSha256: candidate.indexSha256,
            applicationId: candidate.manifest.applicationId,
            version: candidate.manifest.version,
            channel: 'stable',
            loaderPath,
          },
        },
        { timeoutMs: 190000 }
      );
      if (
        bound.deviceId !== fresh.device.id ||
        bound.boardUid !== fresh.device.boardUid ||
        bound.manifest.image.sha256 !== files.image.sha256 ||
        bound.manifest.loader.sha256 !== files.loader?.sha256 ||
        reviewingUsb.current !== reviewing
      )
        throw new Error('设备或发布文件已变化，请重新预检。');
      publishedFiles = { imagePath: bound.imagePath, loaderPath: bound.loaderPath };
      ticket = await invokeCommand('workbench_firmware_prepare', {
        deviceId: fresh.device.id,
        candidateId: bound.id,
        postAction: 'reboot',
      });
    }
    if (reviewingUsb.current !== reviewing) throw new Error('目标 USB 连接已变化，请重新预检。');
    reviewingUsb.current = fresh.usb;
    setTarget({ ...fresh, files, ticket, vendorEvidence, publishedFiles });
    setStep(4);
  }
  async function startFlash(confirmed: boolean) {
    if (!board || !confirmed || !target?.device.id || taskId) return;
    const deviceId = target.device.id;
    let submitted = false;
    try {
      const files = await inspectFiles();
      if (
        files.image.sha256 !== target.files.image.sha256 ||
        files.loader?.sha256 !== target.files.loader?.sha256
      )
        throw new Error('确认后文件已变化，请重新预检。');
      const fresh = await checkTarget(target.device);
      if (!sameUsb(fresh.usb, target.usb))
        throw new Error('USB 设备标识或工作模式已变化，请重新检查接口。');
      if ((await checkVendor(fresh.usb, fresh.device)) !== target.vendorEvidence)
        throw new Error('厂商目标或镜像依赖已变化，请重新预检。');
      if (!watchReady || reviewingUsb.current !== target.usb)
        throw new Error('目标 USB 连接已变化，请重新预检。');
      // The backend owns device transitions after the explicit start request.
      reviewingUsb.current = null;
      submitted = true;
      const singlePort = {
        model: boardName,
        medium: board.storage,
        key: fresh.usb.key,
        vid: fresh.usb.vid,
        pid: fresh.usb.pid,
      };
      const id = target.ticket
        ? await invokeCommand('workbench_firmware_start', {
            deviceId,
            confirmationId: target.ticket.id,
            confirmed,
            singlePort,
          })
        : await invokeCommand('workbench_start_flash', {
            deviceId,
            firmwarePath: imagePath,
            singlePort,
            options: selection
              ? vendorFlashOptions(selection, loaderPath, inspection, confirmed)
              : flashOptions(board.route, board.chipVendor, loaderPath),
          });
      setTaskId(id);
    } catch (e) {
      const started =
        target.ticket &&
        /FIRMWARE_TASK_STARTED_RECORD_FAILED:([^:\s]+):DO_NOT_RETRY/.exec(formatErrorMessage(e));
      if (started) {
        setTaskId(started[1]);
        setError('任务已经启动，发布记录未完整保存。');
        return;
      }
      setSelected(null);
      setTarget(null);
      setStep(3);
      if (!submitted) throw new PreSubmitError(formatErrorMessage(e));
      throw new Error('提交未取得任务编号，请先在任务记录核对设备状态。' + formatErrorMessage(e));
    }
  }
  function retry() {
    if (!terminal) return;
    setTaskId('');
    invalidate();
    setSelected(null);
    setCount(null);
    setStep(3);
  }
  const vendorLabels: Record<string, string> = {
    'rk-update': '瑞芯微厂商升级包',
    'rk-emmc': '瑞芯微主线 eMMC 整盘',
    'nxp-uuu': 'NXP UUU 脚本',
    'nxp-configured': 'NXP 板级配置',
    'st-dfuse': 'STM32 DfuSe 容器',
    'st-raw': 'STM32 RAW',
    'k230-kdimage': 'K230 分区包',
    'k230-raw': 'K230 RAW',
  };
  const route = selection
    ? vendorLabels[selection.route]
    : (
        {
          mainline_spinor: '全志 SPI NOR 物理写入',
          mainline_emmc: '全志主线 eMMC',
          mainline_nand: '全志主线 NAND 组件包',
          vendor: '全志原厂系统',
        } as Record<string, string>
      )[routeKey || 'vendor'];
  const usesRecipe = board?.route === 'vendor' && board.chipVendor !== 'allwinner';
  const verify =
    board?.route === 'mainline_spinor'
      ? '独立物理回读校验'
      : usesRecipe
        ? '由当前厂商配置决定'
        : '启用后端写入校验';
  const imageError =
    inspectionError ||
    image?.error ||
    (candidate && image?.value && !imageValid ? '镜像 SHA-256 与清单不符。' : '');
  const vendorFileIssue = selection && inspection ? vendorGate(selection, inspection) : '';
  const targetIssue =
    step === 3 && selection && selected
      ? vendorGate(selection, inspection, selected.usb, 'target', selected.device, choice?.medium)
      : '';
  const filesReady =
    (rockchipLocal || reviewReady) &&
    imageValid &&
    (!board?.needsLoader || loaderValid) &&
    (!selection || (!!inspection && !vendorFileIssue));
  const cardReader = !!choice?.reader;
  const enabled =
    step === 1
      ? !!choice && (!!board || cardReader)
      : step === 2
        ? rockchipLocal
          ? !!imagePath.trim() && (!board?.needsLoader || !!loaderPath.trim())
          : filesReady && (source === 'local' || (source === 'catalog' && !!candidate))
        : watchReady && !!selected && filesReady && !targetIssue;
  const canAdvance =
    step < 4 && (!cardReader || step === 1) && !failedPreflight && !locked && enabled;
  function saveHardware(hardware: TargetChoice, variant: string) {
    const platform = { ...hardware, boardVariant: variant.trim() };
    if (!isSavablePlatform(platform)) {
      if (platformOnly) setPlatformSaveError('此平台配置无法保存，请检查板型和介质。');
      return;
    }
    const saved = onSavePlatform(platform);
    setPlatformSaveError(saved ? '' : '烧录平台配置已满，可在工作台增加容量。');
  }
  function advance() {
    if (!canAdvance) return;
    if (step === 1 && choice) {
      saveHardware(choice, boardVariant);
      if (platformOnly) return;
    }
    if (step === 3) void run('只读预检中', preflight);
    else {
      invalidate();
      setStep((step + 1) as BasicStep);
    }
  }
  const stage = step === 1 ? (manufacturer ? 2 : 1) : step === 2 ? 3 : 4;
  const stageValues = [
    manufacturers.find((v) => v.id === manufacturer)?.brand ?? (cardReader ? '读卡器直写' : ''),
    boardName || choice?.model,
    baseName(imagePath),
    cardReader
      ? readerName
      : selected && [selected.usb.mode, selected.usb.port].filter(Boolean).join(' · '),
  ];
  const prompts = [
    '选择芯片厂商',
    '选择型号与介质',
    '选择系统镜像',
    cardReader ? '选择存储卡' : '选择下载设备',
  ];
  const directCard = cardReader && !manufacturer;
  const visibleStages = STEPS.map((name, index) => ({
    name: cardReader && index === 3 ? '存储卡' : name,
    index,
    number: index + 1,
  })).slice(directCard ? 2 : 0, platformOnly ? 2 : STEPS.length);
  function selectStage(n: number) {
    if (locked || taskId || n > stage) return;
    if (n === 1) {
      back(1);
      chooseHardware(null);
      setManufacturer(null);
      setPickerVersion((v) => v + 1);
    } else if (n === 2 && manufacturer) back(1);
    else if (n === 3) back(2);
    else if (n === 4 && step === 4) back(3);
  }
  function openReader() {
    saveHardware(genericCardReader, '');
    if (platformOnly) return;
    chooseHardware(genericCardReader);
    setManufacturer(null);
    setReaderName('');
    setStep(2);
  }
  return (
    <section
      ref={wizardRef}
      className="v2-basic studio-wizard"
      aria-label={platformOnly ? '添加烧录平台配置' : '单台烧录'}
      data-step={step}
    >
      <div className="studio-canvas">
        <div className="single-flow-bar">
          <nav className="single-steps" aria-label={platformOnly ? '配置步骤' : '烧录步骤'}>
            {visibleStages.map(({ name, index: i, number: n }, position) => (
              <button
                key={name}
                type="button"
                id={'v2-step-' + n}
                disabled={locked || !!taskId || n > stage}
                aria-current={n === stage ? 'step' : undefined}
                data-done={n < stage}
                onClick={() => selectStage(n)}
              >
                <span className="single-step-number" aria-hidden="true">
                  {n < stage ? <LynxIcon name="check" size={16} /> : position + 1}
                </span>
                <span className="single-step-label">
                  <small>{name}</small>
                  <strong title={stageValues[i] || undefined}>
                    {stageValues[i] || prompts[i]}
                  </strong>
                </span>
              </button>
            ))}
          </nav>
          <div className="single-flow-actions">
            {platformOnly && (
              <button type="button" onClick={onCancelPlatform}>
                取消添加
              </button>
            )}
            {directCard && (
              <button type="button" disabled={locked || !!taskId} onClick={() => selectStage(1)}>
                <LynxIcon name="board" size={16} />
                选择开发板
              </button>
            )}
            {!platformOnly && (
              <button type="button" onClick={onOpenQuick}>
                <LynxIcon name="plug" size={16} />
                已绑定端口
              </button>
            )}
          </div>
        </div>
        <div className="v2-content">
          <fieldset className="v2-control-area" disabled={!!busy}>
            {step === 1 && (
              <V2BoardPicker
                key={pickerVersion}
                manufacturer={manufacturer}
                onManufacturer={setManufacturer}
                active={active}
                choice={choice}
                onChoice={chooseHardware}
                boardName={boardVariant}
                onBoardName={selectVariant}
                onOpenReader={openReader}
              />
            )}
            {cardReader && step >= 2 && choice && (
              <HostCardWriter
                key={choice.model}
                active={active}
                model={choice.model}
                onTargetName={setReaderName}
                onSingleFlash={onSingleFlash}
                step={step}
                onStep={(n) => {
                  setError('');
                  if (n === 1 && !manufacturer) chooseHardware(null);
                  setStep(n);
                }}
                run={run}
                onPath={setImagePath}
                busy={busy}
              />
            )}
            {step === 2 && !cardReader && board && (
              <V2SystemPicker
                memoryScope={JSON.stringify([
                  choice?.model,
                  board.storage,
                  boardName,
                  vendorRoute ?? board.route,
                ])}
                onRestore={restoreFiles}
                board={board}
                boardName={boardName}
                source={source}
                onSource={changeSource}
                imagePath={imagePath}
                identity={image?.value ?? null}
                reading={!!imagePath && !image}
                onBrowse={() => void run('选择镜像', () => chooseFile('image'))}
                onImagePath={loadImage}
                onCandidate={selectCandidate}
                candidate={candidate}
                fileError={imageError}
                route={board.route}
                onRoute={changeRoute}
                onUseImageAsLoader={useImageAsLoader}
                loaderPath={loaderPath}
                loaderIdentity={loader?.value ?? null}
                loaderError={loader?.error}
                onChooseLoader={() => void run('选择引导来源', () => chooseFile('loader'))}
                onReviewReady={observeReview}
                vendorTitle={selection ? route : undefined}
                vendorControls={
                  selection && (
                    <VendorRoutePanel
                      boardName={boardName}
                      mode={board.mode}
                      vendor={board.chipVendor}
                      selection={selection}
                      inspection={inspection}
                      fileIssue={vendorFileIssue}
                      loaderError={loader?.error}
                      onChange={changeVendor}
                      imagePath={imagePath}
                      loaderPath={loaderPath}
                      onChooseImage={() => void run('选择镜像', () => chooseFile('image'))}
                      onChooseLoader={() => void run('选择 Loader', () => chooseFile('loader'))}
                    />
                  )
                }
              />
            )}
            {step === 2 &&
              board &&
              filesReady &&
              !cardReader &&
              !candidate &&
              (!selection ||
                ['rk-update', 'nxp-uuu'].includes(selection.route) ||
                (selection.route === 'nxp-configured' && !!selection.uuuRecipe)) && (
                <SaveRecipe
                  recipe={{
                    name: '',
                    model: boardName,
                    medium: board.storage,
                    image: imagePath,
                    kind: (
                      {
                        allwinner: 'openixcli',
                        rockchip: 'openrockcli',
                        nxp: 'uuu',
                        st: 'dfu-util',
                        kendryte: 'k230',
                      } as Record<string, string>
                    )[board.chipVendor],
                    deviceId: null,
                    options: selection
                      ? vendorFlashOptions(selection, loaderPath, inspection)
                      : flashOptions(board.route, board.chipVendor, loaderPath),
                  }}
                />
              )}
            {step === 3 && candidate && selected && !failedPreflight && (
              <details className="station-card" key={selected.usb.key}>
                <summary>首次使用此工位的目录固件？核对板卡硬件档案</summary>
                <FirmwareProfileForm
                  resolveId={async () => {
                    const fresh = await checkTarget(selected.device);
                    if (!sameUsb(fresh.usb, selected.usb))
                      throw new Error('接口已变化，请重新选择目标');
                    const device = await resolveFlashTarget(fresh.device);
                    if (device.id == null) throw new Error('无法保存该 USB 口的板卡档案');
                    return device.id;
                  }}
                  onSaved={async () => {
                    setError('');
                  }}
                />
              </details>
            )}
            {step === 3 && failedPreflight && (
              <WritePreflightFailure
                context={failedPreflight}
                message={error}
                onReconnect={() => {
                  invalidate();
                  setSelected(null);
                  setCount(null);
                  refreshInterface((n) => n + 1);
                }}
              />
            )}
            {step === 3 && !cardReader && board && !failedPreflight && (
              <V2Interface
                key={interfaceRevision}
                routeLabel={route}
                vendorTarget={
                  selection &&
                  selected && (
                    <VendorTargetPanel
                      targetMedium={choice?.medium}
                      selection={selection}
                      inspection={inspection}
                      usb={selected.usb}
                      profile={selected.device}
                      onChange={changeVendor}
                    />
                  )
                }
                board={board}
                boardName={boardName}
                busy={locked}
                onTargetChange={selectTarget}
                onDetected={setCount}
                active={active}
                onOpenPorts={onOpenPorts}
              />
            )}
            {step === 4 && !cardReader && board && target && (
              <V2Write
                saveRecipe={
                  !taskId && (
                    <SaveRecipe
                      saveLabel={selection?.route === 'rk-emmc' ? '保存整盘擦除配置' : undefined}
                      recipe={{
                        name: '',
                        model: boardName,
                        medium: board.storage,
                        image: target.publishedFiles?.imagePath ?? imagePath,
                        kind: target.device.flasherKind,
                        deviceId: target.device.id ?? null,
                        candidateId: target.ticket?.candidateId,
                        options: selection
                          ? vendorFlashOptions(
                              selection,
                              loaderPath,
                              inspection,
                              selection.route === 'rk-emmc'
                            )
                          : flashOptions(
                              board.route,
                              board.chipVendor,
                              target.publishedFiles?.loaderPath ?? loaderPath
                            ),
                      }}
                    />
                  )
                }
                snapshot={{
                  board: boardName,
                  deviceId: target.device.id ?? undefined,
                  candidateId: target.ticket?.candidateId,
                  eraseEmmcUserArea: board.route === 'rockchip_raw_emmc',
                  targetDetails: selection
                    ? [
                        ...(selection.medium
                          ? [['目标介质', selection.medium] as [string, string]]
                          : []),
                        ...(selection.alt !== ''
                          ? [['DFU Alternate', selection.alt] as [string, string]]
                          : []),
                        ...(selection.address
                          ? [['目标地址', selection.address] as [string, string]]
                          : []),
                        ...(inspection
                          ? [['输入格式', inspection.format] as [string, string]]
                          : []),
                      ]
                    : undefined,
                  chip: board.chip,
                  vendor: linuxVendorLabel(board.chipVendor),
                  storage: board.storage,
                  route,
                  imagePath,
                  imageSize: target.files.image.sizeBytes,
                  imageSha256: target.files.image.sha256,
                  loaderPath,
                  loaderSha256: target.files.loader?.sha256,
                  device: target.device.name,
                  port: portLabel(target.usb),
                  usb:
                    target.usb.vid.toString(16).padStart(4, '0') +
                    ':' +
                    target.usb.pid.toString(16).padStart(4, '0') +
                    ' · ' +
                    target.usb.key,
                  mode: target.usb.mode,
                  verify,
                  postAction: usesRecipe ? '由当前厂商配置决定' : '校验成功后发送重启指令',
                }}
                task={taskId ? task : undefined}
                busy={!!busy}
                onStart={(confirmed) => void run('复核并提交', () => startFlash(confirmed))}
                onBack={() => back(3)}
                onRetry={retry}
                onOpenRecords={onOpenRecords}
              />
            )}
          </fieldset>
          {targetIssue && !failedPreflight && (
            <p role="status" className="vi-help">
              {targetIssue}
            </p>
          )}
          {!failedPreflight && (error || (step === 3 && (watchError || loader?.error))) && (
            <p role="alert" className="v2-engine-error">
              {error || watchError || loader?.error}
              {step === 3 && !cardReader && (
                <button
                  type="button"
                  onClick={() => {
                    invalidate();
                    setSelected(null);
                    refreshInterface((n) => n + 1);
                  }}
                >
                  重新检测设备
                </button>
              )}
            </p>
          )}
        </div>
        {platformSaveError && (
          <p className="vi-help" role="status">
            {platformSaveError}
          </p>
        )}
        {step < 4 && (step !== 1 || choice) && (!cardReader || step === 1) && !failedPreflight && (
          <div className="v2-foot-actions">
            <p className="flash-next-hint">
              {step === 1
                ? choice
                  ? choice.model + ' / ' + (choice.medium === 'SD' ? 'TF / SD' : choice.medium)
                  : '请选择芯片型号和目标存储'
                : step === 2
                  ? rockchipLocal
                    ? '选择所需文件即可连接设备，镜像检查在后台继续'
                    : '镜像及所需引导文件就绪后继续'
                  : rockchipLocal && !filesReady
                    ? imageError ||
                      loader?.error ||
                      vendorFileIssue ||
                      '正在后台检查镜像，可以先选择 USB 端口'
                    : '下一步只读预检，不会立即写入'}
            </p>
            {step > 1 && (
              <button type="button" disabled={locked} onClick={() => back((step - 1) as BasicStep)}>
                ← 上一步
              </button>
            )}
            <button
              type="button"
              className="v2-primary"
              id={step === 3 ? 'v2-preflight' : undefined}
              disabled={locked || !enabled}
              onClick={advance}
            >
              {platformOnly
                ? '保存平台配置'
                : step === 1
                  ? '下一步：选择系统'
                  : step === 2
                    ? '下一步：设备连接'
                    : '下一步：确认烧写'}{' '}
              {platformOnly ? <LynxIcon name="save" size={20} /> : <ArrowRight20Regular />}
            </button>
          </div>
        )}
        {step > 1 && !(cardReader && step === 3) && (
          <footer className="v2-foot">
            <div className="v2-status-facts" role="status">
              <span>
                <i aria-hidden="true" className={statusTone} />
                {statusText}
              </span>
              <span>
                <UsbPlug24Regular />
                {cardReader
                  ? '电脑读卡器'
                  : count === null
                    ? 'USB 未检测'
                    : '检测到 ' + count + ' 台'}
              </span>
              <span>
                <Layer24Regular />
                {cardReader ? choice?.model + ' / TF / SD' : boardName}
              </span>
            </div>
          </footer>
        )}
      </div>
    </section>
  );
}
