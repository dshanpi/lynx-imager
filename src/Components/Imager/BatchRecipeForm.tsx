import { useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand, type WorkbenchDevice } from '../../Platform/IPC';
import type { StationRecipe } from '../../Platform/IPC/contracts/Station';
import { LINUX_CHIP_VENDORS } from '../Workbench/linuxWorkbenchModel';
import { flashOptions, type BasicRoute } from './BasicPlan';
import { BatchChipPicker } from './BatchChipPicker';
import { awMainline, awRouteText, ramComponents, sourceProblem } from './imageReviewModel';
import { imagePickerDirectory } from './V2Catalog';
import { models } from './targetCatalog';
import {
  defaultVendorSelection,
  inspectVendorImage,
  k230Media,
  vendorFlashOptions,
  vendorGate,
  vendorRoutes,
  type VendorRoute,
} from './vendorPlan';
import type { PanelProps } from './StationPanel';

const reader = '读卡器';
type Route =
  | { id: 'card'; label: string; family: 'card' }
  | { id: BasicRoute; label: string; family: 'allwinner' }
  | { id: VendorRoute; label: string; family: 'vendor' };

function routesFor(vendor: WorkbenchDevice['chipVendor'] | undefined, medium: string): Route[] {
  if (medium === reader) return [{ id: 'card', label: 'TF / SD 整盘镜像', family: 'card' }];
  if (!vendor || !medium) return [];
  if (vendor === 'allwinner') {
    const mainline = awMainline(medium);
    return [
      { id: 'vendor', label: '原厂固件包', family: 'allwinner' },
      ...(mainline
        ? ([{ id: mainline, label: awRouteText[mainline]![0], family: 'allwinner' }] as const)
        : []),
    ];
  }
  return (vendorRoutes[vendor] ?? []).map(({ route, label }) => ({
    id: route,
    label,
    family: 'vendor',
  }));
}

export function batchFileName(path: string) {
  return path.split(/[\\/]/).pop() || path;
}

