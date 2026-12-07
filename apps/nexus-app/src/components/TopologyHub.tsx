import { motion } from "framer-motion";
import {
  Activity,
  FolderPlus,
  HardDrive,
  Laptop,
  Link2,
  Monitor,
  Smartphone,
  Unlink,
  ExternalLink,
  Wifi,
  Globe,
  ShieldCheck,
} from "lucide-react";
import type { DashboardState, MeshNode } from "../types/nexus";
import { formatBytes, formatSpeed, shortNodeId } from "../lib/format";

interface Props {
  state: DashboardState;
  onNavigate: (tab: "topology" | "explorer" | "transfers" | "nodes") => void;
  onMountVfs: () => Promise<void>;
  onUnmountVfs: () => Promise<void>;
  onOpenExplorer: () => Promise<void>;
  mounting: boolean;
}

export function TopologyHub({
  state,
  onNavigate,
  onMountVfs,
  onUnmountVfs,
  onOpenExplorer,
  mounting,
}: Props) {
  const localNode = state.nodes.find((n) => n.node_id === state.local_node_id);
  const remoteNodes = state.nodes.filter((n) => n.node_id !== state.local_node_id);

  const totalQuota = Math.max(state.summary.total_quota_bytes, 0);
  const totalUsed = Math.max(state.summary.total_used_bytes, 0);
  const usedPct = totalQuota > 0 ? Math.min(100, (totalUsed / totalQuota) * 100) : 0;

  const latestBw = state.bandwidth_samples[state.bandwidth_samples.length - 1] ?? {
    upload_bps: 0,
    download_bps: 0,
  };
  const maxBw = Math.max(
    1024,
    ...state.bandwidth_samples.map((s) => Math.max(s.upload_bps, s.download_bps)),
  );

  const buildPolyline = (pick: (s: { upload_bps: number; download_bps: number }) => number) => {
    const samples = state.bandwidth_samples;
    if (samples.length < 2) return "0,56 300,56";
    return samples
      .map((s, i) => {
        const x = (i / (samples.length - 1)) * 300;
        const y = 56 - (pick(s) / maxBw) * 48;
        return `${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(" ");
  };

  return (
    <div className="space-y-5">
      {/* Top KPI Row */}
      <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
        <div className="nexus-card p-5 space-y-3">
          <div className="flex items-center justify-between text-xs text-zinc-400">
            <span className="flex items-center gap-2 font-medium text-zinc-200">
              <HardDrive className="w-4 h-4 text-cyan-400" />
              Espace Fusionné (Storage Pool)
            </span>
            <span className="font-mono text-cyan-300">{state.summary.total_pools} pool(s)</span>
          </div>
          <div className="flex items-baseline gap-2">
            <span className="text-2xl font-semibold tracking-tight">
              {formatBytes(totalQuota)}
            </span>
            <span className="text-xs text-zinc-400">
              alloués · {formatBytes(totalUsed)} utilisés
            </span>
          </div>
          <div className="h-2 rounded-full bg-zinc-900 overflow-hidden border border-white/[0.06]">
            <motion.div
              className="h-full bg-gradient-to-r from-cyan-400 to-violet-500"
              initial={{ width: 0 }}
              animate={{ width: `${usedPct}%` }}
              transition={{ duration: 0.5 }}
            />
          </div>
          {state.pools.length === 0 && (
            <button
              onClick={() => onNavigate("nodes")}
              className="text-xs text-cyan-400 hover:text-cyan-300 inline-flex items-center gap-1.5"
            >
              <FolderPlus className="w-3.5 h-3.5" />
              Partager un disque ou dossier local →
            </button>
          )}
        </div>

        <div className="nexus-card p-5 space-y-3">
          <div className="flex items-center justify-between text-xs text-zinc-400">
            <span className="flex items-center gap-2 font-medium text-zinc-200">
              <Activity className="w-4 h-4 text-violet-400" />
              Débit P2P temps réel
            </span>
            <span className="font-mono text-zinc-400">QUIC + XChaCha20</span>
          </div>
          <div className="flex items-center gap-5 text-xs font-mono">
            <div>
              <span className="text-zinc-500 block">DOWNLOAD</span>
              <span className="text-base font-semibold text-cyan-400">
                {formatSpeed(latestBw.download_bps)}
              </span>
            </div>
            <div>
              <span className="text-zinc-500 block">UPLOAD</span>
              <span className="text-base font-semibold text-violet-400">
                {formatSpeed(latestBw.upload_bps)}
              </span>
            </div>
          </div>
          <svg viewBox="0 0 300 60" className="w-full h-12 overflow-visible">
            <polyline
              fill="none"
              stroke="#06B6D4"
              strokeWidth="2"
              strokeLinecap="round"
              strokeLinejoin="round"
              points={buildPolyline((s) => s.download_bps)}
            />
            <polyline
              fill="none"
              stroke="#8B5CF6"
              strokeWidth="2"
              strokeLinecap="round"
              strokeLinejoin="round"
              strokeDasharray="4 3"
              points={buildPolyline((s) => s.upload_bps)}
            />
          </svg>
        </div>

        <div className="nexus-card p-5 flex flex-col justify-between gap-3">
          <div className="flex items-center justify-between text-xs">
            <span className="flex items-center gap-2 font-medium text-zinc-200">
              <HardDrive className="w-4 h-4 text-emerald-400" />
              Lecteur Virtuel ({state.vfs.mount_point})
            </span>
            <span
              className={`px-2 py-0.5 rounded-full text-[11px] font-mono border ${
                state.vfs.is_mounted
                  ? "bg-emerald-500/10 text-emerald-300 border-emerald-500/30"
                  : "bg-zinc-900 text-zinc-400 border-white/10"
              }`}
            >
              {state.vfs.is_mounted ? "MONTÉ" : "WEBDAV ACTIF"}
            </span>
          </div>
          <div className="text-[11px] font-mono text-zinc-400 truncate">
            {state.vfs.webdav_url}
          </div>
          <div className="flex items-center gap-2">
            {state.vfs.is_mounted ? (
              <button
                onClick={onUnmountVfs}
                disabled={mounting}
                className="flex-1 px-3 py-1.5 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-white/10 text-xs flex items-center justify-center gap-1.5"
              >
                <Unlink className="w-3.5 h-3.5" />
                Démonter
              </button>
            ) : (
              <button
                onClick={onMountVfs}
                disabled={mounting}
                className="flex-1 px-3 py-1.5 rounded-lg bg-cyan-500/15 hover:bg-cyan-500/25 border border-cyan-500/30 text-cyan-200 text-xs font-medium flex items-center justify-center gap-1.5"
              >
                <Link2 className="w-3.5 h-3.5" />
                {mounting ? "Montage..." : `Monter ${state.vfs.mount_point}`}
              </button>
            )}
            <button
              onClick={onOpenExplorer}
              title="Ouvrir dans l'Explorateur de fichiers"
              className="px-3 py-1.5 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-white/10 text-xs flex items-center gap-1.5"
            >
              <ExternalLink className="w-3.5 h-3.5" />
              Ouvrir
            </button>
          </div>
        </div>
      </div>

      {/* Interactive Live Topology Map */}
      <div className="nexus-card p-6 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-semibold text-zinc-100">
              Topologie du Maillage P2P (Temps réel)
            </h2>
            <p className="text-xs text-zinc-400">
              Identité locale Ed25519 :{" "}
              <span className="font-mono text-cyan-300">{state.local_fingerprint}</span> ·{" "}
              {state.summary.online_nodes}/{state.summary.total_nodes} nœud(s) en ligne
            </p>
          </div>
          <div className="flex items-center gap-3 text-[11px] font-mono">
            <span className="flex items-center gap-1.5 text-cyan-300">
              <span className="h-2 w-2 rounded-full bg-cyan-400 shadow-[0_0_8px_#06B6D4]" />
              LAN Direct
            </span>
            <span className="flex items-center gap-1.5 text-violet-300">
              <span className="h-2 w-2 rounded-full bg-violet-400 shadow-[0_0_8px_#8B5CF6]" />
              WAN QUIC / Relay
            </span>
          </div>
        </div>

        <div className="relative rounded-xl bg-zinc-950/80 border border-white/[0.06] p-6 min-h-[260px] flex flex-col items-center justify-center">
          <div className="grid grid-cols-1 md:grid-cols-3 gap-6 w-full items-center">
            {/* Local Node Card */}
            <div className="rounded-xl bg-cyan-500/[0.07] border border-cyan-500/30 p-4 space-y-2">
              <div className="flex items-center justify-between">
                <span className="inline-flex items-center gap-2 text-sm font-semibold text-zinc-100">
                  <Monitor className="w-4 h-4 text-cyan-400" />
                  {localNode?.name ?? state.device_name}
                </span>
                <span className="text-[10px] font-mono px-2 py-0.5 rounded-full bg-cyan-500/20 text-cyan-300">
                  CE PC
                </span>
              </div>
              <div className="text-[11px] font-mono text-zinc-400">
                ID: {shortNodeId(state.local_node_id)}
              </div>
              <div className="text-xs text-zinc-300">
                {state.pools.filter((p) => p.is_local).length} disque(s)/dossier(s) partagé(s)
              </div>
            </div>

            {/* Center Mesh Link Indicator */}
            <div className="flex flex-col items-center justify-center gap-2 text-center">
              <div className="w-full h-[2px] bg-gradient-to-r from-cyan-400 via-violet-400 to-cyan-400 opacity-70" />
              <div className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full bg-zinc-900 border border-white/10 text-[11px] font-mono text-zinc-300">
                <ShieldCheck className="w-3.5 h-3.5 text-emerald-400" />
                iroh QUIC · E2EE Actif
              </div>
              {state.lan_peers.length > 0 && (
                <button
                  onClick={() => onNavigate("nodes")}
                  className="text-[11px] text-cyan-400 hover:text-cyan-300 underline"
                >
                  {state.lan_peers.length} PC détecté(s) sur le Wi-Fi/LAN →
                </button>
              )}
            </div>

            {/* Remote Paired Nodes */}
            <div className="space-y-2.5">
              {remoteNodes.length === 0 ? (
                <div className="rounded-xl border border-dashed border-white/15 p-4 text-center space-y-2">
                  <p className="text-xs text-zinc-400">Aucun autre PC connecté pour l&apos;instant.</p>
                  <button
                    onClick={() => onNavigate("nodes")}
                    className="px-3 py-1.5 rounded-lg bg-violet-500/20 hover:bg-violet-500/30 border border-violet-500/40 text-violet-200 text-xs font-medium"
                  >
                    Connecter mon autre PC →
                  </button>
                </div>
              ) : (
                remoteNodes.map((peer) => <PeerNodeMiniCard key={peer.node_id} peer={peer} />)
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

function PeerNodeMiniCard({ peer }: { peer: MeshNode }) {
  const isLan = peer.last_transport === "lan";
  const isOnline = peer.last_transport !== "offline" && peer.trust_status === "trusted";
  const Icon =
    peer.device_type === "mobile_ios" || peer.device_type === "mobile_android"
      ? Smartphone
      : Laptop;

  return (
    <div
      className={`rounded-xl p-3.5 border transition-colors ${
        isOnline
          ? isLan
            ? "bg-cyan-500/[0.06] border-cyan-500/30"
            : "bg-violet-500/[0.06] border-violet-500/30"
          : "bg-zinc-900/60 border-white/[0.07]"
      }`}
    >
      <div className="flex items-center justify-between gap-2">
        <span className="inline-flex items-center gap-2 text-xs font-semibold text-zinc-100">
          <Icon className={`w-4 h-4 ${isLan ? "text-cyan-400" : "text-violet-400"}`} />
          {peer.name}
        </span>
        <span
          className={`inline-flex items-center gap-1 text-[10px] font-mono px-2 py-0.5 rounded-full ${
            !isOnline
              ? "bg-zinc-800 text-zinc-400"
              : isLan
                ? "bg-cyan-500/20 text-cyan-300"
                : "bg-violet-500/20 text-violet-300"
          }`}
        >
          {isLan ? <Wifi className="w-3 h-3" /> : <Globe className="w-3 h-3" />}
          {peer.last_transport.toUpperCase()}
          {peer.last_latency_ms != null && isOnline ? ` · ${peer.last_latency_ms}ms` : ""}
        </span>
      </div>
      <div className="mt-1.5 flex items-center justify-between text-[11px] text-zinc-400 font-mono">
        <span>{shortNodeId(peer.node_id)}</span>
        <span>{formatBytes(peer.storage_quota_bytes)} partagés</span>
      </div>
    </div>
  );
}
