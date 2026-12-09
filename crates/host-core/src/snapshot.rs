use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sliver_ui_dsl::{A2UiCatalogManifest, UiTreeArena};
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Persisted "Compile Once, Run Forever" workspace snapshot record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSnapshotSummary {
    pub slug: String,
    pub title: String,
    pub catalog_sha256: String,
    pub dsl_bytes: usize,
    pub node_count: usize,
    pub compute_count: usize,
    pub launch_count: u64,
    pub updated_at_ms: u64,
}

/// Restored workspace ready to render on `wgpu` in <10ms (typically <1ms) with 0 cloud API calls.
#[derive(Debug, Clone)]
pub struct RestoredSnapshot {
    pub slug: String,
    pub title: String,
    pub dsl_source: String,
    pub arena: UiTreeArena,
    pub state_map: Map<String, Value>,
    pub load_latency_us: u64,
}

/// Embedded SQLite WAL snapshot engine for instant local app persistence.
pub struct SnapshotStore {
    conn: Connection,
}

impl SnapshotStore {
    /// Opens or initializes an on-disk SQLite WAL snapshot database.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path.as_ref())
            .with_context(|| format!("Failed to open SQLite snapshot DB at {:?}", path.as_ref()))?;
        Self::init_conn(conn)
    }

    /// Opens an ultra-fast in-memory SQLite snapshot database (for ephemeral sessions & benchmarks).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_conn(conn)
    }

    fn init_conn(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -8000;
             CREATE TABLE IF NOT EXISTS app_snapshots (
                 slug TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 dsl_source TEXT NOT NULL,
                 arena_json TEXT NOT NULL,
                 state_json TEXT NOT NULL,
                 catalog_sha256 TEXT NOT NULL,
                 node_count INTEGER NOT NULL,
                 compute_count INTEGER NOT NULL,
                 launch_count INTEGER NOT NULL DEFAULT 1,
                 created_at_ms INTEGER NOT NULL,
                 updated_at_ms INTEGER NOT NULL
             );",
        )?;
        Ok(Self { conn })
    }

    /// Saves or updates a compiled UI spec, its pre-parsed `SlotMap` AST, `@compute` scripts, and live state.
    pub fn save_snapshot(
        &self,
        slug: &str,
        title: &str,
        dsl_source: &str,
        arena: &UiTreeArena,
        state_map: &Map<String, Value>,
    ) -> Result<u64> {
        let t0 = Instant::now();
        let arena_json = serde_json::to_string(arena)?;
        let state_json = serde_json::to_string(state_map)?;
        let manifest = A2UiCatalogManifest::current();
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        self.conn.execute(
            "INSERT INTO app_snapshots (
                 slug, title, dsl_source, arena_json, state_json, catalog_sha256,
                 node_count, compute_count, launch_count, created_at_ms, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?9)
             ON CONFLICT(slug) DO UPDATE SET
                 title = excluded.title,
                 dsl_source = excluded.dsl_source,
                 arena_json = excluded.arena_json,
                 state_json = excluded.state_json,
                 catalog_sha256 = excluded.catalog_sha256,
                 node_count = excluded.node_count,
                 compute_count = excluded.compute_count,
                 updated_at_ms = excluded.updated_at_ms;",
            params![
                slug,
                title,
                dsl_source,
                arena_json,
                state_json,
                manifest.catalog_sha256,
                arena.nodes.len() as i64,
                arena.computes.len() as i64,
                now_ms as i64,
            ],
        )?;

        Ok(t0.elapsed().as_micros() as u64)
    }

    /// Instantaneously restores a pre-compiled app from SQLite with zero re-parsing and zero LLM calls.
    pub fn load_snapshot(&self, slug: &str) -> Result<Option<RestoredSnapshot>> {
        let t0 = Instant::now();
        let row: Option<(String, String, String, String)> = self
            .conn
            .query_row(
                "SELECT title, dsl_source, arena_json, state_json
                 FROM app_snapshots WHERE slug = ?1",
                params![slug],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        let Some((title, dsl_source, arena_json, state_json)) = row else {
            return Ok(None);
        };

        let _ = self.conn.execute(
            "UPDATE app_snapshots SET launch_count = launch_count + 1 WHERE slug = ?1",
            params![slug],
        );

        let arena: UiTreeArena = serde_json::from_str(&arena_json)?;
        let state_map: Map<String, Value> = serde_json::from_str(&state_json)?;
        let load_latency_us = t0.elapsed().as_micros() as u64;

        Ok(Some(RestoredSnapshot {
            slug: slug.to_string(),
            title,
            dsl_source,
            arena,
            state_map,
            load_latency_us,
        }))
    }

    /// Lists all persisted local workspaces sorted by most recently updated.
    pub fn list_snapshots(&self) -> Result<Vec<AppSnapshotSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT slug, title, catalog_sha256, LENGTH(dsl_source), node_count, compute_count, launch_count, updated_at_ms
             FROM app_snapshots ORDER BY updated_at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(AppSnapshotSummary {
                slug: r.get(0)?,
                title: r.get(1)?,
                catalog_sha256: r.get(2)?,
                dsl_bytes: r.get::<_, i64>(3)? as usize,
                node_count: r.get::<_, i64>(4)? as usize,
                compute_count: r.get::<_, i64>(5)? as usize,
                launch_count: r.get::<_, i64>(6)? as u64,
                updated_at_ms: r.get::<_, i64>(7)? as u64,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }
}