export function BatchRecipeForm({
  data,
  busy,
  run,
  onSaved,
  onClose,
}: PanelProps & { onSaved: (name: string) => void; onClose: () => void }) {
  const [name, setName] = useState('');
  const [model, setModel] = useState('');
  const [mediumChoice, setMedium] = useState('');
  const [routeChoice, setRoute] = useState('');
  const [image, setImage] = useState('');
  const [loader, setLoader] = useState('');
  const [uuuRecipe, setUuuRecipe] = useState('');
  const [alt, setAlt] = useState('');
  const [address, setAddress] = useState('');
  const [eraseConfirmed, setEraseConfirmed] = useState(false);
  const [picking, setPicking] = useState(false);
  const [pickError, setPickError] = useState('');
  const chip = models.find((entry) => entry.name === model);
  const vendor = LINUX_CHIP_VENDORS.find((platform) => platform.value === chip?.vendor);
  const media = chip ? [...(chip.profile?.media ?? []), reader] : model ? [reader] : [];
  const medium = media.includes(mediumChoice) ? mediumChoice : media.length === 1 ? media[0] : '';
  const routes = routesFor(vendor?.value, medium);
  const route = routes.find(({ id }) => id === routeChoice) ?? routes[0];
  const routeId = route?.id;
  const allwinnerMainline = route?.family === 'allwinner' && route.id !== 'vendor';
  const loaderRequired = allwinnerMainline || routeId === 'rk-emmc';
  const duplicate = Object.prototype.hasOwnProperty.call(data.recipes, name.trim());
  const rawDfuReady =
    /^\d{1,3}$/.test(alt) && Number(alt) <= 255 && /^0x[\da-f]{1,8}$/i.test(address.trim());
  const ready =
    !!name.trim() &&
    !duplicate &&
    !!image &&
    (!loaderRequired || !!loader) &&
    (routeId !== 'rk-emmc' || eraseConfirmed) &&
    (routeId !== 'st-raw' || rawDfuReady) &&
    (routeId !== 'nxp-configured' || !!uuuRecipe);

  function clearFiles() {
    setImage('');
    setLoader('');
    setUuuRecipe('');
    setAlt('');
    setAddress('');
    setEraseConfirmed(false);
    setPickError('');
  }

  async function pick(which: 'image' | 'loader') {
    setPicking(true);
    setPickError('');
    try {
      const path = await open({
        multiple: false,
        title: which === 'image' ? '选择本批镜像' : '选择引导文件',
        defaultPath: imagePickerDirectory((which === 'loader' && loader) || image),
      });
      if (typeof path !== 'string') return;
      if (which === 'image') {
        setImage(path);
        setEraseConfirmed(false);
      } else {
        setLoader(path);
        setEraseConfirmed(false);
      }
    } catch {
      setPickError('无法打开文件选择窗口，请重试。');
    } finally {
      setPicking(false);
    }
  }

  async function save() {
    if (!route || !ready) return;
    const recipe: StationRecipe = {
      name: name.trim(),
      model,
      medium: route.family === 'card' ? 'TF / SD' : medium,
      kind: route.family === 'card' ? 'card' : vendor!.flasher,
      image,
      deviceId: null,
      options: {},
    };
    if (route.family === 'card') {
      await invokeCommand('imager_card_image', { path: image }, { timeoutMs: 600000 });
    } else if (route.family === 'allwinner') {
      const report = await invokeCommand(
        'imager_inspect_image',
        { path: image },
        { timeoutMs: 600000 }
      );
      const issue = sourceProblem(route.id, report);
      if (issue) throw new Error(issue);
      if (allwinnerMainline) {
        const boot = await invokeCommand(
          'imager_inspect_image',
          { path: loader },
          { timeoutMs: 600000 }
        );
        if (!ramComponents(boot).every(Boolean) || boot.sha256 === report.sha256)
          throw new Error('请选择与镜像不同、包含 FES 和 U-Boot 的配套引导包。');
      }
      recipe.options = flashOptions(route.id, 'allwinner', loader);
    } else {
      const inspection = await inspectVendorImage(route.id, image);
      const selection = {
        ...defaultVendorSelection(vendor!.value),
        route: route.id,
        uuuRecipe,
        alt: route.id === 'st-dfuse' ? String(inspection.alternates[0] ?? '') : alt,
        address,
        medium:
          k230Media.find(([, label]) => label === (medium === 'SD' ? 'SD 卡' : medium))?.[0] ?? '',
      };
      const issue = vendorGate(selection, inspection);
      if (issue) throw new Error(issue);
      if (route.id === 'rk-emmc') {
        const boot = await invokeCommand(
          'imager_file_identity',
          { path: loader },
          { timeoutMs: 600000 }
        );
        if (!boot.sizeBytes || boot.sizeBytes > 64 * 1024 * 1024)
          throw new Error('请选择不超过 64 MiB 的有效 Rockchip Loader。');
      }
      recipe.options = vendorFlashOptions(selection, loader, inspection, eraseConfirmed);
    }
    await invokeCommand('station_recipe', { recipe, createOnly: true });
    onSaved(recipe.name);
  }

  return (
    <section className="batch-editor" aria-labelledby="batch-recipe-heading">
      <header className="batch-card-head">
        <h3 id="batch-recipe-heading">新建产品配置</h3>
        <button type="button" onClick={onClose} disabled={busy || picking}>
          取消
        </button>
      </header>
      <fieldset disabled={picking} className="station-controls">
        <div className="batch-fields">
          <label className="batch-product-name">
            产品名称
            <input
              value={name}
              maxLength={60}
              placeholder="例如 DshanPI-A1 量产"
              onChange={(e) => setName(e.target.value)}
            />
          </label>
          <BatchChipPicker
            value={model}
            disabled={busy || picking}
            onChange={(next) => {
              if (next !== model) {
                setModel(next);
                setMedium('');
                setRoute('');
                clearFiles();
              }
            }}
          />
          <label>
            目标介质
            <select
              value={medium}
              disabled={!model}
              onChange={(e) => {
                setMedium(e.target.value);
                setRoute('');
                clearFiles();
              }}
            >
              <option value="">选择介质</option>
              {media.map((item) => (
                <option key={item} value={item}>
                  {item === reader ? 'TF / SD · 读卡器' : item}
                </option>
              ))}
            </select>
          </label>
          <label>
            烧录方式
            <select
              value={routeId ?? ''}
              disabled={!route}
              onChange={(e) => {
                setRoute(e.target.value);
                clearFiles();
              }}
            >
              {!route && <option value="">请先选择介质</option>}
              {routes.map(({ id, label }) => (
                <option key={id} value={id}>
                  {label}
                </option>
              ))}
            </select>
          </label>
          {routeId === 'nxp-configured' && (
            <label>
              UUU 配方
              <select value={uuuRecipe} onChange={(e) => setUuuRecipe(e.target.value)}>
                <option value="">选择配方</option>
                {(medium === 'SD' ? ['sd', 'sd_all'] : ['emmc', 'emmc_all']).map((item) => (
                  <option key={item}>{item}</option>
                ))}
              </select>
            </label>
          )}
          {routeId === 'st-raw' && (
            <>
              <label>
                DFU Alternate
                <input inputMode="numeric" value={alt} onChange={(e) => setAlt(e.target.value)} />
              </label>
              <label>
                写入地址
                <input
                  placeholder="0x…"
                  value={address}
                  onChange={(e) => setAddress(e.target.value)}
                />
              </label>
            </>
          )}
        </div>
        <div className="batch-files">
          <div>
            <span title={image || undefined}>
              {image ? batchFileName(image) : routeId === 'nxp-uuu' ? 'UUU 脚本' : '镜像文件'}
            </span>
            <button type="button" disabled={!route} onClick={() => void pick('image')}>
              {image ? '更换镜像' : '选择镜像'}
            </button>
          </div>
          {loaderRequired && (
            <div>
              <span title={loader || undefined}>
                {loader ? batchFileName(loader) : '配套引导文件'}
              </span>
              <button type="button" onClick={() => void pick('loader')}>
                {loader ? '更换引导文件' : '选择引导文件'}
              </button>
            </div>
          )}
        </div>
        {routeId === 'rk-emmc' && (
          <label className="batch-ack">
            <input
              type="checkbox"
              checked={eraseConfirmed}
              onChange={(e) => setEraseConfirmed(e.target.checked)}
            />
            我已核对产品，确认此配置覆盖本批设备的整个 eMMC 用户区
          </label>
        )}
        {duplicate && <p role="status">已有同名产品配置，请修改名称。</p>}
        {pickError && <p role="alert">{pickError}</p>}
        <button
          type="button"
          className="station-primary"
          disabled={!ready || busy}
          onClick={() => void run(save, '产品配置已保存')}
        >
          <LynxIcon name="save" size={16} /> {busy ? '正在检查文件…' : '保存配置'}
        </button>
      </fieldset>
    </section>
  );
}
