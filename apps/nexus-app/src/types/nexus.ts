export type DeviceType =
  | "desktop_windows"
  | "desktop_linux"
  | "mobile_ios"
  | "mobile_android";

export type TransportKind = "lan" | "wan" | "relay" | "offline";
export type TrustStatus = "pending" | "trusted" | "revoked";

export interface MeshNode {
  node_id: string;
  name: string;
  device_type: DeviceType;
  os_info: string;
  public_key_hex: string;
  iroh_node_addr_json: string | null;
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
  created_at: string;
  updated_at: string;
}

export interface NodePermission {
  permission_id: string;
  node_id: string;
  pool_id: string;
  path_pattern: string;
  can_read: boolean;
  can_write: boolean;
  can_delete: boolean;
  can_pin: boolean;
}

export interface RemoteDirEntry {
  name: string;
  rel_path: string;
  virtual_path: string;
  pool_id: string;
  owner_node_id: string;
  is_dir: boolean;
  size_bytes: number;
  modified_at: string;
  is_pinned: boolean;
  is_local: boolean;
}

export interface TransferRecord {
  transfer_id: string;
  file_id: string | null;
  virtual_path: string;
  source_node_id: string;
  target_node_id: string;
  direction: "upload" | "download" | "quick_drop" | "auto_offload";
  transport: TransportKind;
  status: "queued" | "active" | "paused" | "completed" | "failed" | "cancelled";
  total_bytes: number;
  transferred_bytes: number;
  avg_speed_bps: number;
  error_message: string | null;
  started_at: string | null;
  completed_at: string | null;
  created_at: string;
}

export interface ClipboardItem {
  clip_id: string;
  origin_node_id: string;
  content_type: "text" | "image_png" | "url" | "file_ref";
  payload_text: string | null;
  payload_hash: string;
  size_bytes: number;
  created_at: string;
}

export interface DiscoveredLanPeer {
  node_id: string;
  device_name: string;
  ip: string;
  port: number;
  endpoint_addr_json: string;
  last_seen_unix: number;
}

export interface BandwidthSample {
  timestamp_unix: number;
  upload_bps: number;
  download_bps: number;
}

export interface VfsStatus {
  running: boolean;
  webdav_url: string;
  mount_point: string;
  is_mounted: boolean;
  last_message: string;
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

export interface DashboardState {
  app: string;
  version: string;
  device_name: string;
  local_node_id: string;
  local_fingerprint: string;
  endpoint_addr_json: string;
  summary: MeshSummary;
  nodes: MeshNode[];
  pools: StoragePool[];
  lan_peers: DiscoveredLanPeer[];
  bandwidth_samples: BandwidthSample[];
  vfs: VfsStatus;
}

export interface LocalDriveInfo {
  path: string;
  label: string;
}

export interface PairingTicketInfo {
  code: string;
  ticket_uri: string;
  endpoint_addr_json: string;
  node_id: string;
  fingerprint: string;
  expires_at: string;
}
