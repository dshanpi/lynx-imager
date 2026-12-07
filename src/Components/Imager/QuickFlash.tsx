import { useEffect, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand } from '../../Platform/IPC';
import type {
  StationDeviceChoice,
  StationDeviceTarget,
  StationRecipe,
} from '../../Platform/IPC/contracts/Station';
import { formatErrorMessage } from '../../Utils';
import { stationPortLabel } from './stationPortLabel';
import type { PanelProps } from './StationPanel';

export function RecipeFacts({
  recipe,
  image = recipe.image,
}: {
  recipe: StationRecipe;
  image?: string;
}) {
  const loader =
    recipe.options && 'loaderPath' in recipe.options ? recipe.options.loaderPath : undefined;
  return (
    <dl className="recipe-facts">
      <div>
        <dt>产品配置</dt>
        <dd>{recipe.name}</dd>
      </div>
      <div>
        <dt>写入目标</dt>
        <dd>
          {recipe.model} · {recipe.medium}
        </dd>
      </div>
      <div>
        <dt>系统镜像</dt>
        <dd>
          <code>{image}</code>
        </dd>
      </div>
      {typeof loader === 'string' && loader && (
        <div>
          <dt>引导文件</dt>
          <dd>
            <code>{loader}</code>
          </dd>
        </div>
      )}
    </dl>
  );
}

interface QuickProps extends PanelProps {
  onOpenPorts: () => void;
  onOpenWizard: () => void;
  onOpenHistory: () => void;
}
export function QuickFlash({
  data,
  busy,
  run,
  onOpenPorts,
  onOpenWizard,
  onOpenHistory,
}: QuickProps) {
  const names = Object.keys(data.ports);
  const [port, setPort] = useState(() => (names.length === 1 ? names[0] : ''));
  const selected = data.ports[port];
  const recipe = selected && data.recipes[selected.selected];
  const binding = selected?.routes[selected.selected];
  const hasDevices = Object.values(data.recipes).some((item) => item.kind !== 'card');
  const block = !selected?.enabled
    ? '端口已停用'
    : data.busy.includes(port)
      ? '端口正在烧录'
      : data.reservedPorts.includes(port)
        ? '端口由工厂批次占用'
        : '';
  return (
    <div className="quick-flash">
      {hasDevices && (
        <DeviceProfiles data={data} run={run} busy={busy} onOpenHistory={onOpenHistory} />
      )}
      <details open={!hasDevices} className="station-save-disclosure">
        <summary>使用已绑定的烧录端口或读卡器</summary>
        {!names.length ? (
          <div className="station-empty">
            <h2>尚无已绑定端口</h2>
            <p>可在端口管理中绑定烧录端口，或通过向导开始烧录。</p>
            <button className="station-primary" onClick={onOpenWizard}>
              打开烧录向导
            </button>
            <button onClick={onOpenPorts}>打开端口管理</button>
          </div>
        ) : (
          <>
            <label className="quick-port">
              烧录端口
              <select
                aria-label="烧录端口"
                value={selected ? port : ''}
                onChange={(e) => setPort(e.target.value)}
                disabled={busy}
              >
                <option value="">选择本次烧录的端口</option>
                {names.map((name) => (
                  <option key={name} value={name}>
                    {stationPortLabel(name)} · {data.ports[name].selected}
                  </option>
                ))}
              </select>
            </label>
            {recipe && binding && (
              <BoundWrite
                key={JSON.stringify([port, binding, recipe, block])}
                recipe={recipe}
                binding={binding}
                port={port}
                block={block}
                busy={busy}
                run={run}
                onOpenHistory={onOpenHistory}
              />
            )}
            {selected && (!recipe || !binding) && (
              <p>
                该端口需要重新绑定产品配置。 <button onClick={onOpenPorts}>打开端口管理</button>
              </p>
            )}
          </>
        )}
      </details>
    </div>
  );
}

