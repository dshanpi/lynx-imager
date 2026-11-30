const brandIcon = new URL('../../../src-tauri/icons/128x128.png', import.meta.url).href;

export function ImagerBrand({ dragRegion = false }: { dragRegion?: boolean }) {
  return (
    <div
      className="imager-wordmark"
      aria-label="LYNX Imager"
      data-tauri-drag-region={dragRegion ? 'deep' : undefined}
    >
      <img className="imager-brand-icon" src={brandIcon} alt="" width={29} height={29} draggable={false} />
      <strong>LYNX</strong>
      <span>Imager</span>
    </div>
  );
}
