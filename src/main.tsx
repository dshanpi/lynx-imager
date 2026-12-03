import React, { useState, useEffect, useCallback, useRef } from 'react';
import ReactDOM from 'react-dom/client';
import { motion, useReducedMotion } from 'framer-motion';
import { LynxIcon } from './CoreUI/LynxIcon/LynxIcon';
import { Popup } from './CoreUI';
import { StationPanel } from './Components/Imager/StationPanel';
import { HardwareCloseDialog } from './Components/Imager/HardwareCloseDialog';
import { TaskRecords } from './Components/Imager/TaskRecords';
import { StudioHeader } from './Components/Imager/StudioHeader';
import { useCustomWindow, WindowControls } from './Components/Imager/WindowControls';
import { FlashHome } from './Components/Imager/FlashHome';
import { OnlinePorts } from './Components/Imager/OnlinePorts';
import { FirstLaunchIntro } from './Components/Imager/FirstLaunchIntro';
import {
  clearImagerHistory,
  clearScheduledBootEvidence,
  platformId,
  mergeSingleTargets,
  readSingleTargets,
  readSavedPlatforms,
  writeSingleTargets,
  writeSavedPlatforms,
  type FlashPlatform,
} from './Components/Imager/imagerHistory';
import { jobLabel, jobPercent, useStationActivity } from './Components/Imager/useStationActivity';
import { ImagerPage } from './Components/Imager/ImagerPage';
import { useAppVersion } from './Hooks/useAppVersion';
import { Settings, loadSettings, saveSettings, type AppSettings } from './Settings';
import { authService, AuthUserInfo } from './Services';
import { efexService } from './Services';
import { ThemeProvider, useTheme, ThemeMode } from './Themes';
import './i18n';
import './Themes/tokens.css';
import './Themes/themes.css';
import './Themes/AIWorkspace.css';
import './Themes/EmbeddedWorkbenchTypography.css';
import './Themes/GlobalUI.css';
import './Themes/FlatUI.css';
import './Themes/LynxLightPages.css';
import i18n from './i18n';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { BaseDirectory, exists, remove } from '@tauri-apps/plugin-fs';
import { scheduleAutomaticUpdateCheck } from './Services/AutoUpdater';
import { installDiagnosticReporter } from './Services/DiagnosticReporter';
import { invokeCommand } from './Platform/IPC';
import type { RecentSingleTarget } from './Platform/IPC/contracts/Station';
import { formatErrorMessage } from './Utils';
import './Components/Imager/ImagerShell.css';
import './Components/Imager/FlashLight.css';
import './Components/Imager/LinearWorkspace.css';
import '@astryxdesign/theme-matcha/theme.css';
import '@astryxdesign/theme-matcha/fonts.css';
import './Components/Imager/ImagerStudio.css';
import './Components/Imager/LynxAppearance.css';
import './Components/Imager/ImagerMotion.css';

type Workspace = 'home' | 'single' | 'batch' | 'history' | 'ports' | 'ai';
const workspaceNames = {
  home: '工作台概览',
  single: '单台烧录',
  batch: '批量烧录',
  history: '烧录记录',
  ports: '端口管理',
  ai: 'MCP 接口',
};
const navigation = [
  {
    label: '烧录系统',
    pages: [
      ['home', 'workbench'],
      ['single', 'task'],
      ['batch', 'list'],
      ['history', 'history'],
    ],
  },
  {
    label: '连接',
    pages: [
      ['ports', 'plug'],
      ['ai', 'agent'],
    ],
  },
] as const;

/**
 * Shows the application window.
 *
 * Called after initialization to display the main window,
 * avoiding the white flash during React hydration.
 */
async function showAppWindow() {
  const appWindow = getCurrentWindow();
  appWindow.show();
}

/**
 * Main application content component.
 *
 * Renders the complete application UI including:
 * - Sidebar navigation with tool selection
 * - Multiple tool page panels (firmware flash, sector flash, etc.)
 * - Settings modal overlay
 *
 * Manages state for:
 * - Active tool selection
 * - Sidebar collapse state
 * - Working/flashing state (preserved across workspace navigation)
 * - Settings visibility
 */
