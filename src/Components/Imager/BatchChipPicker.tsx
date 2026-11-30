import { useEffect, useId, useRef, useState } from 'react';
import { LynxIcon } from '../../CoreUI';
import { genericCardReader, manufacturers, models, searchModels } from './targetCatalog';

function modelLabel(model: (typeof models)[number]) {
  const alias = model.profile?.aliases[0];
  return alias ? model.name + ' · ' + alias : model.name;
}

const cardReaderName = genericCardReader.model;
const menuMaxHeight = 310;

function menuSpace(details: HTMLDetailsElement) {
  const panel = details.closest('.station-panel')?.getBoundingClientRect();
  const trigger = details.getBoundingClientRect();
  const above = trigger.top - (panel?.top ?? 0);
  const below = (panel?.bottom ?? window.innerHeight) - trigger.bottom;
  const aboveTrigger = below < menuMaxHeight && above > below;
  return {
    aboveTrigger,
    maxHeight: Math.max(0, Math.min(menuMaxHeight, (aboveTrigger ? above : below) - 8)),
  };
}

export function BatchChipPicker({
  value,
  disabled,
  onChange,
}: {
  value: string;
  disabled: boolean;
  onChange: (model: string) => void;
}) {
  const labelId = useId();
  const valueId = useId();
  const menu = useRef<HTMLDetailsElement>(null);
  const selected = models.find((model) => model.name === value);
  const [vendorId, setVendorId] = useState('');
  const [family, setFamily] = useState('');
  const [query, setQuery] = useState('');
  const [space, setSpace] = useState({ aboveTrigger: false, maxHeight: menuMaxHeight });
  const vendor = manufacturers.find((entry) => entry.id === vendorId);
  const term = query.trim();
  const matches = term
    ? searchModels(term)
    : models.filter((model) => model.vendor === vendorId && model.family === family);
  const matchesCardReader = ['通用存储卡', '读卡器', 'tf', 'sd'].some((name) =>
    name.includes(term.toLowerCase())
  );
  const showModels = !!term || !!family;
  const count = matches.length + Number(!!term && matchesCardReader);

  useEffect(() => {
    function dismiss(event: PointerEvent) {
      const details = menu.current;
      if (details?.open && event.target instanceof Node && !details.contains(event.target))
        details.open = false;
    }
    function fitMenu() {
      const details = menu.current;
      if (details?.open) setSpace(menuSpace(details));
    }
    document.addEventListener('pointerdown', dismiss);
    window.addEventListener('resize', fitMenu);
    return () => {
      document.removeEventListener('pointerdown', dismiss);
      window.removeEventListener('resize', fitMenu);
    };
  }, []);

  function choose(model: string) {
    onChange(model);
    if (menu.current) {
      menu.current.open = false;
      menu.current.querySelector('summary')?.focus();
    }
  }

  function modelButton(model: (typeof models)[number]) {
    const maker = manufacturers.find((entry) => entry.id === model.vendor);
    return (
      <button
        key={model.name}
        type="button"
        aria-pressed={model.name === value}
        onClick={() => choose(model.name)}
      >
        <span>{modelLabel(model)}</span>
        {term && (
          <small>
            {maker?.name} · {model.family} 系列
          </small>
        )}
        {model.name === value && <LynxIcon name="check" size={16} />}
      </button>
    );
  }

  return (
    <div className="batch-chip-picker">
      <span id={labelId} className="batch-chip-label">
        芯片型号
      </span>
      <details
        ref={menu}
        onBlur={(event) => {
          if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget))
            event.currentTarget.open = false;
        }}
        onToggle={(event) => {
          if (event.currentTarget.open) {
            setSpace(menuSpace(event.currentTarget));
            setVendorId(selected?.vendor ?? '');
            setFamily(selected?.family ?? '');
          } else setQuery('');
        }}
        onKeyDown={(event) => {
          if (event.key === 'Escape' && event.currentTarget.open) {
            event.preventDefault();
            event.currentTarget.open = false;
            event.currentTarget.querySelector('summary')?.focus();
          }
        }}
      >
        <summary
          aria-labelledby={labelId + ' ' + valueId}
          aria-disabled={disabled || undefined}
          onClick={(event) => {
            if (disabled) event.preventDefault();
          }}
        >
          <span id={valueId}>{selected ? modelLabel(selected) : value || '选择型号'}</span>
          <LynxIcon name="chevron-down" size={16} />
        </summary>
        <div
          className="batch-chip-menu"
          data-above={space.aboveTrigger}
          style={{ maxHeight: space.maxHeight }}
        >
          <input
            type="search"
            aria-label="搜索芯片型号或板名"
            placeholder="输入型号或板名"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key !== 'Enter' || !term || event.nativeEvent.isComposing) return;
              const exact = matches.find(
                (model) => model.name.toLowerCase() === term.toLowerCase()
              );
              if (exact || count === 1) {
                event.preventDefault();
                choose(exact?.name ?? matches[0]?.name ?? cardReaderName);
              }
            }}
          />
          {!term && vendor && (
            <div className="batch-chip-path" aria-label="当前芯片目录">
              <button
                type="button"
                onClick={() => {
                  setVendorId('');
                  setFamily('');
                }}
              >
                <LynxIcon name="arrow-left" size={16} /> 厂商
              </button>
              <LynxIcon name="chevron-right" size={16} />
              {family ? (
                <>
                  <button type="button" onClick={() => setFamily('')}>
                    {vendor.name}
                  </button>
                  <LynxIcon name="chevron-right" size={16} />
                  <span>{family} 系列</span>
                </>
              ) : (
                <span>{vendor.name}</span>
              )}
            </div>
          )}
          <div
            key={term ? 'search' : vendorId + ':' + family}
            className="batch-chip-options"
            role="group"
            aria-label={showModels ? '芯片型号列表' : vendor ? '芯片系列列表' : '芯片厂商列表'}
          >
            {showModels ? (
              <>
                {matches.map(modelButton)}
                {term && matchesCardReader && (
                  <button type="button" onClick={() => choose(cardReaderName)}>
                    {cardReaderName}
                  </button>
                )}
                {count === 0 && <p role="status">未找到匹配的型号</p>}
              </>
            ) : vendor ? (
              Object.keys(vendor.families).map((series) => (
                <button key={series} type="button" onClick={() => setFamily(series)}>
                  {series} 系列 <LynxIcon name="chevron-right" size={16} />
                </button>
              ))
            ) : (
              <>
                {manufacturers.map((maker) => (
                  <button key={maker.id} type="button" onClick={() => setVendorId(maker.id)}>
                    <span>{maker.name}</span> <small>{maker.brand}</small>
                    <LynxIcon name="chevron-right" size={16} />
                  </button>
                ))}
                <button type="button" onClick={() => choose(cardReaderName)}>
                  {cardReaderName}
                </button>
              </>
            )}
          </div>
        </div>
      </details>
    </div>
  );
}
