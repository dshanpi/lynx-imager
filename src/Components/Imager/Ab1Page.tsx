import { useEffect, useRef, useState } from 'react';
import { LynxIcon } from '../../CoreUI/LynxIcon/LynxIcon';
import { invokeCommand, subscribeEvent } from '../../Platform/IPC';
import type { Ab1Action, Ab1Status, Ab1View } from '../../Platform/IPC/contracts/Workbench';
import { ImagerBrand } from './ImagerIdentity';
import { useTheme } from '../../Themes';
import { workspacePalette } from './workspacePalette';
import { useCustomWindow, WindowControls } from './WindowControls';
import './Ab1Page.css';

const stages: Record<string, string> = {
  start: '正在读取任务',
  status: '正在读取设备状态',
  preview: '正在生成预览',
  apply: '正在复核授权',
  signature: '正在验证升级包签名和内容',
  pairing: '正在核对设备身份与分区表',
  paired: '已读取槽位',
  verifying: '正在传输升级包并执行板端验签',
  submitting: '正在提交一次试启动，请保持连接',
};
const errors: Record<string, string> = {
  AB1_CONNECTION: '无法连接配对串口，请检查 USB 适配器和串口占用。',
  AB1_STATUS_UNAVAILABLE: '无法核实设备状态。请检查配对记录，等待系统启动后再刷新。',
  AB1_GRANT_MISMATCH: '授权与当前设备、槽位或升级包不匹配。',
  AB1_GRANT_EXPIRED: '本次授权已过期，请重新选择授权文件。',
  AB1_GRANT_SPENT: '该授权已使用，请核对上次任务结果。',
  AB1_SIGNATURE: '签名验证失败，请使用可信的 A1 AB1 升级包。',
  AB1_LAYOUT: '分区布局不匹配，已阻止升级。',
  AB1_TRIAL_OUTSTANDING: '上次试启动尚未确认，请先检查启动结果。',
  AB1_NOT_READY: '系统健康检查或数据卷检查未通过。',
  AB1_BOARD_VERIFY_FAILED: '板端预检未通过，请检查连接、服务与暂存包。',
  AB1_BUSY: '硬件任务正在运行，请等待任务结束。',
  AB1_RUNTIME: '缺少 A/B 组件，请使用完整安装包。',
  AB1_RESULT_PATH: '结果文件不可写，请使用新的本地文件名。',
};
const labels: Record<string, string> = { healthy: '健康', checking: '检查中', failed: '异常' };

