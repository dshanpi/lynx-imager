import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { LynxIcon } from './LynxIcon/LynxIcon';
import './CopyFeedbackButton.css';

const RESET_AFTER = 1500;
const TRANSITION_DURATION = 350;

type Props = {
  label: string;
  onCopy: () => Promise<void>;
  onError: (error: unknown) => void;
  announcement?: string;
  className?: string;
  disabled?: boolean;
  iconOnly?: boolean;
};

export function CopyFeedbackButton({
  label,
  onCopy,
  onError,
  announcement = '已复制',
  className,
  disabled,
  iconOnly,
}: Props) {
  const button = useRef<HTMLButtonElement>(null);
  const tooltip = useRef<HTMLSpanElement>(null);
  const timer = useRef<number | undefined>(undefined);
  const [phase, setPhase] = useState<'idle' | 'copied' | 'return'>('idle');
  const [pulse, setPulse] = useState(0);
  const [pending, setPending] = useState(false);
  const [dialog, setDialog] = useState<HTMLDialogElement | null>(null);
  const visible = !disabled && phase !== 'idle';
  const copied = visible && phase === 'copied';

  useEffect(() => () => window.clearTimeout(timer.current), []);

  useLayoutEffect(() => {
    const anchor = button.current;
    const bubble = tooltip.current;
    if (!visible || !anchor || !bubble) return;
    const position = () => {
      const { left, width, top, bottom } = anchor.getBoundingClientRect();
      const bounds = dialog?.getBoundingClientRect();
      const originX = bounds?.left ?? 0;
      const originY = bounds?.top ?? 0;
      const right = bounds?.right ?? innerWidth;
      const lowerEdge = bounds?.bottom ?? innerHeight;
      const center = Math.min(right - 34, Math.max(originX + 34, left + width / 2));
      bubble.style.left = center - originX - (dialog?.clientLeft ?? 0) + 'px';
      bubble.style.top = Math.max(31, top - originY - 14) - (dialog?.clientTop ?? 0) + 'px';
      bubble.style.visibility = width && bottom > originY && top < lowerEdge ? 'visible' : 'hidden';
    };
    position();
    window.addEventListener('resize', position);
    window.addEventListener('scroll', position, true);
    return () => {
      window.removeEventListener('resize', position);
      window.removeEventListener('scroll', position, true);
    };
  }, [dialog, visible]);

  function restore() {
    setPhase((current) => (current === 'idle' ? 'idle' : 'return'));
    timer.current = window.setTimeout(() => setPhase('idle'), TRANSITION_DURATION);
  }

  async function copy() {
    if (pending || disabled) return;
    if (phase === 'copied') {
      window.clearTimeout(timer.current);
      restore();
    }
    setPending(true);
    try {
      await onCopy();
      if (!button.current) return;
      setDialog(button.current.closest<HTMLDialogElement>('dialog[open]'));
      window.clearTimeout(timer.current);
      setPhase('copied');
      setPulse((count) => count + 1);
      timer.current = window.setTimeout(restore, RESET_AFTER);
    } catch (error) {
      if (!button.current) return;
      window.clearTimeout(timer.current);
      restore();
      onError(error);
    } finally {
      if (button.current) setPending(false);
    }
  }

  return (
    <>
      <button
        ref={button}
        type="button"
        className={['copy-feedback', iconOnly && 'copy-feedback-icon-only', className]
          .filter(Boolean)
          .join(' ')}
        aria-label={label}
        aria-busy={pending || undefined}
        title={iconOnly && !copied ? label : undefined}
        data-copied={copied || undefined}
        disabled={disabled}
        onClick={() => void copy()}
      >
        <span className="copy-feedback-icons" aria-hidden="true">
          <LynxIcon name="copy" size={16} className="copy-feedback-copy" />
          <LynxIcon name="check" size={16} className="copy-feedback-check" />
        </span>
        {!iconOnly && label}
        {visible && <span key={pulse} className="copy-feedback-ripple" aria-hidden="true" />}
      </button>
      <span className="copy-feedback-status" role="status">
        {copied && <span key={pulse}>{announcement}</span>}
      </span>
      {visible &&
        createPortal(
          <span
            ref={tooltip}
            className="copy-feedback-tooltip"
            data-in-dialog={!!dialog || undefined}
            data-phase={phase}
            aria-hidden="true"
          >
            <span>已复制</span>
          </span>,
          dialog ?? document.body
        )}
    </>
  );
}
