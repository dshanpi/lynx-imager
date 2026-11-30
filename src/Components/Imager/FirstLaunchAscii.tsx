// Motion Prompt #1-209 · MIT License (c) 2026 sadjjk · https://reactbits.dev/
import { useEffect, useRef, type RefObject } from 'react';

const width = 539;
const height = 208;
const cycle = 6.4;
const downloadCycle = cycle / 2;
const rowHeight = 12;
const fontSize = 11;
const trayLipRow = 10;
const trayBottomRow = 15;
const arrowTopRow = 1;
const rowY = (row: number) => row * rowHeight + 8;
const trayFloorY = rowY(trayBottomRow) - 3;
const arrowStartY = -30;
const arrowEndY = trayFloorY - rowY(arrowTopRow) + fontSize;
const centerColumn = 38;
const glyphs = ' .`-:;=+*#%@';
const scramble = '#$%&*+=?@<>/\\|01';
const beams = [
  { ax: 190, fx: 1, px: 0, ay: 50, fy: 2, py: 0.6, radius: 120, rgb: [109, 146, 38] },
  { ax: 160, fx: 2, px: 2.1, ay: 45, fy: 1, py: 2.4, radius: 105, rgb: [41, 133, 104] },
  { ax: 200, fx: 1, px: 4, ay: 55, fy: 3, py: 1.2, radius: 95, rgb: [59, 111, 155] },
];
const downloadInk = '#226237';
const highlightInk = [14, 71, 45];
const scanStops = [
  [0.4, -30, 140],
  [1.4, 150, 90],
  [2.6, 330, 120],
  [3.6, 420, 70],
  [4.5, 260, 100],
  [5.2, 600, 150],
];

function isArrow(row: number, distance: number) {
  return (
    (row >= arrowTopRow && row <= 6 && distance <= 3) ||
    (row >= 7 && row <= 12 && distance <= (12 - row) * 2)
  );
}

function isTray(row: number, distance: number) {
  return (
    (row === trayLipRow && distance >= 16 && distance <= 19) ||
    (row > trayLipRow && row < trayBottomRow && (distance === 18 || distance === 19)) ||
    (row === trayBottomRow && distance <= 18)
  );
}

type Point = { x: number; y: number };
type Cell = Point & { row: number; column: number; halo: number };

const arrowGlyphs: (Point & { glyph: string })[] = [];
const trayGlyphs: (Point & { glyph: string })[] = [];
for (let row = arrowTopRow; row <= trayBottomRow; row++) {
  for (let column = centerColumn - 19; column <= centerColumn + 19; column++) {
    const distance = Math.abs(column - centerColumn);
    const x = column * 7 + 3.5;
    const y = rowY(row);
    if (isArrow(row, distance)) arrowGlyphs.push({ x, y, glyph: row <= 6 ? '+' : '#' });
    if (isTray(row, distance)) {
      trayGlyphs.push({ x, y, glyph: row === trayLipRow || row === trayBottomRow ? '=' : '|' });
    }
  }
}

const clamp = (value: number) => Math.max(0, Math.min(1, value));
const cubicInOut = (t: number) => (t < 0.5 ? 4 * t ** 3 : 1 - (-2 * t + 2) ** 3 / 2);
const mix = (from: number, to: number, by: number) => from + (to - from) * by;

function downloadPose(time: number, reducedMotion: boolean) {
  if (reducedMotion) return { offset: arrowStartY, visibility: 1 };
  const phase = time % downloadCycle;
  if (phase >= 2.45) {
    return {
      offset: arrowStartY,
      visibility: cubicInOut(clamp((phase - 2.5) / 0.48)),
    };
  }
  return {
    offset: mix(arrowStartY, arrowEndY, cubicInOut(clamp((phase - 0.26) / 1.87))),
    visibility: 1,
  };
}

