import { LynxIcon } from '../../CoreUI';
import { FirmwareProfileForm } from '../Workbench/FirmwareLifecyclePanel';
import { SaveRecipe } from './StationPanel';
import { HostCardWriter } from './HostCardWriter';
import { V2BoardPicker } from './TargetPicker';
import {
  isSavablePlatform,
  readLastFlash,
  writeLastFlash,
  type FlashPlatform,
  type LastFlash,
} from './imagerHistory';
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
import { awMainline } from './imageReviewModel';
import {
  defaultVendorSelection,
  inspectVendorImage,
  vendorNeedsLoader,
  vendorRoutes,
  vendorGate,
  vendorTargetGate,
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
    route: 'vendor',
    needsLoader: false,
  },
  ...allwinnerModels.map((model): BoardPreset => ({
    id: allwinnerEmmcPreset(model),
    name: model === 'T153' ? 'T153 Omnigate' : model,
    chipVendor: 'allwinner',
    chip: '全志 · ' + model,
    storage: 'eMMC',
    mode: 'FEL',
    route: 'vendor',
    needsLoader: false,
  })),
  ...rockchipModels.map((model): BoardPreset => ({
    id: model.toLowerCase(),
    name: model,
    chipVendor: 'rockchip',
    chip: '瑞芯微 · ' + model,
    storage: 'eMMC',
    mode: 'Maskrom / Loader',
    route: 'vendor',
    needsLoader: false,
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

function platformRoutes(
  choice: TargetChoice | null,
  variant = ''
): {
  selection: VendorSelection | null;
  routeOverride: BasicRoute | null;
  lastFlash: LastFlash | null;
} {
  const presetId = platformPreset(choice);
  const preset = BOARD_PRESETS.find((p) => p.id === presetId);
  if (!choice || !preset || choice.reader)
    return { selection: null, routeOverride: null, lastFlash: null };
  const allwinner = preset.chipVendor === 'allwinner';
  const name = variant.trim() || (allwinner ? preset.name : choice.model);
  const scope: [string, string, string] = [choice.model, choice.medium, name];
  if (allwinner) {
    const mainline = awMainline(choice.medium);
    const lastFlash = readLastFlash(scope, mainline ? ['vendor', mainline] : ['vendor']);
    return {
      selection: null,
      routeOverride: mainline && lastFlash?.route === mainline ? mainline : null,
      lastFlash,
    };
  }
  const selection = defaultVendorSelection(preset.chipVendor);
  const routes = vendorRoutes[preset.chipVendor] ?? [];
  const lastFlash = readLastFlash(
    scope,
    routes.map(({ route }) => route)
  );
  selection.route =
    routes.find(({ route }) => route === lastFlash?.route)?.route ?? selection.route;
  return { selection, routeOverride: null, lastFlash };
}

type Files = { image: FileIdentity; loader: FileIdentity | null };
type Target = { device: WorkbenchDevice; usb: WorkbenchFlasherDevice };
type Preflight = Target & {
  files?: Files;
  ticket: FirmwareConfirmation | null;
  publishedFiles?: { imagePath: string; loaderPath: string };
  vendorEvidence?: string;
};
interface ImagerPageProps {
  active: boolean;
  initialPlatform: FlashPlatform | null;
  onSwitchPlatform: () => void;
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
  onSwitchPlatform,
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
  const [showManufacturers, setShowManufacturers] = useState(!initialPlatform);
  const [readerName, setReaderName] = useState('');
  const [choice, setChoice] = useState<TargetChoice | null>(initialPlatform);
  const boardId = platformPreset(choice);
  const [boardVariant, setBoardVariant] = useState(initialPlatform?.boardVariant ?? '');
  const [platformSaveError, setPlatformSaveError] = useState('');
  const [routes, setRoutes] = useState(() => platformRoutes(initialPlatform, boardVariant));
  const { selection, routeOverride } = routes;
  const [reviewReady, setReviewReady] = useState(false);
  const [reviewProblem, setReviewProblem] = useState('');
  const reviewEvidence = useRef<ImageReviewEvidence | null>(null);
  const observeReview = useCallback(
    (ready: boolean, evidence?: ImageReviewEvidence, problem = '') => {
      reviewEvidence.current = ready ? (evidence ?? null) : null;
      setReviewReady(ready);
      setReviewProblem(problem);
    },
    []
  );
  const [interfaceRevision, refreshInterface] = useState(0);
  const [source, setSource] = useState<V2ImageSource>('local');
  const [imagePath, setImagePath] = useState(routes.lastFlash?.path ?? '');
  const [loaderPath, setLoaderPath] = useState(routes.lastFlash?.loaderPath ?? '');
  const [imageRevision, recheckImage] = useState(0);
  const [loaderRevision, recheckLoader] = useState(0);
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
  const pendingReview = useRef<{ selected: Target; confirmed: true } | null>(null);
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
  const inspectionKey = JSON.stringify([vendorRoute, imagePath, imageRevision]);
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
  const image = useFingerprint(choice?.reader ? '' : imagePath, imageRevision);
  const loader = useFingerprint(loaderPath, loaderRevision);
  const imageValid =
    !!image?.value && (!candidate || candidate.manifest.image.sha256 === image.value.sha256);
  const loaderValid =
    !!loader?.value && (!candidate || candidate.manifest.loader.sha256 === loader.value.sha256);
  const task = useBasicTask(taskId);
  const recordedTask = useRef('');
  const targetMedium = board?.storage;
  const flashRoute = vendorRoute ?? board?.route;
  const flashLoader = board?.needsLoader ? (target?.publishedFiles?.loaderPath ?? loaderPath) : '';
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
    const path = target.publishedFiles?.imagePath ?? imagePath;
    if (choice && flashRoute) {
      writeLastFlash([choice.model, targetMedium, boardName], {
        route: flashRoute,
        path,
        loaderPath: flashLoader,
      });
    }
    onSingleFlash({
      name: target.device.name,
      binding: target.usb.key,
      kind: target.device.flasherKind,
      finishedAt: task.finishedAt ? task.finishedAt * 1000 : Date.now(),
      locationLabel: portLabel(target.usb),
      model: boardName,
      medium: targetMedium,
      image: path,
    });
  }, [
    choice,
    flashRoute,
    flashLoader,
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
  const preparing = step === 4 && !taskId && !choice?.reader;
  const reviewing = step === 3 || preparing;
  const watchTarget = (active || !!selected) && !choice?.reader && reviewing && !taskId;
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
      if (lock.current) {
        setError('目标 USB 已断开，请重新选择设备。');
        setFailedPreflight(reviewedContext.current);
      }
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
  function resetFiles(lastFlash: LastFlash | null = null) {
    setReviewReady(false);
    setImagePath(lastFlash?.path ?? '');
    setLoaderPath(lastFlash?.loaderPath ?? '');
    setCandidate(null);
  }
  function chooseHardware(next: TargetChoice | null) {
    if (
      choice?.model === next?.model &&
      choice?.medium === next?.medium &&
      !!choice?.reader === !!next?.reader
    )
      return;
    setPlatformSaveError('');
    setChoice(next);
    invalidate();
    const nextRoutes = platformRoutes(next);
    resetFiles(nextRoutes.lastFlash);
    setRoutes(nextRoutes);
    setBoardVariant('');
    setSource('local');
    setSelected(null);
    setCount(null);
  }
  function selectVariant(name: string) {
    if (name === boardVariant) return;
    invalidate();
    const nextRoutes = platformRoutes(choice, name);
    resetFiles(nextRoutes.lastFlash);
    setSelected(null);
    setBoardVariant(name);
    setRoutes(nextRoutes);
  }
  function changeSource(value: V2ImageSource) {
    if (value === source) {
      if (value === 'local') browseImage();
      return;
    }
    invalidate();
    if (value === 'catalog' || source === 'catalog') resetFiles();
    setSelected(null);
    setSource(value);
  }
  const loadImage = useCallback((path: string) => {
    setReviewReady(false);
    setCandidate(null);
    setSource('local');
    setImagePath(path.trim());
    recheckImage((r) => r + 1);
    setTarget(null);
    setSelected(null);
    setError('');
  }, []);
  const restoreFiles = useCallback(
    (image: string, loader: string) => {
      loadImage(image);
      setLoaderPath(loader);
      recheckLoader((r) => r + 1);
    },
    [loadImage]
  );
  function loadLoader(path: string) {
    if (candidate) return;
    setLoaderPath(path.trim());
    setReviewReady(false);
    recheckLoader((r) => r + 1);
    invalidate();
  }
  function changeRoute(next: BasicRoute) {
    if (candidate || next === routeKey) return;
    setRoutes((r) => ({ ...r, routeOverride: next }));
    if (source === 'catalog' && next !== 'mainline_spinor') setSource('local');
    resetFiles();
    setSelected(null);
    invalidate();
  }
  function useImageAsLoader(next: BasicRoute) {
    if (candidate || !imagePath) return;
    setRoutes((r) => ({ ...r, routeOverride: next }));
    setLoaderPath(imagePath);
    loadImage('');
  }
  function changeVendor(next: VendorSelection) {
    reviewingUsb.current = null;
    if (selection?.route !== next.route) {
      resetFiles();
      setSelected(null);
    }
    setRoutes((r) => ({ ...r, selection: next }));
    setTarget(null);
    setError('');
  }
  function browseImage() {
    void run('选择镜像', () => chooseFile('image'));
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
    setRoutes((r) => ({ ...r, routeOverride: 'mainline_spinor' }));
    setReviewReady(false);
    setCandidate(c);
    setImagePath(c.imagePath);
    setLoaderPath(c.loaderPath);
    recheckImage((r) => r + 1);
    recheckLoader((r) => r + 1);
  }
  const selectTarget = useCallback(
    (device: WorkbenchDevice | null, usb: WorkbenchFlasherDevice | null) => {
      if (lock.current) return;
      reviewingUsb.current = null;
      setRoutes((routes) => {
        const previous = routes.selection;
        const key = usb?.key ?? '';
        if (!previous || previous.targetKey === key) return routes;
        if (previous.route === 'rk-emmc') {
          return { ...routes, selection: { ...previous, targetKey: key } };
        }
        if (!previous.targetKey) return routes;
        return {
          ...routes,
          selection: { ...previous, targetKey: '', medium: '', alt: '', address: '' },
        };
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
    setCount(null);
    if (to === 1) setShowManufacturers(!manufacturer);
    setStep(to);
  }
  function beginOperation(label: string) {
    if (lock.current || running) return false;
    lock.current = true;
    setBusy(label);
    setError('');
    setFailedPreflight(null);
    return true;
  }
  async function run(label: string, fn: () => Promise<void>) {
    if (beginOperation(label)) await finishOperation(fn);
  }
  async function finishOperation(fn: () => Promise<void>) {
    try {
      await fn();
    } catch (e) {
      if (e instanceof PreSubmitError) {
        reviewingUsb.current = null;
        setFailedPreflight(reviewedContext.current);
        setSelected(null);
        setTarget(null);
        setCount(null);
        setStep(3);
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
      recheckImage((r) => r + 1);
      if (board.needsLoader) recheckLoader((r) => r + 1);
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
  function reviewContext({ device, usb }: Target, preset: BoardPreset): PreflightContext {
    return {
      board: boardName,
      device: device.name,
      route,
      storage: preset.storage,
      imagePath,
      loaderPath: preset.needsLoader ? loaderPath : '',
      usb: usb.key,
      usbId: [usb.vid, usb.pid].map((v) => v.toString(16).padStart(4, '0')).join(':'),
      mode: usb.mode,
    };
  }
  const prepareConfirmation = useEffectEvent(async (current: () => boolean) => {
    if (!selected || !board || !watchReady) return;
    const reviewing = selected.usb;
    reviewedContext.current = reviewContext(selected, board);
    reviewingUsb.current = reviewing;
    if (!candidate) {
      const device = await resolveFlashTarget(selected.device);
      if (!current() || reviewingUsb.current !== reviewing) return;
      if (device.id == null) throw new Error('无法准备本次烧录目标。');
      setTarget({ device, usb: reviewing, ticket: null });
      return;
    }
    const files = await inspectFiles();
    const fresh = await checkTarget(selected.device);
    const vendorEvidence = await checkVendor(fresh.usb, fresh.device);
    if (!current() || reviewingUsb.current !== reviewing) return;
    if (!sameUsb(selected.usb, fresh.usb)) {
      throw new Error('实际接口已变化，请重新选择设备。');
    }
    fresh.device = await resolveFlashTarget(fresh.device);
    if (!current() || reviewingUsb.current !== reviewing) return;
    if (fresh.device.id == null) throw new Error('无法准备本次烧录目标。');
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
    if (!current()) return;
    const publishedFiles = { imagePath: bound.imagePath, loaderPath: bound.loaderPath };
    const ticket = await invokeCommand('workbench_firmware_prepare', {
      deviceId: fresh.device.id,
      candidateId: bound.id,
      postAction: 'reboot',
    });
    if (!current() || reviewingUsb.current !== reviewing) return;
    reviewingUsb.current = fresh.usb;
    setTarget({ ...fresh, files, ticket, vendorEvidence, publishedFiles });
  });
  async function submitConfirmedFlash(confirmed: true) {
    if (
      !board ||
      !target?.device.id ||
      taskId ||
      confirmBlocker ||
      reviewingUsb.current !== target.usb
    )
      throw new PreSubmitError('目标或文件已变化，请重新确认。');
    const deviceId = target.device.id;
    let submitted = false;
    try {
      const files = await inspectFiles();
      if (
        target.files &&
        (files.image.sha256 !== target.files.image.sha256 ||
          files.loader?.sha256 !== target.files.loader?.sha256)
      )
        throw new Error('确认后文件已变化，请重新预检。');
      const fresh = await checkTarget(target.device);
      if (!sameUsb(fresh.usb, target.usb))
        throw new Error('USB 设备标识或工作模式已变化，请重新检查接口。');
      const vendorEvidence = await checkVendor(fresh.usb, fresh.device);
      if (target.vendorEvidence !== undefined && vendorEvidence !== target.vendorEvidence)
        throw new Error('厂商目标或镜像依赖已变化，请重新预检。');
      if (!watchReady || reviewingUsb.current !== target.usb)
        throw new Error('目标 USB 连接已变化，请重新预检。');
      // The backend owns device transitions after the explicit start request.
      reviewingUsb.current = null;
      setTarget({ ...target, files, vendorEvidence });
      submitted = true;
      const singlePort = {
        model: boardName,
        chipModel: choice?.model,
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
      setStep(4);
    } catch (e) {
      const started =
        target.ticket &&
        /FIRMWARE_TASK_STARTED_RECORD_FAILED:([^:\s]+):DO_NOT_RETRY/.exec(formatErrorMessage(e));
      if (started) {
        setTaskId(started[1]);
        setStep(4);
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
    reviewing && selection && selected
      ? vendorTargetGate(selection, inspection, selected.usb, selected.device, choice?.medium)
      : '';
  const filesReady =
    (rockchipLocal || reviewReady) &&
    imageValid &&
    (!board?.needsLoader || loaderValid) &&
    (!selection || (!!inspection && !vendorFileIssue));
  const cardReader = !!choice?.reader;
  const pathsSelected = !!imagePath.trim() && (!board?.needsLoader || !!loaderPath.trim());
  const fileProblem =
    imageError ||
    loader?.error ||
    (candidate && loader?.value && !loaderValid ? 'Loader SHA-256 与清单不符。' : '') ||
    vendorFileIssue ||
    reviewProblem;
  const confirmBlocker =
    fileProblem ||
    (!pathsSelected && '请选择镜像和所需的 Loader') ||
    (!selected && '请选择 USB 设备') ||
    targetIssue ||
    (!watchReady && (watchError || '正在检测 USB 设备…')) ||
    (!target && error) ||
    '';
  function confirmFlash(confirmed: true) {
    if (!confirmed || !selected || !board || taskId || confirmBlocker) return;
    if (target && reviewingUsb.current !== target.usb) return;
    if (!beginOperation('正在检查镜像和设备')) return;
    reviewedContext.current = reviewContext(selected, board);
    reviewingUsb.current = target?.usb ?? selected.usb;
    pendingReview.current = { selected, confirmed };
    setStep(4);
  }
  // Resume once with the checked files and target from the current render.
  useEffect(() => {
    const pending = pendingReview.current;
    if (!pending) return;
    const problem =
      error ||
      confirmBlocker ||
      (selected !== pending.selected || !reviewingUsb.current
        ? '目标 USB 连接已变化，请重新选择设备。'
        : '');
    if (!problem && !(filesReady && target)) return;
    pendingReview.current = null;
    setBusy('正在复核设备和文件指纹');
    void finishOperation(async () => {
      if (problem) throw new PreSubmitError(problem);
      await submitConfirmedFlash(pending.confirmed);
    });
  });
  const canPrepare =
    reviewing &&
    watchReady &&
    !failedPreflight &&
    !targetIssue &&
    !!selected &&
    (!candidate || filesReady);
  useEffect(() => {
    if (!canPrepare) return;
    let current = true;
    void prepareConfirmation(() => current).catch((error) => {
      if (!current) return;
      reviewingUsb.current = null;
      setTarget(null);
      setError(formatErrorMessage(error));
    });
    return () => {
      current = false;
    };
  }, [canPrepare, selected, selection, candidate]);
  const displayedTarget = target ?? selected;
  const usb = displayedTarget?.usb;
  const snapshotImage = target?.files?.image ?? image?.value;
  const rockchipFileHint =
    fileProblem ||
    [
      imagePath
        ? imageValid && inspection
          ? '镜像预读完成'
          : '正在后台预读镜像'
        : '请选择镜像文件',
      board?.needsLoader && !loaderValid && (loaderPath ? '正在检查 Loader' : '请选择配套 Loader'),
      pathsSelected && !filesReady && '可先连接设备',
    ]
      .filter(Boolean)
      .join(' · ');
  const hardwareReady = !!choice && (!!board || cardReader);
  const canConnect = cardReader
    ? !!imagePath
    : source === 'local'
      ? pathsSelected && (rockchipLocal || !fileProblem)
      : filesReady && source === 'catalog' && !!candidate;
  const enabled = step === 1 ? hardwareReady : canConnect;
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
    if (locked || taskId || !enabled || failedPreflight) return;
    if (platformOnly && step === 1 && choice) {
      saveHardware(choice, boardVariant);
      return;
    }
    selectStage(step === 1 ? 3 : 4);
  }
  const stage = step === 1 ? (showManufacturers ? 1 : 2) : step === 2 ? 3 : 4;
  const stageValues = [
    manufacturers.find((v) => v.id === manufacturer)?.brand ?? (cardReader ? '读卡器直写' : ''),
    boardName || choice?.model,
    baseName(imagePath),
    cardReader ? readerName : usb && [usb.mode, usb.port].filter(Boolean).join(' · '),
  ];
  const stageComplete = [
    !!manufacturer,
    hardwareReady,
    cardReader ? !!imagePath : filesReady,
    !!(cardReader ? readerName : usb),
  ];
  const prompts = [
    '选择芯片厂商',
    '选择型号与介质',
    '选择系统镜像',
    cardReader ? '选择存储卡' : '选择下载设备',
  ];
  const directCard = cardReader && !manufacturer && step !== 1;
  const visibleStages = STEPS.map((name, index) => ({
    name: cardReader && index === 3 ? '存储卡' : name,
    index,
    number: index + 1,
  })).slice(directCard ? 2 : 0, platformOnly ? 2 : STEPS.length);
  function canVisitStage(n: number) {
    if (locked) return false;
    if (terminal) return true;
    if (n === 1) return true;
    if (n === 2) return !!manufacturer;
    return !platformOnly && hardwareReady && (n === 3 || canConnect);
  }
  function selectStage(n: number) {
    if (!canVisitStage(n)) return;
    if (n === stage && step !== 4) {
      if (n === 3 && !cardReader && source === 'local') browseImage();
      return;
    }
    if (terminal) {
      setTaskId('');
      selectTarget(null, null);
    }
    if (step === 1 && n >= 3 && choice) saveHardware(choice, boardVariant);
    invalidate();
    setCount(null);
    if (n <= 2) setShowManufacturers(n === 1);
    setStep(n <= 2 ? 1 : n === 3 ? 2 : 3);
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
                disabled={!canVisitStage(n)}
                aria-current={n === stage ? 'step' : undefined}
                data-done={n !== stage && stageComplete[i]}
                onClick={() => selectStage(n)}
              >
                <span className="single-step-number" aria-hidden="true">
                  {n !== stage && stageComplete[i] ? (
                    <LynxIcon name="check" size={16} />
                  ) : (
                    position + 1
                  )}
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
                选择烧录设备
              </button>
            )}
          </div>
        </div>
        <div className="v2-content">
          <fieldset className="v2-control-area" disabled={!!busy}>
            {step === 1 && (
              <V2BoardPicker
                showManufacturers={showManufacturers}
                manufacturer={manufacturer}
                onManufacturer={(id) => {
                  setShowManufacturers(id === null);
                  if (id) setManufacturer(id);
                }}
                active={active}
                choice={choice}
                onChoice={chooseHardware}
                boardName={boardVariant}
                onBoardName={selectVariant}
                onOpenReader={openReader}
              />
            )}
            {cardReader && !platformOnly && choice && (
              <HostCardWriter
                key={choice.model}
                active={active}
                model={choice.model}
                onTargetName={setReaderName}
                onSwitchPlatform={onSwitchPlatform}
                onSingleFlash={onSingleFlash}
                step={step}
                onStep={(n) => {
                  setError('');
                  if (n === 1) setShowManufacturers(!manufacturer);
                  setStep(n);
                }}
                run={run}
                onPath={setImagePath}
                busy={busy}
              />
            )}
            {(step <= 3 || preparing) && !platformOnly && !cardReader && board && (
              <V2SystemPicker
                hidden={step !== 2}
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
                onBrowse={browseImage}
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
                      onChooseImage={browseImage}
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
            {(step === 3 || step === 4) && !cardReader && board && !failedPreflight && (
              <V2Write
                devicePicker={
                  step === 3 && (
                    <>
                      <V2Interface
                        key={interfaceRevision}
                        initialDevice={selected?.device}
                        initialUsb={selected?.usb}
                        routeLabel={route}
                        vendorTarget={
                          selection &&
                          selected &&
                          selection.route !== 'rk-emmc' && (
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
                        active={active || !!selected}
                        onOpenPorts={onOpenPorts}
                      />
                      {candidate && selected && (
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
                              invalidate();
                              setSelected(null);
                              refreshInterface((n) => n + 1);
                            }}
                          />
                        </details>
                      )}
                    </>
                  )
                }
                reviewTarget={selected}
                saveRecipe={
                  !taskId &&
                  target &&
                  filesReady &&
                  !confirmBlocker && (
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
                  deviceId: displayedTarget?.device.id ?? undefined,
                  candidateId: target?.ticket?.candidateId,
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
                  imageSize: snapshotImage?.sizeBytes ?? 0,
                  imageSha256: snapshotImage?.sha256 ?? '',
                  loaderPath,
                  loaderSha256: (target?.files ? target.files.loader : loader?.value)?.sha256,
                  device: displayedTarget?.device.name ?? '',
                  port: usb && portLabel(usb),
                  usb: usb
                    ? usb.vid.toString(16).padStart(4, '0') +
                      ':' +
                      usb.pid.toString(16).padStart(4, '0') +
                      ' · ' +
                      usb.key
                    : '',
                  mode: usb?.mode ?? '',
                  verify,
                  postAction: usesRecipe ? '由当前厂商配置决定' : '校验成功后发送重启指令',
                }}
                task={taskId ? task : undefined}
                busy={!!busy}
                confirmBlocker={confirmBlocker}
                preparation={preparing ? busy : undefined}
                onStart={confirmFlash}
                onBack={() => back(2)}
                onRetry={() => selectStage(4)}
                onSwitchPlatform={onSwitchPlatform}
                onOpenRecords={onOpenRecords}
              />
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
          </fieldset>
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
        {step < 3 &&
          (step !== 1 || (choice && !showManufacturers)) &&
          (!cardReader || step === 1) &&
          !failedPreflight && (
            <div className="v2-foot-actions">
              <p className="flash-next-hint" aria-live="polite">
                {step === 1
                  ? choice
                    ? choice.model + ' / ' + (choice.medium === 'SD' ? 'TF / SD' : choice.medium)
                    : '请选择芯片型号和目标存储'
                  : rockchipLocal
                    ? rockchipFileHint
                    : fileProblem || (pathsSelected ? '可继续连接设备' : '请选择所需文件')}
              </p>
              {step > 1 && (
                <button
                  type="button"
                  disabled={locked}
                  onClick={() => back((step - 1) as BasicStep)}
                >
                  ← 上一步
                </button>
              )}
              <button
                type="button"
                className="v2-primary"
                disabled={locked || !enabled}
                onClick={advance}
              >
                {platformOnly
                  ? '保存平台配置'
                  : step === 1
                    ? '下一步：选择系统'
                    : '下一步：设备连接'}{' '}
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
