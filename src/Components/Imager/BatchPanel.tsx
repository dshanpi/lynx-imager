import { useState } from 'react';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand } from '../../Platform/IPC';
import type { StationRecipe, StationSlot } from '../../Platform/IPC/contracts/Station';
import { BatchRecipeForm, batchFileName } from './BatchRecipeForm';
import type { PanelProps } from './StationPanel';
import './BatchPanel.css';

const slotLabels: Record<string, string> = {
  idle: '未开始',
  queued: '准备烧录',
  waiting: '等待插入',
  remove: '请先拔出',
  running: '烧录中',
  success: '烧录完成，可拔出',
  failed: '烧录失败',
  interrupted: '已中断',
};

export function stationJobLabel(status: string) {
  return slotLabels[status] ?? status;
}

const idleSlot: StationSlot = { binding: '', status: 'idle', detail: '', progress: null };
const maxSlots = 999;
type SlotAdjustment = 'add' | 'reduce';

function ProductSummary({ recipe }: { recipe: StationRecipe }) {
  const loader = 'loaderPath' in recipe.options ? recipe.options.loaderPath : undefined;
  return (
    <dl className="batch-product-facts">
      <dt>写入目标</dt>
      <dd>
        {recipe.model} · {recipe.medium}
      </dd>
      <dt>镜像</dt>
      <dd title={recipe.image}>{batchFileName(recipe.image)}</dd>
      {typeof loader === 'string' && loader && (
        <>
          <dt>引导文件</dt>
          <dd title={loader}>{batchFileName(loader)}</dd>
        </>
      )}
    </dl>
  );
}

function SlotCard({ number, slot }: { number: string; slot: StationSlot }) {
  const label = '烧录位 ' + number;
  const done = slot.status === 'success';
  const running = slot.status === 'running';
  const percent =
    running && typeof slot.progress === 'number' && Number.isFinite(slot.progress)
      ? Math.max(0, Math.min(100, Math.round(slot.progress)))
      : null;
  const value = done ? 100 : percent;
  const details = [stationJobLabel(slot.status), value === null ? '' : value + '%', slot.detail]
    .filter(Boolean)
    .join(' · ');
  return (
    <article
      className="batch-device"
      data-status={slot.status}
      aria-label={label}
      title={label + ' · ' + details}
    >
      <strong>{number}</strong>
      <progress
        aria-label={label + ' 烧录进度'}
        aria-valuetext={details}
        max={100}
        value={running ? (value ?? undefined) : (value ?? 0)}
      />
    </article>
  );
}

