import chipPlatforms from './chipPlatforms.json';

const { aliases: boardAliases, families: chipFamilies } = chipPlatforms;

export const mediaNames = ['SPI NOR', 'SPI NAND', 'eMMC', 'SD'] as const;
export type Medium = (typeof mediaNames)[number];
export type TargetChoice = { model: string; medium: Medium; reader?: boolean };
export const genericCardReader: TargetChoice = { model: '通用存储卡', medium: 'SD', reader: true };

type Manufacturer = {
  id: string;
  name: string;
  brand: string;
  mark: string;
  tip: string;
  families: Record<string, string>;
};
export const manufacturers: Manufacturer[] = [
  {
    id: 'allwinner',
    name: '全志',
    brand: 'Allwinner',
    mark: 'AW',
    tip: '按主控表面的完整丝印查找型号，也可以搜索板名。',
    families: chipFamilies.allwinner,
  },
  {
    id: 'rockchip',
    name: '瑞芯微',
    brand: 'Rockchip',
    mark: 'RK',
    tip: '核对芯片型号末尾的字母。RK3588 与 RK3588S 分别列出。',
    families: chipFamilies.rockchip,
  },
  {
    id: 'nxp',
    name: '恩智浦',
    brand: 'NXP',
    mark: 'NXP',
    tip: '以板卡配套的 UUU 脚本为准，核对脚本选用的存储设备。',
    families: chipFamilies.nxp,
  },
  {
    id: 'st',
    name: '意法半导体',
    brand: 'ST',
    mark: 'ST',
    tip: '按板级存储布局核对 DFU 接口及目标区域。',
    families: chipFamilies.st,
  },
  {
    id: 'kendryte',
    name: '嘉楠',
    brand: 'Canaan',
    mark: 'CA',
    tip: '请按开发板实际装配的存储器选择目标，连接设备后再次核对。',
    families: chipFamilies.kendryte,
  },
];

type Profile = { preset: string; media: Medium[]; aliases: string[]; routes: string };
export const profiles: Record<string, Profile | undefined> = {
  T113: {
    preset: 't113-pro',
    media: ['SPI NAND', 'eMMC'],
    aliases: boardAliases.T113,
    routes: '厂商包 / 主线 NAND / 主线整盘',
  },
  T153: {
    preset: 't153-emmc',
    media: ['eMMC'],
    aliases: boardAliases.T153,
    routes: '厂商包 / 主线整盘',
  },
  F101: {
    preset: 'f101',
    media: ['SPI NOR', 'eMMC'],
    aliases: boardAliases.F101,
    routes: '厂商包 / 主线整盘',
  },
  RK3576: {
    preset: 'rk3576',
    media: ['eMMC'],
    aliases: boardAliases.RK3576,
    routes: 'update.img / 整盘',
  },
  RK3588: {
    preset: 'rk3588',
    media: ['eMMC'],
    aliases: boardAliases.RK3588,
    routes: 'update.img / 整盘',
  },
  'i.MX6ULL': {
    preset: 'nxp-imx6ull',
    media: ['eMMC', 'SD'],
    aliases: boardAliases['i.MX6ULL'],
    routes: '板级 UUU 配方',
  },
  'i.MX8': {
    preset: 'nxp-imx',
    media: ['eMMC', 'SD'],
    aliases: boardAliases['i.MX8'],
    routes: '板级 UUU 配方',
  },
  'i.MX9': {
    preset: 'nxp-imx',
    media: ['eMMC', 'SD'],
    aliases: boardAliases['i.MX9'],
    routes: '板级 UUU 配方',
  },
  STM32MP157: { preset: 'stm32mp157', media: ['eMMC', 'SD'], aliases: [], routes: 'DFU / DfuSe' },
  STM32MP1: { preset: 'stm32mp1', media: ['eMMC', 'SD'], aliases: [], routes: 'DFU / DfuSe' },
  K230: {
    preset: 'canaan-k230',
    media: [...mediaNames],
    aliases: boardAliases.K230,
    routes: 'KDImage / RAW',
  },
};
function vendorModels(vendor: string) {
  return Object.values(manufacturers.find((m) => m.id === vendor)!.families).flatMap((family) =>
    family.split(' ')
  );
}
export const rockchipModels = vendorModels('rockchip');
export const allwinnerModels = vendorModels('allwinner');
export function allwinnerEmmcPreset(model: string) {
  return model.toLowerCase() + '-emmc';
}
for (const model of allwinnerModels) {
  profiles[model] ??= {
    preset: allwinnerEmmcPreset(model),
    media: ['eMMC'],
    aliases: [],
    routes: '厂商包 / 主线整盘',
  };
}
for (const model of rockchipModels) {
  profiles[model] ??= {
    preset: model.toLowerCase(),
    media: ['eMMC'],
    aliases: [],
    routes: 'update.img / 整盘',
  };
}
export const models = manufacturers.flatMap((v) =>
  Object.entries(v.families).flatMap(([family, names]) =>
    names.split(' ').map((name) => ({ name, family, vendor: v.id, profile: profiles[name] }))
  )
);
export function searchModels(query: string) {
  const normalize = (s: string) => s.toLowerCase().replace(/[\s._-]/g, '');
  const needle = normalize(query);
  return models.filter((m) =>
    [m.name, ...(m.profile?.aliases ?? [])].some((alias) => normalize(alias).includes(needle))
  );
}