export function Ab1Page() {
  const [view, setView] = useState<Ab1View>();
  const [status, setStatus] = useState<Ab1Status>();
  const [stage, setStage] = useState('start');
  const [problem, setProblem] = useState('');
  const busy = useRef(false);
  const report = view?.report;
  const ready = report?.state === 'preview';
  const submitted = report?.state === 'submitted';
  const unknown = report?.state === 'unknown';
  const error = problem || report?.result_error || report?.error || status?.blocked_by;

  async function run(action: Ab1Action) {
    if (busy.current) return;
    busy.current = true;
    setStage(action);
    setProblem('');
    try {
      const next = await invokeCommand('imager_ab1', { action });
      setView(next);
      setStatus(next.report?.status);
    } catch {
      setProblem('AB1_IPC');
    } finally {
      busy.current = false;
      setStage('');
    }
  }
  useEffect(() => {
    let alive = true;
    let release: (() => void) | undefined;
    void subscribeEvent('imager-ab1-progress', (event) => {
      if (!alive || !busy.current) return;
      setStage(event.stage);
      if (event.status) setStatus({ ...event.status, data_ready: event.status.dataReady });
    })
      .then((off) => {
        if (alive) release = off;
        else off();
      })
      .catch(() => undefined);
    // One request even when React StrictMode replays the mount effect.
    const timer = window.setTimeout(() => void run('start'), 0);
    return () => {
      alive = false;
      window.clearTimeout(timer);
      release?.();
    };
  }, []);
  const disabled = !!stage || view?.submitted || view?.automatic;
  const message = stage
    ? stages[stage] || '请选择文件'
    : unknown
      ? '提交结果未知。请刷新状态并核对板端日志，切勿重复提交。'
      : error
        ? (errors[error] || '操作未完成，请核对配对、授权和升级包。') + '  ' + error
        : submitted
          ? '已交接给板端。待设备重新启动后，刷新并核对已确认槽位。'
          : ready
            ? '两端验签通过。仅更新槽 ' + report.target + '（' + report.root + '），试启动一次。'
            : !view?.paired
              ? '先选择本机配对记录，读取开发板的当前槽位。'
              : status
                ? '已核实 A1 AB1 分区布局。升级仅写入备用槽及试启动标志。'
                : '选择升级包并预览，或刷新设备状态。';

  return (
    <section className="station-panel ab1-page" aria-label="A/B 系统升级">
      <header className="ab1-heading">
        <div>
          <h1>A/B 系统升级</h1>
          <p>DshanPi A1 · RK3576 · eMMC{status && ' · ' + status.serial}</p>
        </div>
        <button disabled={!!stage || !view?.paired} onClick={() => void run('status')}>
          <LynxIcon name="refresh" size={16} />
          刷新状态
        </button>
      </header>
      <div className="ab1-slots">
        {(['A', 'B'] as const).map((id) => {
          const current = status?.current === id;
          const pending = status?.pending === id;
          return (
            <article key={id} className={current ? 'active' : ''}>
              <b>{id}</b>
              <div>
                <h2>
                  {current
                    ? '当前系统'
                    : pending
                      ? '待试启动'
                      : status
                        ? '备用系统'
                        : '系统槽 ' + id}
                </h2>
                <p>
                  {id === 'A' ? 'p2' : 'p4'} · 992 MiB
                  {status?.confirmed === id ? ' · 已确认' : current ? ' · 未确认' : ''}
                </p>
              </div>
            </article>
          );
        })}
        <article>
          <b>
            <LynxIcon name="shield" size={24} />
          </b>
          <div>
            <h2>保留用户数据</h2>
            <p>p3 · {status ? (status.data_ready ? '数据卷就绪' : '未就绪') : '等待检查'}</p>
          </div>
        </article>
      </div>
      <div className="ab1-form">
        <div>
          <strong>设备配对</strong>
          <span>
            {status
              ? '系统' +
                (labels[status.health] || status.health) +
                ' · 已确认槽 ' +
                status.confirmed
              : view?.paired
                ? '已选择配对记录'
                : '选择此开发板的配对记录'}
          </span>
          <button disabled={disabled} onClick={() => void run('pair')}>
            {view?.paired ? '更换配对' : '选择配对'}
          </button>
        </div>
        <div>
          <strong>升级包</strong>
          <span>
            {view?.package || '仅支持已签名的 .a1up 文件'}
            {report?.expected && (
              <small title={report.expected.sha256}>
                {report.expected.version} · SHA-256 {report.expected.sha256.slice(0, 16)}…
              </small>
            )}
          </span>
          <button disabled={disabled} onClick={() => void run('package')}>
            <LynxIcon name="folder" size={16} />
            选择文件
          </button>
        </div>
        <div>
          <strong>一次授权</strong>
          <span>
            {view?.submitted
              ? '本次提交已结束'
              : view?.hasGrant
                ? '已选择，提交前复核'
                : '仅升级时需要，绑定本次设备、槽位和固件'}
          </span>
          <button
            disabled={disabled || !view?.paired || !view?.package}
            onClick={() => void run('grant')}
          >
            {view?.hasGrant ? '更换授权' : '选择授权'}
          </button>
        </div>
      </div>
      <div
        role="status"
        aria-live="polite"
        className={'ab1-note' + (error && !stage ? ' issue' : '')}
      >
        <LynxIcon name={ready || submitted ? 'check-circle' : 'shield'} size={20} />
        <span>{message}</span>
      </div>
      <footer>
        <span>保留共用引导区 p1 和原系统槽</span>
        <button
          disabled={disabled || !view?.paired || !view?.package}
          onClick={() => void run('preview')}
        >
          验签预览
        </button>
        <button
          className="primary"
          disabled={disabled || !ready || !view?.hasGrant}
          onClick={() => void run('apply')}
        >
          {ready ? '升级到 ' + report.target + ' 槽' : '开始升级'}
        </button>
      </footer>
    </section>
  );
}

export function Ab1TaskWindow() {
  const win = useCustomWindow();
  const { currentColors } = useTheme();
  return (
    <div
      className="imager-themed linear-themed imager-studio"
      data-astryx-theme="matcha"
      data-theme="light"
      style={workspacePalette(currentColors)}
    >
      <div className="imager-app-shell v2-basic-shell linear-shell studio-shell">
        <header className="studio-header" data-tauri-drag-region="">
          <ImagerBrand dragRegion />
          <div className="studio-title-drag" data-tauri-drag-region="" />
          {win && <WindowControls appWindow={win} onError={() => undefined} />}
        </header>
        <main className="imager-app-main studio-main ab1-task">
          <Ab1Page />
        </main>
      </div>
    </div>
  );
}
