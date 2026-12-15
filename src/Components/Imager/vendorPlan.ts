import { invokeCommand } from '../../Platform/IPC';
import type {
  WorkbenchCommandMap,
  WorkbenchDevice,
  WorkbenchFlasherDevice,
  WorkbenchVendorInspection,
  WorkbenchVendorRoute,
} from '../../Platform/IPC/contracts/Workbench';

export type VendorRoute = WorkbenchVendorRoute;
export type VendorInspection = WorkbenchVendorInspection;
export interface VendorSelection {
  route: VendorRoute;
  medium: string;
  alt: string;
  address: string;
  targetKey: string;
  uuuRecipe?: string;
}
type Options = NonNullable<WorkbenchCommandMap['workbench_start_flash']['args']['options']>;
type Family = WorkbenchDevice['chipVendor'];
export const vendorRoutes: Partial<Record<Family, Array<{ route: VendorRoute; label: string }>>> = {
  rockchip: [
    { route: 'rk-update', label: '厂商 update.img' },
    { route: 'rk-emmc', label: '主线 eMMC 整盘' },
  ],
  nxp: [
    { route: 'nxp-uuu', label: 'UUU 脚本' },
    { route: 'nxp-configured', label: 'UUU 内置配方' },
  ],
  st: [
    { route: 'st-dfuse', label: 'DfuSe 容器' },
    { route: 'st-raw', label: 'RAW 二进制' },
  ],
  kendryte: [
    { route: 'k230-kdimage', label: 'KDImage 分区包' },
    { route: 'k230-raw', label: 'RAW 整盘' },
  ],
};
const k230Media = [
  ['emmc', 'eMMC'],
  ['sdcard', 'SD'],
  ['spi_nand', 'SPI NAND'],
  ['spi_nor', 'SPI NOR'],
] as const;

export function defaultVendorSelection(vendor: Family, targetMedium?: string): VendorSelection {
  return {
    route: vendorRoutes[vendor]?.[0].route ?? 'rk-update',
    medium:
      vendor === 'kendryte'
        ? (k230Media.find(([, label]) => label === targetMedium)?.[0] ?? '')
        : '',
    alt: '',
    address: '',
    targetKey: '',
  };
}
export function vendorNeedsLoader(route: VendorRoute) {
  return route === 'rk-emmc';
}
export async function inspectVendorImage(
  route: VendorRoute,
  path: string
): Promise<VendorInspection> {
  return invokeCommand('imager_inspect_vendor_image', { route, path });
}
export function vendorFlashOptions(
  s: VendorSelection,
  loaderPath: string,
  inspection?: VendorInspection | null,
  confirmEmmcErase = false
): Options {
  const base: Options = {
    systemType: s.route === 'rk-emmc' ? 'mainline' : 'vendor',
    vendorSetup: { route: s.route },
  };
  if (s.route === 'nxp-uuu')
    return { ...base, vendorSetup: { route: s.route, dependencies: inspection?.dependencies } };
  if (s.route === 'rk-emmc')
    return {
      ...base,
      loaderPath: loaderPath.trim(),
      mainlineRoute: 'rockchip_raw_emmc',
      verify: true,
      mode: 'full_erase',
      postFlashAction: 'reboot',
      vendorSetup: { route: s.route, targetKey: s.targetKey, eraseConfirmed: confirmEmmcErase },
    };
  if (s.route.startsWith('k230-'))
    return { ...base, vendorSetup: { route: s.route, medium: s.medium, targetKey: s.targetKey } };
  if (s.route.startsWith('st-'))
    return {
      ...base,
      vendorSetup: {
        route: s.route,
        alt: /^\d+$/.test(s.alt) ? Number(s.alt) : undefined,
        targetKey: s.targetKey,
        address: s.route === 'st-raw' ? s.address.trim() : undefined,
      },
    };
  if (s.route === 'nxp-configured' && s.uuuRecipe)
    return { ...base, vendorSetup: { route: s.route, uuuRecipe: s.uuuRecipe } };
  return base;
}
const uuuRecipeMedium: Record<string, string> = {
  emmc: 'eMMC',
  emmc_all: 'eMMC',
  sd: 'SD',
  sd_all: 'SD',
  qspi: 'SPI NOR',
  nand: 'NAND',
  fspinand: 'SPI NAND',
  nvme_all: 'NVMe',
  spl: 'RAM',
};

