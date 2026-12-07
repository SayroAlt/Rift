# Rift

**Rift** est une application multiplateforme (Windows, Linux, iOS, Android) de **Storage Pooling P2P chiffré en temps réel** sans serveur central ni dépendance cloud — un portail direct entre vos PC et votre smartphone.

## Exécutable Windows
Lancez directement [Rift.exe](./Rift.exe) à la racine du dépôt.

## Architecture Monorepo

```text
Rift/
├── Rift.exe                          # Binaire standalone Windows (Tauri v2 + React embarqué)
├── Cargo.toml                        # Workspace Rust unifié
├── package.json                      # Scripts npm workspace (Desktop, Mobile, Rust)
├── crates/
│   ├── nexus-core/                   # Modèles de domaine, VectorClock, Config, Erreurs
│   ├── nexus-db/                     # SQLite (WAL) + migrations + index fichiers/chunks Blake3
│   ├── nexus-crypto/                 # Ed25519, XChaCha20-Poly1305, PAKE/Noise, Blake3 chunking
│   ├── nexus-net/                    # iroh QUIC + mDNS LAN + NAT hole-punching WAN
│   ├── nexus-vfs/                    # WebDAV local auto-monté (Z:\ / /mnt/rift) + Sync CRDT
│   └── nexus-daemon/                 # Démon headless pour nœuds serveurs / arrière-plan
└── apps/
    └── nexus-app/                    # Application Tauri v2 (Windows, Linux, iOS, Android)
        ├── src/                      # React + TypeScript + Tailwind CSS + Framer Motion
        └── src-tauri/                # Shell natif Tauri v2 + commandes IPC
```

## Feuille de route incrémentale
1. **Étape 1 (Complétée)** : Architecture monorepo, configurations Cargo/Tauri/React, schéma SQLite & modèles core.
2. **Étape 2** : Moteur P2P & Crypto en Rust (`nexus-crypto` + `nexus-net`).
3. **Étape 3** : Système de fichiers virtuel & synchronisation bidirectionnelle (`nexus-vfs`).
4. **Étape 4** : Interface Tauri / React "Cyber-Minimalist" (Topology Hub, Unified Explorer, Transfers, Quick Drop).
5. **Étape 5** : Adaptateur mobile responsive (iOS/Android), Auto-Offload & scripts de build/test.