function drawDownload(context: CanvasRenderingContext2D, time: number, reducedMotion: boolean) {
  const pose = downloadPose(time, reducedMotion);
  context.fillStyle = downloadInk;
  context.save();
  context.beginPath();
  context.rect(0, -height, width, height + trayFloorY);
  context.clip();
  context.globalAlpha = 0.93 * pose.visibility;
  for (const { glyph, x, y } of arrowGlyphs) context.fillText(glyph, x, y + pose.offset);
  context.restore();
  context.globalAlpha = 0.9;
  for (const { glyph, x, y } of trayGlyphs) context.fillText(glyph, x, y);
  context.globalAlpha = 1;
}

function makeScene(area: DOMRect, anchor: DOMRect) {
  const scale = anchor.width / width;
  const origin = { x: anchor.left - area.left, y: anchor.top - area.top };
  const left = -origin.x / scale;
  const top = -origin.y / scale;
  const sceneWidth = area.width / scale;
  const sceneHeight = area.height / scale;
  const firstColumn = Math.floor(left / 7);
  const lastColumn = Math.ceil((left + sceneWidth) / 7);
  const firstRow = Math.floor(top / rowHeight);
  const lastRow = Math.ceil((top + sceneHeight) / rowHeight);
  const sample = Math.max(
    1,
    Math.ceil(((lastColumn - firstColumn) * (lastRow - firstRow)) / 14000)
  );
  const cells: Cell[] = [];
  for (let row = firstRow; row <= lastRow; row++) {
    for (let column = firstColumn; column <= lastColumn; column++) {
      if (isTray(row, Math.abs(column - centerColumn)) || (column + row * 3) % sample !== 0)
        continue;
      const x = column * 7 + 3.5;
      const y = rowY(row);
      // Extend the same three lights into the rest of the window without a rectangular seam.
      const halo = clamp((Math.hypot((x - width / 2) / 280, (y - height / 2) / 112) - 0.58) / 0.8);
      cells.push({ x, y, row, column, halo });
    }
  }
  return { cells, left, top, width: sceneWidth, height: sceneHeight, scale, origin };
}

function scanAt(time: number): Point {
  const index = scanStops.findIndex(([at]) => at > time);
  if (index >= 1) {
    const [from, x, y] = scanStops[index - 1];
    const [to, endX, endY] = scanStops[index];
    const progress = cubicInOut((time - from) / (to - from));
    return { x: mix(x, endX, progress), y: mix(y, endY, progress) };
  }
  const [, x, y] = index === 0 ? scanStops[0] : scanStops[scanStops.length - 1];
  return { x, y };
}

function drawAscii(
  context: CanvasRenderingContext2D,
  scene: ReturnType<typeof makeScene>,
  time: number,
  pointer: Point | null,
  reducedMotion: boolean
) {
  const phase = (2 * Math.PI * time) / cycle;
  const glow = beams.map((beam) => ({
    ...beam,
    x: width / 2 + beam.ax * Math.sin(beam.fx * phase + beam.px),
    y: height / 2 + beam.ay * Math.sin(beam.fy * phase + beam.py),
  }));
  const scan = pointer ?? scanAt(time);
  const presence = pointer
    ? 1
    : cubicInOut(clamp((time - 0.4) / 0.6)) * (1 - cubicInOut(clamp((time - 4.5) / 0.7)));
  context.clearRect(scene.left, scene.top, scene.width, scene.height);
  context.font = `600 ${fontSize}px "SF Mono", Menlo, Consolas, monospace`;
  context.textAlign = 'center';
  context.textBaseline = 'middle';
  for (const { x, y, row, column, halo } of scene.cells) {
    let intensity = 0;
    let red = 0;
    let green = 0;
    let blue = 0;
    for (const beam of glow) {
      const distance = (x - beam.x) ** 2 + ((y - beam.y) * 1.6) ** 2;
      const falloff = distance / beam.radius ** 2;
      const weight = Math.exp(-falloff) + 0.47 * halo * Math.exp(-falloff / 9);
      intensity += weight;
      red += beam.rgb[0] * weight;
      green += beam.rgb[1] * weight;
      blue += beam.rgb[2] * weight;
    }
    const level = clamp(intensity * 0.95 + 0.04 * Math.sin(column * 0.7 + row * 1.3 + phase));
    const index = Math.min(glyphs.length - 1, Math.floor(level * glyphs.length));
    let glyph = glyphs[index];
    const near = presence * Math.exp(-(((x - scan.x) ** 2 + (y - scan.y) ** 2) / 55 ** 2));
    if (near > 0.2) {
      const seed = row * 97 + column * 13 + Math.floor(time * 15) * 0.71;
      const hash = Math.sin(seed * 12.9898 + 78.233) * 43758.5453;
      glyph = scramble[Math.floor((hash - Math.floor(hash)) * scramble.length)];
    }
    if (glyph === ' ' || intensity === 0) continue;
    const palette = [red / intensity, green / intensity, blue / intensity];
    const color = palette.map((value, channel) =>
      Math.round(mix(value, highlightInk[channel], near))
    );
    const opacity = mix(0.25 + 0.75 * level, 1, near);
    context.globalAlpha = mix(0.25, 0.18, halo) * opacity;
    context.fillStyle = 'rgb(' + color.join(',') + ')';
    context.fillText(glyph, x, y);
  }
  context.globalAlpha = 1;
  drawDownload(context, time, reducedMotion);
}

