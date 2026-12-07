import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Shield, HardDrive, Network, Database, CheckCircle2 } from "lucide-react";
import type { MeshSummary } from "./types/nexus";

interface AppStatusResponse {
  app: string;
  version: string;
  device_name: string;
  webdav_port: number;
  summary: MeshSummary;
}

/**
 * Bootstrap shell for Step 1 (Architecture & Initialization), connected live to
 * the Rust + SQLite backend via Tauri v2 IPC (`get_app_status`).
 */
export default function App() {
  const [status, setStatus] = useState<AppStatusResponse | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<AppStatusResponse>("get_app_status")
      .then((res) => setStatus(res))
      .catch((err) => setError(String(err)));
  }, []);

  return (
    <main className="min-h-screen bg-[#09090B] text-zinc-100 flex items-center justify-center p-6">
      <div className="nexus-card max-w-xl w-full p-8 space-y-6">
        <div className="flex items-center gap-3">
          <div className="h-10 w-10 rounded-lg bg-cyan-500/15 border border-cyan-500/30 flex items-center justify-center text-cyan-400">
            <Network className="w-5 h-5" />
          </div>
          <div className="flex-1">
            <div className="flex items-center gap-2">
              <h1 className="text-xl font-semibold tracking-tight">Rift</h1>
              <span className="text-[11px] font-mono px-2 py-0.5 rounded-full bg-cyan-500/10 text-cyan-300 border border-cyan-500/20">
                v{status?.version ?? "0.1.0"}
              </span>
            </div>
            <p className="text-xs text-zinc-400">
              Étape 1 initialisée — Monorepo Rust + Tauri v2 + SQLite WAL
            </p>
          </div>
          {status && (
            <span className="inline-flex items-center gap-1.5 text-xs text-emerald-400 bg-emerald-500/10 border border-emerald-500/20 px-2.5 py-1 rounded-full">
              <CheckCircle2 className="w-3.5 h-3.5" />
              IPC Ready
            </span>
          )}
        </div>

        <div className="grid grid-cols-2 gap-3 text-xs">
          <div className="rounded-lg bg-zinc-950/70 border border-white/[0.06] p-3 flex items-center gap-2.5">
            <HardDrive className="w-4 h-4 text-cyan-400 shrink-0" />
            <div>
              <div className="font-medium text-zinc-200">Storage Pooling</div>
              <div className="text-zinc-500 font-mono">
                WebDAV :{status?.webdav_port ?? 49210}
              </div>
            </div>
          </div>
          <div className="rounded-lg bg-zinc-950/70 border border-white/[0.06] p-3 flex items-center gap-2.5">
            <Shield className="w-4 h-4 text-violet-400 shrink-0" />
            <div>
              <div className="font-medium text-zinc-200">Zero-Trust E2EE</div>
              <div className="text-zinc-500 font-mono">Ed25519 + XChaCha20</div>
            </div>
          </div>
        </div>

        <div className="rounded-lg bg-zinc-950/80 border border-white/[0.06] p-4 space-y-2 text-xs">
          <div className="flex items-center justify-between text-zinc-400">
            <span className="inline-flex items-center gap-2 font-medium text-zinc-200">
              <Database className="w-4 h-4 text-cyan-400" />
              Nœud local &amp; Catalogue SQLite
            </span>
            <span className="font-mono text-cyan-300">
              {status?.device_name ?? "Connexion IPC..."}
            </span>
          </div>
          {status ? (
            <div className="grid grid-cols-3 gap-2 pt-2 border-t border-white/[0.06] font-mono text-[11px]">
              <div>
                <span className="text-zinc-500 block">Nœuds</span>
                <span className="text-zinc-100">{status.summary.total_nodes}</span>
              </div>
              <div>
                <span className="text-zinc-500 block">Pools</span>
                <span className="text-zinc-100">{status.summary.total_pools}</span>
              </div>
              <div>
                <span className="text-zinc-500 block">Fichiers / Chunks</span>
                <span className="text-zinc-100">
                  {status.summary.indexed_files} / {status.summary.unique_chunks}
                </span>
              </div>
            </div>
          ) : error ? (
            <p className="text-amber-400 font-mono text-[11px]">
              Mode aperçu navigateur (IPC Tauri inactif) : {error}
            </p>
          ) : null}
        </div>
      </div>
    </main>
  );
}
