import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { MoreHorizontal20Regular } from '@fluentui/react-icons';
import { LynxIcon } from '../../CoreUI';
import {
  platformId,
  platformLabels,
  type FlashPlatform,
  type SavedPlatforms,
} from './imagerHistory';

function PlatformDialog({
  title,
  onClose,
  children,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    dialog.showModal();
    dialog.querySelector<HTMLElement>('[data-initial-focus]')?.focus();
    return () => dialog.close();
  }, []);

  return (
    <dialog
      ref={ref}
      className="saved-platform-dialog"
      aria-labelledby="saved-platform-dialog-title"
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <h2 id="saved-platform-dialog-title">{title}</h2>
      {children}
    </dialog>
  );
}

function PlatformCapacity({
  capacity,
  minimum,
  onSave,
  onClose,
}: {
  capacity: number;
  minimum: number;
  onSave: (capacity: number) => void;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState(String(capacity));
  const [error, setError] = useState('');

  return (
    <form
      className="saved-platform-capacity"
      onSubmit={(event) => {
        event.preventDefault();
        const text = draft.trim();
        const value = Number(text);
        if (!/^\d+$/.test(text) || !Number.isSafeInteger(value) || value < 1) {
          setError('请输入有效的正整数。');
        } else if (value < minimum) {
          setError(`保存上限至少为 ${minimum} 条。`);
        } else {
          onSave(value);
        }
      }}
    >
      <label>
        保存上限
        <input
          type="text"
          inputMode="numeric"
          value={draft}
          data-initial-focus
          aria-invalid={!!error}
          aria-describedby={error ? 'saved-platform-capacity-error' : undefined}
          onFocus={(event) => event.currentTarget.select()}
          onChange={(event) => {
            setDraft(event.target.value);
            setError('');
          }}
        />
      </label>
      {error && (
        <small id="saved-platform-capacity-error" role="alert">
          {error}
        </small>
      )}
      <footer>
        <button type="button" onClick={onClose}>
          取消
        </button>
        <button type="submit" className="saved-platform-dialog-save">
          保存
        </button>
      </footer>
    </form>
  );
}

function BatchDelete({
  items,
  onRemove,
  onClose,
}: {
  items: readonly FlashPlatform[];
  onRemove: (ids: string[]) => void;
  onClose: () => void;
}) {
  const [selected, setSelected] = useState<ReadonlySet<string>>(() => new Set());
  const allSelected = items.length > 0 && selected.size === items.length;

  return (
    <>
      <div className="saved-platform-select-all">
        <label>
          <input
            type="checkbox"
            checked={allSelected}
            ref={(input) => {
              if (input) input.indeterminate = selected.size > 0 && !allSelected;
            }}
            onChange={(event) =>
              setSelected(new Set(event.target.checked ? items.map(platformId) : []))
            }
          />
          全选
        </label>
        <span role="status">已选 {selected.size} 条</span>
      </div>
      <ul className="saved-platform-delete-list" aria-label="选择要删除的配置">
        {items.map((platform) => {
          const id = platformId(platform);
          const { name, detail } = platformLabels(platform);
          return (
            <li key={id}>
              <label>
                <input
                  type="checkbox"
                  checked={selected.has(id)}
                  onChange={(event) => {
                    const checked = event.target.checked;
                    setSelected((current) => {
                      const next = new Set(current);
                      if (checked) next.add(id);
                      else next.delete(id);
                      return next;
                    });
                  }}
                />
                <strong>{name}</strong>
                <small>{detail}</small>
              </label>
            </li>
          );
        })}
      </ul>
      <footer>
        <button type="button" data-initial-focus onClick={onClose}>
          取消
        </button>
        <button
          type="button"
          className="saved-platform-dialog-delete"
          disabled={selected.size === 0}
          onClick={() => onRemove([...selected])}
        >
          删除所选
        </button>
      </footer>
    </>
  );
}

export function SavedPlatformActions({
  platforms: { capacity, items },
  wizardBusy,
  onAdd,
  onCapacityChange,
  onRemove,
}: {
  platforms: SavedPlatforms;
  wizardBusy: boolean;
  onAdd: () => void;
  onCapacityChange: (capacity: number) => void;
  onRemove: (ids: readonly string[]) => void;
}) {
  const menu = useRef<HTMLDetailsElement>(null);
  const trigger = useRef<HTMLElement>(null);
  const [dialog, setDialog] = useState<'capacity' | 'delete' | null>(null);
  const full = items.length >= capacity;

  function closeMenu() {
    if (menu.current) menu.current.open = false;
  }

  function closeDialog() {
    setDialog(null);
    requestAnimationFrame(() => trigger.current?.focus());
  }

  return (
    <footer className="saved-platform-footer">
      <details
        className="saved-platform-menu"
        ref={menu}
        onBlur={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget as Node | null)) closeMenu();
        }}
        onKeyDown={(event) => {
          if (event.key === 'Escape' && event.currentTarget.open) {
            event.preventDefault();
            closeMenu();
            trigger.current?.focus();
          }
        }}
      >
        <summary ref={trigger} aria-label="烧录平台配置操作" title="烧录平台配置操作">
          <MoreHorizontal20Regular aria-hidden="true" />
        </summary>
        <div className="saved-platform-flyout" role="group" aria-label="烧录平台配置操作">
          <button
            type="button"
            disabled={wizardBusy || full}
            title={full ? '容量已满，可调整保存上限或移除配置' : undefined}
            onClick={() => {
              closeMenu();
              onAdd();
            }}
          >
            <LynxIcon name="add" size={16} /> 添加配置
          </button>
          <button
            type="button"
            onClick={() => {
              closeMenu();
              setDialog('capacity');
            }}
          >
            <LynxIcon name="save" size={16} /> 调整保存上限
          </button>
          <button
            type="button"
            disabled={items.length === 0}
            onClick={() => {
              closeMenu();
              setDialog('delete');
            }}
          >
            <LynxIcon name="delete" size={16} /> 批量删除
          </button>
        </div>
      </details>
      {dialog === 'capacity' && (
        <PlatformDialog title="调整保存上限" onClose={closeDialog}>
          <PlatformCapacity
            capacity={capacity}
            minimum={Math.max(1, items.length)}
            onSave={(value) => {
              onCapacityChange(value);
              closeDialog();
            }}
            onClose={closeDialog}
          />
        </PlatformDialog>
      )}
      {dialog === 'delete' && (
        <PlatformDialog title="批量删除配置" onClose={closeDialog}>
          <BatchDelete
            items={items}
            onRemove={(ids) => {
              onRemove(ids);
              closeDialog();
            }}
            onClose={closeDialog}
          />
        </PlatformDialog>
      )}
    </footer>
  );
}
