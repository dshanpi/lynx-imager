import type { IpcCommandSpec } from '../Types';
import type { Ch347Device, SerialIdentity } from '../Commands';

export interface StationRecipe {
  name: string;
  model: string;
  chipModel?: string;
  medium: string;
  kind: string;
  image: string;
  deviceId: number | null;
  candidateId?: string;
  options: object;
}
export interface DebugBoard {
  id: string;
  name: string;
  serial: SerialIdentity | null;
  power: StationPowerBinding | null;
}
export interface BoardTarget {
  product: string;
  board: string;
}
export interface StationPort {
  boards: Record<string, DebugBoard[]>;
  physical?: string;
  routes: Record<string, string>;
  observedRoutes?: Record<string, string>;
  factoryRoutes?: Record<string, string>;
  selected: string;
  enabled: boolean;
  agentFlash: boolean;
  agentBind: boolean;
}
export interface StationPowerBinding {
  controllerId: string;
  gpio: number;
  activeHigh: boolean;
  agentControl: boolean;
}
export interface StationCandidate {
  key: string;
  physical: string;
  label: string;
}
export interface StationDeviceTarget {
  key: string;
  physical: string;
  vid: number;
  pid: number;
  mode: string;
  chip: string;
}
export interface StationDeviceChoice {
  label: string;
  location: string;
  target: StationDeviceTarget;
  modelVerified: boolean;
}
export interface OnlinePort {
  physical: string;
  location: string;
  name: string | null;
  vendor: string;
  model: string | null;
}
export interface RecentSingleTarget {
  name: string;
  binding: string;
  kind: string;
  finishedAt: number;
  locationLabel?: string;
  model?: string;
  medium?: string;
  image?: string;
}
export interface StationSlot {
  binding: string;
  status: string;
  detail: string;
  progress: number | null;
}
export interface StationSnapshot {
  deviceFlashGrants?: string[];
  powerControlEnabled: boolean;
  recipes: Record<string, StationRecipe>;
  ports: Record<string, StationPort>;
  reservedPorts: string[];
  lastProduct: string;
  batchCapacity: number;
  busy: string[];
  batch: null | {
    id: string;
    recipe: string;
    accepting: boolean;
    ready: boolean;
    slots: Record<string, StationSlot>;
    message: string;
  };
  endpoint: string | null;
  token: string | null;
  mcpStartupPort: number | null;
  mcpStartupError: string | null;
  historyCleanupDays: number | null;
  lanEnabled: boolean;
  lanEndpoint: string | null;
  lanError: string | null;
}
export interface StationFilter {
  port?: string;
  product?: string;
  batch?: string;
  status?: string;
  id?: string;
  offset?: number;
  actor?: string;
  query?: string;
  limit?: number;
}
export interface StationJob {
  id: string;
  batch: string | null;
  port: string;
  product: string;
  actor: string;
  image: string;
  sha: string;
  started: number;
  finished: number | null;
  status: string;
  detail: string;
  native: string | null;
  progress: number | null;
  phase: string | null;
}
export interface StationActivity {
  authorizedProducts?: number;
  endpoint: string | null;
  authorizedPorts: number;
  lastClient: { name: string; at: number } | null;
  lastRejection: { port: string; reason: string; at: number } | null;
  jobs: StationJob[];
}
export type StationClearScope = 'history' | 'ports' | 'all';

export interface StationCommands {
  station_clear_user_data: IpcCommandSpec<{ scope: StationClearScope }, void>;
  station_set_history_cleanup: IpcCommandSpec<{ days: number | null }, void>;
  station_run_due_history_cleanup: IpcCommandSpec<Record<string, never>, number | null>;
  station_activity: IpcCommandSpec<Record<string, never>, StationActivity>;
  station_recipe: IpcCommandSpec<{ recipe: StationRecipe; createOnly?: boolean }, void>;
  station_state: IpcCommandSpec<Record<string, never>, StationSnapshot>;
  station_online_ports: IpcCommandSpec<Record<string, never>, OnlinePort[]>;
  station_recent_single_ports: IpcCommandSpec<Record<string, never>, RecentSingleTarget[]>;
  station_scan: IpcCommandSpec<{ recipe: string }, StationCandidate[]>;
  station_device_scan: IpcCommandSpec<{ product: string }, StationDeviceChoice[]>;
  station_device_grant: IpcCommandSpec<{ recipe: StationRecipe; enabled: boolean }, void>;
  station_device_flash: IpcCommandSpec<{ recipe: StationRecipe; target: StationDeviceTarget; image?: string }, string>;
  station_port: IpcCommandSpec<
    {
      setup: {
        name: string;
        recipe: string;
        binding: string;
        enabled: boolean;
        agentFlash: boolean;
        agentBind: boolean;
        additionalRecipes?: string[];
        createOnly?: boolean;
      };
    },
    void
  >;
  station_port_enabled: IpcCommandSpec<{ name: string; enabled: boolean }, void>;
  station_port_select: IpcCommandSpec<{ name: string; recipe: string }, void>;
  station_debug_board: IpcCommandSpec<{ name: string; physical: string; product: string; label: string; remove?: string }, void>;
  station_bind_serial: IpcCommandSpec<{ name: string; physical: string; target: BoardTarget; expected: SerialIdentity | null; serial: SerialIdentity | null }, void>;
  station_set_power_control: IpcCommandSpec<{ enabled: boolean }, void>;
  station_power_controllers: IpcCommandSpec<undefined, Ch347Device[]>;
  station_bind_power: IpcCommandSpec<{ name: string; physical: string; target: BoardTarget; expected: StationPowerBinding | null; binding: StationPowerBinding | null }, void>;
  station_power: IpcCommandSpec<{ name: string; target: BoardTarget; expected: StationPowerBinding; action: 'on' | 'off' }, void>;
  station_forget: IpcCommandSpec<{ name: string }, void>;
  station_jobs: IpcCommandSpec<{ filter: StationFilter }, StationJob[]>;
  station_flash: IpcCommandSpec<
    { port: string; image?: string; expected?: { recipe: StationRecipe; binding: string } },
    string
  >;
  station_batch_start: IpcCommandSpec<{ recipe: string }, string>;
  station_batch_expand: IpcCommandSpec<{ slots: number }, void>;
  station_batch_reduce: IpcCommandSpec<{ slots: number; expectedSlots: number }, void>;
  station_batch_stop: IpcCommandSpec<Record<string, never>, void>;
  station_mcp: IpcCommandSpec<{ enable: boolean; port: number }, void>;
  station_mcp_startup: IpcCommandSpec<{ port: number | null }, void>;
  station_mcp_lan: IpcCommandSpec<{ enabled: boolean }, void>;
}
