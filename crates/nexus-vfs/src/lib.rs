//! Real Virtual Filesystem (Local WebDAV Server + Windows Z:\ / Linux auto-mounter) for Rift.
//!
//! Exposes all local AND remote paired PCs' Storage Pools as a single unified network drive
//! (`http://127.0.0.1:<port>` -> mounted as `Z:\` on Windows or `dav://` on Linux) with
//! on-demand chunk streaming over `iroh` QUIC (`HTTP 206 Partial Content`).

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use axum::Router;
use chrono::Utc;
use nexus_core::{NexusError, NexusResult, StoragePool};
use nexus_net::MeshEngine;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;
use tracing::{info, warn};

/// Runtime status of the local WebDAV virtual filesystem server & OS drive mount.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VfsStatus {
    pub running: bool,
    pub webdav_url: String,
    pub mount_point: String,
    pub is_mounted: bool,
    pub last_message: String,
}

#[derive(Clone)]
struct DavState {
    engine: Arc<MeshEngine>,
}

/// Starts the local loopback WebDAV server (`127.0.0.1:<port>`) in a background Tokio task.
pub async fn start_webdav_server(engine: Arc<MeshEngine>, port: u16) -> NexusResult<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| NexusError::Network(format!("Impossible de démarrer WebDAV sur {addr}: {e}")))?;

    let actual_addr = listener.local_addr()?;
    let url = format!("http://127.0.0.1:{}", actual_addr.port());
    let state = DavState { engine };

    let app = Router::new()
        .fallback(handle_webdav)
        .with_state(state);

    info!(%url, "Rift local WebDAV VFS server listening");
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            warn!(error = %e, "WebDAV server stopped");
        }
    });

    Ok(url)
}

/// Mounts the local WebDAV server as a Windows network drive (e.g. `Z:`) or Linux GVFS mount.
pub fn mount_virtual_drive(mount_point: &str, webdav_url: &str) -> NexusResult<String> {
    #[cfg(target_os = "windows")]
    {
        let drive = mount_point.trim().trim_end_matches('\\');
        let drive_letter = if drive.ends_with(':') {
            drive.to_string()
        } else {
            format!("{drive}:")
        };

        // Disconnect any stale mapping first
        let _ = std::process::Command::new("net")
            .args(["use", &drive_letter, "/delete", "/y"])
            .output();

        let output = std::process::Command::new("net")
            .args(["use", &drive_letter, webdav_url, "/persistent:no"])
            .output()?;

        if output.status.success() {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("{drive_letter}\\"))
                .spawn();
            return Ok(format!("Lecteur virtuel {drive_letter}\\ monté sur {webdav_url}"));
        }

        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(NexusError::Config(format!(
            "Montage {drive_letter} refusé par Windows (assurez-vous que le service Windows 'WebClient' est démarré). Détails: {stderr} {stdout}"
        )))
    }

    #[cfg(not(target_os = "windows"))]
    {
        let dav_url = webdav_url.replacen("http://", "dav://", 1);
        let output = std::process::Command::new("gio")
            .args(["mount", &dav_url])
            .output();
        match output {
            Ok(o) if o.status.success() => Ok(format!("Volume WebDAV monté via GVFS ({dav_url})")),
            _ => Ok(format!(
                "Serveur WebDAV actif sur {webdav_url} (montez via gestionnaire de fichiers -> {dav_url} ou davfs2 sur {mount_point})"
            )),
        }
    }
}

