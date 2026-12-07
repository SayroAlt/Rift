import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ArrowDownLeft,
  ArrowUpRight,
  Check,
  Clipboard,
  Copy,
  Send,
  Sparkles,
  Wifi,
  Globe,
  RefreshCw,
} from "lucide-react";
import type { ClipboardItem, DashboardState, TransferRecord } from "../types/nexus";
import { formatBytes, formatDate, formatSpeed } from "../lib/format";

interface Props {
  state: DashboardState;
  onNotify: (msg: string, isError?: boolean) => void;
}

export function TransfersActivity({ state, onNotify }: Props) {
  const [transfers, setTransfers] = useState<TransferRecord[]>([]);
  const [clipboard, setClipboard] = useState<ClipboardItem[]>([]);
  const [clipDraft, setClipDraft] = useState("");
  const [dropTarget, setDropTarget] = useState("");
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const remoteTrusted = state.nodes.filter(
    (n) => n.node_id !== state.local_node_id && n.trust_status === "trusted",
  );

  useEffect(() => {
    if (!dropTarget && remoteTrusted.length > 0) {
      setDropTarget(remoteTrusted[0].node_id);
    }
  }, [remoteTrusted, dropTarget]);

  const refresh = async () => {
    try {
      const [t, c] = await Promise.all([
        invoke<TransferRecord[]>("list_transfers"),
        invoke<ClipboardItem[]>("list_clipboard"),
      ]);
      setTransfers(t);
      setClipboard(c);
    } catch {
      // ignore transient errors
    }
  };

  useEffect(() => {
    refresh();
    const id = setInterval(refresh, 2500);
    return () => clearInterval(id);
  }, []);

  const nodeName = (id: string) => state.nodes.find((n) => n.node_id === id)?.name ?? id.slice(0, 8);

  const handleQuickDrop = async () => {
    if (!dropTarget) {
      onNotify("Sélectionnez un PC destinataire appairé", true);
      return;
    }
    try {
      const sent = await invoke<TransferRecord[]>("quick_drop_dialog", {
        targetNodeId: dropTarget,
      });
      if (sent.length > 0) {
        onNotify(`${sent.length} fichier(s) envoyé(s) en Quick Drop !`);
        await refresh();
      }
    } catch (e) {
      onNotify(`Erreur Quick Drop : ${e}`, true);
    }
  };

  const handlePushClipboard = async () => {
    const text = clipDraft.trim();
    if (!text) return;
    try {
      await invoke("push_clipboard", { text });
      setClipDraft("");
      onNotify("Presse-papier synchronisé vers les PC appairés");
      await refresh();
    } catch (e) {
      onNotify(`Erreur presse-papier : ${e}`, true);
    }
  };

  const handleCopyItem = async (item: ClipboardItem) => {
    if (!item.payload_text) return;
    try {
      await navigator.clipboard.writeText(item.payload_text);
      setCopiedId(item.clip_id);
      setTimeout(() => setCopiedId(null), 1500);
    } catch {
      onNotify("Copie dans le presse-papier impossible", true);
    }
  };

  return (
    <div className="space-y-5">
      {/* Quick Drop + Universal Clipboard */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <div className="nexus-card p-5 space-y-4">
          <div className="flex items-center justify-between">
            <h2 className="text-sm font-semibold flex items-center gap-2">
              <Sparkles className="w-4 h-4 text-cyan-400" />
              Quick Drop (Envoi direct chiffré)
            </h2>
            <span className="text-[11px] font-mono text-zinc-500">AirDrop P2P</span>
          </div>
          <p className="text-xs text-zinc-400">
            Envoyez instantanément un ou plusieurs fichiers vers le dossier{" "}
            <span className="font-mono text-zinc-300">QuickDrop/</span> d&apos;un PC appairé via
            QUIC + XChaCha20-Poly1305.
          </p>
          <div className="flex items-center gap-2">
            <select
              value={dropTarget}
              onChange={(e) => setDropTarget(e.target.value)}
              className="flex-1 px-3 py-2 rounded-lg bg-zinc-950 border border-white/10 text-xs text-zinc-200 focus:outline-none focus:border-cyan-500/50"
            >
              {remoteTrusted.length === 0 ? (
                <option value="">Aucun PC distant appairé</option>
              ) : (
                remoteTrusted.map((n) => (
                  <option key={n.node_id} value={n.node_id}>
                    {n.name} ({n.last_transport.toUpperCase()})
                  </option>
                ))
              )}
            </select>
            <button
              onClick={handleQuickDrop}
              disabled={!dropTarget}
              className="px-4 py-2 rounded-lg bg-cyan-500/20 hover:bg-cyan-500/30 disabled:opacity-40 border border-cyan-500/40 text-cyan-200 text-xs font-medium inline-flex items-center gap-1.5"
            >
              <Send className="w-3.5 h-3.5" />
              Choisir &amp; Envoyer
            </button>
          </div>
        </div>

        <div className="nexus-card p-5 space-y-3">
          <div className="flex items-center justify-between">
            <h2 className="text-sm font-semibold flex items-center gap-2">
              <Clipboard className="w-4 h-4 text-violet-400" />
              Presse-Papier Universel
            </h2>
            <span className="text-[11px] font-mono text-zinc-500">Sync E2EE</span>
          </div>
          <div className="flex gap-2">
            <input
              value={clipDraft}
              onChange={(e) => setClipDraft(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && handlePushClipboard()}
              placeholder="Collez un texte ou un lien à partager avec vos PC..."
              className="flex-1 px-3 py-2 rounded-lg bg-zinc-950 border border-white/10 text-xs text-zinc-200 focus:outline-none focus:border-violet-500/50"
            />
            <button
              onClick={handlePushClipboard}
              className="px-3.5 py-2 rounded-lg bg-violet-500/20 hover:bg-violet-500/30 border border-violet-500/40 text-violet-200 text-xs font-medium"
            >
              Envoyer
            </button>
          </div>
          <div className="space-y-1.5 max-h-36 overflow-y-auto pr-1">
            {clipboard.length === 0 ? (
              <p className="text-xs text-zinc-500 py-2">Aucun élément partagé pour le moment.</p>
            ) : (
              clipboard.map((c) => (
                <div
                  key={c.clip_id}
                  className="flex items-center justify-between gap-2 px-3 py-2 rounded-lg bg-zinc-950/80 border border-white/[0.06] text-xs"
                >
                  <div className="min-w-0">
                    <div className="truncate text-zinc-200">{c.payload_text}</div>
                    <div className="text-[10px] font-mono text-zinc-500">
                      {nodeName(c.origin_node_id)} · {formatDate(c.created_at)}
                    </div>
                  </div>
                  <button
                    onClick={() => handleCopyItem(c)}
                    className="p-1.5 rounded hover:bg-white/10 text-zinc-400 hover:text-zinc-100 shrink-0"
                    title="Copier"
                  >
                    {copiedId === c.clip_id ? (
                      <Check className="w-3.5 h-3.5 text-emerald-400" />
                    ) : (
                      <Copy className="w-3.5 h-3.5" />
                    )}
                  </button>
                </div>
              ))
            )}
          </div>
        </div>
      </div>

      {/* Real Transfers History */}
      <div className="nexus-card p-5 space-y-3">
        <div className="flex items-center justify-between">
          <h2 className="text-sm font-semibold">File d&apos;attente &amp; Historique des transferts</h2>
          <button
            onClick={refresh}
            className="p-1.5 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-white/10 text-zinc-400"
          >
            <RefreshCw className="w-3.5 h-3.5" />
          </button>
        </div>

        <div className="space-y-2">
          {transfers.length === 0 ? (
            <div className="py-8 text-center text-xs text-zinc-500">
              Aucun transfert enregistré. Téléchargez, envoyez un fichier dans l&apos;Explorateur ou
              utilisez Quick Drop.
            </div>
          ) : (
            transfers.map((tr) => {
              const pct =
                tr.total_bytes > 0
                  ? Math.min(100, Math.round((tr.transferred_bytes / tr.total_bytes) * 100))
                  : tr.status === "completed"
                    ? 100
                    : 0;
              const isLan = tr.transport === "lan";
              const isUp = tr.direction === "upload" || tr.direction === "quick_drop";
              return (
                <div
                  key={tr.transfer_id}
                  className="rounded-xl bg-zinc-950/75 border border-white/[0.06] p-3.5 space-y-2"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                    <div className="flex items-center gap-2 min-w-0">
                      {isUp ? (
                        <ArrowUpRight className="w-4 h-4 text-violet-400 shrink-0" />
                      ) : (
                        <ArrowDownLeft className="w-4 h-4 text-cyan-400 shrink-0" />
                      )}
                      <span className="font-medium text-zinc-100 truncate">{tr.virtual_path}</span>
                      <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-white/5 text-zinc-400">
                        {tr.direction}
                      </span>
                    </div>
                    <div className="flex items-center gap-2 font-mono text-[11px]">
                      <span className={isLan ? "text-cyan-300" : "text-violet-300"}>
                        {isLan ? (
                          <Wifi className="w-3 h-3 inline mr-1" />
                        ) : (
                          <Globe className="w-3 h-3 inline mr-1" />
                        )}
                        {tr.transport.toUpperCase()}
                      </span>
                      <span className="text-zinc-300">{formatSpeed(tr.avg_speed_bps)}</span>
                      <span
                        className={`px-2 py-0.5 rounded-full text-[10px] ${
                          tr.status === "completed"
                            ? "bg-emerald-500/15 text-emerald-300"
                            : tr.status === "failed"
                              ? "bg-red-500/15 text-red-300"
                              : "bg-cyan-500/15 text-cyan-300"
                        }`}
                      >
                        {tr.status.toUpperCase()}
                      </span>
                    </div>
                  </div>
                  <div className="h-1.5 rounded-full bg-zinc-900 overflow-hidden">
                    <div
                      className={`h-full transition-all ${
                        tr.status === "failed"
                          ? "bg-red-500"
                          : isLan
                            ? "bg-cyan-400"
                            : "bg-violet-400"
                      }`}
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                  <div className="flex justify-between text-[11px] font-mono text-zinc-500">
                    <span>
                      {nodeName(tr.source_node_id)} → {nodeName(tr.target_node_id)}
                    </span>
                    <span>
                      {formatBytes(tr.transferred_bytes)} / {formatBytes(tr.total_bytes)} ({pct}%)
                    </span>
                  </div>
                  {tr.error_message && (
                    <div className="text-[11px] text-red-400 font-mono">{tr.error_message}</div>
                  )}
                </div>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
}
