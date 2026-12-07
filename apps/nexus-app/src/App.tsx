import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Activity,
  FolderOpen,
  Network,
  Shield,
  CheckCircle2,
  AlertCircle,
} from "lucide-react";
import type { DashboardState } from "./types/nexus";
import { TopologyHub } from "./components/TopologyHub";
import { UnifiedExplorer } from "./components/UnifiedExplorer";
import { TransfersActivity } from "./components/TransfersActivity";
import { NodesSecurity } from "./components/NodesSecurity";

type TabId = "topology" | "explorer" | "transfers" | "nodes";

export default function App() {
  const [tab, setTab] = useState<TabId>("topology");
  const [state, setState] = useState<DashboardState | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);
  const [toast, setToast] = useState<{ msg: string; isError?: boolean } | null>(null);
  const [mounting, setMounting] = useState(false);

  const notify = useCallback((msg: string, isError = false) => {
    setToast({ msg, isError });
    setTimeout(() => setToast((cur) => (cur?.msg === msg ? null : cur)), 4500);
  }, []);

  const refreshDashboard = useCallback(async () => {
    try {
      const data = await invoke<DashboardState>("get_dashboard_state");
      setState(data);
      setBootError(null);
    } catch (e) {
      setBootError(String(e));
    }
  }, []);

  useEffect(() => {
    refreshDashboard();
    const timer = setInterval(refreshDashboard, 2500);
    return () => clearInterval(timer);
  }, [refreshDashboard]);

  const handleMountVfs = async () => {
    setMounting(true);
    try {
      const vfs = await invoke<{ last_message: string }>("mount_vfs", { mountPoint: null });
      notify(vfs.last_message);
      await refreshDashboard();
    } catch (e) {
      notify(String(e), true);
    } finally {
      setMounting(false);
    }
  };

  const handleUnmountVfs = async () => {
    setMounting(true);
    try {
      const vfs = await invoke<{ last_message: string }>("unmount_vfs");
      notify(vfs.last_message);
      await refreshDashboard();
    } catch (e) {
      notify(String(e), true);
    } finally {
      setMounting(false);
    }
  };

  const handleOpenExplorer = async () => {
    try {
      await invoke("open_vfs_in_explorer");
    } catch (e) {
      notify(String(e), true);
    }
  };

  const navItems: { id: TabId; label: string; icon: typeof Network }[] = [
    { id: "topology", label: "Topology Hub", icon: Network },
    { id: "explorer", label: "Explorateur Unifié", icon: FolderOpen },
    { id: "transfers", label: "Transferts & Drop", icon: Activity },
    { id: "nodes", label: "Disques & Appairage", icon: Shield },
  ];

  return (
    <div className="min-h-screen bg-[#09090B] text-zinc-100 flex flex-col md:flex-row">
      {/* Desktop Sidebar */}
      <aside className="hidden md:flex md:w-60 shrink-0 flex-col border-r border-white/[0.08] bg-zinc-950/80 p-4 justify-between">
        <div className="space-y-6">
          <div className="flex items-center gap-2.5 px-2">
            <div className="h-8 w-8 rounded-lg bg-gradient-to-br from-cyan-500/25 to-violet-500/25 border border-cyan-500/35 flex items-center justify-center text-cyan-300">
              <Network className="w-4 h-4" />
            </div>
            <div>
              <div className="text-sm font-semibold tracking-tight leading-none">Rift</div>
              <div className="text-[10px] font-mono text-zinc-500 mt-0.5">
                P2P Storage Mesh v{state?.version ?? "0.1.0"}
              </div>
            </div>
          </div>

          <nav className="space-y-1">
            {navItems.map(({ id, label, icon: Icon }) => {
              const active = tab === id;
              return (
                <button
                  key={id}
                  onClick={() => setTab(id)}
                  className={`w-full flex items-center gap-2.5 px-3 py-2 rounded-lg text-xs font-medium transition-colors ${
                    active
                      ? "bg-cyan-500/15 text-cyan-200 border border-cyan-500/30"
                      : "text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.04] border border-transparent"
                  }`}
                >
                  <Icon className="w-4 h-4" />
                  {label}
                </button>
              );
            })}
          </nav>
        </div>

        <div className="rounded-xl bg-zinc-900/60 border border-white/[0.06] p-3 space-y-1 text-[11px] font-mono">
          <div className="flex items-center justify-between">
            <span className="text-zinc-400">{state?.device_name ?? "Démarrage..."}</span>
            <span className="h-2 w-2 rounded-full bg-emerald-400 shadow-[0_0_8px_#34D399]" />
          </div>
          <div className="text-zinc-500 truncate">
            {state ? `Key ${state.local_fingerprint}` : "Initialisation iroh..."}
          </div>
        </div>
      </aside>

      {/* Main Content Area */}
      <main className="flex-1 min-w-0 p-4 md:p-6 pb-20 md:pb-6 overflow-y-auto">
        {toast && (
          <div
            className={`fixed top-4 right-4 z-50 max-w-md px-4 py-2.5 rounded-xl border backdrop-blur-md text-xs flex items-center gap-2 shadow-xl ${
              toast.isError
                ? "bg-red-950/90 border-red-500/40 text-red-200"
                : "bg-zinc-900/90 border-cyan-500/40 text-cyan-100"
            }`}
          >
            {toast.isError ? (
              <AlertCircle className="w-4 h-4 text-red-400 shrink-0" />
            ) : (
              <CheckCircle2 className="w-4 h-4 text-cyan-400 shrink-0" />
            )}
            <span>{toast.msg}</span>
          </div>
        )}

        {!state ? (
          <div className="h-[70vh] flex items-center justify-center">
            <div className="nexus-card p-6 max-w-md text-center space-y-2">
              <div className="text-sm font-medium">Démarrage du moteur P2P Rift (iroh QUIC)…</div>
              {bootError && (
                <div className="text-xs text-red-400 font-mono break-all">{bootError}</div>
              )}
            </div>
          </div>
        ) : (
          <div className="max-w-6xl mx-auto space-y-5">
            {tab === "topology" && (
              <TopologyHub
                state={state}
                onNavigate={setTab}
                onMountVfs={handleMountVfs}
                onUnmountVfs={handleUnmountVfs}
                onOpenExplorer={handleOpenExplorer}
                mounting={mounting}
              />
            )}
            {tab === "explorer" && (
              <UnifiedExplorer
                state={state}
                onNotify={notify}
                onRefreshDashboard={refreshDashboard}
                onGoToNodes={() => setTab("nodes")}
              />
            )}
            {tab === "transfers" && <TransfersActivity state={state} onNotify={notify} />}
            {tab === "nodes" && (
              <NodesSecurity
                state={state}
                onNotify={notify}
                onRefreshDashboard={refreshDashboard}
              />
            )}
          </div>
        )}
      </main>

      {/* Mobile Companion Bottom Bar */}
      <nav className="md:hidden fixed bottom-0 inset-x-0 bg-zinc-950/95 backdrop-blur-md border-t border-white/[0.08] grid grid-cols-4 p-1.5 z-40">
        {navItems.map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            onClick={() => setTab(id)}
            className={`flex flex-col items-center gap-1 py-1.5 rounded-lg text-[10px] ${
              tab === id ? "text-cyan-300 bg-cyan-500/10" : "text-zinc-500"
            }`}
          >
            <Icon className="w-4 h-4" />
            <span className="truncate max-w-full px-1">{label.split(" ")[0]}</span>
          </button>
        ))}
      </nav>
    </div>
  );
}