pub fn unmount_virtual_drive(mount_point: &str) -> NexusResult<String> {
    #[cfg(target_os = "windows")]
    {
        let drive = mount_point.trim().trim_end_matches('\\');
        let drive_letter = if drive.ends_with(':') {
            drive.to_string()
        } else {
            format!("{drive}:")
        };
        let _ = std::process::Command::new("net")
            .args(["use", &drive_letter, "/delete", "/y"])
            .output()?;
        Ok(format!("Lecteur {drive_letter}\\ démonté"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = mount_point;
        Ok("Volume démonté".into())
    }
}

pub fn is_drive_mounted(mount_point: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        let drive = mount_point.trim().trim_end_matches('\\');
        let path = if drive.ends_with(':') {
            format!("{drive}\\")
        } else {
            format!("{drive}:\\")
        };
        std::path::Path::new(&path).exists()
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::path::Path::new(mount_point).exists()
    }
}

// ----------------------------------------------------------------------------
// RFC 4918 WebDAV HTTP Handler (Windows Explorer & Linux GVFS compatible)
// ----------------------------------------------------------------------------

async fn handle_webdav(State(state): State<DavState>, req: Request<Body>) -> Response<Body> {
    let method = req.method().clone();
    let raw_path = req.uri().path().to_string();
    let decoded_path = percent_decode(&raw_path);
    let headers = req.headers().clone();

    match method.as_str() {
        "OPTIONS" => Response::builder()
            .status(StatusCode::OK)
            .header("DAV", "1, 2")
            .header("MS-Author-Via", "DAV")
            .header(
                header::ALLOW,
                "OPTIONS, GET, HEAD, PUT, DELETE, PROPFIND, MKCOL, LOCK, UNLOCK",
            )
            .body(Body::empty())
            .unwrap(),

        "PROPFIND" => handle_propfind(&state.engine, &decoded_path, &headers).await,

        "GET" | "HEAD" => {
            handle_get_head(&state.engine, &decoded_path, &headers, method == Method::HEAD).await
        }

        "PUT" => {
            let body_bytes = match axum::body::to_bytes(req.into_body(), 256 * 1024 * 1024).await {
                Ok(b) => b,
                Err(_) => return text_resp(StatusCode::PAYLOAD_TOO_LARGE, "Fichier trop grand"),
            };
            let Some((pool, rel)) = resolve_pool_and_rel(&state.engine, &decoded_path).await else {
                return text_resp(StatusCode::FORBIDDEN, "Écriture interdite à la racine");
            };
            match state.engine.write_pool_file_bytes(&pool.pool_id, &rel, &body_bytes).await {
                Ok(_) => Response::builder()
                    .status(StatusCode::CREATED)
                    .body(Body::empty())
                    .unwrap(),
                Err(e) => text_resp(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }

        "MKCOL" => {
            let Some((pool, rel)) = resolve_pool_and_rel(&state.engine, &decoded_path).await else {
                return text_resp(StatusCode::FORBIDDEN, "Impossible de créer un pool ici");
            };
            match state.engine.create_dir_in_pool(&pool.pool_id, &rel).await {
                Ok(_) => Response::builder()
                    .status(StatusCode::CREATED)
                    .body(Body::empty())
                    .unwrap(),
                Err(e) => text_resp(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }

        "DELETE" => {
            let Some((pool, rel)) = resolve_pool_and_rel(&state.engine, &decoded_path).await else {
                return text_resp(StatusCode::FORBIDDEN, "Suppression interdite à la racine");
            };
            match state.engine.delete_in_pool(&pool.pool_id, &rel).await {
                Ok(_) => Response::builder()
                    .status(StatusCode::NO_CONTENT)
                    .body(Body::empty())
                    .unwrap(),
                Err(e) => text_resp(StatusCode::FORBIDDEN, &e.to_string()),
            }
        }

        "LOCK" => {
            let token = format!("urn:uuid:{}", chrono::Utc::now().timestamp_nanos_opt().unwrap_or(1));
            let xml = format!(
                r#"<?xml version="1.0" encoding="utf-8"?><D:prop xmlns:D="DAV:"><D:lockdiscovery><D:activelock><D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope><D:depth>0</D:depth><D:timeout>Second-600</D:timeout><D:locktoken><D:href>{token}</D:href></D:locktoken></D:activelock></D:lockdiscovery></D:prop>"#
            );
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
                .header("Lock-Token", format!("<{token}>"))
                .body(Body::from(xml))
                .unwrap()
        }

        "UNLOCK" => Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(Body::empty())
            .unwrap(),

        _ => text_resp(StatusCode::METHOD_NOT_ALLOWED, "Méthode non supportée"),
    }
}

async fn handle_propfind(
    engine: &Arc<MeshEngine>,
    decoded_path: &str,
    headers: &HeaderMap,
) -> Response<Body> {
    let depth = headers
        .get("Depth")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("1");

    let clean = decoded_path.trim_end_matches('/');
    let mut responses_xml = String::new();
    let now_rfc2822 = Utc::now().to_rfc2822();

    // Virtual root: lists every enabled Storage Pool (local + remote PCs)
    if clean.is_empty() || clean == "/" {
        responses_xml.push_str(&dav_dir_xml("/", &now_rfc2822));
        if depth != "0" {
            if let Ok(pools) = engine.db.list_storage_pools().await {
                for pool in pools.into_iter().filter(|p| p.is_enabled) {
                    let href = format!("{}/", encode_href(&pool.mount_prefix));
                    responses_xml.push_str(&dav_dir_xml(&href, &pool.updated_at.to_rfc2822()));
                }
            }
        }
        return xml_multistatus(responses_xml);
    }

    let Some((pool, rel)) = resolve_pool_and_rel(engine, clean).await else {
        return text_resp(StatusCode::NOT_FOUND, "Chemin introuvable");
    };

    // Check if `rel` is a directory or file by trying list_pool_dir first
    if rel.is_empty() {
        let self_href = format!("{}/", encode_href(&pool.mount_prefix));
        responses_xml.push_str(&dav_dir_xml(&self_href, &pool.updated_at.to_rfc2822()));
        if depth != "0" {
            if let Ok(entries) = engine.list_pool_dir(&pool.pool_id, "").await {
                for e in entries {
                    let href = if e.is_dir {
                        format!("{}/", encode_href(&e.virtual_path))
                    } else {
                        encode_href(&e.virtual_path)
                    };
                    if e.is_dir {
                        responses_xml.push_str(&dav_dir_xml(&href, &e.modified_at.to_rfc2822()));
                    } else {
                        responses_xml.push_str(&dav_file_xml(
                            &href,
                            e.size_bytes,
                            &e.modified_at.to_rfc2822(),
                        ));
                    }
                }
            }
        }
        return xml_multistatus(responses_xml);
    }

    // Try listing as directory; if it fails, treat as single file by querying parent dir
    match engine.list_pool_dir(&pool.pool_id, &rel).await {
        Ok(entries) => {
            let self_href = format!("{}/", encode_href(clean));
            responses_xml.push_str(&dav_dir_xml(&self_href, &now_rfc2822));
            if depth != "0" {
                for e in entries {
                    let href = if e.is_dir {
                        format!("{}/", encode_href(&e.virtual_path))
                    } else {
                        encode_href(&e.virtual_path)
                    };
                    if e.is_dir {
                        responses_xml.push_str(&dav_dir_xml(&href, &e.modified_at.to_rfc2822()));
                    } else {
                        responses_xml.push_str(&dav_file_xml(
                            &href,
                            e.size_bytes,
                            &e.modified_at.to_rfc2822(),
                        ));
                    }
                }
            }
            xml_multistatus(responses_xml)
        }
        Err(_) => {
            // Check file metadata via 0-byte range read
            match engine.read_pool_file_range(&pool.pool_id, &rel, 0, 0).await {
                Ok((_, total_size)) => {
                    let href = encode_href(clean);
                    responses_xml.push_str(&dav_file_xml(&href, total_size, &now_rfc2822));
                    xml_multistatus(responses_xml)
                }
                Err(_) => text_resp(StatusCode::NOT_FOUND, "Fichier ou dossier introuvable"),
            }
        }
    }
}

async fn handle_get_head(
    engine: &Arc<MeshEngine>,
    decoded_path: &str,
    headers: &HeaderMap,
    head_only: bool,
) -> Response<Body> {
    let Some((pool, rel)) = resolve_pool_and_rel(engine, decoded_path).await else {
        return text_resp(StatusCode::OK, "Rift WebDAV VFS Server Active");
    };
    if rel.is_empty() {
        return text_resp(StatusCode::OK, &format!("Rift Storage Pool: {}", pool.name));
    }

    let (_, total_size) = match engine.read_pool_file_range(&pool.pool_id, &rel, 0, 0).await {
        Ok(r) => r,
        Err(e) => return text_resp(StatusCode::NOT_FOUND, &e.to_string()),
    };

    if head_only {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_LENGTH, total_size.to_string())
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::empty())
            .unwrap();
    }

    // Parse optional HTTP Range header for instant on-demand media streaming
    let (start, end, is_partial) = if let Some(range_hdr) =
        headers.get(header::RANGE).and_then(|v| v.to_str().ok())
    {
        if let Some((s, e)) = parse_byte_range(range_hdr, total_size) {
            (s, e, true)
        } else {
            (0, total_size.saturating_sub(1), false)
        }
    } else {
        (0, total_size.saturating_sub(1), false)
    };

    let want_len = if total_size == 0 {
        0
    } else {
        (end - start + 1) as usize
    };
    let mut out = Vec::with_capacity(want_len.min(8 * 1024 * 1024));
    let mut offset = start;
    let mut remaining = want_len;

    while remaining > 0 {
        let req_len = remaining.min(nexus_net::STREAM_CHUNK_SIZE) as u32;
        match engine
            .read_pool_file_range(&pool.pool_id, &rel, offset, req_len)
            .await
        {
            Ok((chunk, _)) => {
                if chunk.is_empty() {
                    break;
                }
                offset += chunk.len() as u64;
                remaining = remaining.saturating_sub(chunk.len());
                out.extend_from_slice(&chunk);
            }
            Err(e) => return text_resp(StatusCode::BAD_GATEWAY, &e.to_string()),
        }
    }

    let mut builder = Response::builder()
        .status(if is_partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, out.len().to_string());

    if is_partial && total_size > 0 {
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{end}/{total_size}")) {
            builder = builder.header(header::CONTENT_RANGE, v);
        }
    }

    builder.body(Body::from(out)).unwrap()
}

async fn resolve_pool_and_rel(
    engine: &Arc<MeshEngine>,
    decoded_path: &str,
) -> Option<(StoragePool, String)> {
    let trimmed = decoded_path.trim_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.splitn(2, '/');
    let first = parts.next()?;
    let rel = parts.next().unwrap_or("").to_string();
    let prefix = format!("/{first}");

    let pool = engine.db.get_storage_pool_by_prefix(&prefix).await.ok()??;
    Some((pool, rel))
}

fn xml_multistatus(inner: String) -> Response<Body> {
    let xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">{inner}</D:multistatus>"#
    );
    Response::builder()
        .status(StatusCode::MULTI_STATUS)
        .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
        .body(Body::from(xml))
        .unwrap()
}

fn dav_dir_xml(href: &str, last_modified: &str) -> String {
    format!(
        r#"<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype><D:getlastmodified>{last_modified}</D:getlastmodified></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"#
    )
}

fn dav_file_xml(href: &str, size: u64, last_modified: &str) -> String {
    format!(
        r#"<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:resourcetype/><D:getcontentlength>{size}</D:getcontentlength><D:getlastmodified>{last_modified}</D:getlastmodified></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"#
    )
}

fn text_resp(status: StatusCode, msg: &str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(msg.to_string()))
        .unwrap()
}

fn parse_byte_range(header_val: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let spec = header_val.strip_prefix("bytes=")?;
    let (s, e) = spec.split_once('-')?;
    let start: u64 = s.parse().ok()?;
    let end: u64 = if e.is_empty() {
        total - 1
    } else {
        e.parse::<u64>().ok()?.min(total - 1)
    };
    if start <= end {
        Some((start, end))
    } else {
        None
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex_str, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn encode_href(path: &str) -> String {
    path.split('/')
        .map(|seg| {
            seg.bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("/")
}
