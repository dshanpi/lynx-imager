import { useEffect, useRef, useState } from 'react';
import { useReducedMotion } from 'framer-motion';
import { LynxIcon } from '../../CoreUI/LynxIcon/LynxIcon';
import { formatErrorMessage } from '../../Utils';
import { FirstLaunchAscii } from './FirstLaunchAscii';
import { useCustomWindow, WindowControls } from './WindowControls';
import './FirstLaunchIntro.css';

export function FirstLaunchIntro({ onContinue }: { onContinue: () => Promise<void> }) {
  const reducedMotion = useReducedMotion() === true;
  const startButton = useRef<HTMLButtonElement>(null);
  const artwork = useRef<HTMLDivElement>(null);
  const appWindow = useCustomWindow();
  const [windowError, setWindowError] = useState('');
  const [starting, setStarting] = useState(false);

  async function start() {
    setStarting(true);
    try {
      await onContinue();
    } catch (error) {
      console.error('Failed to complete first use:', error);
      setWindowError('未能保存首次使用状态，请重试。');
      setStarting(false);
    }
  }

  // Motion Prompt #1-107 · MIT License (c) 2026 Hannah · https://kittenjam-motion-library.vercel.app/
  useEffect(() => {
    const button = startButton.current;
    if (!button || reducedMotion) return;
    const start = performance.now();
    let boostAt: number | null = null;
    let wasActive = false;
    let frame = 0;
    function rotate(now: number) {
      if (!button) return;
      const time = (now - start) / 1000;
      const active = button.matches(':hover, :focus-visible');
      if (active && !wasActive && boostAt === null) boostAt = time + 0.1;
      wasActive = active;
      let extraTurns = 0;
      if (boostAt !== null) {
        const progress = Math.max(0, (time - boostAt) / 3.1);
        if (progress >= 1) boostAt = null;
        else extraTurns = progress < 0.5 ? 4 * progress ** 2 : 2 - (-2 * progress + 2) ** 2;
      }
      button.style.setProperty('--intro-angle', ((time / 4.8 + extraTurns) % 1) + 'turn');
      frame = requestAnimationFrame(rotate);
    }
    frame = requestAnimationFrame(rotate);
    return () => {
      cancelAnimationFrame(frame);
      button.style.removeProperty('--intro-angle');
    };
  }, [reducedMotion]);

  return (
    <div className="first-launch">
      <FirstLaunchAscii reducedMotion={reducedMotion} artwork={artwork} />
      <header className="studio-header first-launch-header" data-tauri-drag-region="">
        <div className="studio-title-drag" data-tauri-drag-region="" />
        {appWindow && (
          <WindowControls
            appWindow={appWindow}
            onError={(error) => setWindowError(formatErrorMessage(error))}
          />
        )}
      </header>
      <main className="first-launch-main" aria-labelledby="first-launch-title">
        <div className="first-launch-content">
          <h1 id="first-launch-title">
            LYNX <span>Imager</span>
          </h1>
          <div ref={artwork} className="first-launch-art-space" aria-hidden="true" />
          <p>通过 USB 将系统镜像下载到开发板，或写入 TF / SD 卡。</p>
          <button
            type="button"
            className="first-launch-start"
            data-testid="first-launch-start"
            ref={startButton}
            disabled={starting}
            onClick={() => void start()}
          >
            开始使用 <LynxIcon name="chevron-right" size={16} />
          </button>
          {windowError && (
            <p className="first-launch-error" role="alert">
              {windowError}
            </p>
          )}
        </div>
      </main>
    </div>
  );
}
