import { useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand } from '../../Platform/IPC';
import type { StationRecipe } from '../../Platform/IPC/contracts/Station';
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
  const block = !selected?.enabled
    ? '端口已停用'
    : data.busy.includes(port)
      ? '端口正在烧录'
      : data.reservedPorts.includes(port)
        ? '端口由工厂批次占用'
        : '';
  return (
    <div className="quick-flash">
      {!names.length ? (
        <div className="station-empty">
          <h2>尚无已绑定端口</h2>
          <p>在烧录向导中成功烧录一次，使用的 USB 口和配置就会自动出现在这里。</p>
          <button className="station-primary" onClick={onOpenWizard}>
            打开烧录向导
          </button>
          <button onClick={onOpenPorts}>打开端口管理</button>
        </div>
      ) : (
        <>
          <label className="quick-port">
            物理端口
            <select
              aria-label="物理端口"
              value={selected ? port : ''}
              onChange={(e) => setPort(e.target.value)}
              disabled={busy}
            >
              <option value="">选择本次烧录的端口</option>
              {names.map((name) => (
                <option key={name} value={name}>
                  {name} · {data.ports[name].selected}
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
    </div>
  );
}

function BoundWrite({
  recipe,
  port,
  binding,
  block,
  busy,
  run,
  onOpenHistory,
}: {
  recipe: StationRecipe;
  port: string;
  binding: string;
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
          <h2>确认写入端口 {port}？</h2>
          <p>
            将覆盖 {recipe.model} 的 {recipe.medium}。请核对上方镜像和物理接口。
          </p>
          <button
            disabled={busy || !!block}
            className="station-primary"
            onClick={() =>
              void run(async () => {
                await invokeCommand('station_flash', {
                  port,
                  image: override || undefined,
                  expected: { recipe, binding },
                });
                setReviewing(false);
              }, '烧录任务已提交，可在烧录记录查看进度。')
            }
          >
            确认写入该端口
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
              更换本次镜像
            </button>
          )}
          {override && (
            <button disabled={busy} onClick={() => setOverride('')}>
              使用配置镜像
            </button>
          )}
          <button onClick={onOpenHistory}>烧录记录</button>
          {block && <span role="status">{block}</span>}
        </div>
      )}
    </div>
  );
}
