import { useRef, type PointerEvent } from 'react';
import {
  animate,
  motion,
  useIsPresent,
  useMotionValue,
  useReducedMotion,
  useTransform,
} from 'framer-motion';
import { LynxIcon } from '../../CoreUI';
import { platformLabels, type FlashPlatform } from './imagerHistory';

// Motion Prompt #1-035 · MIT License (c) 2026 Hannah · https://kittenjam-motion-library.vercel.app/
const swipeDistance = 150;
const dragSlop = 8;
const slideTime = 0.3;
const easeInCubic = (t: number) => t ** 3;
const easeInOutCubic = (t: number) => (t < 0.5 ? 4 * t ** 3 : 1 - (-2 * t + 2) ** 3 / 2);

type Gesture = {
  pointer: number;
  x: number;
  y: number;
  direction?: 'swipe' | 'other';
};

export function SavedPlatformRow({
  platform,
  wizardBusy,
  onOpen,
  onRemove,
}: {
  platform: FlashPlatform;
  wizardBusy: boolean;
  onOpen: () => void;
  onRemove: () => void;
}) {
  const row = useRef<HTMLLIElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const suppressClick = useRef(false);
  const present = useIsPresent();
  const reduced = useReducedMotion() === true;
  const offset = useMotionValue(0);
  const deleteVisibility = useTransform(offset, (value) => (value < 0 ? 'visible' : 'hidden'));
  const labelOpacity = useTransform(offset, (value) => Math.min(1, Math.max(0, -value / 80)));
  const { name, detail } = platformLabels(platform);

  function press(event: PointerEvent<HTMLButtonElement>) {
    if (!event.isPrimary || event.button !== 0) return;
    offset.stop();
    offset.set(0);
    gesture.current = { pointer: event.pointerId, x: event.clientX, y: event.clientY };
    suppressClick.current = false;
    event.currentTarget.setPointerCapture(event.pointerId);
  }

  function drag(event: PointerEvent<HTMLButtonElement>) {
    const active = gesture.current;
    if (active?.pointer !== event.pointerId) return;
    const dx = event.clientX - active.x;
    const dy = event.clientY - active.y;
    if (!active.direction && Math.max(Math.abs(dx), Math.abs(dy)) >= dragSlop) {
      active.direction = dx < 0 && -dx > Math.abs(dy) ? 'swipe' : 'other';
    }
    if (active.direction === 'swipe') offset.set(Math.max(-swipeDistance, Math.min(0, dx)));
  }

  function release(event: PointerEvent<HTMLButtonElement>, completed: boolean) {
    const active = gesture.current;
    if (active?.pointer !== event.pointerId) return;
    if (completed) drag(event);
    gesture.current = null;
    suppressClick.current = !!active.direction;
    if (completed && active.direction === 'swipe' && offset.get() <= -swipeDistance) onRemove();
    else if (offset.get() !== 0) {
      void animate(offset, 0, { duration: reduced ? 0 : 0.2, ease: easeInOutCubic });
    }
  }

  return (
    <motion.li
      ref={row}
      className="saved-platform-row"
      inert={!present}
      initial={false}
      exit="removed"
      variants={{
        removed: {
          height: 0,
          transition: reduced
            ? { duration: 0 }
            : { delay: slideTime, duration: 0.3, ease: easeInOutCubic },
        },
      }}
    >
      <motion.div
        className="saved-platform-swiped"
        aria-hidden="true"
        style={{ visibility: deleteVisibility }}
      >
        <motion.span style={{ opacity: labelOpacity }}>删除</motion.span>
      </motion.div>
      <motion.div
        className="saved-platform-front"
        style={{ x: offset }}
        variants={{
          removed: () => ({
            x: -(row.current?.clientWidth ?? swipeDistance),
            transition: { duration: reduced ? 0 : slideTime, ease: easeInCubic },
          }),
        }}
      >
        <button
          type="button"
          className="saved-platform-open"
          disabled={wizardBusy}
          title={wizardBusy ? '当前烧录操作结束后可切换平台' : `${name} · ${detail}，选择镜像`}
          onPointerDown={press}
          onPointerMove={drag}
          onPointerUp={(event) => release(event, true)}
          onPointerCancel={(event) => release(event, false)}
          onLostPointerCapture={(event) => release(event, false)}
          onClick={(event) => {
            if (!suppressClick.current || event.detail === 0) onOpen();
          }}
        >
          <span className="saved-platform-icon" aria-hidden="true" />
          <span className="saved-platform-label">
            <strong>{name}</strong>
            <small>{detail}</small>
          </span>
          <span className="saved-platform-next">
            选镜像 <LynxIcon name="chevron-right" size={16} />
          </span>
        </button>
      </motion.div>
    </motion.li>
  );
}
