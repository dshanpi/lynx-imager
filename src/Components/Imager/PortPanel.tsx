import { useEffect, useRef, useState } from 'react';
import { confirm } from '@tauri-apps/plugin-dialog';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand } from '../../Platform/IPC';
import type {
  StationCandidate,
  StationPort,
  StationPowerBinding,
} from '../../Platform/IPC/contracts/Station';
import { formatErrorMessage } from '../../Utils';
import { batchFileName } from './BatchRecipeForm';
import type { PanelProps } from './StationPanel';
import { SerialBindingForm } from './SerialBindingForm';
import { PowerBindingForm } from './PowerBindingForm';
import { stationPortLabel } from './stationPortLabel';
import './PortPanel.css';

const portStatus = {
  writing: '烧录中',
  reserved: '批量占用',
  enabled: '已启用',
  disabled: '已停用',
};

function stateFor(data: PanelProps['data'], name: string, port: StationPort) {
  if (data.busy.includes(name)) return 'writing';
  if (data.reservedPorts.includes(name)) return 'reserved';
  return port.enabled ? 'enabled' : 'disabled';
}

export function PortPanel({
  data,
  busy,
  run,
  onSetPowerControl,
  onOpenWizard,
}: PanelProps & {
  onOpenWizard: () => void;
  onSetPowerControl: (enabled: boolean) => Promise<void>;
}) {
  const [editing, setEditing] = useState<string | null>(null);
  const [serialEditor, setSerialEditor] = useState<string | null>(null);
  const [powerEditor, setPowerEditor] = useState<string | null>(null);
  const [pendingPowerControl, setPendingPowerControl] = useState<boolean | null>(null);
  const [powerControlError, setPowerControlError] = useState('');
  const [sendingPower, setSendingPower] = useState(false);
  const entries = Object.entries(data.ports);
  const canCreate = Object.keys(data.recipes).length > 0;
  async function togglePowerControl(enabled: boolean) {
    setPendingPowerControl(enabled);
    setPowerControlError('');
    try {
      await onSetPowerControl(enabled);
      if (!enabled) setPowerEditor(null);
    } catch (e) {
      setPowerControlError(formatErrorMessage(e));
    } finally {
      setPendingPowerControl(null);
    }
  }
  async function sendPower(name: string, expected: StationPowerBinding, action: 'on' | 'off') {
    setSendingPower(true);
    try {
      if (
        action === 'off' &&
        !(await confirm('断开「' + stationPortLabel(name) + '」GPIO' + expected.gpio + ' 的电源？', {
          title: '确认断电',
          kind: 'warning',
        }))
      )
        return false;
      await invokeCommand('station_power', { name, expected, action });
      return true;
    } finally {
      setSendingPower(false);
    }
  }
  if (editing !== null) {
    return (
      <PortEditor
        key={editing}
        data={data}
        busy={busy}
        run={run}
        portName={editing}
        onBack={() => setEditing(null)}
      />
    );
  }
  return (
    <div className="ports-overview">
      <section className="ports-list" aria-labelledby="ports-list-title">
        <header className="ports-list-head">
          <h2 id="ports-list-title">
            烧录端口 <small>{entries.length} 个</small>
          </h2>
          <label className="ports-power-toggle" title="启用后可单独操作各端口的上电、断电。关闭后保留绑定并释放控制器。">
            电源控制
            <input
              type="checkbox"
              role="switch"
              className="mcp-switch"
              checked={pendingPowerControl ?? data.powerControlEnabled}
              disabled={busy || pendingPowerControl !== null}
              onChange={(event) => void togglePowerControl(event.target.checked)}
            />
          </label>
          {canCreate && (
            <button
              type="button"
              className="station-primary"
              onClick={() => setEditing('')}
            >
              <LynxIcon name="add" size={16} />
              绑定烧录端口
            </button>
          )}
        </header>
        {powerControlError && <p className="station-error" role="alert">{powerControlError}</p>}
        {entries.length === 0 ? (
          <div className="ports-empty">
            <span className="ports-icon">
              <LynxIcon name="plug" size={24} />
            </span>
            <h3>暂无烧录端口</h3>
            <p>{canCreate ? '可以绑定已有配置，或完成一次单台烧录后自动添加端口。' : '完成一次单台烧录后，这里会显示使用的端口和配置。'}</p>
            <button
              type="button"
              className="station-primary"
              onClick={onOpenWizard}
            >
              去单台烧录
              <LynxIcon name="chevron-right" size={16} />
            </button>
          </div>
        ) : (
          <>
            <div className="ports-columns" aria-hidden="true">
              <span>烧录端口 / 状态</span>
              <span>烧录配置</span>
              <span>调试串口</span>
              <span>电源</span>
              <span>Agent 权限</span>
              <span>操作</span>
            </div>
            <ul className="ports-rows">
              {entries.map(([name, port]) => {
                const state = stateFor(data, name, port);
                const inUse = state === 'writing' || state === 'reserved';
                const label = stationPortLabel(name);
                const boundRecipes = Object.keys(port.routes);
                const factoryRecipes = Object.keys(port.factoryRoutes ?? {});
                const pendingRecipes = Object.keys(port.observedRoutes ?? {});
                const action = port.enabled ? '停用' : '启用';
                return (
                  <li key={name} className="ports-row">
                    <div className="port-identity">
                      <span className="ports-icon">
                        <LynxIcon name="plug" size={20} />
                      </span>
                      <div>
                        <strong>{label}</strong>
                        <span className="port-state" data-state={state}>
                          {portStatus[state]}
                        </span>
                      </div>
                    </div>
                    <div className="port-current">
                      {boundRecipes.length > 1 || (boundRecipes.length === 1 && boundRecipes[0] !== port.selected) ? (
                        <>
                          <small>已绑定 {boundRecipes.length} 份 · 当前使用</small>
                          <select className="port-current-select" aria-label={label + ' 的当前烧录配置'}
                            value={port.selected} disabled={busy || inUse}
                            onChange={(event) => {
                              const recipe = event.target.value;
                              void run(() => invokeCommand('station_port_select', { name, recipe }));
                            }}>
                            {!boundRecipes.includes(port.selected) && <option value={port.selected}>选择配置</option>}
                            {boundRecipes.map((n) => <option key={n}>{n}</option>)}
                          </select>
                        </>
                      ) : <strong>{port.selected || (factoryRecipes.length ? '仅批量烧录' : '尚未设置')}</strong>}
                      {!port.selected && factoryRecipes.length > 0 && (
                        <small>{factoryRecipes.join('、')}</small>
                      )}
                      {pendingRecipes.length > 0 && (
                        <small>待绑定：{pendingRecipes.join('、')}</small>
                      )}
                    </div>
                    <div className="port-serial">
                      <button
                        type="button"
                        aria-label={label + ' 的调试串口：' + (port.serial?.port || '未绑定')}
                        aria-expanded={serialEditor === name}
                        disabled={busy || inUse}
                        onClick={() => { setPowerEditor(null); setSerialEditor(serialEditor === name ? null : name); }}
                      >
                        {port.serial?.port || '绑定串口'}
                      </button>
                    </div>
                    <div className="port-power">
                      <button type="button"
                        disabled={busy || inUse || pendingPowerControl !== null || !data.powerControlEnabled}
                        aria-label={label + ' 的电源：' + (port.power ? 'GPIO' + port.power.gpio : '未绑定')}
                        aria-expanded={data.powerControlEnabled && powerEditor === name}
                        onClick={() => { setSerialEditor(null); setPowerEditor(powerEditor === name ? null : name); }}>
                        {port.power ? 'GPIO' + port.power.gpio : '绑定电源'}
                      </button>
                    </div>
                    <div className="port-permissions">
                      {port.agentFlash && (
                        <span data-granted={port.enabled}>
                          {port.enabled ? '允许烧录' : '烧录已暂停'}
                        </span>
                      )}
                      {port.agentBind && <span data-granted>允许换配置</span>}
                      {port.power?.agentControl && <span data-granted={port.enabled && data.powerControlEnabled}>
                        {port.enabled && data.powerControlEnabled ? '允许控电' : '控电已暂停'}
                      </span>}
                      {!port.agentFlash && !port.agentBind && !port.power?.agentControl && <span>未授权</span>}
                    </div>
                    <div className="port-row-actions">
                      <button
                        type="button"
                        aria-label={action + ' ' + label}
                        disabled={busy || inUse}
                        onClick={() =>
                          void run(
                            () =>
                              invokeCommand('station_port_enabled', {
                                name,
                                enabled: !port.enabled,
                              }),
                            label + ' 已' + action
                          )
                        }
                      >
                        {action}
                      </button>
                      <button
                        type="button"
                        aria-label={'管理 ' + label}
                        onClick={() => setEditing(name)}
                      >
                        管理
                        <LynxIcon name="chevron-right" size={16} />
                      </button>
                    </div>
                    {serialEditor === name && (
                      <SerialBindingForm
                        key={port.physical}
                        name={name}
                        data={data}
                        busy={busy || inUse}
                        run={run}
                        onClose={() => setSerialEditor(null)}
                      />
                    )}
                    {data.powerControlEnabled && powerEditor === name && (
                      <PowerBindingForm
                        key={JSON.stringify([port.physical, port.power])}
                        name={name}
                        data={data}
                        busy={busy || inUse || pendingPowerControl !== null}
                        run={run}
                        sendingPower={sendingPower}
                        onPower={sendPower}
                        onClose={() => setPowerEditor(null)}
                      />
                    )}
                  </li>
                );
              })}
            </ul>
          </>
        )}
      </section>
    </div>
  );
}