function BoundWrite({
  recipe,
  port,
  binding,
  target,
  onSubmitted,
  block,
  busy,
  run,
  onOpenHistory,
}: {
  recipe: StationRecipe;
  port: string;
  binding: string;
  target?: StationDeviceTarget;
  onSubmitted?: () => void;
  block: string;
  onOpenHistory: () => void;
} & Pick<PanelProps, 'busy' | 'run'>) {
  const [override, setOverride] = useState('');
  const [reviewing, setReviewing] = useState(false);
  return (
    <div className="station-card">
      <RecipeFacts recipe={recipe} image={override || recipe.image} />
      <div className="binding-location">
        <LynxIcon name="plug" size={16} />
        <code>{binding}</code>
      </div>
      {reviewing ? (
        <section className="station-confirm">
          <h2>确认写入 {stationPortLabel(port)}？</h2>
          <p>
            将覆盖 {recipe.model} 的 {recipe.medium}。请核对上方镜像和物理接口。
          </p>
          <button
            disabled={busy || !!block}
            className="station-primary"
            onClick={() =>
              void run(async () => {
                if (target)
                  await invokeCommand('station_device_flash', {
                    recipe,
                    target,
                    image: override || undefined,
                  });
                else
                  await invokeCommand('station_flash', {
                    port,
                    image: override || undefined,
                    expected: { recipe, binding },
                  });
                setReviewing(false);
                onSubmitted?.();
              }, '烧录任务已提交，可在烧录记录查看进度。')
            }
          >
            确认写入
          </button>
          <button disabled={busy} onClick={() => setReviewing(false)}>
            返回
          </button>
        </section>
      ) : (
        <div className="station-actions">
          <button
            disabled={busy || !!block}
            className="station-primary"
            onClick={() => setReviewing(true)}
          >
            核对并烧录
          </button>
          {!recipe.candidateId && (
            <button
              disabled={busy || !!block}
              onClick={() =>
                void run(async () => {
                  const path = await open({ multiple: false, directory: false });
                  if (typeof path === 'string') setOverride(path);
                })
              }
            >
              更换镜像
            </button>
          )}
          {override && (
            <button disabled={busy} onClick={() => setOverride('')}>
              使用配置镜像
            </button>
          )}
          {override && <small>烧录成功后将用作默认镜像。</small>}
          <button onClick={onOpenHistory}>烧录记录</button>
          {block && <span role="status">{block}</span>}
        </div>
      )}
    </div>
  );
}

type DeviceProps = PanelProps & { onOpenHistory: () => void };

function DeviceProfiles({ data, run, busy, onOpenHistory }: DeviceProps) {
  const groups = new Map<string, StationRecipe[]>();
  for (const recipe of Object.values(data.recipes)) {
    if (recipe.kind === 'card') continue;
    const group = JSON.stringify([recipe.kind, recipe.model.trim().toLowerCase()]);
    if (!groups.has(group)) groups.set(group, []);
    groups.get(group)!.push(recipe);
  }
  const [expanded, setExpanded] = useState('');
  return (
    <section className="ports-list" aria-label="烧录设备">
      <header className="ports-list-head">
        <h2>
          烧录设备 <small>{groups.size} 个型号</small>
        </h2>
      </header>
      {!groups.size && (
        <p className="device-profile-row">单台烧录成功后，这里会保存该型号的配置。</p>
      )}
      {Array.from(groups, ([id, recipes]) => (
        <div key={id} className="device-profile-row">
          <div className="device-profile-heading">
            <strong>{recipes[0].model}</strong>
            <small>{Array.from(new Set(recipes.map((r) => r.medium))).join(' / ')}</small>
            <button
              type="button"
              aria-expanded={expanded === id}
              onClick={() => setExpanded(expanded === id ? '' : id)}
            >
              {expanded === id ? '收起' : '选择在线设备'}
            </button>
          </div>
          {expanded === id && (
            <DeviceProfile
              recipes={recipes}
              data={data}
              busy={busy}
              run={run}
              onOpenHistory={onOpenHistory}
            />
          )}
        </div>
      ))}
    </section>
  );
}