const AppContent: React.FC = () => {
  const appWindow = useCustomWindow();
  const { setThemeMode, isDark, currentColors } = useTheme();
  const reducedMotion = useReducedMotion();
  const version = useAppVersion();
  const [page, setPage] = useState<Workspace>('home');
  const [quick, setQuick] = useState(false);
  const [platforms, setPlatforms] = useState(readSavedPlatforms);
  const [singleTargets, setSingleTargets] = useState(readSingleTargets);
  const onSingleFlash = useCallback((target: RecentSingleTarget) => {
    setSingleTargets((current) => mergeSingleTargets([target, ...current]));
  }, []);
  const [addingPlatform, setAddingPlatform] = useState(false);
  const [wizardBusy, setWizardBusy] = useState(false);
  const [launch, setLaunch] = useState<{ platform: FlashPlatform | null; id: number }>({
    platform: null,
    id: 0,
  });
  useEffect(() => writeSavedPlatforms(platforms), [platforms]);
  useEffect(() => writeSingleTargets(singleTargets), [singleTargets]);
  const [historyActor, setHistoryActor] = useState('');
  const [mcpPort, setMcpPort] = useState<string>();
  const activity = useStationActivity();
  const live = activity.data?.jobs.filter((j) => j.finished === null) ?? [];
  const current = live[0];
  const percent = current ? jobPercent(current) : null;
  const activeLabel = current
    ? [
        'MCP',
        current.port,
        jobLabel(current) + (percent !== null ? ' ' + percent + '%' : ''),
        live.length > 1 ? '共 ' + live.length + ' 项' : '',
      ]
        .filter(Boolean)
        .join(' · ')
    : '';
  function navigate(next: Workspace) {
    if (addingPlatform && next !== 'single') {
      setAddingPlatform(false);
      setLaunch(({ id }) => ({ platform: null, id: id + 1 }));
    }
    setPage(next);
    if (next === 'single') setQuick(false);
    if (next === 'history') setHistoryActor('');
  }
  function savePlatform(platform: FlashPlatform) {
    const id = platformId(platform);
    const exists = platforms.items.some((item) => platformId(item) === id);
    if (!exists && platforms.items.length >= platforms.capacity) return false;
    if (!exists) {
      setPlatforms((current) => {
        if (
          current.items.length >= current.capacity ||
          current.items.some((item) => platformId(item) === id)
        ) {
          return current;
        }
        return { ...current, items: [platform, ...current.items] };
      });
    }
    if (addingPlatform) navigate('home');
    return true;
  }
  function changePlatformCapacity(capacity: number) {
    setPlatforms((current) => {
      if (
        capacity === current.capacity ||
        !Number.isSafeInteger(capacity) ||
        capacity < Math.max(1, current.items.length)
      ) {
        return current;
      }
      return { ...current, capacity };
    });
  }
  function openFilteredHistory(actor: 'agent' | 'factory') {
    navigate('history');
    setHistoryActor(actor);
  }
  function openMcp() {
    navigate('ai');
    if (current)
      requestAnimationFrame(() => {
        document.getElementById('mcp-activity-title')?.scrollIntoView({ block: 'start' });
      });
  }
  const [recordsOpen, setRecordsOpen] = useState(false);
  const openRecords = useCallback(() => setRecordsOpen(true), []);
  const settingsTrigger = useRef<HTMLElement | null>(null);
  const workspaceStyle = {
    '--color-background': currentColors.base,
    '--color-surface': currentColors.mantle,
    '--color-sidebar': currentColors.mantle,
    '--color-subtle': currentColors.crust,
    '--color-text': currentColors.text,
    '--color-muted': currentColors.subtext0,
    '--color-brand': currentColors.accentInk ?? currentColors.accent,
    '--color-primary': currentColors.accent,
    '--color-on-primary': currentColors.accentText,
    '--color-selected': currentColors.interactiveActive,
    '--color-selection-line': currentColors.accent,
    '--color-focus': currentColors.accentInk ?? currentColors.accent,
    '--color-border': currentColors.border,
    '--color-divider': currentColors.surface1,
    '--color-control-border': currentColors.overlay1,
    '--color-connected': currentColors.success,
    '--color-error': currentColors.error,
    '--color-warning': currentColors.warning,
    '--flash-progress': currentColors.flashProgress ?? currentColors.accent,
    '--flash-progress-text': currentColors.flashProgressText ?? currentColors.accent,
    '--color-chart-cpu': currentColors.accent,
    '--color-chart-memory': currentColors.subtext0,
  } as React.CSSProperties;
  const [settingsVisible, setSettingsVisible] = useState(false);
  const [stationRevision, setStationRevision] = useState(0);
  const [historyClearedAt, setHistoryClearedAt] = useState(0);
  useEffect(() => {
    if (wizardBusy) return;
    let active = true;
    let checking = false;
    async function checkSchedule() {
      if (checking) return;
      checking = true;
      try {
        const clearedAt = await invokeCommand('station_run_due_history_cleanup', {});
        if (active && clearedAt && clearedAt > historyClearedAt) {
          clearScheduledBootEvidence(clearedAt);
          setSingleTargets((targets) => targets.filter((target) => target.finishedAt > clearedAt));
          setHistoryClearedAt(clearedAt);
        }
      } catch (error) {
        console.warn('Could not check scheduled flash history cleanup', error);
      } finally {
        checking = false;
      }
    }
    void checkSchedule();
    const timer = window.setInterval(checkSchedule, 60_000);
    window.addEventListener('focus', checkSchedule);
    return () => {
      active = false;
      window.clearInterval(timer);
      window.removeEventListener('focus', checkSchedule);
    };
  }, [wizardBusy, historyClearedAt]);
  const [hardwareBlockMessage, setHardwareBlockMessage] = useState('');
  // 当前登录用户（null 表示未登录）。登录结果经 auth-login-result 事件回传。
  const [authUser, setAuthUser] = useState<AuthUserInfo | null>(null);
  const clearExpiredAuthentication = useCallback(() => {
    setAuthUser(null);
  }, []);

  // Load saved settings on mount
  useEffect(() => {
    loadSettings().then(async (loadedSettings) => {
      if (loadedSettings.language) {
        i18n.changeLanguage(loadedSettings.language);
      }
      if (loadedSettings.themeMode) {
        setThemeMode(loadedSettings.themeMode);
      }
      try {
        await efexService.setUsbBackend(loadedSettings.usbBackend);
      } catch (e) {
        console.error('Failed to set USB backend:', e);
      }
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Hide loading screen after React hydrates
  useEffect(() => {
    const loadingScreen = document.getElementById('loading-screen');
    if (loadingScreen) {
      loadingScreen.classList.add('hidden');
      setTimeout(() => {
        loadingScreen.remove();
      }, 500);
    }
  }, []);

  // Show window after initialization
  useEffect(() => {
    showAppWindow();
  }, []);

  // Check the signed public GitHub release feed shortly after startup.
  useEffect(() => scheduleAutomaticUpdateCheck(), []);

  // Capture only global software failures. Rust enforces the reporting opt-in,
  // fixed schema, redaction, queue bounds and authenticated upload boundary.
  useEffect(() => installDiagnosticReporter(), []);

  // 订阅登录结果事件，并查询已有登录态（重启后从后端会话恢复）。
  useEffect(() => {
    let unreg: (() => void) | undefined;
    authService
      .onLoginResult((success, user, error) => {
        if (success && user) {
          setAuthUser(user);
          void invokeCommand('diagnostics_set_enabled', { enabled: true })
            .then(() => invokeCommand('diagnostics_sync_now'))
            .catch((diagnosticError) => {
              // 登录本身已经成功；诊断失败保持本地队列并由状态页呈现，不影响登录结果。
              console.warn('登录后自动开启诊断上报失败:', diagnosticError);
            });
        } else if (error) {
          clearExpiredAuthentication();
          console.error('登录失败:', error);
          alert(error);
        }
      })
      .then((fn) => {
        unreg = fn;
      });
    // 恢复已有会话
    authService
      .getUser()
      .then((user) => {
        if (user) setAuthUser(user);
        else clearExpiredAuthentication();
      })
      .catch(() => {
        clearExpiredAuthentication();
        alert('登录已过期，请重新登录');
      });
    return () => {
      unreg?.();
    };
  }, [clearExpiredAuthentication]);

  // 已登录期间持续复核后端 Bearer 会话；一旦刷新或 userinfo 校验失败，立即撤销 UI 登录投影。
  useEffect(() => {
    if (!authUser) return;
    let active = true;
    const interval = window.setInterval(() => {
      void authService
        .getUser()
        .then((user) => {
          if (active && !user) {
            clearExpiredAuthentication();
          }
        })
        .catch(() => {
          if (!active) return;
          active = false;
          window.clearInterval(interval);
          clearExpiredAuthentication();
          alert('登录已过期，请重新登录');
        });
    }, 30_000);
    return () => {
      active = false;
      window.clearInterval(interval);
    };
  }, [authUser, clearExpiredAuthentication]);

  const handleSettingsClick = useCallback(() => {
    settingsTrigger.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setSettingsVisible(true);
  }, []);
  const closeSettings = useCallback(() => {
    setSettingsVisible(false);
    requestAnimationFrame(() => settingsTrigger.current?.focus());
  }, []);
  function openWizard() {
    setQuick(false);
    setPage('single');
  }
  const wizardVisible = page === 'single' && !quick;
  const windowControls = appWindow && (
    <WindowControls
      appWindow={appWindow}
      onError={(error) => setHardwareBlockMessage('窗口操作失败。' + formatErrorMessage(error))}
    />
  );
  function goToWorkspace(key: Workspace) {
    if (key === 'ai') openMcp();
    else navigate(key);
  }
  function renderHeader(settings?: { onClose: () => void; saving: boolean }) {
    return (
      <StudioHeader
        windowControls={windowControls}
        settingsOpen={!!settings}
        disabled={settings?.saving}
        onSettings={settings?.onClose ?? handleSettingsClick}
      />
    );
  }
  const mcpStatus = activity.error
    ? 'MCP 状态未知'
    : current
      ? activeLabel
      : activity.data?.endpoint
        ? 'MCP 监听中'
        : 'MCP 接口';
  return (
    <div
      className="imager-themed linear-themed imager-studio"
      data-astryx-theme="matcha"
      data-theme={isDark ? 'dark' : 'light'}
      style={workspaceStyle}
    >
      <div
        className="imager-app-shell v2-basic-shell linear-shell studio-shell"
        inert={settingsVisible || undefined}
        aria-hidden={settingsVisible || undefined}
      >
        {renderHeader()}
        <main className="imager-app-main studio-main">
          <div className="station-spread">
            <aside className="studio-rail">
              <nav className="workspace-nav" aria-label="工作台导航">
                {navigation.map((group) => (
                  <div className="workspace-group" key={group.label}>
                    <h2>{group.label}</h2>
                    {group.pages.map(([key, icon]) => (
                      <button
                        key={key}
                        aria-current={key === page ? 'page' : undefined}
                        onClick={() => goToWorkspace(key)}
                        title={key === 'ai' ? mcpStatus : workspaceNames[key]}
                      >
                        {key === page && (
                          // Motion Prompt #1-022 · MIT License (c) 2026 Shohei Ohtaki · https://showheyohtaki.github.io/motion-prompt/#060
                          <motion.span
                            className="workspace-selection"
                            aria-hidden="true"
                            layoutId={reducedMotion ? undefined : 'workbench-page-selection'}
                            transition={{ layout: { duration: 0.25, ease: [0.65, 0, 0.35, 1] } }}
                          />
                        )}
                        <span className="workspace-icon" aria-hidden="true">
                          <LynxIcon name={icon} size={24} filled={key === page} />
                        </span>
                        <span className="workspace-label">{workspaceNames[key]}</span>
                        {key === 'ai' && live.length > 0 && (
                          <b className="nav-count">{live.length}</b>
                        )}
                      </button>
                    ))}
                  </div>
                ))}
              </nav>
              <footer className="studio-rail-footer">
                <OnlinePorts key={stationRevision} />
                <small className="studio-version">LYNX Imager · v{version}</small>
              </footer>
            </aside>
            {/* Keep the wizard mounted so workspace navigation preserves its current step and task. */}
            <div className="imager-screen" hidden={!wizardVisible}>
              <ImagerPage
                key={launch.id}
                initialPlatform={launch.platform}
                onSwitchPlatform={() => setLaunch(({ id }) => ({ platform: null, id: id + 1 }))}
                platformOnly={addingPlatform}
                onSavePlatform={savePlatform}
                onCancelPlatform={() => navigate('home')}
                onBusyChange={setWizardBusy}
                onSingleFlash={onSingleFlash}
                active={wizardVisible}
                onOpenQuick={() => setQuick(true)}
                onOpenPorts={() => setPage('ports')}
                onOpenRecords={openRecords}
              />
            </div>
            {page === 'home' && (
              <FlashHome
                platforms={platforms}
                wizardBusy={wizardBusy}
                onOpenPlatform={(platform) => {
                  if (wizardBusy) return;
                  setLaunch(({ id }) => ({ platform, id: id + 1 }));
                  openWizard();
                }}
                onAddPlatform={() => {
                  if (wizardBusy || platforms.items.length >= platforms.capacity) return;
                  setLaunch(({ id }) => ({ platform: null, id: id + 1 }));
                  setAddingPlatform(true);
                  openWizard();
                }}
                onRemovePlatforms={(ids) => {
                  const removed = new Set(ids);
                  setPlatforms((current) => ({
                    ...current,
                    items: current.items.filter((item) => !removed.has(platformId(item))),
                  }));
                }}
                onChangePlatformCapacity={changePlatformCapacity}
                onManual={openWizard}
                onOpenMcp={openMcp}
                onQuick={() => {
                  setPage('single');
                  setQuick(true);
                }}
              />
            )}
            {page !== 'home' && !wizardVisible && (
              <StationPanel
                key={page + stationRevision}
                mode={page === 'single' ? 'quick' : page}
                onOpenPorts={() => setPage('ports')}
                onOpenWizard={openWizard}
                onOpenRecords={openRecords}
                onOpenHistory={() => {
                  if (page === 'batch' || page === 'ai')
                    openFilteredHistory(page === 'batch' ? 'factory' : 'agent');
                  else navigate('history');
                }}
                initialActor={historyActor}
                activity={activity}
                mcpPort={mcpPort}
                onMcpPortChange={setMcpPort}
              />
            )}
          </div>
        </main>
      </div>
      {activity.notice && (page !== 'ai' || settingsVisible) && (
        <div className="mcp-notice" role="status">
          <LynxIcon name="agent" size={20} />
          <span>{activity.notice}</span>
        </div>
      )}
      {recordsOpen && <TaskRecords key={historyClearedAt} onClose={() => setRecordsOpen(false)} />}
      {settingsVisible && (
        <Settings
          visible
          renderHeader={renderHeader}
          authenticated={Boolean(authUser)}
          onAuthExpired={clearExpiredAuthentication}
          onClose={closeSettings}
          hardwareBusy={wizardBusy || live.length > 0}
          onMaintenance={(action) => {
            if (action === 'history' || action === 'all') {
              clearImagerHistory(action === 'all');
              setSingleTargets([]);
              if (action === 'all') setPlatforms(readSavedPlatforms());
              setAddingPlatform(false);
              setLaunch(({ id }) => ({ platform: null, id: id + 1 }));
              setRecordsOpen(false);
            }
            if (action === 'defaults') setMcpPort(undefined);
            setStationRevision((revision) => revision + 1);
            activity.refresh();
          }}
          onSettingsChange={() => undefined}
        />
      )}
      <HardwareCloseDialog />
      <Popup
        visible={Boolean(hardwareBlockMessage)}
        type="warning"
        title="工作台提示"
        message={hardwareBlockMessage}
        onClose={() => setHardwareBlockMessage('')}
      />
    </div>
  );
};

/**
 * Initial settings for ThemeProvider.
 *
 * Used to delay rendering until settings are loaded,
 * ensuring correct initial theme state.
 */
interface InitialSettings {
  /** Theme mode preference */
  themeMode: ThemeMode;
  /** Dark theme identifier */
  themeIdDark: string;
  /** Light theme identifier */
  themeIdLight: string;
  firstLaunch?: { settings: AppSettings; pendingInstall: boolean };
}

const firstUseMarker = 'first-use.pending';
const markerOptions = { baseDir: BaseDirectory.AppConfig };
const FALLBACK_INITIAL_SETTINGS: InitialSettings = {
  themeMode: 'light',
  themeIdDark: 'lynx-dark',
  themeIdLight: 'lynx-light',
};

/**
 * Root App component with settings loading.
 *
 * Loads settings before rendering the full workspace. A visible startup shell
 * and a bounded fallback prevent a filesystem/plugin stall from becoming an
 * indefinite blank window.
 */
const App: React.FC = () => {
  const [initialSettings, setInitialSettings] = useState<InitialSettings | null>(null);
  const [startupDelayed, setStartupDelayed] = useState(false);
  const settingsRequest = useRef<Promise<[AppSettings, boolean]> | null>(null);

  useEffect(() => {
    let active = true;
    const fallbackTimer = window.setTimeout(() => {
      if (active) setStartupDelayed(true);
    }, 5000);

    void showAppWindow().catch((error) =>
      console.error('Failed to show application window:', error)
    );
    settingsRequest.current ??= Promise.all([
      loadSettings(),
      exists(firstUseMarker, markerOptions).catch((error) => {
        console.error('Failed to check installation welcome marker:', error);
        return false;
      }),
    ]);
    void settingsRequest.current
      .then(([settings, pendingInstall]) => {
        if (!active) return;
        setInitialSettings((current) =>
          current ?? {
            themeMode: settings.themeMode || FALLBACK_INITIAL_SETTINGS.themeMode,
            themeIdDark: settings.themeIdDark || FALLBACK_INITIAL_SETTINGS.themeIdDark,
            themeIdLight: settings.themeIdLight || FALLBACK_INITIAL_SETTINGS.themeIdLight,
            firstLaunch: pendingInstall || !settings.firstLaunchComplete
              ? { settings, pendingInstall }
              : undefined,
          }
        );
      })
      .catch((error) => {
        console.error('Failed to initialize application settings:', error);
        if (active) setInitialSettings(FALLBACK_INITIAL_SETTINGS);
      })
      .finally(() => window.clearTimeout(fallbackTimer));

    return () => {
      active = false;
      window.clearTimeout(fallbackTimer);
    };
  }, []);

  if (initialSettings === null) {
    return (
      <div className="app-startup-shell" role="status" aria-live="polite">
        <div className="app-startup-mark">LYNX</div>
        <div className="app-startup-spinner" aria-hidden="true" />
        <p>正在加载工作台…</p>
        {startupDelayed && (
          <button type="button" onClick={() => setInitialSettings(FALLBACK_INITIAL_SETTINGS)}>
            直接进入工作台
          </button>
        )}
      </div>
    );
  }

  const { firstLaunch } = initialSettings;
  async function finishFirstLaunch() {
    if (!firstLaunch) return;
    const { settings, pendingInstall } = firstLaunch;
    if (!settings.firstLaunchComplete) {
      await saveSettings({ ...settings, firstLaunchComplete: true });
    }
    if (pendingInstall) await remove(firstUseMarker, markerOptions);
    setInitialSettings((current) => (current ? { ...current, firstLaunch: undefined } : current));
  }

  return (
    <ThemeProvider
      key={`${initialSettings.themeMode}-${initialSettings.themeIdDark}-${initialSettings.themeIdLight}`}
      initialMode={initialSettings.themeMode}
      initialThemeIdDark={initialSettings.themeIdDark}
      initialThemeIdLight={initialSettings.themeIdLight}
    >
      {firstLaunch ? (
        <FirstLaunchIntro onContinue={finishFirstLaunch} />
      ) : (
        <AppContent />
      )}
    </ThemeProvider>
  );
};

/**
 * Application entry point.
 *
 * Renders the App component into the root element with
 * React.StrictMode for development checks.
 */
ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