function PortEditor({
  data,
  busy,
  run,
  portName,
  onBack,
}: PanelProps & { portName: string; onBack: () => void }) {
  const port = data.ports[portName];
  const names = Object.keys(data.recipes);
  const [name, setName] = useState(portName);
  const [recipe, setRecipe] = useState(port?.selected || (names.length === 1 ? names[0] : ''));
  const [additionalRecipes, setAdditionalRecipes] = useState<string[]>([]);
  const knownBinding = (n: string) => port?.routes[n] ?? port?.observedRoutes?.[n];
  const [binding, setBinding] = useState(knownBinding(recipe) ?? '');
  const [candidates, setCandidates] = useState<StationCandidate[]>();
  const [scanning, setScanning] = useState(false);
  const [scanError, setScanError] = useState('');
  const [agentFlash, setAgentFlash] = useState(port?.agentFlash ?? !portName);
  const [agentBind, setAgentBind] = useState(port?.agentBind ?? false);
  const [removing, setRemoving] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);

  const product = data.recipes[recipe];
  const extraChoices = names.filter((n) => n !== recipe && !port?.routes[n] &&
    (port?.observedRoutes?.[n] || (product && data.recipes[n].kind === product.kind && data.recipes[n].model === product.model)));
  const state = port ? stateFor(data, portName, port) : null;
  const inUse = state === 'writing' || state === 'reserved';
  const blocked = busy || scanning || inUse || Boolean(portName && !port);
  const savedBinding = knownBinding(recipe);
  const boundRecipes = names.filter((n) => port?.routes[n]);
  const observedRecipes = names.filter((n) => port?.observedRoutes?.[n]);
  const unboundRecipes = names.filter((n) => !knownBinding(n));
  const trimmed = name.trim();
  const nameIssue =
    !portName && trimmed && Object.keys(data.ports).some((n) => stationPortLabel(n) === stationPortLabel(trimmed))
      ? '这个名称已分配给其他烧录端口。'
      : new TextEncoder().encode(trimmed).length > 100
        ? '名称过长，请缩短后再保存。'
        : '';

  function matches(c: StationCandidate) {
    return !port?.physical || !c.physical || port.physical === c.physical;
  }
  function taken(c: StationCandidate) {
    return Object.entries(data.ports).some(
      ([n, p]) =>
        n !== portName &&
        ((c.physical && p.physical === c.physical) ||
          Object.values(p.routes).includes(c.key) ||
          Object.values(p.observedRoutes ?? {}).includes(c.key) ||
          Object.values(p.factoryRoutes ?? {}).includes(c.key))
    );
  }
  function available(rows: StationCandidate[]) {
    return rows.filter(
      (c) => matches(c) && !taken(c) && rows.filter((row) => row.key === c.key).length === 1
    );
  }
  const choices = candidates ? available(candidates) : [];
  const selected =
    binding === savedBinding || choices.some((c) => c.key === binding) ? binding : '';
  const ready = Boolean(product && selected);

  async function scan() {
    setScanning(true);
    setScanError('');
    setCandidates(undefined);
    setBinding(savedBinding ?? '');
    try {
      const rows = await invokeCommand('station_scan', { recipe });
      setCandidates(rows);
      const found = available(rows);
      if (!savedBinding && found.length === 1) setBinding(found[0].key);
    } catch (e) {
      setScanError(formatErrorMessage(e));
    } finally {
      setScanning(false);
    }
  }

  return (
    <section className="ports-editor" aria-labelledby="port-editor-title">
      <header className="ports-editor-head">
        <button type="button" onClick={onBack} disabled={scanning}>
          <LynxIcon name="arrow-left" size={16} /> 返回端口列表
        </button>
        <h2 id="port-editor-title" ref={heading} tabIndex={-1}>
          {portName ? '管理 · ' + stationPortLabel(portName) : '绑定烧录端口'}
        </h2>
        {inUse && <p role="status">{portStatus[state]}，任务结束后可修改。</p>}
        {portName && !port && <p role="status">此烧录端口的绑定已移除。</p>}
      </header>
      <fieldset className="station-controls port-form" disabled={blocked}>
        <section className="port-form-step">
          <h3>
            <span aria-hidden="true">1</span> 选择烧录配置
          </h3>
          <div className="port-step-body">
            <label className="port-field">
              当前烧录配置
              <select
                value={recipe}
                onChange={(event) => {
                  const next = event.target.value;
                  setRecipe(next);
                  setAdditionalRecipes([]);
                  setBinding(knownBinding(next) ?? '');
                  setCandidates(undefined);
                  setScanError('');
                }}
              >
                <option value="">请选择已保存的配置</option>
                {[
                  { list: boundRecipes, label: '此口已绑定' },
                  { list: observedRecipes, label: '此口烧录过，待绑定' },
                  { list: unboundRecipes, label: '可选烧录配置' },
                ].map(
                  ({ list, label }) =>
                    list.length > 0 && (
                      <optgroup key={label} label={label}>
                        {list.map((n) => (
                          <option key={n} value={n}>
                            {n}
                          </option>
                        ))}
                      </optgroup>
                    )
                )}
              </select>
            </label>
            {product && (
              <p className="port-recipe-preview" title={product.image}>
                <LynxIcon name="document" size={16} />
                <span>
                  {product.model} · {product.medium} · {batchFileName(product.image)}
                </span>
              </p>
            )}
            {product && extraChoices.length > 0 && (
              <fieldset className="port-extra-profiles">
                <legend>同时绑定其他配置</legend>
                {extraChoices.map((n) => (
                  <label key={n} title={data.recipes[n].image}>
                    <input type="checkbox" checked={additionalRecipes.includes(n)}
                      onChange={(event) => {
                        const checked = event.target.checked;
                        setAdditionalRecipes((current) => checked ? [...current, n] : current.filter((key) => key !== n));
                      }} />
                    {n}
                  </label>
                ))}
              </fieldset>
            )}
            {boundRecipes.length > 0 && <small>已绑定：{boundRecipes.join('、')}</small>}
            {!names.length && <p>请先在单台烧录的镜像页保存配置。</p>}
          </div>
        </section>
        <section className="port-form-step">
          <h3>
            <span aria-hidden="true">2</span> 识别烧录端口
          </h3>
          <div className="port-step-body">
            {!product ? (
              <p>先选择对应的烧录配置。</p>
            ) : (
              <>
                <p>
                  {port?.observedRoutes?.[recipe]
                    ? '此配置已在这个烧录端口烧录成功，保存即可绑定。'
                    : savedBinding
                    ? '此配置已绑定到这个烧录端口，可以直接保存。'
                    : product.kind === 'card'
                      ? '把存储卡插入读卡器，再连接要绑定的烧录端口。'
                      : '把处于下载模式的开发板接到要绑定的烧录端口。'}
                  {port && !savedBinding && ' 添加配置时，请使用这个名称原先对应的烧录端口。'}
                </p>
                <div className="port-scan">
                  <button type="button" onClick={() => void scan()}>
                    <LynxIcon name="search" size={16} />
                    {scanning ? '正在识别…' : candidates ? '重新识别' : '识别烧录端口'}
                  </button>
                  {(choices.length > 0 || savedBinding) && (
                    <select
                      aria-label="检测到的烧录端口"
                      value={selected}
                      onChange={(event) => setBinding(event.target.value)}
                    >
                      <option value="">选择检测到的烧录端口</option>
                      {savedBinding && !choices.some((c) => c.key === savedBinding) && (
                        <option value={savedBinding}>已保存的位置 · {savedBinding}</option>
                      )}
                      {choices.map((c) => (
                        <option key={c.key} value={c.key}>
                          {c.label} · {c.key}
                        </option>
                      ))}
                    </select>
                  )}
                </div>
                {scanError && (
                  <div className="port-scan-error">
                    <p className="port-inline-error" role="alert">
                      无法识别烧录端口。请检查设备连接和烧录驱动后重试。
                    </p>
                    <details>
                      <summary>检测详情</summary>
                      <p>{scanError}</p>
                    </details>
                  </div>
                )}
                {candidates && (
                  <p className="port-scan-result" role="status">
                    {choices.length === 0
                      ? candidates.length
                        ? port
                          ? '未识别到原来的烧录端口。请核对接入位置，再试一次。'
                          : '未发现可绑定的接口。请核对接口是否已绑定，或只连接要绑定的设备后重试。'
                        : '未检测到烧录设备。检查连接后再试。'
                      : choices.length > 1
                        ? '检测到多个可用接口，请选择要绑定的烧录端口。'
                        : '检测到 1 个可用接口。'}
                  </p>
                )}
                {!portName && (
                  <label className="port-field">
                    烧录端口名称
                    <input
                      maxLength={100}
                      value={name}
                      placeholder="例如 调试口 A"
                      aria-invalid={Boolean(nameIssue)}
                      aria-describedby={nameIssue ? 'port-name-issue' : undefined}
                      onChange={(event) => setName(event.target.value)}
                    />
                  </label>
                )}
                {nameIssue && (
                  <p className="port-inline-error" id="port-name-issue">
                    {nameIssue}
                  </p>
                )}
              </>
            )}
          </div>
        </section>
        <section className="port-form-step">
          <h3>
            <span aria-hidden="true">3</span> 设置 Agent 权限
          </h3>
          <div className="port-step-body port-access">
            <label>
              <input
                type="checkbox"
                checked={agentFlash}
                onChange={(event) => setAgentFlash(event.target.checked)}
              />
              <span>
                <strong>允许 Agent 烧录</strong>
                <small>Agent 可通过 MCP 向此烧录端口提交烧录任务。</small>
              </span>
            </label>
            <label>
              <input
                type="checkbox"
                checked={agentBind}
                onChange={(event) => setAgentBind(event.target.checked)}
              />
              <span>
                <strong>允许 Agent 更换配置</strong>
                <small>Agent 可切换此口已绑定的配置，也可启用或停用此口。</small>
              </span>
            </label>
          </div>
        </section>
        {removing ? (
          <div className="port-remove-confirm">
            <div>
              <strong>解除「{stationPortLabel(portName)}」的全部绑定？</strong>
              <p>该烧录端口的烧录配置、Agent 授权和批量工位绑定都会解除。</p>
            </div>
            <button type="button" onClick={() => setRemoving(false)}>
              取消
            </button>
            <button
              type="button"
              className="port-remove"
              onClick={() =>
                void run(async () => {
                  await invokeCommand('station_forget', { name: portName });
                  onBack();
                }, '已解除烧录端口绑定')
              }
            >
              确认解除
            </button>
          </div>
        ) : (
          <footer className="port-form-actions">
            {port && (
              <button type="button" className="port-remove" onClick={() => setRemoving(true)}>
                解除绑定
              </button>
            )}
            {!portName && <small>保存后即可使用此口。下次可在端口列表中启用或停用。</small>}
            <button
              type="button"
              className="station-primary"
              disabled={!ready || !trimmed || Boolean(nameIssue)}
              onClick={() =>
                void run(async () => {
                  await invokeCommand('station_port', {
                    setup: {
                      name: trimmed,
                      recipe,
                      additionalRecipes: additionalRecipes.filter((n) => extraChoices.includes(n)),
                      binding: selected,
                      enabled: port?.enabled ?? true,
                      agentFlash,
                      agentBind,
                      createOnly: !portName,
                    },
                  });
                  onBack();
                }, '烧录端口绑定已保存')
              }
            >
              {port ? '保存更改' : '保存绑定'}
            </button>
          </footer>
        )}
      </fieldset>
    </section>
  );
}
