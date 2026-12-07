import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ChevronRight,
  Download,
  ExternalLink,
  File as FileIcon,
  Folder,
  FolderPlus,
  HardDrive,
  Pin,
  RefreshCw,
  Search,
  Trash2,
  Upload,
} from "lucide-react";
import type { DashboardState, RemoteDirEntry, StoragePool } from "../types/nexus";
import { formatBytes, formatDate } from "../lib/format";

interface Props {
  state: DashboardState;
  onNotify: (msg: string, isError?: boolean) => void;
  onRefreshDashboard: () => Promise<void>;
  onGoToNodes: () => void;
}

export function UnifiedExplorer({ state, onNotify, onRefreshDashboard, onGoToNodes }: Props) {
  const [selectedPoolId, setSelectedPoolId] = useState<string>("");
  const [relPath, setRelPath] = useState<string>("");
  const [entries, setEntries] = useState<RemoteDirEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [search, setSearch] = useState("");
  const [creatingDir, setCreatingDir] = useState(false);
  const [newDirName, setNewDirName] = useState("");

  useEffect(() => {
    if (!selectedPoolId && state.pools.length > 0) {
      setSelectedPoolId(state.pools[0].pool_id);
      setRelPath("");
    }
  }, [state.pools, selectedPoolId]);

  const selectedPool: StoragePool | undefined = state.pools.find(
    (p) => p.pool_id === selectedPoolId,
  );

  const loadDir = async (poolId: string, path: string) => {
    if (!poolId) return;
    setLoading(true);
    try {
      const list = await invoke<RemoteDirEntry[]>("list_directory", {
        poolId,
        relPath: path,
      });
      setEntries(list);
    } catch (e) {
      onNotify(`Erreur lecture dossier : ${e}`, true);
      setEntries([]);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    if (selectedPoolId) {
      loadDir(selectedPoolId, relPath);
    }
  }, [selectedPoolId, relPath]);

  const ownerName = (nodeId: string) =>
    state.nodes.find((n) => n.node_id === nodeId)?.name ?? "PC distant";

  const filtered = entries.filter((e) =>
    e.name.toLowerCase().includes(search.trim().toLowerCase()),
  );

  const breadcrumbs = relPath ? relPath.split("/").filter(Boolean) : [];

  const handleUpload = async () => {
    if (!selectedPoolId) return;
    try {
      const res = await invoke<unknown[]>("upload_files_dialog", {
        poolId: selectedPoolId,
        currentRelPath: relPath,
      });
      if (res.length > 0) {
        onNotify(`${res.length} fichier(s) envoyé(s) avec succès`);
        await loadDir(selectedPoolId, relPath);
        await onRefreshDashboard();
      }
    } catch (e) {
      onNotify(`Erreur upload : ${e}`, true);
    }
  };

  const handleCreateDir = async () => {
    if (!selectedPoolId || !newDirName.trim()) return;
    const target = relPath ? `${relPath}/${newDirName.trim()}` : newDirName.trim();
    try {
      await invoke("create_folder", { poolId: selectedPoolId, relPath: target });
      setNewDirName("");
      setCreatingDir(false);
      onNotify(`Dossier "${newDirName.trim()}" créé`);
      await loadDir(selectedPoolId, relPath);
    } catch (e) {
      onNotify(`Erreur création dossier : ${e}`, true);
    }
  };

  const handleDownload = async (entry: RemoteDirEntry) => {
    try {
      const tr = await invoke("download_file_dialog", {
        poolId: entry.pool_id,
        relPath: entry.rel_path,
        fileName: entry.name,
      });
      if (tr) {
        onNotify(`"${entry.name}" téléchargé avec succès`);
        await onRefreshDashboard();
      }
    } catch (e) {
      onNotify(`Erreur téléchargement : ${e}`, true);
    }
  };

  const handleOpen = async (entry: RemoteDirEntry) => {
    try {
      await invoke("open_file_in_os", {
        poolId: entry.pool_id,
        relPath: entry.rel_path,
      });
    } catch (e) {
      onNotify(`Erreur ouverture : ${e}`, true);
    }
  };

  const handlePin = async (entry: RemoteDirEntry) => {
    try {
      const cached = await invoke<string>("pin_file_offline", {
        poolId: entry.pool_id,
        relPath: entry.rel_path,
      });
      onNotify(`Épinglé hors-ligne : ${cached}`);
      await loadDir(selectedPoolId, relPath);
    } catch (e) {
      onNotify(`Erreur épinglage : ${e}`, true);
    }
  };

  const handleDelete = async (entry: RemoteDirEntry) => {
    if (!window.confirm(`Supprimer définitivement "${entry.name}" ?`)) return;
    try {
      await invoke("delete_entry", {
        poolId: entry.pool_id,
        relPath: entry.rel_path,
      });
      onNotify(`"${entry.name}" supprimé`);
      await loadDir(selectedPoolId, relPath);
    } catch (e) {
      onNotify(`Suppression refusée : ${e}`, true);
    }
  };

  if (state.pools.length === 0) {
    return (
      <div className="nexus-card p-10 text-center space-y-4">
        <HardDrive className="w-10 h-10 text-cyan-400 mx-auto opacity-80" />
        <div className="space-y-1">
          <h2 className="text-base font-semibold">Aucun disque ou dossier partagé</h2>
          <p className="text-xs text-zinc-400 max-w-md mx-auto">
            Ajoutez un disque ou dossier local (ex: D:\, Documents) ou connectez un autre PC pour
            parcourir et transférer vos fichiers ici.
          </p>
        </div>
        <button
          onClick={onGoToNodes}
          className="px-4 py-2 rounded-lg bg-cyan-500/20 hover:bg-cyan-500/30 border border-cyan-500/40 text-cyan-200 text-xs font-medium"
        >
          Partager un disque ou connecter un PC →
        </button>
      </div>
    );
  }

  return (
    <div className="grid grid-cols-1 lg:grid-cols-4 gap-4">
      {/* Pools Sidebar */}
      <div className="nexus-card p-3 space-y-2 lg:col-span-1">
        <div className="px-2 py-1 text-[11px] font-mono uppercase tracking-wider text-zinc-500">
          Disques &amp; Pools ({state.pools.length})
        </div>
        <div className="space-y-1">
          {state.pools.map((pool) => {
            const active = pool.pool_id === selectedPoolId;
            return (
              <button
                key={pool.pool_id}
                onClick={() => {
                  setSelectedPoolId(pool.pool_id);
                  setRelPath("");
                }}
                className={`w-full text-left px-3 py-2.5 rounded-lg border transition-colors ${
                  active
                    ? "bg-cyan-500/10 border-cyan-500/35 text-zinc-100"
                    : "bg-transparent border-transparent hover:bg-white/[0.04] text-zinc-300"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-medium truncate flex items-center gap-2">
                    <HardDrive
                      className={`w-3.5 h-3.5 shrink-0 ${
                        pool.is_local ? "text-cyan-400" : "text-violet-400"
                      }`}
                    />
                    {pool.name}
                  </span>
                  <span
                    className={`text-[10px] font-mono px-1.5 py-0.5 rounded ${
                      pool.is_local
                        ? "bg-cyan-500/15 text-cyan-300"
                        : "bg-violet-500/15 text-violet-300"
                    }`}
                  >
                    {pool.is_local ? "LOCAL" : "P2P"}
                  </span>
                </div>
                <div className="mt-1 flex items-center justify-between text-[11px] text-zinc-500 font-mono">
                  <span className="truncate">{ownerName(pool.owner_node_id)}</span>
                  <span>{pool.mount_prefix}</span>
                </div>
              </button>
            );
          })}
        </div>
      </div>

      {/* Main File Browser */}
      <div className="nexus-card p-4 space-y-4 lg:col-span-3">
        {/* Toolbar */}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1 text-xs font-mono text-zinc-300 flex-wrap">
            <button
              onClick={() => setRelPath("")}
              className="px-2 py-1 rounded hover:bg-white/5 text-cyan-300"
            >
              {selectedPool?.mount_prefix ?? "/"}
            </button>
            {breadcrumbs.map((seg, i) => {
              const target = breadcrumbs.slice(0, i + 1).join("/");
              return (
                <span key={target} className="inline-flex items-center gap-1">
                  <ChevronRight className="w-3.5 h-3.5 text-zinc-600" />
                  <button
                    onClick={() => setRelPath(target)}
                    className="px-1.5 py-1 rounded hover:bg-white/5"
                  >
                    {seg}
                  </button>
                </span>
              );
            })}
          </div>

          <div className="flex items-center gap-2">
            <div className="relative">
              <Search className="w-3.5 h-3.5 text-zinc-500 absolute left-2.5 top-2" />
              <input
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="Filtrer..."
                className="pl-8 pr-3 py-1.5 rounded-lg bg-zinc-950 border border-white/10 text-xs text-zinc-200 w-36 focus:outline-none focus:border-cyan-500/50"
              />
            </div>
            <button
              onClick={handleUpload}
              className="px-3 py-1.5 rounded-lg bg-cyan-500/15 hover:bg-cyan-500/25 border border-cyan-500/30 text-cyan-200 text-xs font-medium inline-flex items-center gap-1.5"
            >
              <Upload className="w-3.5 h-3.5" />
              Envoyer
            </button>
            <button
              onClick={() => setCreatingDir((v) => !v)}
              className="px-2.5 py-1.5 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-white/10 text-xs inline-flex items-center gap-1.5"
            >
              <FolderPlus className="w-3.5 h-3.5" />
            </button>
            <button
              onClick={() => loadDir(selectedPoolId, relPath)}
              className="px-2.5 py-1.5 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-white/10 text-xs"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${loading ? "animate-spin" : ""}`} />
            </button>
          </div>
        </div>

        {creatingDir && (
          <div className="flex items-center gap-2 bg-zinc-950/90 border border-white/10 rounded-lg p-2.5">
            <input
              value={newDirName}
              onChange={(e) => setNewDirName(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && handleCreateDir()}
              placeholder="Nom du nouveau dossier..."
              className="flex-1 bg-transparent text-xs px-2 py-1 focus:outline-none"
              autoFocus
            />
            <button
              onClick={handleCreateDir}
              className="px-3 py-1 rounded bg-cyan-500/20 text-cyan-200 text-xs"
            >
              Créer
            </button>
          </div>
        )}

        {/* File Table */}
        <div className="rounded-xl border border-white/[0.06] overflow-hidden">
          <table className="w-full text-xs">
            <thead className="bg-zinc-950/90 text-zinc-500 font-mono text-[11px]">
              <tr>
                <th className="text-left px-3 py-2.5">Nom</th>
                <th className="text-left px-3 py-2.5">Hôte</th>
                <th className="text-right px-3 py-2.5">Taille</th>
                <th className="text-right px-3 py-2.5">Modifié</th>
                <th className="text-right px-3 py-2.5">Actions</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-white/[0.05]">
              {loading ? (
                <tr>
                  <td colSpan={5} className="px-4 py-8 text-center text-zinc-400">
                    Chargement du répertoire {selectedPool?.is_local ? "local" : "distant P2P"}...
                  </td>
                </tr>
              ) : filtered.length === 0 ? (
                <tr>
                  <td colSpan={5} className="px-4 py-8 text-center text-zinc-500">
                    Dossier vide.
                  </td>
                </tr>
              ) : (
                filtered.map((entry) => (
                  <tr
                    key={entry.virtual_path}
                    className="hover:bg-white/[0.03] transition-colors"
                  >
                    <td className="px-3 py-2.5">
                      {entry.is_dir ? (
                        <button
                          onClick={() => setRelPath(entry.rel_path)}
                          className="inline-flex items-center gap-2 font-medium text-zinc-100 hover:text-cyan-300"
                        >
                          <Folder className="w-4 h-4 text-cyan-400" />
                          {entry.name}
                        </button>
                      ) : (
                        <button
                          onClick={() => handleOpen(entry)}
                          className="inline-flex items-center gap-2 text-zinc-200 hover:text-cyan-300"
                        >
                          <FileIcon className="w-4 h-4 text-zinc-400" />
                          {entry.name}
                        </button>
                      )}
                    </td>
                    <td className="px-3 py-2.5">
                      <span
                        className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-mono ${
                          entry.is_local
                            ? "bg-cyan-500/10 text-cyan-300"
                            : entry.is_pinned
                              ? "bg-emerald-500/10 text-emerald-300"
                              : "bg-violet-500/10 text-violet-300"
                        }`}
                      >
                        {ownerName(entry.owner_node_id)} ·{" "}
                        {entry.is_local
                          ? "Local"
                          : entry.is_pinned
                            ? "Pinned"
                            : "Stream 0 o"}
                      </span>
                    </td>
                    <td className="px-3 py-2.5 text-right font-mono text-zinc-400">
                      {entry.is_dir ? "—" : formatBytes(entry.size_bytes)}
                    </td>
                    <td className="px-3 py-2.5 text-right font-mono text-zinc-500">
                      {formatDate(entry.modified_at)}
                    </td>
                    <td className="px-3 py-2.5 text-right">
                      <div className="inline-flex items-center gap-1">
                        {!entry.is_dir && (
                          <>
                            <button
                              onClick={() => handleOpen(entry)}
                              title="Ouvrir"
                              className="p-1.5 rounded hover:bg-white/10 text-zinc-300"
                            >
                              <ExternalLink className="w-3.5 h-3.5" />
                            </button>
                            <button
                              onClick={() => handleDownload(entry)}
                              title="Télécharger"
                              className="p-1.5 rounded hover:bg-white/10 text-cyan-300"
                            >
                              <Download className="w-3.5 h-3.5" />
                            </button>
                            {!entry.is_local && (
                              <button
                                onClick={() => handlePin(entry)}
                                title="Pin Offline"
                                className="p-1.5 rounded hover:bg-white/10 text-emerald-300"
                              >
                                <Pin className="w-3.5 h-3.5" />
                              </button>
                            )}
                          </>
                        )}
                        <button
                          onClick={() => handleDelete(entry)}
                          title="Supprimer"
                          className="p-1.5 rounded hover:bg-red-500/20 text-zinc-400 hover:text-red-300"
                        >
                          <Trash2 className="w-3.5 h-3.5" />
                        </button>
                      </div>
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}
