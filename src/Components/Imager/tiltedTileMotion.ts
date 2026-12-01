/*! Motion Prompt #1-214 · MIT License (c) 2026 sadjjk · https://reactbits.dev/
 * Tile wall, webfx easing and cursor: https://motion.sadjjk.cn/api/v1/zh-Hans/e/1-214.txt
 */

const tileWidth = 92;
const tileHeight = 58;
const pitch = 104;
const angle = (-12 * Math.PI) / 180;
export const wallCycle = 6.4;
const rowSteps = [2, 3, 2, 3, 2] as const;
const rowOrder = [2, 1, 3, 0, 4];
const cursorPath = [
  [0.4, -30, 160],
  [1.2, 140, 120],
  [2.4, 400, 90],
  [3.6, 220, 130],
  [4.6, 330, 80],
  [5.3, 600, 40],
] as const;

const light = [
  ['#f3e9d7', '#e5d7ca'],
  ['#e4ebf7', '#d3dfed'],
  ['#e5f1df', '#d1e6d3'],
  ['#f2edcf', '#eadfc4'],
  ['#e5ebed', '#d8e3e5'],
  ['#eee7f3', '#e3daea'],
];
const dark = [
  ['#3c3430', '#30282c'],
  ['#2d394a', '#232c41'],
  ['#2e4037', '#23382f'],
  ['#393a2c', '#333027'],
  ['#303b40', '#242f36'],
  ['#3a3246', '#2d2939'],
];

type Point = { x: number; y: number };
export type WallItem = { id: string; label: string; detail: string };
export type WallPointer = Point & { active: boolean; since: number; from: number };
type Scene = { width: number; height: number };
type PaintedTile = Point & { scale: number; item: WallItem };

const mod = (value: number, length: number) => ((value % length) + length) % length;
const clamp = (value: number) => Math.min(1, Math.max(0, value));
const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
const ease = (t: number) => (t < 0.5 ? 4 * t ** 3 : 1 - (-2 * t + 2) ** 3 / 2);

export function pointerPresence(pointer: WallPointer, now: number) {
  const duration = pointer.active ? 600 : 700;
  return lerp(pointer.from, Number(pointer.active), ease(clamp((now - pointer.since) / duration)));
}

function demoPointer(time: number, { width, height }: Scene) {
  const phase = time % wallCycle;
  const index = cursorPath.findIndex(([at]) => at > phase);
  const start = cursorPath[Math.max(0, index - 1)];
  const end = cursorPath[Math.max(0, index)];
  const [at, x, y] = index === -1 ? cursorPath[cursorPath.length - 1] : start;
  const progress = index > 0 ? ease((phase - at) / (end[0] - at)) : 0;
  return {
    x: width / 2 + lerp(x, end[1], progress) - 539 / 2,
    y: height / 2 + lerp(y, end[2], progress) - 208 / 2,
    presence: ease(clamp((phase - 0.4) / 0.6)) * (1 - ease(clamp((phase - 4.6) / 0.7))),
  };
}

function wallPoint(point: Point, scene: Scene) {
  const x = point.x - scene.width / 2;
  const y = point.y - scene.height / 2;
  return {
    x: x * Math.cos(angle) + y * Math.sin(angle),
    y: -x * Math.sin(angle) + y * Math.cos(angle),
  };
}

export function wallRows(items: WallItem[]) {
  const rows: WallItem[][] = rowSteps.map(() => []);
  items.forEach((item, index) => rows[rowOrder[index % rowOrder.length]].push(item));
  return rows.map((row) => (row.length ? row : items));
}

export function tileAt(point: Point, scene: Scene, tiles: PaintedTile[]) {
  const local = wallPoint(point, scene);
  return tiles.find(({ x, y, scale }) => {
    const dx = Math.abs(local.x - x) / scale;
    const dy = Math.abs(local.y - y) / scale;
    const radius = 9;
    return (
      dx <= tileWidth / 2 &&
      dy <= tileHeight / 2 &&
      Math.hypot(
        Math.max(0, dx - tileWidth / 2 + radius),
        Math.max(0, dy - tileHeight / 2 + radius)
      ) <= radius
    );
  })?.item;
}