export function BatchPanel({
  data,
  busy,
  run,
  onOpenHistory,
}: PanelProps & {
  onOpenHistory: () => void;
}) {
  const [choice, setChoice] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [cardConfirmed, setCardConfirmed] = useState(false);
  const [slotAdjustment, setSlotAdjustment] = useState<SlotAdjustment | null>(null);
  const [slotInput, setSlotInput] = useState('');
  const names = Object.keys(data.recipes);
  const batch = data.batch;
  const defaultRecipe = names.includes(data.lastProduct)
    ? data.lastProduct
    : names.length === 1
      ? names[0]
      : '';
  const recipeName = batch?.recipe ?? choice ?? defaultRecipe;
  const recipe = data.recipes[recipeName];
  const capacity = data.batchCapacity ?? 50;
  const slots = Array.from({ length: capacity }, (_, i): [string, StationSlot] => {
    const number = String(i + 1).padStart(2, '0');
    return [number, batch?.slots['工位 ' + number] ?? idleSlot];
  });
  const requiredSlots = slots.reduce(
    (required, [, slot], i) =>
      slot.status === 'idle' || slot.status === 'waiting' ? required : i + 1,
    1
  );
  const reducing = slotAdjustment === 'reduce';
  const adjustmentLimit = reducing ? capacity - requiredSlots : maxSlots - capacity;
  const delta = Number(slotInput);
  const canAdjust = Number.isInteger(delta) && delta > 0 && delta <= adjustmentLimit;
  const nextCapacity = capacity + (reducing ? -delta : delta);
  const reductionBlocked =
    capacity <= 1
      ? '至少保留 1 个烧录位'
      : requiredSlots === capacity
        ? '最后一个烧录位尚未空闲，请等待任务结束并拔出设备'
        : '';
  const activeCount = slots.filter(([, slot]) => slot.status === 'running').length;
  const successCount = slots.filter(([, slot]) => slot.status === 'success').length;
  const failedCount = slots.filter(([, slot]) =>
    ['failed', 'interrupted'].includes(slot.status)
  ).length;
  function choose(name: string) {
    setChoice(name);
    setCardConfirmed(false);
    setEditing(false);
  }
  function toggleAdjustment(mode: SlotAdjustment) {
    setSlotAdjustment((current) => (current === mode ? null : mode));
    setSlotInput('');
  }
  return (
    <div className="batch-workspace">
      <section className="station-card batch-setup" aria-labelledby="batch-product-title">
        <header className="batch-card-head">
          <h2 id="batch-product-title">本批产品</h2>
          {!batch && (
            <button type="button" disabled={editing} onClick={() => setEditing(true)}>
              <LynxIcon name="add" size={16} /> 新建配置
            </button>
          )}
        </header>
        {batch ? (
          <strong>{batch.recipe}</strong>
        ) : (
          <select
            aria-label="本批产品"
            value={recipe?.name ?? ''}
            onChange={(e) => choose(e.target.value)}
          >
            <option value="">{names.length ? '选择已保存的产品' : '暂无已保存的产品'}</option>
            {names.map((name) => (
              <option key={name}>{name}</option>
            ))}
          </select>
        )}
        {recipe && <ProductSummary recipe={recipe} />}
        {editing && !batch && (
          <BatchRecipeForm
            data={data}
            busy={busy}
            run={run}
            onSaved={choose}
            onClose={() => setEditing(false)}
          />
        )}
        {recipe && !batch && !editing && (
          <div className="batch-start">
            <p>
              {recipe.kind === 'card'
                ? '开启后，插入已装卡的读卡器即可自动写入。已连接的读卡器需先拔出。'
                : '开启后，插入处于下载模式的同款设备即可自动烧录。已连接的设备需先拔出。'}
            </p>
            {recipe.kind === 'card' && (
              <label className="batch-card-confirm">
                <input
                  type="checkbox"
                  checked={cardConfirmed}
                  onChange={(e) => setCardConfirmed(e.target.checked)}
                />
                本批只接入用于写卡的读卡器
              </label>
            )}
            <button
              type="button"
              className="station-primary"
              disabled={busy || (recipe.kind === 'card' && !cardConfirmed)}
              onClick={() => {
                setCardConfirmed(false);
                void run(() =>
                  invokeCommand(
                    'station_batch_start',
                    { recipe: recipeName },
                    { timeoutMs: 600000 }
                  )
                );
              }}
            >
              <LynxIcon name="play" size={16} /> {busy ? '正在准备本批镜像…' : '开启插入即烧'}
            </button>
          </div>
        )}
        {batch && (
          <div className="batch-start">
            <p>
              批次 <code>{batch.id}</code>
            </p>
            {!batch.accepting && <p role="status">等待当前烧录完成…</p>}
            <div className="batch-start-actions">
              {batch.accepting && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void run(() => invokeCommand('station_batch_stop', {}))}
                >
                  <LynxIcon name="stop" size={16} /> 停止接收新设备
                </button>
              )}
              <button type="button" onClick={onOpenHistory}>
                <LynxIcon name="history" size={16} /> 烧录记录
              </button>
            </div>
          </div>
        )}
      </section>
      <section className="station-card batch-floor" aria-labelledby="batch-floor-title">
        <header className="batch-card-head">
          <h2 id="batch-floor-title">设备进度</h2>
          <span className="batch-live" data-live={batch?.accepting && batch.ready}>
            {batch?.accepting
              ? !batch.ready
                ? '正在检测已连接设备'
                : activeCount
                  ? '接收新设备'
                  : '等待插入设备'
              : batch
                ? '停止接收'
                : capacity + ' 个烧录位'}
          </span>
        </header>
        {batch?.accepting && !batch.ready && !batch.message && (
          <p role="status">请等初次检测结束后再插入设备。</p>
        )}
        {batch?.message && <p role="status">{batch.message}</p>}
        {batch && (
          <div className="batch-device-summary" role="group" aria-label="当前设备状态">
            <span data-tone="running">
              烧录中 <b>{activeCount}</b>
            </span>
            <span data-tone="success">
              成功 <b>{successCount}</b>
            </span>
            <span data-tone="failed">
              失败或中断 <b>{failedCount}</b>
            </span>
          </div>
        )}
        <div className="batch-device-grid">
          {slots.map(([number, slot]) => (
            <SlotCard key={number} number={number} slot={slot} />
          ))}
          <button
            type="button"
            className="batch-slot-control"
            aria-label="增加烧录位"
            title={capacity >= maxSlots ? '已达烧录位上限' : '增加烧录位'}
            aria-expanded={slotAdjustment === 'add'}
            disabled={busy || capacity >= maxSlots}
            onClick={() => toggleAdjustment('add')}
          >
            <LynxIcon name="add" size={16} />
          </button>
          <button
            type="button"
            className="batch-slot-control"
            aria-label="减少烧录位"
            title={reductionBlocked || '减少烧录位'}
            aria-expanded={reducing}
            disabled={busy || Boolean(reductionBlocked)}
            onClick={() => toggleAdjustment('reduce')}
          >
            <LynxIcon name="subtract" size={16} />
          </button>
        </div>
        {slotAdjustment && (
          <form
            className="batch-slot-form"
            onSubmit={(event) => {
              event.preventDefault();
              if (busy || !canAdjust) return;
              void run(async () => {
                if (reducing) {
                  await invokeCommand('station_batch_reduce', {
                    slots: nextCapacity,
                    expectedSlots: capacity,
                  });
                } else {
                  await invokeCommand('station_batch_expand', { slots: nextCapacity });
                }
                setSlotAdjustment(null);
                setSlotInput('');
              });
            }}
          >
            <label>
              {reducing ? '减少烧录位数' : '新增烧录位数'}
              <input
                type="number"
                min={1}
                max={adjustmentLimit}
                step={1}
                required
                placeholder={reducing ? '例如 1' : '例如 10'}
                value={slotInput}
                onChange={(event) => setSlotInput(event.target.value)}
              />
            </label>
            <button type="submit" className="station-primary" disabled={busy || !canAdjust}>
              {canAdjust
                ? (reducing ? '减少到 ' : '增加到 ') + nextCapacity + ' 个烧录位'
                : reducing
                  ? '确认减少'
                  : '确认增加'}
            </button>
            <button type="button" onClick={() => setSlotAdjustment(null)}>
              取消
            </button>
            {reducing && (
              <small>
                {reductionBlocked || '最多可从末尾减少 ' + adjustmentLimit + ' 个空闲烧录位。'}
              </small>
            )}
          </form>
        )}
      </section>
    </div>
  );
}
