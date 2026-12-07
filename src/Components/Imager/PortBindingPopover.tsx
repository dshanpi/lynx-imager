import { useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';

const supportsPopover = typeof HTMLElement !== 'undefined' && 'showPopover' in HTMLElement.prototype;

interface Props {
  title: string;
  context: string;
  trigger: ReactNode;
  triggerLabel: string;
  iconOnly?: boolean;
  wide?: boolean;
  disabled: boolean;
  children: (close: () => void) => ReactNode;
}

export function PortBindingPopover({ title, context, trigger, triggerLabel, iconOnly, wide, disabled, children }: Props) {
  const id = useId();
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDialogElement>(null);
  const restoreFocus = useRef(false);
  const [open, setOpen] = useState(false);

  useLayoutEffect(() => {
    const anchor = button.current;
    const element = panel.current;
    if (!open || !anchor || !element) return;
    const place = () => {
      const rect = anchor.getBoundingClientRect();
      const { width, height } = element.getBoundingClientRect();
      const edge = 12;
      const gap = 6;
      const left = Math.max(edge, Math.min(rect.left, window.innerWidth - width - edge));
      const below = window.innerHeight - rect.bottom - gap - edge;
      const above = rect.top - gap - edge;
      const top = below >= height || below >= above ? rect.bottom + gap : rect.top - gap - height;
      element.style.left = left + 'px';
      element.style.top = Math.max(edge, Math.min(top, window.innerHeight - height - edge)) + 'px';
    };
    place();
    (element.querySelector<HTMLElement>('[data-initial-focus]:enabled') ?? element).focus({ preventScroll: true });
    const observer = new ResizeObserver(place);
    observer.observe(element);
    observer.observe(anchor);
    window.addEventListener('resize', place);
    window.addEventListener('scroll', place, true);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', place);
      window.removeEventListener('scroll', place, true);
    };
  }, [open]);

  useLayoutEffect(() => {
    if (!open && restoreFocus.current && button.current && !button.current.matches(':disabled')) {
      restoreFocus.current = false;
      if (document.activeElement === document.body || document.activeElement === button.current) {
        button.current.focus({ preventScroll: true });
      }
    }
  }, [open, disabled]);

  function close() {
    restoreFocus.current = true;
    if (supportsPopover) panel.current?.hidePopover();
    else panel.current?.close();
  }

  return <>
    <button ref={button} type="button" className={iconOnly ? 'port-board-icon-button' : undefined}
      title={iconOnly ? title : undefined} aria-label={triggerLabel} aria-haspopup="dialog"
      aria-expanded={open} popoverTarget={supportsPopover ? id : undefined} disabled={disabled}
      onClick={supportsPopover ? undefined : () => { panel.current?.showModal(); setOpen(true); }}>
      {trigger}
    </button>
    <dialog ref={panel} id={id} popover={supportsPopover ? 'auto' : undefined} tabIndex={-1}
      aria-labelledby={id + '-title'} aria-describedby={id + '-context'}
      className={'port-binding-popover' + (wide ? ' port-binding-wide' : '')}
      onToggle={(e) => setOpen(e.newState === 'open')} onClose={() => setOpen(false)}>
      {open && <>
        <header>
          <h3 id={id + '-title'}>{title}</h3>
          <p id={id + '-context'}>{context}</p>
        </header>
        {children(close)}
      </>}
    </dialog>
  </>;
}