function drawChip(context: CanvasRenderingContext2D) {
  context.beginPath();
  context.roundRect(-35, -20, 12, 12, 2);
  context.roundRect(-32, -17, 6, 6, 1);
  for (const offset of [3, 6, 9]) {
    context.moveTo(-35 + offset, -22);
    context.lineTo(-35 + offset, -20);
    context.moveTo(-35 + offset, -8);
    context.lineTo(-35 + offset, -6);
    context.moveTo(-37, -20 + offset);
    context.lineTo(-35, -20 + offset);
    context.moveTo(-23, -20 + offset);
    context.lineTo(-21, -20 + offset);
  }
  context.lineWidth = 1;
  context.stroke();
}

function drawItem(context: CanvasRenderingContext2D, item: WallItem, isDark: boolean) {
  context.fillStyle = isDark ? '#e4ebea' : '#223734';
  context.strokeStyle = isDark ? '#b5c9c2' : '#53736b';
  const font = '"Microsoft YaHei UI", "PingFang SC", system-ui, sans-serif';
  drawChip(context);
  context.font = '650 13px ' + font;
  context.fillText(item.label, -35, 10, 75);
  context.font = '10px ' + font;
  context.fillStyle = isDark ? '#bad0c8' : '#425e55';
  context.fillText(item.detail, -35, 23, 75);
}

function drawDemoCursor(context: CanvasRenderingContext2D, point: Point) {
  context.save();
  context.translate(point.x, point.y);
  context.beginPath();
  context.moveTo(0, 0);
  context.lineTo(0, 17);
  context.lineTo(4.5, 13);
  context.lineTo(7.5, 19.5);
  context.lineTo(10.5, 18.2);
  context.lineTo(7.6, 11.8);
  context.lineTo(13, 11.8);
  context.closePath();
  context.fillStyle = '#fff';
  context.fill();
  context.strokeStyle = '#16151b';
  context.lineWidth = 1.3;
  context.lineJoin = 'round';
  context.stroke();
  context.restore();
}

export function drawTileWall(
  context: CanvasRenderingContext2D,
  scene: Scene,
  rows: WallItem[][],
  time: number,
  pointer: (Point & { presence: number }) | null,
  isDark: boolean
) {
  const cursor = pointer ?? demoPointer(time, scene);
  const local = wallPoint(cursor, scene);
  const palette = isDark ? dark : light;
  const bounds = scene.width / 2 + tileWidth + scene.height * Math.abs(Math.sin(angle));
  const tiles: PaintedTile[] = [];
  context.clearRect(0, 0, scene.width, scene.height);
  context.save();
  context.translate(scene.width / 2, scene.height / 2);
  context.rotate(angle);
  rows.forEach((row, r) => {
    const steps = rowSteps[r];
    const direction = r % 2 ? 1 : -1;
    const offset =
      (direction * steps * pitch * time) / wallCycle +
      cursor.presence * (cursor.x - scene.width / 2) * (0.12 + 0.07 * r);
    const y = (r - 2) * (tileHeight + 14);
    const first = Math.floor((-bounds - offset) / pitch);
    const last = Math.ceil((bounds - offset) / pitch);
    for (let index = first; index <= last; index++) {
      const x = index * pitch + offset;
      const hover = cursor.presence * clamp(1 - Math.hypot((local.x - x) / 60, (local.y - y) / 40));
      const scale = 1 + 0.08 * hover;
      const item = row[mod(index, row.length)];
      const colors = palette[(r * 2 + mod(index, steps)) % palette.length];
      context.save();
      context.translate(x, y);
      context.scale(scale, scale);
      const gradient = context.createLinearGradient(-46, -29, 46, 29);
      gradient.addColorStop(0, colors[0]);
      gradient.addColorStop(1, colors[1]);
      context.beginPath();
      context.roundRect(-46, -29, tileWidth, tileHeight, 9);
      context.globalAlpha = 0.55 + 0.45 * hover;
      context.fillStyle = gradient;
      context.fill();
      if (hover > 0.02) {
        context.globalAlpha = hover;
        context.strokeStyle = '#fff';
        context.lineWidth = 2;
        context.stroke();
      }
      context.globalAlpha = 1;
      drawItem(context, item, isDark);
      context.restore();
      tiles.push({ x, y, scale, item });
    }
  });
  context.restore();
  if (!pointer && cursor.presence > 0) drawDemoCursor(context, cursor);
  return tiles;
}
