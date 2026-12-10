import { AnimatePresence } from 'framer-motion';
import { useEffect, useRef } from 'react';
import companyLogo from '../../../assets/branding/100ask-logo.svg?url';
import { LynxIcon } from '../../CoreUI';
import { platformId, type FlashPlatform, type SavedPlatforms } from './imagerHistory';
import { ProductCatalog } from './ProductCatalog';
import { SavedPlatformActions } from './SavedPlatformActions';
import { SavedPlatformRow } from './SavedPlatformRow';
import { attachVelocityLean } from './velocityLean';
import './FlashHome.css';

type Props = {
  platforms: SavedPlatforms;
  wizardBusy: boolean;
  onOpenPlatform: (platform: FlashPlatform) => void;
  onAddPlatform: () => void;
  onRemovePlatforms: (ids: readonly string[]) => void;
  onChangePlatformCapacity: (capacity: number) => void;
  onManual: () => void;
  onQuick: () => void;
  onOpenMcp: () => void;
};

export function FlashHome({
  platforms,
  wizardBusy,
  onOpenPlatform,
  onAddPlatform,
  onRemovePlatforms,
  onChangePlatformCapacity,
  onManual,
  onQuick,
  onOpenMcp,
}: Props) {
  const { items } = platforms;
  const viewportRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  useEffect(() => {
    const viewport = viewportRef.current;
    const list = listRef.current;
    if (viewport && list) return attachVelocityLean(viewport, list);
  }, []);
  return (
    <section className="station-panel flash-home" aria-label="烧录工作台">
      <div className="flash-home-main">
        <header className="home-heading">
          <h1>烧录工作台</h1>
          <img src={companyLogo} alt="百问网 100ASK" width={116} height={29} />
        </header>
        <div className="home-methods">
          <div className="home-entry-stack">
            <section className="home-method home-entry" aria-labelledby="home-manual-title">
              <div className="method-heading">
                <h2 id="home-manual-title">
                  <LynxIcon name="task" size={20} />
                  单台设备烧录
                </h2>
              </div>
              <p>通过 USB 烧录开发板，或用读卡器写入 TF / SD 卡。</p>
              <div className="method-actions">
                <button type="button" className="home-primary" onClick={onManual}>
                  <LynxIcon name="play" size={16} />
                  进入烧录向导
                </button>
                <button type="button" onClick={onQuick}>
                  选择烧录设备
                </button>
              </div>
            </section>
            <section className="home-method home-entry" aria-labelledby="home-mcp-title">
              <div className="method-heading">
                <h2 id="home-mcp-title">
                  <LynxIcon name="terminal" size={20} />
                  MCP 烧录接口
                </h2>
              </div>
              <p>连接外部 Agent，通过已授权的端口自动烧录。</p>
              <div className="method-actions">
                <button type="button" className="home-primary" onClick={onOpenMcp}>
                  <LynxIcon name="chevron-right" size={16} />
                  打开 MCP 接口
                </button>
              </div>
            </section>
          </div>
          <section className="home-method saved-platforms" aria-labelledby="saved-platforms-title">
            <div className="method-heading saved-platform-heading">
              <h2 id="saved-platforms-title">
                <LynxIcon name="save" size={20} />
                已保存的烧录配置
              </h2>
              <small role="status">{items.length} 条</small>
            </div>
            <div className="saved-platform-list" ref={viewportRef}>
              <div className="saved-platform-clip">
                <ul ref={listRef} aria-label="已保存的烧录平台">
                  <AnimatePresence initial={false}>
                    {items.map((platform) => (
                      <SavedPlatformRow
                        key={platformId(platform)}
                        platform={platform}
                        wizardBusy={wizardBusy}
                        onOpen={() => onOpenPlatform(platform)}
                        onRemove={() => onRemovePlatforms([platformId(platform)])}
                      />
                    ))}
                  </AnimatePresence>
                </ul>
              </div>
            </div>
            {items.length === 0 && (
              <p className="saved-platform-note">
                保存芯片、板型和目标介质，下次直接进入镜像选择。
              </p>
            )}
            <SavedPlatformActions
              platforms={platforms}
              wizardBusy={wizardBusy}
              onAdd={onAddPlatform}
              onCapacityChange={onChangePlatformCapacity}
              onRemove={onRemovePlatforms}
            />
          </section>
        </div>
      </div>
      <ProductCatalog />
    </section>
  );
}
