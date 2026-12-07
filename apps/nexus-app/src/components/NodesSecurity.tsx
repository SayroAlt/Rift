import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Check,
  Copy,
  FolderOpen,
  HardDrive,
  KeyRound,
  Link2,
  Plus,
  QrCode,
  ShieldAlert,
  ShieldCheck,
  Trash2,
  Wifi,
} from "lucide-react";
import type {
  DashboardState,
  LocalDriveInfo,
  NodePermission,
  PairingTicketInfo,
} from "../types/nexus";
import { formatBytes, shortNodeId } from "../lib/format";

interface Props {
  state: DashboardState;
  onNotify: (msg: string, isError?: boolean) => void;
  onRefreshDashboard: () => Promise<void>;
}

export function NodesSecurity({ state, onNotify, onRefreshDashboard }: Props) {
  const [drives, setDrives] = useState<LocalDriveInfo[]>([]);
  const [poolName, setPoolName] = useState("Disque Partagé");
  const [poolPath, setPoolPath] = useState("");
  const [poolPrefix, setPoolPrefix] = useState("/Disque-1");
  const [quotaGb, setQuotaGb] = useState(250);
  const [autoOffload, setAutoOffload] = useState(false);
  const [addingPool, setAddingPool] = useState(false);

  const [ticket, setTicket] = useState<PairingTicketInfo | null>(null);
  const [copiedTicket, setCopiedTicket] = useState(false);
  const [remoteTicketInput, setRemoteTicketInput] = useState("");
  const [lanCodeInput, setLanCodeInput] = useState("");
  const [pairing, setPairing] = useState(false);

  const [permissions, setPermissions] = useState<NodePermission[]>([]);

  useEffect(() => {
    invoke<LocalDriveInfo[]>("list_local_drives")
      .then((d) => setDrives(d))
      .catch(() => {});
    invoke<NodePermission[]>("list_permissions")
      .then((p) => setPermissions(p))
      .catch(() => {});
  }, [state.nodes.length, state.pools.length]);

  const handlePickFolder = async () => {
    try {
      const folder = await invoke<string | null>("pick_folder_dialog");
      if (folder) {
        setPoolPath(folder);
        const seg = folder.split(/[/\\]/).filter(Boolean).pop() ?? "Disque";
        const clean = seg.replace(/[^a-zA-Z0-9_-]/g, "");
        setPoolName(seg);
        setPoolPrefix(`/${clean || "Partage"}`);
      }
    } catch (e) {
      onNotify(`Sélection dossier impossible : ${e}`, true);
    }
  };

  const handleSelectDrive = (d: LocalDriveInfo) => {
    setPoolPath(d.path);
    const letter = d.path.replace(/[^a-zA-Z]/g, "") || "Disk";
    setPoolName(`Disque ${letter}`);
    setPoolPrefix(`/Disque-${letter}`);
  };

  const handleAddPool = async () => {
    if (!poolPath.trim()) {
      onNotify("Choisissez d'abord un disque ou un dossier local", true);
      return;
    }
    setAddingPool(true);
    try {
      await invoke("add_storage_pool", {
        name: poolName.trim() || "Mon Disque",
        localPath: poolPath.trim(),
        mountPrefix: poolPrefix.trim() || "/Disque",
        quotaGb,
        autoOffloadTarget: autoOffload,
      });
      onNotify(`Disque/dossier "${poolName}" partagé sur le réseau P2P !`);
      setPoolPath("");
      await onRefreshDashboard();
    } catch (e) {
      onNotify(`Erreur partage disque : ${e}`, true);
    } finally {
      setAddingPool(false);
    }
  };

  const handleRemovePool = async (poolId: string) => {
    try {
      await invoke("remove_storage_pool", { poolId });
      onNotify("Pool retiré du partage");
      await onRefreshDashboard();
    } catch (e) {
      onNotify(`Erreur suppression pool : ${e}`, true);
    }
  };

  const handleGenerateTicket = async () => {
    try {
      const t = await invoke<PairingTicketInfo>("generate_pairing_ticket");
      setTicket(t);
      onNotify(`Ticket d'appairage généré (Code: ${t.code})`);
    } catch (e) {
      onNotify(`Erreur génération ticket : ${e}`, true);
    }
  };

  const handleCopyTicket = async () => {
    if (!ticket) return;
    await navigator.clipboard.writeText(ticket.ticket_uri);
    setCopiedTicket(true);
    onNotify("Ticket rift://pair/... copié ! Collez-le sur l'autre PC.");
    setTimeout(() => setCopiedTicket(false), 2000);
  };

  const handlePairTicket = async () => {
    if (!remoteTicketInput.trim()) {
      onNotify("Collez le ticket rift://pair/... généré sur l'autre PC", true);
      return;
    }
    setPairing(true);
    try {
      const node = await invoke<{ name: string }>("pair_with_peer", {
        ticketOrAddr: remoteTicketInput.trim(),
        codeOverride: null,
      });
      setRemoteTicketInput("");
      onNotify(`Connecté avec succès à "${node.name}" ! Ses disques partagés sont maintenant accessibles.`);
      await onRefreshDashboard();
    } catch (e) {
      onNotify(`Échec appairage P2P : ${e}`, true);
    } finally {
      setPairing(false);
    }
  };

  const handlePairLanPeer = async (addrJson: string) => {
    if (!addrJson) {
      onNotify("Utilisez le ticket complet rift://pair/... pour cet appareil", true);
      return;
    }
    if (!lanCodeInput.trim()) {
      onNotify("Entrez le code à 6 chiffres affiché sur l'autre PC", true);
      return;
    }
    setPairing(true);
    try {
      const node = await invoke<{ name: string }>("pair_with_peer", {
        ticketOrAddr: addrJson,
        codeOverride: lanCodeInput.trim(),
      });
      setLanCodeInput("");
      onNotify(`Connecté en LAN à "${node.name}" !`);
      await onRefreshDashboard();
    } catch (e) {
      onNotify(`Échec connexion LAN : ${e}`, true);
    } finally {
      setPairing(false);
    }
  };

  const handleToggleTrust = async (nodeId: string, currentlyRevoked: boolean) => {
    try {
      await invoke("set_peer_trust", { nodeId, revoked: !currentlyRevoked });
      onNotify(currentlyRevoked ? "Accès rétabli" : "Clé révoquée (Zero-Trust)");
      await onRefreshDashboard();
    } catch (e) {
      onNotify(`Erreur : ${e}`, true);
    }
  };

  const handleTogglePerm = async (
    nodeId: string,
    poolId: string,
    field: "can_read" | "can_write" | "can_delete",
  ) => {
    const existing = permissions.find((p) => p.node_id === nodeId && p.pool_id === poolId) ?? {
      can_read: true,
      can_write: true,
      can_delete: false,
      can_pin: true,
    };
    const next = {
      ...existing,
      [field]: !existing[field],
    };
    try {
      await invoke("set_permission", {
        nodeId,
        poolId,
        canRead: next.can_read,
        canWrite: next.can_write,
        canDelete: next.can_delete,
        canPin: next.can_pin,
      });
      const updated = await invoke<NodePermission[]>("list_permissions");
      setPermissions(updated);
      onNotify("Permissions mises à jour");
    } catch (e) {
      onNotify(`Erreur permissions : ${e}`, true);
    }
  };

  const localPools = state.pools.filter((p) => p.is_local);
  const remotePeers = state.nodes.filter((n) => n.node_id !== state.local_node_id);

  return (
    <div className="space-y-5">
      {/* SECTION 1: Share a Real Local Disk / Folder */}
      <div className="nexus-card p-5 space-y-4">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-sm font-semibold flex items-center gap-2">
              <HardDrive className="w-4 h-4 text-cyan-400" />
              1. Connecter &amp; Partager un Disque ou Dossier de ce PC
            </h2>
            <p className="text-xs text-zinc-400">
              Choisissez un disque entier (ex: D:\) ou un dossier : il deviendra immédiatement
              accessible depuis votre autre PC dans l&apos;Explorateur et sur le lecteur Z:\.
            </p>
          </div>
        </div>

        {/* Quick Drive Buttons */}
        {drives.length > 0 && (
          <div className="flex flex-wrap gap-2">
            {drives.map((d) => (
              <button
                key={d.path}
                onClick={() => handleSelectDrive(d)}
                className={`px-3 py-1.5 rounded-lg border text-xs font-mono transition-colors ${
                  poolPath === d.path
                    ? "bg-cyan-500/20 border-cyan-500/50 text-cyan-200"
                    : "bg-zinc-950 border-white/10 text-zinc-300 hover:border-cyan-500/30"
                }`}
              >
                {d.label}
              </button>
            ))}
            <button
              onClick={handlePickFolder}
              className="px-3 py-1.5 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-white/15 text-xs text-zinc-200 inline-flex items-center gap-1.5"
            >
              <FolderOpen className="w-3.5 h-3.5 text-cyan-400" />
              Parcourir un dossier...
            </button>
          </div>
        )}

        <div className="grid grid-cols-1 md:grid-cols-4 gap-3 text-xs">
          <div className="md:col-span-2 space-y-1">
            <label className="text-zinc-400">Chemin physique sur ce PC</label>
            <input
              value={poolPath}
              onChange={(e) => setPoolPath(e.target.value)}
              placeholder="Ex: D:\ ou E:\Partage"
              className="w-full px-3 py-2 rounded-lg bg-zinc-950 border border-white/10 font-mono text-zinc-100 focus:outline-none focus:border-cyan-500/50"
            />
          </div>
          <div className="space-y-1">
            <label className="text-zinc-400">Nom affiché</label>
            <input
              value={poolName}
              onChange={(e) => setPoolName(e.target.value)}
              className="w-full px-3 py-2 rounded-lg bg-zinc-950 border border-white/10 text-zinc-100 focus:outline-none focus:border-cyan-500/50"
            />
          </div>
          <div className="space-y-1">
            <label className="text-zinc-400">Quota alloué ({quotaGb} Go)</label>
            <input
              type="range"
              min={10}
              max={4000}
              step={10}
              value={quotaGb}
              onChange={(e) => setQuotaGb(Number(e.target.value))}
              className="w-full accent-cyan-400 mt-2"
            />
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3">
          <label className="inline-flex items-center gap-2 text-xs text-zinc-400 cursor-pointer">
            <input
              type="checkbox"
              checked={autoOffload}
              onChange={(e) => setAutoOffload(e.target.checked)}
              className="accent-cyan-400"
            />
            Cible Auto-Offload mobile (sauvegarde photos/vidéos Wi-Fi)
          </label>
          <button
            onClick={handleAddPool}
            disabled={addingPool || !poolPath.trim()}
            className="px-4 py-2 rounded-lg bg-cyan-500/20 hover:bg-cyan-500/30 disabled:opacity-40 border border-cyan-500/40 text-cyan-200 text-xs font-medium inline-flex items-center gap-1.5"
          >
            <Plus className="w-4 h-4" />
            {addingPool ? "Partage en cours..." : "Partager ce disque sur le Mesh"}
          </button>
        </div>

        {localPools.length > 0 && (
          <div className="pt-3 border-t border-white/[0.06] space-y-2">
            <div className="text-[11px] font-mono text-zinc-500 uppercase">
              Disques locaux actuellement partagés ({localPools.length})
            </div>
            {localPools.map((p) => (
              <div
                key={p.pool_id}
                className="flex items-center justify-between gap-3 px-3.5 py-2.5 rounded-lg bg-zinc-950/80 border border-white/[0.06] text-xs"
              >
                <div className="min-w-0">
                  <div className="font-medium text-zinc-100">
                    {p.name}{" "}
                    <span className="font-mono text-cyan-400 text-[11px]">{p.mount_prefix}</span>
                  </div>
                  <div className="font-mono text-[11px] text-zinc-500 truncate">
                    {p.local_path} · Quota {formatBytes(p.quota_bytes)}
                  </div>
                </div>
                <button
                  onClick={() => handleRemovePool(p.pool_id)}
                  className="p-1.5 rounded hover:bg-red-500/20 text-zinc-400 hover:text-red-300"
                  title="Retirer du partage"
                >
                  <Trash2 className="w-4 h-4" />
                </button>
              </div>
            ))}
          </div>
        )}
      </div>

      {/* SECTION 2: Zero-Config P2P Pairing (PC 1 <-> PC 2) */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        {/* Generate Pairing Ticket (Host PC) */}
        <div className="nexus-card p-5 space-y-4">
          <div className="flex items-center justify-between">
            <h2 className="text-sm font-semibold flex items-center gap-2">
              <QrCode className="w-4 h-4 text-cyan-400" />
              2A. Inviter un autre PC (Générer un Ticket)
            </h2>
            <button
              onClick={handleGenerateTicket}
              className="px-3 py-1.5 rounded-lg bg-cyan-500/20 hover:bg-cyan-500/30 border border-cyan-500/40 text-cyan-200 text-xs font-medium"
            >
              Générer un code
            </button>
          </div>
          <p className="text-xs text-zinc-400">
            Fonctionne en <strong>LAN Wi-Fi/Ethernet</strong> ET à distance sur{" "}
            <strong>Internet (WAN QUIC + NAT hole-punching)</strong> sans ouvrir aucun port routeur.
          </p>

          {ticket ? (
            <div className="rounded-xl bg-zinc-950 border border-cyan-500/30 p-4 space-y-3">
              <div className="flex items-center justify-between">
                <span className="text-xs text-zinc-400">Code à 6 chiffres (valide 10 min)</span>
                <span className="text-2xl font-mono font-bold tracking-widest text-cyan-300">
                  {ticket.code}
                </span>
              </div>
              <div className="space-y-1.5">
                <div className="text-[11px] text-zinc-400">
                  Ticket complet (à copier-coller sur l&apos;autre PC) :
                </div>
                <div className="flex gap-2">
                  <input
                    readOnly
                    value={ticket.ticket_uri}
                    className="flex-1 px-2.5 py-1.5 rounded bg-zinc-900 border border-white/10 font-mono text-[11px] text-zinc-300"
                  />
                  <button
                    onClick={handleCopyTicket}
                    className="px-3 py-1.5 rounded bg-cyan-500/20 hover:bg-cyan-500/30 text-cyan-200 text-xs inline-flex items-center gap-1"
                  >
                    {copiedTicket ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
                    Copier
                  </button>
                </div>
              </div>
            </div>
          ) : (
            <div className="rounded-xl border border-dashed border-white/10 p-6 text-center text-xs text-zinc-500">
              Cliquez sur « Générer un code » puis collez le ticket sur votre 2e PC.
            </div>
          )}
        </div>

        {/* Join another PC (Client PC) */}
        <div className="nexus-card p-5 space-y-4">
          <h2 className="text-sm font-semibold flex items-center gap-2">
            <Link2 className="w-4 h-4 text-violet-400" />
            2B. Rejoindre un autre PC
          </h2>
          <div className="space-y-2">
            <label className="text-xs text-zinc-400 block">
              Collez le ticket <span className="font-mono text-zinc-300">rift://pair/...</span> de
              l&apos;autre PC :
            </label>
            <textarea
              rows={3}
              value={remoteTicketInput}
              onChange={(e) => setRemoteTicketInput(e.target.value)}
              placeholder="rift://pair/eyJlbmRwb2ludF9hZGRyX2pzb24iOi..."
              className="w-full px-3 py-2 rounded-lg bg-zinc-950 border border-white/10 font-mono text-xs text-zinc-200 focus:outline-none focus:border-violet-500/50"
            />
            <button
              onClick={handlePairTicket}
              disabled={pairing || !remoteTicketInput.trim()}
              className="w-full py-2 rounded-lg bg-violet-500/20 hover:bg-violet-500/30 disabled:opacity-40 border border-violet-500/40 text-violet-200 text-xs font-medium"
            >
              {pairing ? "Connexion QUIC chiffrée en cours..." : "Connecter ce PC & Monter ses disques"}
            </button>
          </div>

          {/* Automatic mDNS LAN Peers */}
          {state.lan_peers.length > 0 && (
            <div className="pt-3 border-t border-white/[0.06] space-y-2">
              <div className="text-[11px] font-mono text-cyan-400 flex items-center gap-1.5">
                <Wifi className="w-3.5 h-3.5" />
                PC détectés automatiquement sur votre Wi-Fi/LAN :
              </div>
              <input
                value={lanCodeInput}
                onChange={(e) => setLanCodeInput(e.target.value)}
                placeholder="Code 6 chiffres affiché sur l'autre PC (ex: 482-910)"
                className="w-full px-3 py-1.5 rounded bg-zinc-950 border border-white/10 font-mono text-xs"
              />
              {state.lan_peers.map((lp) => (
                <div
                  key={lp.node_id}
                  className="flex items-center justify-between gap-2 px-3 py-2 rounded-lg bg-cyan-500/[0.06] border border-cyan-500/25 text-xs"
                >
                  <div>
                    <div className="font-medium text-zinc-100">{lp.device_name}</div>
                    <div className="font-mono text-[10px] text-zinc-400">
                      {lp.ip}:{lp.port}
                    </div>
                  </div>
                  <button
                    onClick={() => handlePairLanPeer(lp.endpoint_addr_json)}
                    disabled={pairing}
                    className="px-3 py-1 rounded bg-cyan-500/25 text-cyan-200 text-xs"
                  >
                    Connecter
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>

      {/* SECTION 3: Zero-Trust Paired Devices & Granular Permissions */}
      <div className="nexus-card p-5 space-y-4">
        <h2 className="text-sm font-semibold flex items-center gap-2">
          <KeyRound className="w-4 h-4 text-emerald-400" />
          3. Appareils appairés &amp; Permissions Zero-Trust (Ed25519)
        </h2>

        {remotePeers.length === 0 ? (
          <p className="text-xs text-zinc-500">
            Aucun appareil distant appairé. Utilisez la section ci-dessus pour lier votre second PC.
          </p>
        ) : (
          <div className="space-y-3">
            {remotePeers.map((peer) => {
              const revoked = peer.trust_status === "revoked";
              return (
                <div
                  key={peer.node_id}
                  className="rounded-xl bg-zinc-950/80 border border-white/[0.07] p-4 space-y-3"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <div className="text-sm font-semibold text-zinc-100 flex items-center gap-2">
                        {peer.name}
                        <span
                          className={`text-[10px] font-mono px-2 py-0.5 rounded-full ${
                            revoked
                              ? "bg-red-500/15 text-red-300"
                              : "bg-emerald-500/15 text-emerald-300"
                          }`}
                        >
                          {revoked ? "RÉVOQUÉ" : "AUTORISÉ"}
                        </span>
                      </div>
                      <div className="text-[11px] font-mono text-zinc-500">
                        Ed25519: {shortNodeId(peer.node_id)} · {peer.os_info} ·{" "}
                        {peer.last_transport.toUpperCase()}
                        {peer.last_latency_ms != null ? ` (${peer.last_latency_ms}ms)` : ""}
                      </div>
                    </div>
                    <button
                      onClick={() => handleToggleTrust(peer.node_id, revoked)}
                      className={`px-3 py-1.5 rounded-lg border text-xs inline-flex items-center gap-1.5 ${
                        revoked
                          ? "bg-emerald-500/15 border-emerald-500/30 text-emerald-300"
                          : "bg-red-500/10 border-red-500/30 text-red-300 hover:bg-red-500/20"
                      }`}
                    >
                      {revoked ? (
                        <>
                          <ShieldCheck className="w-3.5 h-3.5" />
                          Réautoriser
                        </>
                      ) : (
                        <>
                          <ShieldAlert className="w-3.5 h-3.5" />
                          Révoquer la clé
                        </>
                      )}
                    </button>
                  </div>

                  {/* Per-Pool ACL toggles for local pools */}
                  {localPools.length > 0 && !revoked && (
                    <div className="pt-2 border-t border-white/[0.06] space-y-1.5">
                      <div className="text-[11px] font-mono text-zinc-500">
                        Permissions de {peer.name} sur vos disques locaux :
                      </div>
                      {localPools.map((pool) => {
                        const perm = permissions.find(
                          (x) => x.node_id === peer.node_id && x.pool_id === pool.pool_id,
                        ) ?? {
                          can_read: true,
                          can_write: true,
                          can_delete: false,
                          can_pin: true,
                        };
                        return (
                          <div
                            key={pool.pool_id}
                            className="flex flex-wrap items-center justify-between gap-2 text-xs py-1"
                          >
                            <span className="font-mono text-zinc-300">{pool.mount_prefix}</span>
                            <div className="flex items-center gap-2">
                              {(
                                [
                                  ["can_read", "Lecture"],
                                  ["can_write", "Écriture"],
                                  ["can_delete", "Suppression"],
                                ] as const
                              ).map(([field, label]) => (
                                <button
                                  key={field}
                                  onClick={() => handleTogglePerm(peer.node_id, pool.pool_id, field)}
                                  className={`px-2 py-0.5 rounded text-[11px] border ${
                                    perm[field]
                                      ? "bg-cyan-500/15 border-cyan-500/35 text-cyan-200"
                                      : "bg-zinc-900 border-white/10 text-zinc-500"
                                  }`}
                                >
                                  {label}
                                </button>
                              ))}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
