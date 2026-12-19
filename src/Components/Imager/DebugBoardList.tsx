import { useId, useRef, useState, type ComponentProps } from 'react';
import { LynxIcon } from '../../CoreUI';
import { invokeCommand } from '../../Platform/IPC';
import type { DebugBoard, StationPort } from '../../Platform/IPC/contracts/Station';
import { debugBoardLabel, stationPortLabel } from './stationPortLabel';
import type { PanelProps } from './StationPanel';
import { PowerBindingForm } from './PowerBindingForm';
import type { PowerMeter } from './PowerMeter';
import { SerialBindingForm } from './SerialBindingForm';
import { PortBindingPopover } from './PortBindingPopover';
import { formatErrorMessage } from '../../Utils';

interface Props {
  name: string;
  port: StationPort;
  boards: DebugBoard[];
  busy: boolean;
  powerEnabled: boolean;
  meter: PowerMeter;
  data: PanelProps['data'];
  sendingPower: boolean;
  onPower: ComponentProps<typeof PowerBindingForm>['onPower'];
  run: PanelProps['run'];
}

export function AddDebugBoard({ name, port, busy, run }: Pick<Props, 'name' | 'port' | 'busy' | 'run'>) {
  return <PortBindingPopover title="添加板子" triggerLabel="添加板子" iconOnly disabled={busy}
    context={[stationPortLabel(name), port.selected].filter(Boolean).join(' / ')}
    trigger={<LynxIcon name="add" size={16} />}>
    {(close) => <BoardNameForm name={name} port={port} busy={busy} run={run} close={close} />}
  </PortBindingPopover>;
}

function BoardNameForm({ name, port, busy, run, close }: Pick<Props, 'name' | 'port' | 'busy' | 'run'> & { close: () => void }) {
  const [label, setLabel] = useState('');
  const [error, setError] = useState('');
  const trimmed = label.trim();
  const duplicate = port.boards?.[port.selected]?.some((board) => debugBoardLabel(board.name) === debugBoardLabel(trimmed));
  function add() {
    if (busy || !trimmed || duplicate) return;
    void run(async () => {
      try {
        await invokeCommand('station_debug_board', { name, physical: port.physical ?? '', product: port.selected, label: trimmed });
      } catch (e) {
        setError(formatErrorMessage(e));
        throw e;
      }
      close();
    }, '已添加调试板');
  }
  return <form className="port-board-add" onSubmit={(e) => { e.preventDefault(); add(); }}>
    <label className="port-binding-field">板子名称
      <input data-initial-focus maxLength={64} placeholder="例如：测试板 A" value={label}
        aria-invalid={duplicate || undefined} onChange={(e) => { setLabel(e.target.value); setError(''); }} />
    </label>
    {(duplicate || error) && <p className="station-error" role="alert">{duplicate ? '此配置已有同名板子' : error}</p>}
    <footer className="port-binding-actions">
      <button type="button" onClick={close}>取消</button>
      <button type="submit" className="station-primary" disabled={busy || !trimmed || duplicate}>添加</button>
    </footer>
  </form>;
}

function RemoveDebugBoard({ name, port, board, busy, run }: Pick<Props, 'name' | 'port' | 'busy' | 'run'> & { board: DebugBoard }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const id = useId();
  const label = debugBoardLabel(board.name);
  const bindings = [board.serial && '串口 ' + board.serial.port, board.power && '电源通道 GPIO' + board.power.gpio].filter(Boolean);
  return <>
    <button type="button" className="port-board-icon-button" disabled={busy} aria-haspopup="dialog"
      title={'移除 ' + label} aria-label={'移除 ' + label} onClick={() => dialog.current?.showModal()}>
      <LynxIcon name="subtract" size={16} />
    </button>
    <dialog ref={dialog} className="saved-platform-dialog port-board-remove-dialog"
      aria-labelledby={id + '-title'} aria-describedby={id + '-scope'} onKeyDown={(event) => event.stopPropagation()}>
      <header>
        <span className="port-remove-icon"><LynxIcon name="board" size={20} /></span>
        <div>
          <h2 id={id + '-title'}>移除「{label}」？</h2>
          <p>{stationPortLabel(name)} · {port.selected}</p>
        </div>
      </header>
      <p id={id + '-scope'}>{bindings.length ? '将解除' + bindings.join(' 和') + ' 的绑定。' : '这块调试板将从当前烧录配置中移除。'}</p>
      <footer>
        <button type="button" onClick={() => dialog.current?.close()}>取消</button>
        <button type="button" className="port-confirm-remove" disabled={busy} onClick={() => {
          dialog.current?.close();
          void run(() => invokeCommand('station_debug_board', { name, physical: port.physical ?? '', product: port.selected, label: board.name, remove: board.id }), '已移除调试板');
        }}>确认移除</button>
      </footer>
    </dialog>
  </>;
}

export function DebugBoardList({ name, port, boards, busy, powerEnabled, meter, data, sendingPower, run, onPower }: Props) {
  const location = stationPortLabel(name);
  return (
    <div className="port-board-list">
      {boards.map((board) => {
        const displayName = boards.length > 1 ? debugBoardLabel(board.name) : '';
        const title = [location, displayName].filter(Boolean).join(' / ');
        const context = [location, port.selected, displayName].filter(Boolean).join(' / ');
        const reading = port.enabled && powerEnabled && !busy ? meter.forBoard(board) : null;
        return (
          <div key={board.id} className="port-board" role="group" aria-label={displayName || '调试板'}>
            {displayName && <div className="port-board-heading">
              <strong>{displayName}</strong>
              <RemoveDebugBoard name={name} port={port} board={board} busy={busy} run={run} />
            </div>}
            <PortBindingPopover title="串口绑定" context={context} disabled={busy}
              triggerLabel={title + ' 的调试串口：' + (board.serial?.port || '未绑定')}
              trigger={board.serial?.port || '绑定串口'}>
              {(close) => <SerialBindingForm name={name} board={board} product={port.selected}
                data={data} busy={busy} run={run} onClose={close} />}
            </PortBindingPopover>
            <div className="port-board-power">
              <PortBindingPopover key={String(data.powerControlEnabled)} title="电源绑定" context={context} wide
                disabled={busy || !powerEnabled} triggerLabel={title + ' 的电源：' + (board.power ? 'GPIO' + board.power.gpio : '未绑定')}
                trigger={board.power ? 'GPIO' + board.power.gpio : '绑定电源'}>
                {(close) => <PowerBindingForm key={JSON.stringify([board.power, board.agentPowerReadOnly])} name={name} board={board} product={port.selected} context={context}
                  reading={reading} enableMeter={() => meter.setEnabled(true)}
                  data={data} busy={busy || !powerEnabled} run={run} sendingPower={sendingPower} onPower={onPower} onClose={close} />}
              </PortBindingPopover>
              {reading && (
                <small className="port-meter-summary" title={reading.error || (reading.voltage
                  ? `母线电压 ${reading.voltage} · 电流 ${reading.label} · 功率 ${reading.power}` : undefined)}>
                  {reading.voltage && <span className="port-voltage-value">{reading.voltage}</span>}
                  <span className="port-current-value" data-valid={!!reading.voltage}>{reading.label}</span>
                </small>
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}
