import { useRef, useState, type MouseEvent, type PointerEvent } from 'react';
import { isTauri } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';
import { LynxIcon } from '../../CoreUI';
import { useTheme } from '../../Themes';
import { ChipPlatformWall } from './ChipPlatformWall';
import catalog from './productWallCatalog.json';
import './ProductCatalog.css';

type Platform = (typeof catalog)[number];
type Product = Platform['products'][number];
const chipTiles = catalog.map(({ chip, vendor }) => ({ id: chip, label: chip, detail: vendor }));

// Local thumbnails and store URLs come from https://100ask.net/hardware/.
const cover = (product: Product) =>
  new URL(`./product-art/${product.id}.webp`, import.meta.url).href;

function updateTouchPress(event: PointerEvent<HTMLAnchorElement>) {
  if (event.pointerType === 'touch' && event.isPrimary) {
    event.currentTarget.toggleAttribute('data-touch-pressed', event.type === 'pointerdown');
  }
}

export function ProductCatalog() {
  const [platform, setPlatform] = useState<Platform | null>(null);
  const [shopError, setShopError] = useState('');
  const [listOpen, setListOpen] = useState(false);
  const [paused, setPaused] = useState(false);
  const listToggle = useRef<HTMLButtonElement>(null);
  const section = useRef<HTMLElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const { isDark } = useTheme();

  function chipButton(chip: string) {
    return section.current?.querySelector<HTMLButtonElement>(`[data-chip="${CSS.escape(chip)}"]`);
  }

  function showProducts(chip: Platform, keyboard: boolean) {
    setShopError('');
    setPlatform(chip);
    requestAnimationFrame(() => {
      if (section.current) section.current.scrollTop = 0;
      if (keyboard) title.current?.focus({ preventScroll: true });
    });
  }

  function showChips(chip: Platform, keyboard: boolean) {
    setShopError('');
    setPlatform(null);
    requestAnimationFrame(() => {
      const button = listOpen ? chipButton(chip.chip) : null;
      if (keyboard) (button ?? listToggle.current)?.focus({ preventScroll: true });
      button?.scrollIntoView({ block: 'nearest' });
    });
  }

  function openShop(event: MouseEvent<HTMLAnchorElement>, product: Product) {
    if (!isTauri()) return;
    event.preventDefault();
    setShopError('');
    void openUrl(product.shopUrl).catch(() => setShopError(product.name));
  }

  return (
    <section
      className="product-catalog"
      data-view={platform ? 'products' : 'chips'}
      aria-labelledby="product-catalog-title"
      ref={section}
    >
      {platform ? (
        <header className="catalog-heading">
          <button
            className="catalog-back"
            type="button"
            aria-label="返回芯片平台"
            onClick={(event) => showChips(platform, event.detail === 0)}
          >
            <LynxIcon name="arrow-left" size={16} />
          </button>
          <div>
            <h2 ref={title} tabIndex={-1} id="product-catalog-title">
              {platform.chip} 产品
            </h2>
            <p>
              {platform.vendor} · {platform.products.length} 款产品
            </p>
          </div>
        </header>
      ) : (
        <h2 className="studio-sr" ref={title} tabIndex={-1} id="product-catalog-title">
          芯片平台
        </h2>
      )}

      {platform ? (
        <ul
          className="catalog-products"
          data-layout={platform.products.length <= 2 ? 'compact' : 'grid'}
          aria-label="产品列表"
        >
          {platform.products.map((product) => (
            <li key={product.id}>
              <a
                className="catalog-product-card"
                href={product.shopUrl}
                target="_blank"
                rel="noreferrer"
                aria-label={`${product.name}，立即购买`}
                onClick={(event) => openShop(event, product)}
                onPointerDown={updateTouchPress}
                onPointerUp={updateTouchPress}
                onPointerCancel={updateTouchPress}
                onLostPointerCapture={updateTouchPress}
              >
                <span className="catalog-product-photo">
                  <img src={cover(product)} alt="" />
                </span>
                <span className="catalog-product-copy">
                  <strong>{product.name}</strong>
                  <span className="catalog-store">
                    立即购买 <span aria-hidden="true">↗</span>
                  </span>
                </span>
              </a>
            </li>
          ))}
        </ul>
      ) : (
        <div className="catalog-chip-browser" data-view={listOpen ? 'list' : 'wall'}>
          <div className="catalog-chip-tools">
            {!listOpen && (
              <button
                type="button"
                aria-label={paused ? '播放图块动画' : '暂停图块动画'}
                title={paused ? '播放图块动画' : '暂停图块动画'}
                onClick={() => setPaused(!paused)}
              >
                <LynxIcon name={paused ? 'play' : 'pause'} size={16} />
              </button>
            )}
            <button
              type="button"
              ref={listToggle}
              aria-label={listOpen ? '返回图块墙' : '按型号选择芯片'}
              title={listOpen ? '返回图块墙' : '按型号选择芯片'}
              aria-controls="catalog-chip-list"
              aria-expanded={listOpen}
              onClick={() => setListOpen(!listOpen)}
            >
              <LynxIcon name={listOpen ? 'board' : 'list'} size={16} />
            </button>
          </div>
          {!listOpen && (
            <ChipPlatformWall
              items={chipTiles}
              isDark={isDark}
              paused={paused}
              onPick={(item) => {
                const chip = catalog.find(({ chip }) => chip === item.id);
                if (chip) showProducts(chip, false);
              }}
            />
          )}
          <ul
            id="catalog-chip-list"
            className="catalog-chips"
            aria-label="芯片列表"
            hidden={!listOpen}
          >
            {catalog.map((chip) => (
              <li key={chip.chip}>
                <button
                  className="catalog-chip-card"
                  type="button"
                  data-chip={chip.chip}
                  onClick={(event) => showProducts(chip, event.detail === 0)}
                >
                  <LynxIcon name="board" size={20} />
                  <span>
                    <strong>{chip.chip}</strong>
                    <small>{chip.vendor}</small>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
      {shopError && (
        <p className="catalog-error" role="alert">
          无法打开「{shopError}」的店铺链接，请重试。
        </p>
      )}
    </section>
  );
}