function DeviceProfile({
  recipes,
  data,
  run,
  busy,
  onOpenHistory,
}: DeviceProps & { recipes: StationRecipe[] }) {
  const [name, setName] = useState(recipes[0].name);
  const recipe = recipes.find((r) => r.name === name) ?? recipes[0];
  return (
    <div className="device-profile-controls">
      <label>
        烧录配置{' '}
        <select value={recipe.name} onChange={(e) => setName(e.target.value)}>
          {recipes.map((r) => (
            <option key={r.name}>{r.name}</option>
          ))}
        </select>
      </label>
      <label>
        <input
          type="checkbox"
          checked={data.deviceFlashGrants?.includes(recipe.name) ?? false}
          disabled={busy}
          onChange={(event) => {
            const enabled = event.target.checked;
            void run(() => invokeCommand('station_device_grant', { recipe, enabled }));
          }}
        />{' '}
        允许 MCP 使用此配置烧录同型号设备
      </label>
      <DevicePicker
        key={JSON.stringify(recipe)}
        recipe={recipe}
        data={data}
        busy={busy}
        run={run}
        onOpenHistory={onOpenHistory}
      />
    </div>
  );
}

function DevicePicker({
  recipe,
  data,
  busy,
  run,
  onOpenHistory,
}: DeviceProps & { recipe: StationRecipe }) {
  const [revision, refresh] = useState(0);
  const [choices, setChoices] = useState<StationDeviceChoice[] | null>(null);
  const [error, setError] = useState('');
  const [selected, select] = useState('');
  useEffect(() => {
    let active = true;
    invokeCommand('station_device_scan', { product: recipe.name }).then(
      (items) => {
        if (active) setChoices(items);
      },
      (e) => {
        if (active) {
          setError(formatErrorMessage(e));
          setChoices([]);
        }
      }
    );
    return () => {
      active = false;
    };
  }, [recipe.name, revision]);
  const choice = choices?.find((item) => JSON.stringify(item.target) === selected);
  const wiring =
    choice && Object.entries(data.ports).find(([, p]) => p.physical === choice.target.physical);
  const block =
    wiring &&
    (!wiring[1].enabled || data.reservedPorts.includes(wiring[0]) || data.busy.includes(wiring[0]))
      ? '这台设备的接线已停用或正在使用'
      : '';
  return (
    <>
      <div className="device-profile-heading">
        <label>
          在线设备{' '}
          <select
            value={selected}
            disabled={!choices?.length || busy}
            onChange={(e) => select(e.target.value)}
          >
            <option value="">
              {choices === null
                ? '正在检测…'
                : choices.length
                  ? '选择本次要写入的设备'
                  : '未检测到下载设备'}
            </option>
            {choices?.map((item) => (
              <option key={JSON.stringify(item.target)} value={JSON.stringify(item.target)}>
                {item.label} ·{' '}
                {choices.some((other) => other !== item && other.location === item.location)
                  ? item.target.key
                  : item.location}
              </option>
            ))}
          </select>
        </label>
        <button
          type="button"
          disabled={busy || choices === null}
          onClick={() => {
            select('');
            setChoices(null);
            setError('');
            refresh((n) => n + 1);
          }}
        >
          重新检测
        </button>
      </div>
      {error && <span role="alert">{error}</span>}
      {choice && (
        <>
          {!choice.modelVerified && <span>设备未报告确切型号，请核对所选板卡和 USB 位置。</span>}
          <BoundWrite
            key={selected}
            target={choice.target}
            binding={choice.target.key}
            port={recipe.model + ' · ' + choice.location}
            recipe={recipe}
            block={block}
            busy={busy}
            run={run}
            onOpenHistory={onOpenHistory}
            onSubmitted={() => {
              select('');
              setChoices(null);
              refresh((n) => n + 1);
            }}
          />
        </>
      )}
    </>
  );
}
