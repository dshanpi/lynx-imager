import { useEffect, useRef, type MouseEvent, type PointerEvent } from 'react';
import {
  drawTileWall,
  pointerPresence,
  tileAt,
  wallCycle,
  wallRows,
  type WallItem,
  type WallPointer,
} from './tiltedTileMotion';

function pointerPoint(event: MouseEvent<HTMLCanvasElement>) {
  const bounds = event.currentTarget.getBoundingClientRect();
  return { x: event.clientX - bounds.left, y: event.clientY - bounds.top };
}

export function ChipPlatformWall({
  items,
  onPick,
  isDark,
  paused,
}: {
  items: WallItem[];
  onPick: (item: WallItem) => void;
  isDark: boolean;
  paused: boolean;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const pointer = useRef<WallPointer | null>(null);
  const elapsedMs = useRef(0);
  const resumeDemoAt = useRef(0);
  const hit = useRef<(point: { x: number; y: number }) => WallItem | undefined>(() => undefined);
  const pressed = useRef<{ item: WallItem; x: number; y: number } | null>(null);

  useEffect(() => {
    const element = canvasRef.current;
    const renderer = element?.getContext('2d');
    if (!element || !renderer) return;
    const canvas = element;
    const context = renderer;
    const rows = wallRows(items);

    const scene = { width: 0, height: 0 };
    let previous: number | null = null;
    let frameId = 0;
    function drawFrame() {
      const now = elapsedMs.current;
      if (pointer.current && !pointer.current.active && now >= resumeDemoAt.current) {
        pointer.current = null;
      }
      const cursor = pointer.current;
      const tiles = drawTileWall(
        context,
        scene,
        rows,
        now / 1000,
        cursor && { x: cursor.x, y: cursor.y, presence: pointerPresence(cursor, now) },
        isDark
      );
      hit.current = (point) => tileAt(point, scene, tiles);
      canvas.style.cursor = cursor?.active && hit.current(cursor) ? 'pointer' : '';
    }
    function resize() {
      const bounds = canvas.getBoundingClientRect();
      scene.width = bounds.width;
      scene.height = bounds.height;
      const density = Math.min(window.devicePixelRatio || 1, 2);
      canvas.width = Math.round(scene.width * density);
      canvas.height = Math.round(scene.height * density);
      context.setTransform(density, 0, 0, density, 0, 0);
      drawFrame();
    }
    function animate(now: number) {
      if (previous !== null) elapsedMs.current += now - previous;
      previous = now;
      drawFrame();
      frameId = requestAnimationFrame(animate);
    }
    const resizeObserver = new ResizeObserver(resize);
    const visibilityObserver = new IntersectionObserver(([entry]) => {
      cancelAnimationFrame(frameId);
      previous = null;
      if (entry.isIntersecting && !paused) frameId = requestAnimationFrame(animate);
    });
    resize();
    resizeObserver.observe(canvas);
    visibilityObserver.observe(canvas);
    return () => {
      resizeObserver.disconnect();
      visibilityObserver.disconnect();
      cancelAnimationFrame(frameId);
    };
  }, [items, isDark, paused]);

  function move(event: PointerEvent<HTMLCanvasElement>) {
    if (event.pointerType === 'touch') return;
    const position = pointerPoint(event);
    if (paused) {
      event.currentTarget.style.cursor = hit.current(position) ? 'pointer' : '';
      return;
    }
    const last = pointer.current;
    const now = elapsedMs.current;
    pointer.current = last?.active
      ? { ...last, ...position }
      : { ...position, active: true, since: now, from: last ? pointerPresence(last, now) : 0 };
  }
  function leave() {
    const last = pointer.current;
    if (!last?.active) return;
    const now = elapsedMs.current;
    pointer.current = { ...last, active: false, since: now, from: pointerPresence(last, now) };
    // Let the real pointer ease out before the next demo cursor enters.
    const cycleMs = wallCycle * 1000;
    resumeDemoAt.current = Math.ceil((now + 700) / cycleMs) * cycleMs;
  }

  return (
    <canvas
      className="product-wall-canvas"
      aria-hidden="true"
      ref={canvasRef}
      onPointerEnter={move}
      onPointerMove={move}
      onPointerLeave={leave}
      onPointerDown={(event) => {
        const point = pointerPoint(event);
        const item = event.button === 0 && hit.current(point);
        pressed.current = item ? { ...point, item } : null;
      }}
      onPointerCancel={() => (pressed.current = null)}
      onClick={(event) => {
        const point = pointerPoint(event);
        const target = pressed.current;
        pressed.current = null;
        if (target && Math.hypot(point.x - target.x, point.y - target.y) <= 10) onPick(target.item);
      }}
    />
  );
}
