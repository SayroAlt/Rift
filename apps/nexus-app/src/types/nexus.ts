export type DeviceType =
  | "desktop_windows"
  | "desktop_linux"
  | "mobile_ios"
  | "mobile_android";

export type TrustStatus = "pending" | "trusted" | "revoked";

export type TransportKind = "lan" | "wan" | "relay" | "offline";

export type SyncState =
  | "placeholder"
  | "streaming"
  | "pinned"
  | "synced"
  | "conflict"
  | "deleted";

export type PinPolicy = "none" | "pinned_offline" | "auto_offload";

export interface MeshNode {
  node_id: string;
  name: string;
  device_type: DeviceType;
  os_info: string;
  public_key_hex: string;
  trust_status: TrustStatus;
  last_transport: TransportKind;
  last_latency_ms: number | null;
  storage_quota_bytes: number;
  storage_used_bytes: number;
  storage_available_bytes: number;
  last_seen_at: string | null;
  paired_at: string;
}

export interface StoragePool {
  pool_id: string;
  owner_node_id: string;
  name: string;
  mount_prefix: string;
  local_path: string | null;
  quota_bytes: number;
  used_bytes: number;
  is_local: boolean;
  is_enabled: boolean;
  auto_offload_target: boolean;
}

export interface FileEntry {
  file_id: string;
  pool_id: string;
  virtual_path: string;
  parent_path: string;
  name: string;
  is_dir: boolean;
  size_bytes: number;
  mime_type: string | null;
  blake3_root_hash: string | null;
  owner_node_id: string;
  sync_state: SyncState;
  pin_policy: PinPolicy;
  modified_at: string;
}

export interface MeshSummary {
  total_nodes: number;
  online_nodes: number;
  total_pools: number;
  total_quota_bytes: number;
  total_used_bytes: number;
  indexed_files: number;
  unique_chunks: number;
  active_transfers: number;
}
