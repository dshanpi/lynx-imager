import { useCallback, useEffect, useRef, useState } from 'react';
import { QuickFlash } from './QuickFlash';
import { PortPanel } from './PortPanel';
import { SerialConsole } from './SerialConsole';
import { BatchPanel } from './BatchPanel';
import { StationHistory } from './StationHistory';
import { invokeCommand } from '../../Platform/IPC';
import type { StationRecipe, StationSnapshot } from '../../Platform/IPC/contracts/Station';
import { formatErrorMessage } from '../../Utils';
import { McpService } from './McpService';
import type { useStationActivity } from './useStationActivity';
import './StationPanel.css';

export function SaveRecipe({
  recipe,
  saveLabel = '保存为可复用配置',
}: {
  recipe: StationRecipe;
  saveLabel?: string;
}) {
  const [name, setName] = useState('');
  const [notice, setNotice] = useState('');
  const [saving, setSaving] = useState(false);
  async function save() {
    setSaving(true);
    setNotice('');
    try {
      await invokeCommand('station_recipe', { recipe: { ...recipe, name: name.trim() } });
      setNotice('已保存，可在「端口管理」查看。');
    } catch (e) {
      setNotice(formatErrorMessage(e));
    } finally {
      setSaving(false);
    }
  }
  return (
    <details className="station-save-disclosure">
      <summary>保存为可复用的产品配置</summary>
      <div className="station-save">
        <label>
          产品配置名{' '}
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder={recipe.model + ' · ' + recipe.medium}
          />
        </label>
        <button type="button" disabled={!name.trim() || saving} onClick={() => void save()}>
          {saveLabel}
        </button>
        <span role="status">{notice}</span>
      </div>
    </details>
  );
}

type StationView = 'quick' | 'ports' | 'serial' | 'ai' | 'batch' | 'history';
const titles = {
  quick: '选择烧录设备',
  ports: '端口管理',
  ai: 'MCP 烧录接口',
  batch: '批量烧录',
};
interface StationPanelProps {
  mode: StationView;
  onOpenMcp: () => void;
  onOpenPorts: () => void;
  onOpenWizard: () => void;
  onOpenRecords: () => void;
  onOpenHistory: () => void;
  initialActor?: string;
  activity: ReturnType<typeof useStationActivity>;
  mcpPort: string | undefined;
  onMcpPortChange: (port: string) => void;
}
export function StationPanel({
  mode,
  onOpenMcp,
  onOpenPorts,
  onOpenWizard,
  onOpenRecords,
  onOpenHistory,
  initialActor,
  activity,
  mcpPort,
  onMcpPortChange,
}: StationPanelProps) {
  const [snapshot, setSnapshot] = useState<StationSnapshot>();
  const [error, setError] = useState('');
  const [pollError, setPollError] = useState('');
  const [message, setMessage] = useState('');
  const [busy, setBusy] = useState(false);
  const snapshotVersion = useRef(0);
  const refresh = useCallback(async () => {
    const version = ++snapshotVersion.current;
    const next = await invokeCommand('station_state', {});
    if (version === snapshotVersion.current) setSnapshot(next);
  }, []);
  async function setPowerControl(enabled: boolean) {
    await invokeCommand('station_set_power_control', { enabled });
    // An earlier station read may still return the old preference after this write.
    snapshotVersion.current++;
    setSnapshot((current) => current && { ...current, powerControlEnabled: enabled });
  }
  async function setLanAccess(enabled: boolean) {
    await invokeCommand('station_mcp_lan', { enabled });
    setSnapshot((current) => current && {
      ...current,
      lanEnabled: enabled,
      lanEndpoint: enabled ? current.lanEndpoint : null,
      lanError: null,
    });
    await refresh();
  }
  useEffect(() => {
    if (mode === 'history') return;
    let active = true;
    let timer = 0;
    async function poll() {
      const version = snapshotVersion.current;
      try {
        const s = await invokeCommand('station_state', {});
        if (active && version === snapshotVersion.current) {
          setSnapshot(s);
          setPollError('');
        }
      } catch (e) {
        if (active && version === snapshotVersion.current) setPollError(formatErrorMessage(e));
      }
      if (active) timer = window.setTimeout(poll, 1300);
    }
    void poll();
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [mode]);
  async function run(fn: () => Promise<unknown>, success = '') {
    setBusy(true);
    setError('');
    setMessage('');
    try {
      await fn();
      activity.refresh();
      await refresh();
      setMessage(success);
    } catch (e) {
      setError(formatErrorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  if (mode === 'serial') {
    return <SerialConsole station={snapshot} stationError={pollError} onOpenMcp={onOpenMcp} />;
  }
  if (mode === 'ai')
    return (
      <McpService
        data={snapshot}
        activity={activity}
        busy={busy}
        readError={pollError}
        actionError={error}
        run={run}
        onSetLanAccess={setLanAccess}
        port={mcpPort}
        onPortChange={onMcpPortChange}
        onPorts={onOpenPorts}
        onHistory={onOpenHistory}
      />
    );
  if (mode === 'history') {
    return (
      <StationHistory
        key={initialActor}
        initialActor={initialActor}
        onOpenRecords={onOpenRecords}
        onOpenWizard={onOpenWizard}
      />
    );
  }
  return (
    <section
      className={mode === 'ports' ? 'station-panel ports-workspace' : 'station-panel'}
      aria-label={titles[mode]}
    >
      <div className="station-heading">
        <div>
          <h1>{titles[mode]}</h1>
          {mode === 'ports' && (
            <p className="ports-purpose">
              同一端口烧录相同芯片后会自动关联配置。每份配置可添加多块调试板，分别绑定串口和电源。
            </p>
          )}
        </div>
      </div>
      {(error || pollError) && (
        <p className="station-error" role="alert">
          {error || pollError}
        </p>
      )}
      {mode !== 'ports' && message && (
        <p className="station-message" role="status">
          {message}
        </p>
      )}
      <fieldset
        className="station-controls"
        disabled={busy || ((mode === 'batch' || mode === 'ports') && !!pollError)}
      >
        {!snapshot ? (
          !pollError && <p role="status">正在读取本机配置…</p>
        ) : mode === 'quick' ? (
          <QuickFlash
            data={snapshot}
            busy={busy}
            run={run}
            onOpenPorts={onOpenPorts}
            onOpenWizard={onOpenWizard}
            onOpenHistory={onOpenHistory}
          />
        ) : mode === 'batch' ? (
          <BatchPanel data={snapshot} busy={busy} run={run} onOpenHistory={onOpenHistory} />
        ) : (
          <PortPanel
            data={snapshot}
            busy={busy}
            run={run}
            onSetPowerControl={setPowerControl}
            onOpenWizard={onOpenWizard}
          />
        )}
      </fieldset>
      {mode === 'ports' && message && <p className="station-message" role="status">{message}</p>}
    </section>
  );
}
export interface PanelProps {
  data: StationSnapshot;
  busy: boolean;
  run: (fn: () => Promise<unknown>, success?: string) => Promise<void>;
}