export function vendorGate(
  s: VendorSelection,
  inspection: VendorInspection | null | undefined,
  usb?: WorkbenchFlasherDevice | null,
  purpose: 'files' | 'target' = 'files',
  profile?: WorkbenchDevice | null,
  targetMedium?: string
): string {
  if (!inspection || inspection.route !== s.route) return '请选择该路线的输入文件并完成分析';
  if (inspection.blockers.length) return inspection.blockers[0];
  if (s.route === 'st-dfuse' && inspection.alternates.length !== 1)
    return '当前基础流程仅支持写入一个明确的 DFU Alternate';
  return purpose === 'files' ? '' : vendorTargetGate(s, inspection, usb, profile, targetMedium);
}

export function vendorTargetGate(
  s: VendorSelection,
  inspection: VendorInspection | null | undefined,
  usb?: WorkbenchFlasherDevice | null,
  profile?: WorkbenchDevice | null,
  targetMedium?: string
): string {
  if (!usb) return '请连接并选择本次操作的 USB 目标';
  if (
    s.route.startsWith('rk-') &&
    (usb.flasherKind !== 'openrockcli' || !['loader', 'maskrom'].includes(usb.mode.toLowerCase()))
  )
    return '请选择处于 Loader 或 Maskrom 模式的 RK 设备';
  if (s.route === 'rk-emmc' && (!usb.key || s.targetKey !== usb.key))
    return '请重新选择本次写入的 eMMC 设备';
  if (s.route.startsWith('nxp-') && usb.flasherKind !== 'uuu')
    return '请选择 UUU 检测到的 i.MX 目标';
  if (s.route === 'nxp-configured' && s.uuuRecipe) {
    if (
      !Object.prototype.hasOwnProperty.call(uuuRecipeMedium, s.uuuRecipe) ||
      (targetMedium && uuuRecipeMedium[s.uuuRecipe] !== targetMedium)
    )
      return '请选择与目标介质匹配的 UUU 内置配方';
  } else if (s.route === 'nxp-configured' && profile) {
    try {
      const a: unknown = JSON.parse(profile.flasherArgs || '[]');
      if (
        !Array.isArray(a) ||
        a.length !== 2 ||
        a[0] !== '-b' ||
        typeof a[1] !== 'string' ||
        !Object.prototype.hasOwnProperty.call(uuuRecipeMedium, a[1])
      ) {
        return '请先在单板设置中保存适用于单个输入文件的 UUU 内置 -b 配方';
      }
      if (targetMedium) {
        if (uuuRecipeMedium[a[1]] !== targetMedium)
          return `当前目标是 ${targetMedium}，已保存的 UUU 配方 -b ${a[1]} 使用 ${uuuRecipeMedium[a[1]]}。请更换目标或单板配方。`;
      }
    } catch {
      return '单板 UUU 参数格式无效';
    }
  }
  if (s.route.startsWith('k230-')) {
    if (usb.flasherKind !== 'k230' || !usb.key || s.targetKey !== usb.key)
      return '请重新选择 K230 设备';
    if (
      !k230Media.some(
        ([id, label]) => id === s.medium && (targetMedium === undefined || label === targetMedium)
      )
    )
      return '请返回「开发板」选择存储介质';
  }
  if (s.route.startsWith('st-')) {
    if (usb.flasherKind !== 'dfu-util') return '请选择 USB DFU 设备';
    if (
      !/^\d+$/.test(s.alt) ||
      s.targetKey !== usb.key ||
      usb.dfuAlternates?.filter((a) => a.number === Number(s.alt)).length !== 1
    )
      return '请从这次设备枚举的 Alternate 中选择唯一目标';
    if (s.route === 'st-dfuse' && inspection && !inspection.alternates.includes(Number(s.alt)))
      return '所选 Alternate 与容器内目标不一致';
    if (s.route === 'st-raw' && !/^0x[\da-f]{1,8}$/i.test(s.address.trim()))
      return '请按板卡文档填写 32 位十六进制目的地址';
  }
  return '';
}