export function FirstLaunchAscii({
  reducedMotion,
  artwork,
}: {
  reducedMotion: boolean;
  artwork: RefObject<HTMLDivElement | null>;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const element = canvas.current;
    const marker = artwork.current;
    const surface = element?.parentElement;
    const context = element?.getContext('2d');
    if (!element || !marker || !surface || !context) return;
    const start = performance.now();
    let scene: ReturnType<typeof makeScene> | null = null;
    let pointer: Point | null = null;
    let lastPaint = -Infinity;
    let frame = 0;
    const render = (now: number) => {
      if (!scene) return;
      const focus = pointer && {
        x: (pointer.x - scene.origin.x) / scene.scale,
        y: (pointer.y - scene.origin.y) / scene.scale,
      };
      drawAscii(
        context,
        scene,
        reducedMotion ? 0 : ((now - start) / 1000) % cycle,
        focus,
        reducedMotion
      );
      lastPaint = now;
    };
    const paint = (now: number) => {
      if (now - lastPaint >= 32) render(now);
      frame = requestAnimationFrame(paint);
    };
    const resize = () => {
      const area = element.getBoundingClientRect();
      const mark = marker.getBoundingClientRect();
      if (!area.width || !area.height || !mark.width) return;
      scene = makeScene(area, mark);
      const resolution = Math.min(devicePixelRatio || 1, 2);
      const pixelWidth = Math.max(1, Math.round(area.width * resolution));
      const pixelHeight = Math.max(1, Math.round(area.height * resolution));
      if (element.width !== pixelWidth) element.width = pixelWidth;
      if (element.height !== pixelHeight) element.height = pixelHeight;
      const dx = pixelWidth / area.width;
      const dy = pixelHeight / area.height;
      context.setTransform(
        dx * scene.scale,
        0,
        0,
        dy * scene.scale,
        dx * scene.origin.x,
        dy * scene.origin.y
      );
      render(performance.now());
    };
    const move = (event: PointerEvent) => {
      const bounds = element.getBoundingClientRect();
      pointer = { x: event.clientX - bounds.left, y: event.clientY - bounds.top };
    };
    const leave = () => {
      pointer = null;
    };
    const observer = new ResizeObserver(resize);
    observer.observe(element);
    observer.observe(marker);
    surface.addEventListener('scroll', resize, true);
    if (!reducedMotion) {
      surface.addEventListener('pointermove', move);
      surface.addEventListener('pointerleave', leave);
      frame = requestAnimationFrame(paint);
    }
    resize();
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      surface.removeEventListener('scroll', resize, true);
      surface.removeEventListener('pointermove', move);
      surface.removeEventListener('pointerleave', leave);
    };
  }, [artwork, reducedMotion]);

  return <canvas ref={canvas} className="first-launch-ascii" aria-hidden="true" />;
}
