/*!
 * Motion Prompt #1-071 · Velocity-lean list · MIT License (c) 2026 Seokwoooo
 * https://lucianlabs.dev/uxui-prompt/ · https://motion.sadjjk.cn/?lang=zh-Hans#1-071
 * Full notice is distributed in public/licenses/velocity-lean-list.txt.
 */
const frameMs = 1000 / 60;
const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));

export function attachVelocityLean(viewport: HTMLDivElement, list: HTMLUListElement) {
  const reduced = window.matchMedia('(prefers-reduced-motion: reduce)');
  let previousTop = viewport.scrollTop;
  let simulatedAt = 0;
  let frame = 0;
  let speed = 0;
  let angle = 0;
  let springSpeed = 0;

  const reset = () => {
    cancelAnimationFrame(frame);
    frame = 0;
    speed = angle = springSpeed = 0;
    previousTop = viewport.scrollTop;
    list.style.removeProperty('transform');
    list.style.removeProperty('transform-origin');
  };

  const tick = (now: number) => {
    const steps = Math.floor((now - simulatedAt) / frameMs);
    if (steps > 0) {
      // Integrate at the reference's 60 Hz even on high-refresh displays.
      const top = viewport.scrollTop;
      const sample = (top - previousTop) / (steps * frameMs);
      previousTop = top;
      simulatedAt += steps * frameMs;
      for (let i = 0; i < Math.min(steps, 30); i++) {
        speed = speed * 0.6 + sample * 0.4;
        const target = clamp(-speed * 3.2, -10, 10);
        springSpeed = (springSpeed + (target - angle) * 0.2) * 0.72;
        angle += springSpeed;
      }
      if (Math.abs(speed) < 0.01 && Math.abs(angle) < 0.02 && Math.abs(springSpeed) < 0.01) {
        reset();
        return;
      }
      const lean = clamp(angle, -10, 10);
      const stretch = 1 + Math.min(0.06, Math.abs(lean) * 0.006);
      list.style.transformOrigin = `50% ${top + viewport.clientHeight / 2}px`;
      list.style.transform = `skewY(${lean}deg) scaleY(${stretch})`;
    }
    frame = requestAnimationFrame(tick);
  };

  function onScroll() {
    if (reduced.matches || document.hidden || frame) return;
    simulatedAt = performance.now() - frameMs;
    frame = requestAnimationFrame(tick);
  }
  viewport.addEventListener('scroll', onScroll, { passive: true });
  reduced.addEventListener('change', reset);
  document.addEventListener('visibilitychange', reset);
  return () => {
    viewport.removeEventListener('scroll', onScroll);
    reduced.removeEventListener('change', reset);
    document.removeEventListener('visibilitychange', reset);
    reset();
  };
}
