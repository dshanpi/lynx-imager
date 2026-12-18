import { stationPortLabel } from './stationPortLabel';
import { useId, useState } from 'react';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand } from '../../Platform/IPC';
import type { BoardTarget, DebugBoard, StationPowerBinding } from '../../Platform/IPC/contracts/Station';
import { formatErrorMessage } from '../../Utils';
import type { PanelProps } from './StationPanel';
import { PowerDetails, type PowerReading } from './PowerMeter';

const controllerName = 'DshanPI USBToolBox V1';

function scan() {
  return invokeCommand('station_power_controllers');
}

export function PowerBindingForm({
  name,
  board,
  product,
  context,
  data,
  busy,
  run,
  sendingPower,
  reading,
  enableMeter,
  onPower,
  onClose,
}: PanelProps & {
  name: string;
  board: DebugBoard;
  product: string;
  context: string;
  sendingPower: boolean;
  reading: PowerReading;
  enableMeter: () => void;
  onPower: (name: string, target: BoardTarget, context: string, binding: StationPowerBinding, action: 'on' | 'off') => Promise<boolean>;
  onClose: () => void;
}) {
  const port = data.ports[name];
  const saved = board.power;
  const target = { product, board: board.id };
  const fieldId = useId();
  const [controller, setController] = useState(saved?.controllerId ?? '');
  const [gpio, setGpio] = useState<number | ''>(saved?.gpio ?? '');
  const [activeHigh, setActiveHigh] = useState(saved?.activeHigh ?? true);
  const [grant, setGrant] = useState(saved?.agentControl ?? true);
  const [readOnly, setReadOnly] = useState(!!board.agentPowerReadOnly);
  const [scanned, setScanned] = useState(false);
  const [controllers, setControllers] = useState<Awaited<ReturnType<typeof scan>>>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const [command, setCommand] = useState('');
  async function detect() {
    setLoading(true);
    setError('');
    let available: typeof controllers = [];
    try {
      const rows = await scan();
      available = rows.filter((r) =>
        r.controllerId && rows.filter((other) => other.controllerId === r.controllerId).length === 1
      ).sort((a, b) => a.index - b.index);
    } catch (e) {
      setError(formatErrorMessage(e));
    }
    const next = available.some((r) => r.controllerId === controller)
      ? controller
      : saved?.controllerId ?? available[0]?.controllerId ?? '';
    if (next !== controller) {
      setController(next);
      setGpio(saved && next === saved.controllerId ? saved.gpio : '');
    }
    setControllers(available);
    setScanned(true);
    setLoading(false);
  }
  const present = controllers.some((r) => r.controllerId === controller);
  const sameChannel = saved?.controllerId === controller && saved?.gpio === gpio;
  const dirty = !sameChannel || saved?.activeHigh !== activeHigh || saved?.agentControl !== grant ||
    !!board.agentPowerReadOnly !== readOnly;
  const canSwitchPower = port.enabled && !dirty && (!scanned || present) && !loading && !sendingPower;
  const taken = (pin: number) =>
    Object.values(data.ports).some((port) => Object.values(port.boards ?? {}).some((boards) =>
      boards.some((other) => other.id !== board.id && other.power?.controllerId === controller && other.power.gpio === pin)
    ));

  function save(unbind = false) {
    if (!unbind && gpio === '') return;
    void run(
      async () => {
        await invokeCommand('station_bind_power', {
          name,
          target,
          physical: port.physical ?? '',
          expected: saved,
          readOnly: { expected: !!board.agentPowerReadOnly, enabled: !unbind && !grant && readOnly },
          binding:
            unbind || gpio === ''
              ? null
              : { controllerId: controller, gpio, activeHigh, agentControl: grant },
        });
        onClose();
      },
      unbind ? '已解除电源绑定' : '电源绑定已保存'
    );
  }
  async function switchPower(action: 'on' | 'off') {
    if (!saved || !canSwitchPower) return;
    setError('');
    try {
      if (await onPower(name, target, context, saved, action))
        setCommand(action === 'on' ? '已发送上电指令' : '已发送断电指令');
    } catch (e) {
      setCommand('');
      setError(formatErrorMessage(e));
    }
  }
  return (
    <fieldset className="port-power-form" disabled={busy} aria-label={stationPortLabel(name) + ' 的电源绑定'}>
      {saved && sameChannel && port.enabled && (!scanned || present) && (
        <PowerDetails reading={reading} enable={enableMeter} />
      )}
      <div className="port-power-fields">
        <div className="port-power-controller">
          <label htmlFor={fieldId}>电源控制器</label>
          <div className="port-power-discovery">
            <select
              id={fieldId}
              value={controller}
              disabled={loading}
              onChange={(e) => {
                setController(e.target.value);
                setGpio('');
              }}
            >
              <option value="" disabled>
                {loading
                  ? '正在检测…'
                  : !scanned
                    ? '点击检测控制器'
                    : controllers.length ? '选择控制器'
                    : `未检测到 ${controllerName}`}
              </option>
              {saved && !controllers.some((r) => r.controllerId === saved.controllerId) && (
                <option value={saved.controllerId}>
                  {controllerName}
                  {loading ? '（检测中）' : scanned ? '（未检测到）' : ''}
                </option>
              )}
              {controllers.map((r) => (
                <option key={r.controllerId} value={r.controllerId!} title={r.controllerId!}>
                  {controllerName}
                  {controllers.length > 1 ? ` · #${r.index}` : ''}
                </option>
              ))}
            </select>
            <button
              type="button"
              disabled={loading}
              aria-label="检测控制器"
              onClick={() => void detect()}
            >
              <LynxIcon name="refresh" size={16} spin={loading} />
              {loading ? '检测中' : '检测'}
            </button>
          </div>
        </div>
        <fieldset className="port-power-channels" disabled={!controller}>
          <legend>电源通道</legend>
          <div className="port-power-pins">
            {[4, 5, 6, 7].map((pin) => (
              <label key={pin} title={taken(pin) ? '此通道已绑定到其他调试板' : undefined}>
                <input
                  type="radio"
                  name={fieldId + '-gpio'}
                  checked={gpio === pin}
                  disabled={taken(pin)}
                  onChange={() => setGpio(pin)}
                />
                <span>GPIO{pin}</span>
              </label>
            ))}
          </div>
        </fieldset>
        <label className="port-power-level">
          上电电平
          <select
            value={activeHigh ? 'high' : 'low'}
            onChange={(e) => setActiveHigh(e.target.value === 'high')}
          >
            <option value="high">高电平</option>
            <option value="low">低电平</option>
          </select>
        </label>
      </div>
      {error && (
        <p className="station-error" role="alert">
          {error}
        </p>
      )}
      <label className="port-power-grant" title="允许 Agent 读取电源数据并控制上电、断电">
        <input
          className="mcp-switch"
          type="checkbox"
          role="switch"
          checked={grant}
          onChange={(e) => {
            setGrant(e.target.checked);
            setReadOnly(false);
          }}
        />
        允许 Agent 控制此板电源
      </label>
      {!grant && (
        <label className="port-power-grant" title="允许 Agent 读取电流、电压和功率，禁止切换电源">
          <input className="mcp-switch" type="checkbox" role="switch" checked={readOnly}
            onChange={(e) => setReadOnly(e.target.checked)} />
          允许 Agent 仅读取电源数据
        </label>
      )}
      {saved && (
        <div className="port-power-manual" role="group" aria-label="手动供电">
          <span>手动供电</span>
          <button type="button" disabled={!canSwitchPower} onClick={() => void switchPower('on')}>
            <LynxIcon name="plug" size={16} /> 上电
          </button>
          <button type="button" disabled={!canSwitchPower} onClick={() => void switchPower('off')}>
            <LynxIcon name="disconnect" size={16} /> 断电
          </button>
          {command && <span role="status">{command}</span>}
        </div>
      )}
      <footer className="port-binding-actions">
        {saved && <button type="button" className="port-binding-unbind" disabled={sendingPower} onClick={() => save(true)}>
          解除电源绑定
        </button>}
        <button type="button" onClick={onClose}>关闭</button>
        <button type="button" className="station-primary"
          disabled={loading || sendingPower || !dirty || !controller || gpio === '' || taken(gpio) || (!present && !sameChannel)}
          onClick={() => save()}>保存绑定</button>
      </footer>
    </fieldset>
  );
}
