import type { CSSProperties } from 'react';
import type { useTheme } from '../../Themes';

export function workspacePalette(currentColors: ReturnType<typeof useTheme>['currentColors']) {
  return {
    '--color-background': currentColors.base,
    '--color-surface': currentColors.mantle,
    '--color-sidebar': currentColors.mantle,
    '--color-subtle': currentColors.crust,
    '--color-text': currentColors.text,
    '--color-muted': currentColors.subtext0,
    '--color-brand': currentColors.accentInk ?? currentColors.accent,
    '--color-primary': currentColors.accent,
    '--color-on-primary': currentColors.accentText,
    '--color-selected': currentColors.interactiveActive,
    '--color-selection-line': currentColors.accent,
    '--color-focus': currentColors.accentInk ?? currentColors.accent,
    '--color-border': currentColors.border,
    '--color-divider': currentColors.surface1,
    '--color-control-border': currentColors.overlay1,
    '--color-connected': currentColors.success,
    '--color-error': currentColors.error,
    '--color-warning': currentColors.warning,
    '--flash-progress': currentColors.flashProgress ?? currentColors.accent,
    '--flash-progress-text': currentColors.flashProgressText ?? currentColors.accent,
    '--color-chart-cpu': currentColors.accent,
    '--color-chart-memory': currentColors.subtext0,
  } as CSSProperties;
}
