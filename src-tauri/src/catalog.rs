use rusqlite::{params, Connection, OpenFlags, OptionalExtension, MAIN_DB};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::UNIX_EPOCH,
};
use symphonia::core::{
    formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};
use uuid::Uuid;
use walkdir::WalkDir;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[derive(Clone)]
pub struct Catalog {
    path: PathBuf,
}
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    pub id: String,
    pub name: String,
    pub path: String,
    pub online: bool,
    pub count: i64,
    pub exclusions: Vec<String>,
    pub last_scan: Option<String>,
    pub volume_uuid: Option<String>,
}
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub root_id: Option<String>,
    pub root_name: Option<String>,
    pub status: String,
    pub priority: i64,
    pub attempts: i64,
    pub max_attempts: i64,
    pub indexed: i64,
    pub errors: i64,
    pub skipped: i64,
    pub current: String,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub count: i64,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SmartQuery {
    pub id: String,
    pub name: String,
    pub filter_json: String,
    pub created_at: String,
}
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AudioFile {
    pub id: String,
    pub root_id: String,
    pub name: String,
    pub relative_path: String,
    pub size: i64,
    pub format: String,
    pub codec: Option<String>,
    pub duration: Option<f64>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub bit_depth: Option<u32>,
    pub status: String,
    pub error: Option<String>,
    pub favorite: bool,
    pub tags: Vec<String>,
    pub notes: String,
    pub rating: u8,
    pub user_status: String,
    pub duplicate_count: u32,
}
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub text: String,
    pub root_id: Option<String>,
    pub favorites: bool,
    pub format: Option<String>,
    pub collection_id: Option<String>,
    pub min_rating: Option<u8>,
    pub duplicates_only: bool,
    pub after: Option<Cursor>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Cursor {
    pub name: String,
    pub id: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    pub roots: Vec<Root>,
    pub files: Vec<AudioFile>,
    pub collections: Vec<Collection>,
    pub smart_queries: Vec<SmartQuery>,
    pub total: i64,
    pub favorites: i64,
    pub duplicates: i64,
    pub matched: i64,
    pub next: Option<Cursor>,
    pub scanning: bool,
    pub active_jobs: i64,
    pub queue_paused: bool,
    pub tray: Vec<AudioFile>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateLocation {
    pub file_id: String,
    pub root_id: String,
    pub root_name: String,
    pub relative_path: String,
    pub full_path: String,
    pub size: i64,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateSummary {
    pub duplicate_files_count: i64,
    pub duplicate_groups_count: i64,
    pub wasted_bytes: i64,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    pub favorite: bool,
    pub tags: Vec<String>,
    pub notes: String,
    #[serde(default)]
    pub rating: u8,
    #[serde(default = "default_status")]
    pub status: String,
}
fn default_status() -> String {
    "pending".to_string()
}
impl Default for Annotation {
    fn default() -> Self {
        Self {
            favorite: false,
            tags: Vec::new(),
            notes: String::new(),
            rating: 0,
            status: "pending".to_string(),
        }
    }
}
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub indexed: usize,
    pub errors: usize,
    pub skipped: usize,
    pub done: bool,
    pub canceled: bool,
    pub current: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportItem {
    pub source_id: String,
    pub source_path: String,
    pub destination_name: String,
    pub sha256: String,
}
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub completed_files: usize,
    pub total_files: usize,
    pub copied_bytes: u64,
    pub total_bytes: u64,
    pub current: String,
    pub done: bool,
    pub canceled: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub directory: String,
    pub files: Vec<ExportItem>,
}

impl Catalog {
    pub fn open(path: PathBuf) -> Result<Self> {
        let catalog = Self { path };
        let conn = catalog.connect()?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let mut version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > 4 {
            return Err("El catálogo pertenece a una versión más reciente".into());
        }
        if version == 0 {
            conn.execute_batch(&format!(
                "BEGIN IMMEDIATE;\n{}\nCOMMIT;",
                include_str!("../migrations/001_catalog.sql")
            ))?;
            conn.pragma_update(None, "user_version", 1)?;
            version = 1;
        }
        if version == 1 {
            conn.execute_batch(&format!(
                "BEGIN IMMEDIATE;\n{}\nCOMMIT;",
                include_str!("../migrations/002_phase1.sql")
            ))?;
            conn.pragma_update(None, "user_version", 2)?;
            version = 2;
        }
        if version == 2 {
            conn.execute_batch(&format!(
                "BEGIN IMMEDIATE;\n{}\nCOMMIT;",
                include_str!("../migrations/003_jobs.sql")
            ))?;
            conn.pragma_update(None, "user_version", 3)?;
            version = 3;
        }
        if version == 3 {
            conn.execute_batch(&format!(
                "BEGIN IMMEDIATE;\n{}\nCOMMIT;",
                include_str!("../migrations/004_tray.sql")
            ))?;
            conn.pragma_update(None, "user_version", 4)?;
        }
        drop(conn);
        catalog.recover_interrupted_jobs()?;
        Ok(catalog)
    }
    fn connect(&self) -> Result<Connection> {
        let conn = Connection::open(&self.path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Ok(conn)
    }
    pub fn add_root(&self, path: &Path) -> Result<String> {
        let path = path.canonicalize()?;
        if !path.is_dir() {
            return Err("Selecciona una carpeta".into());
        }
        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT id, path FROM roots")?;
        for root in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (id, existing) = root?;
            let existing = Path::new(&existing);
            if existing == path {
                return Ok(id);
            }
            if existing.starts_with(&path) || path.starts_with(existing) {
                return Err("Esta carpeta se solapa con una fuente ya añadida".into());
            }
        }
        let id = Uuid::new_v4().to_string();
        let volume_uuid = detect_volume_uuid(&path);
        conn.execute(
            "INSERT INTO roots(id,path,name,volume_uuid) VALUES (?1,?2,?3,?4)",
            params![
                id,
                path.to_str().ok_or("Ruta no válida en UTF-8")?,
                path.file_name().unwrap_or_default().to_string_lossy(),
                volume_uuid
            ],
        )?;
        Ok(id)
    }
    /// Capture a consistent SQLite snapshot, including committed WAL data.
    /// Audio originals are intentionally outside this catalog backup.
    pub fn backup_to(&self, destination: &Path) -> Result<PathBuf> {
        if !destination.is_dir() {
            return Err("Selecciona una carpeta para el respaldo".into());
        }
        let mut temp = tempfile::NamedTempFile::new_in(destination)?;
        self.connect()?.backup(MAIN_DB, temp.path(), None)?;
        validate_catalog_snapshot(temp.path())?;
        temp.as_file_mut().sync_all()?;
        let path = destination.join(format!("AudioAtlas-catalog-{}.sqlite", Uuid::new_v4()));
        temp.persist_noclobber(&path)?;
        Ok(path)
    }
    /// Stage a validated, consistent snapshot for the next application launch.
    pub fn stage_restore(source: &Path, data_dir: &Path) -> Result<()> {
        let pending = data_dir.join("catalog-restore-pending.sqlite");
        if pending.exists() {
            return Err("Ya hay una restauración preparada; reinicia la aplicación".into());
        }
        validate_catalog_snapshot(source)?;
        let temp = tempfile::NamedTempFile::new_in(data_dir)?;
        Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?.backup(
            MAIN_DB,
            temp.path(),
            None,
        )?;
        validate_catalog_snapshot(temp.path())?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(pending)?;
        Ok(())
    }
    /// Run before opening the app's catalog. Keep a recovery snapshot of the
    /// previous catalog because restore replaces its organization in place.
    pub fn apply_pending_restore(data_dir: &Path) -> Result<Option<PathBuf>> {
        let pending = data_dir.join("catalog-restore-pending.sqlite");
        if !pending.exists() {
            return Ok(None);
        }
        validate_catalog_snapshot(&pending)?;
        let current = data_dir.join("catalog.sqlite");
        let recovery = if current.exists() {
            let path = data_dir.join(format!("catalog-before-restore-{}.sqlite", Uuid::new_v4()));
            Connection::open(&current)?.backup(MAIN_DB, &path, None)?;
            Some(path)
        } else {
            None
        };
        let applied = (|| -> Result<()> {
            let mut destination = Connection::open(&current)?;
            destination.restore(MAIN_DB, &pending, None::<fn(rusqlite::backup::Progress)>)?;
            drop(destination);
            validate_catalog_snapshot(&current)?;
            // Upgrade restored v2 backups cleanly to the current schema.
            Catalog::open(current.clone())?;
            validate_catalog_snapshot(&current)
        })();
        if let Err(error) = applied {
            if let Some(previous) = &recovery {
                let mut destination = Connection::open(&current)?;
                destination.restore(MAIN_DB, previous, None::<fn(rusqlite::backup::Progress)>)?;
            }
            return Err(error);
        }
        fs::remove_file(pending)?;
        Ok(recovery)
    }
    fn root_path(&self, id: &str) -> Result<PathBuf> {
        Ok(PathBuf::from(self.connect()?.query_row(
            "SELECT path FROM roots WHERE id=?1",
            [id],
            |r| r.get::<_, String>(0),
        )?))
    }
    fn load_root_exclusions(&self, id: &str) -> Result<Vec<String>> {
        let raw: String =
            self.connect()?
                .query_row("SELECT exclusions FROM roots WHERE id=?1", [id], |r| {
                    r.get(0)
                })?;
        Ok(serde_json::from_str(&raw).unwrap_or_default())
    }
    pub fn update_root_exclusions(&self, id: &str, exclusions: &[String]) -> Result<Vec<String>> {
        let mut cleaned = Vec::new();
        for pattern in exclusions {
            let trimmed = pattern.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.len() > 200 {
                return Err("Cada exclusión admite hasta 200 bytes".into());
            }
            if !cleaned
                .iter()
                .any(|x: &String| x.eq_ignore_ascii_case(trimmed))
            {
                cleaned.push(trimmed.to_string());
            }
        }
        if cleaned.len() > 100 {
            return Err("Se admiten hasta 100 exclusiones por fuente".into());
        }
        let conn = self.connect()?;
        let count = conn.execute(
            "UPDATE roots SET exclusions=?1 WHERE id=?2",
            params![serde_json::to_string(&cleaned)?, id],
        )?;
        if count == 0 {
            return Err("Fuente no encontrada".into());
        }
        Ok(cleaned)
    }
    /// Remove a source and its catalog entries without touching original audio files.
    pub fn remove_root(&self, id: &str) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        let running: i64 = tx.query_row(
            "SELECT COUNT(*) FROM jobs WHERE root_id=?1 AND status='running'",
            [id],
            |r| r.get(0),
        )?;
        if running > 0 {
            return Err("Detén el escaneo de esta fuente antes de quitarla".into());
        }
        let exists: bool = tx
            .query_row("SELECT 1 FROM roots WHERE id=?1", [id], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !exists {
            return Err("Fuente no encontrada".into());
        }
        tx.execute(
            "DELETE FROM search WHERE file_id IN (SELECT id FROM files WHERE root_id=?1)",
            [id],
        )?;
        tx.execute(
            "DELETE FROM annotations WHERE file_id IN (SELECT id FROM files WHERE root_id=?1)",
            [id],
        )?;
        tx.execute(
            "DELETE FROM collection_items WHERE file_id IN (SELECT id FROM files WHERE root_id=?1)",
            [id],
        )?;
        tx.execute(
            "DELETE FROM tray_items WHERE file_id IN (SELECT id FROM files WHERE root_id=?1)",
            [id],
        )?;
        tx.execute(
            "DELETE FROM file_contents WHERE file_id IN (SELECT id FROM files WHERE root_id=?1)",
            [id],
        )?;
        tx.execute("DELETE FROM files WHERE root_id=?1", [id])?;
        tx.execute("DELETE FROM jobs WHERE root_id=?1", [id])?;
        tx.execute("DELETE FROM roots WHERE id=?1", [id])?;
        tx.execute(
            "DELETE FROM contents WHERE hash NOT IN (SELECT hash FROM file_contents)",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn resolve(&self, id: &str) -> Result<PathBuf> {
        let (root, relative): (String,String) = self.connect()?.query_row("SELECT r.path,f.relative_path FROM files f JOIN roots r ON r.id=f.root_id WHERE f.id=?1", [id], |r| Ok((r.get(0)?,r.get(1)?)))?;
        let root = Path::new(&root).canonicalize()?;
        let path = root.join(relative).canonicalize()?;
        if !path.starts_with(&root) || !path.is_file() {
            return Err("El archivo no está dentro de una fuente autorizada".into());
        }
        Ok(path)
    }
    pub fn scan(
        &self,
        root_id: &str,
        cancel: &AtomicBool,
        mut progress: impl FnMut(ScanProgress),
    ) -> Result<ScanProgress> {
        let root = self.root_path(root_id)?;
        if !root.is_dir() {
            return Err("Fuente desconectada; el catálogo y las etiquetas se conservan".into());
        }
        let mut conn = self.connect()?;
        let stored_uuid: Option<String> = conn.query_row(
            "SELECT volume_uuid FROM roots WHERE id=?1",
            [root_id],
            |r| r.get(0),
        )?;
        let live_uuid = detect_volume_uuid(&root);
        match (&stored_uuid, &live_uuid) {
            (Some(saved), Some(live)) if saved != live => {
                return Err(
                    "El volumen montado en esta ruta no coincide con la fuente original; se conservan los registros"
                        .into(),
                );
            }
            (None, Some(live)) => {
                conn.execute(
                    "UPDATE roots SET volume_uuid=?1 WHERE id=?2",
                    params![live, root_id],
                )?;
            }
            _ => {}
        }
        let exclusions = self.load_root_exclusions(root_id)?;
        let mut report = ScanProgress::default();
        for entry in WalkDir::new(&root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                if e.file_name().to_string_lossy().starts_with('.') {
                    return false;
                }
                match e.path().strip_prefix(&root) {
                    Ok(rel) => !is_excluded(rel, &exclusions),
                    Err(_) => false,
                }
            })
        {
            if cancel.load(Ordering::Relaxed) {
                report.canceled = true;
                break;
            }
            let entry = match entry {
                Ok(e) => e,
                Err(_) => {
                    report.errors += 1;
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            // macOS UF_DATALESS: never hydrate iCloud placeholders as a side effect.
            #[cfg(target_os = "macos")]
            {
                use std::os::macos::fs::MetadataExt;
                if entry
                    .metadata()
                    .map(|m| m.st_flags() & 0x40000000 != 0)
                    .unwrap_or(true)
                {
                    report.skipped += 1;
                    continue;
                }
            }
            let ext = entry
                .path()
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            if ![
                "wav", "wave", "aif", "aiff", "flac", "mp3", "m4a", "aac", "ogg", "oga",
            ]
            .contains(&ext.as_str())
            {
                continue;
            }
            report.current = entry.file_name().to_string_lossy().into_owned();
            let result = (|| -> Result<()> {
                let relative = entry
                    .path()
                    .strip_prefix(&root)?
                    .to_str()
                    .ok_or("Ruta no UTF-8")?
                    .to_string();
                let before = stamp(entry.path())?;
                let previous: Option<(String, i64, String)> = conn
                    .query_row(
                        "SELECT id,size,mtime FROM files WHERE root_id=?1 AND relative_path=?2",
                        params![root_id, relative],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                if previous
                    .as_ref()
                    .is_some_and(|(_, size, time)| *size == before.0 && *time == before.1)
                {
                    conn.execute("UPDATE files SET status=CASE WHEN error IS NULL THEN 'ready' ELSE 'unsupported' END WHERE root_id=?1 AND relative_path=?2", params![root_id,relative])?;
                    return Ok(());
                }
                // The old digest no longer describes this path, even if probing fails.
                if let Some((id, _, _)) = &previous {
                    conn.execute("DELETE FROM file_contents WHERE file_id=?1", [id])?;
                }
                let metadata = probe(entry.path());
                if stamp(entry.path())? != before {
                    return Err("El archivo cambió durante la lectura; vuelve a escanear".into());
                }
                let id = previous
                    .map(|x| x.0)
                    .unwrap_or_else(|| Uuid::new_v4().to_string());
                let (duration, sample_rate, channels, bit_depth, codec, error) = match metadata {
                    Ok(m) => (
                        m.duration,
                        m.sample_rate,
                        m.channels,
                        m.bit_depth,
                        Some(m.codec),
                        None,
                    ),
                    Err(e) => {
                        report.errors += 1;
                        (None, None, None, None, None, Some(e.to_string()))
                    }
                };
                let tx = conn.transaction()?;
                tx.execute("INSERT INTO files (id,root_id,relative_path,name,size,mtime,format,codec,duration,sample_rate,channels,bit_depth,status,error) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14) ON CONFLICT(root_id,relative_path) DO UPDATE SET size=excluded.size,mtime=excluded.mtime,format=excluded.format,codec=excluded.codec,duration=excluded.duration,sample_rate=excluded.sample_rate,channels=excluded.channels,bit_depth=excluded.bit_depth,status=excluded.status,error=excluded.error", params![id,root_id,relative,report.current,before.0,before.1,ext.to_uppercase(),codec,duration,sample_rate,channels,bit_depth,if error.is_some() {"unsupported"} else {"ready"},error])?;
                tx.execute(
                    "INSERT OR IGNORE INTO annotations(file_id) VALUES (?1)",
                    [&id],
                )?;
                refresh_search(&tx, &id)?;
                tx.commit()?;
                Ok(())
            })();
            if result.is_err() {
                report.errors += 1;
            }
            report.indexed += 1;
            if report.indexed % 10 == 0 {
                progress(report.clone());
            }
        }
        if !report.canceled && root.is_dir() {
            // Only a completed scan may mark missing files. Never erase their annotations.
            let mut stmt = conn.prepare("SELECT id,relative_path FROM files WHERE root_id=?1")?;
            let known = stmt
                .query_map([root_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            drop(stmt);
            for (id, path) in known {
                if !root.join(path).exists() {
                    let tx = conn.transaction()?;
                    tx.execute("DELETE FROM file_contents WHERE file_id=?1", [&id])?;
                    tx.execute("UPDATE files SET status='missing' WHERE id=?1", [&id])?;
                    tx.commit()?;
                }
            }
            conn.execute(
                "UPDATE roots SET last_scan=CURRENT_TIMESTAMP WHERE id=?1",
                [root_id],
            )?;
        }
        if !report.canceled {
            self.index_duplicates()?;
        }
        report.done = true;
        progress(report.clone());
        Ok(report)
    }
    pub fn query(&self, query: Query) -> Result<Library> {
        let conn = self.connect()?;
        let roots = conn
            .prepare("SELECT r.id,r.name,r.path,COUNT(f.id),r.exclusions,r.last_scan,r.volume_uuid FROM roots r LEFT JOIN files f ON f.root_id=r.id GROUP BY r.id ORDER BY r.name")?
            .query_map([], |r| {
                let path: String = r.get(2)?;
                let exclusions_raw: String = r.get(4)?;
                let volume_uuid: Option<String> = r.get(6)?;
                let dir_exists = Path::new(&path).is_dir();
                let volume_matches = match (&volume_uuid, dir_exists) {
                    (Some(saved), true) => detect_volume_uuid(Path::new(&path))
                        .is_none_or(|live| live == *saved),
                    _ => true,
                };
                Ok(Root {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    online: dir_exists && volume_matches,
                    path,
                    count: r.get(3)?,
                    exclusions: serde_json::from_str(&exclusions_raw).unwrap_or_default(),
                    last_scan: r.get(5)?,
                    volume_uuid,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let active_jobs: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM jobs WHERE status IN ('queued','running','paused','interrupted')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let collections = self.list_collections_with_conn(&conn)?;
        let smart_queries = self.list_smart_queries_with_conn(&conn)?;
        let total = conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?;
        let favorites = conn.query_row(
            "SELECT COUNT(*) FROM annotations WHERE favorite=1",
            [],
            |r| r.get(0),
        )?;
        let duplicates: i64 = conn
            .query_row(
                "SELECT COUNT(DISTINCT fc.file_id) \
                 FROM file_contents fc \
                 JOIN (SELECT hash FROM file_contents GROUP BY hash HAVING COUNT(*) > 1) d \
                   ON d.hash = fc.hash",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let search = query
            .text
            .split_whitespace()
            .take(20)
            .map(|s| format!("\"{}\"*", s.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" AND ");
        let search = if search.is_empty() {
            None
        } else {
            Some(search)
        };
        let base = "FROM files f JOIN annotations a ON a.file_id=f.id WHERE (?1 IS NULL OR f.id IN (SELECT file_id FROM search WHERE search MATCH ?1)) AND (?2 IS NULL OR f.root_id=?2) AND (?3=0 OR a.favorite=1) AND (?4 IS NULL OR f.format=?4) AND (?5 IS NULL OR f.id IN (SELECT file_id FROM collection_items WHERE collection_id=?5)) AND (?6 IS NULL OR a.rating>=?6) AND (?7=0 OR f.id IN (SELECT fc.file_id FROM file_contents fc JOIN (SELECT hash FROM file_contents GROUP BY hash HAVING COUNT(*) > 1) d ON d.hash = fc.hash))";
        let matched = conn.query_row(
            &format!("SELECT COUNT(*) {base}"),
            params![
                search,
                query.root_id,
                query.favorites,
                query.format,
                query.collection_id,
                query.min_rating,
                query.duplicates_only
            ],
            |r| r.get(0),
        )?;
        let sql = format!(
            "SELECT f.id,f.root_id,f.name,f.relative_path,f.size,f.format,f.codec,f.duration,f.sample_rate,\
             f.channels,f.bit_depth,f.status,f.error,a.favorite,a.tags,a.notes,a.rating,a.status,\
             MAX(0, COALESCE((SELECT COUNT(*) - 1 FROM file_contents fc2 WHERE fc2.hash = (SELECT hash FROM file_contents fc WHERE fc.file_id = f.id)), 0)) \
             {base} AND (?8 IS NULL OR (f.name,f.id)>(?8,?9)) ORDER BY f.name,f.id LIMIT 101"
        );
        let mut files = conn
            .prepare(&sql)?
            .query_map(
                params![
                    search,
                    query.root_id,
                    query.favorites,
                    query.format,
                    query.collection_id,
                    query.min_rating,
                    query.duplicates_only,
                    query.after.as_ref().map(|x| &x.name),
                    query.after.as_ref().map(|x| &x.id)
                ],
                |r| {
                    Ok(AudioFile {
                        id: r.get(0)?,
                        root_id: r.get(1)?,
                        name: r.get(2)?,
                        relative_path: r.get(3)?,
                        size: r.get(4)?,
                        format: r.get(5)?,
                        codec: r.get(6)?,
                        duration: r.get(7)?,
                        sample_rate: r.get(8)?,
                        channels: r.get(9)?,
                        bit_depth: r.get(10)?,
                        status: r.get(11)?,
                        error: r.get(12)?,
                        favorite: r.get(13)?,
                        tags: serde_json::from_str(&r.get::<_, String>(14)?).unwrap_or_default(),
                        notes: r.get(15)?,
                        rating: r.get(16)?,
                        user_status: r.get(17)?,
                        duplicate_count: r.get::<_, i64>(18)? as u32,
                    })
                },
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let next = if files.len() > 100 {
            files.pop();
            files.last().map(|f| Cursor {
                name: f.name.clone(),
                id: f.id.clone(),
            })
        } else {
            None
        };
        for file in &mut files {
            if roots.iter().any(|r| r.id == file.root_id && !r.online) {
                file.status = "offline".into();
            }
        }
        let tray = self.list_tray_with_conn(&conn, &roots)?;
        Ok(Library {
            roots,
            files,
            collections,
            smart_queries,
            total,
            favorites,
            duplicates,
            matched,
            next,
            scanning: false,
            active_jobs,
            queue_paused: false,
            tray,
        })
    }
    pub fn annotate(&self, id: &str, mut annotation: Annotation) -> Result<()> {
        if annotation.notes.len() > 20000 || annotation.tags.len() > 100 {
            return Err("Las anotaciones superan el tamaño permitido".into());
        }
        if annotation.rating > 5 {
            return Err("La valoración debe estar entre 0 y 5".into());
        }
        annotation.tags = annotation
            .tags
            .into_iter()
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
        if annotation.tags.iter().any(|x| x.len() > 100) {
            return Err("Cada etiqueta admite hasta 100 bytes".into());
        }
        annotation.tags.sort();
        annotation.tags.dedup();
        let status = if annotation.status.trim().is_empty() {
            "pending".to_string()
        } else {
            annotation.status.trim().to_string()
        };
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        let count = tx.execute(
            "UPDATE annotations SET favorite=?1,tags=?2,notes=?3,rating=?4,status=?5 WHERE file_id=?6",
            params![
                annotation.favorite,
                serde_json::to_string(&annotation.tags)?,
                annotation.notes,
                annotation.rating,
                status,
                id
            ],
        )?;
        if count == 0 {
            return Err("Archivo no encontrado en el catálogo".into());
        }
        refresh_search(&tx, id)?;
        tx.commit()?;
        Ok(())
    }
    fn list_collections_with_conn(&self, conn: &Connection) -> Result<Vec<Collection>> {
        let mut stmt = conn.prepare(
            "SELECT c.id, c.name, c.color, COUNT(ci.file_id), c.created_at, c.updated_at \
             FROM collections c \
             LEFT JOIN collection_items ci ON ci.collection_id = c.id \
             GROUP BY c.id \
             ORDER BY c.name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Collection {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                count: r.get(3)?,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }
    pub fn list_collections(&self) -> Result<Vec<Collection>> {
        let conn = self.connect()?;
        self.list_collections_with_conn(&conn)
    }
    pub fn create_collection(&self, name: &str, color: Option<&str>) -> Result<Collection> {
        let name = name.trim();
        if name.is_empty() {
            return Err("El nombre de la colección no puede estar vacío".into());
        }
        if name.len() > 100 {
            return Err("El nombre de la colección no puede exceder 100 caracteres".into());
        }
        let id = Uuid::new_v4().to_string();
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO collections (id, name, color) VALUES (?1, ?2, ?3)",
            params![id, name, color],
        )?;
        let (created_at, updated_at): (String, String) = conn.query_row(
            "SELECT created_at, updated_at FROM collections WHERE id=?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(Collection {
            id,
            name: name.to_string(),
            color: color.map(|s| s.to_string()),
            count: 0,
            created_at,
            updated_at,
        })
    }
    pub fn rename_collection(&self, id: &str, name: &str, color: Option<&str>) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err("El nombre de la colección no puede estar vacío".into());
        }
        if name.len() > 100 {
            return Err("El nombre de la colección no puede exceder 100 caracteres".into());
        }
        let conn = self.connect()?;
        let count = conn.execute(
            "UPDATE collections SET name=?1, color=COALESCE(?2, color), updated_at=CURRENT_TIMESTAMP WHERE id=?3",
            params![name, color, id],
        )?;
        if count == 0 {
            return Err("Colección no encontrada".into());
        }
        Ok(())
    }
    pub fn delete_collection(&self, id: &str) -> Result<()> {
        let conn = self.connect()?;
        let count = conn.execute("DELETE FROM collections WHERE id=?1", [id])?;
        if count == 0 {
            return Err("Colección no encontrada".into());
        }
        Ok(())
    }
    pub fn add_to_collection(&self, collection_id: &str, file_ids: &[String]) -> Result<usize> {
        if file_ids.is_empty() {
            return Ok(0);
        }
        let mut conn = self.connect()?;
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM collections WHERE id=?1",
                [collection_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        if !exists {
            return Err("Colección no encontrada".into());
        }
        let tx = conn.transaction()?;
        let mut added = 0;
        let mut next_pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM collection_items WHERE collection_id=?1",
            [collection_id],
            |r| r.get(0),
        )?;
        for file_id in file_ids {
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO collection_items (collection_id, file_id, position) VALUES (?1, ?2, ?3)",
                params![collection_id, file_id, next_pos],
            )?;
            if inserted > 0 {
                added += 1;
                next_pos += 1;
            }
        }
        tx.execute(
            "UPDATE collections SET updated_at=CURRENT_TIMESTAMP WHERE id=?1",
            [collection_id],
        )?;
        tx.commit()?;
        Ok(added)
    }
    pub fn remove_from_collection(&self, collection_id: &str, file_ids: &[String]) -> Result<()> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        for file_id in file_ids {
            tx.execute(
                "DELETE FROM collection_items WHERE collection_id=?1 AND file_id=?2",
                params![collection_id, file_id],
            )?;
        }
        tx.execute(
            "UPDATE collections SET updated_at=CURRENT_TIMESTAMP WHERE id=?1",
            [collection_id],
        )?;
        tx.commit()?;
        Ok(())
    }
    fn list_smart_queries_with_conn(&self, conn: &Connection) -> Result<Vec<SmartQuery>> {
        let mut stmt = conn.prepare(
            "SELECT id, name, filter_json, created_at FROM smart_queries ORDER BY name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SmartQuery {
                id: r.get(0)?,
                name: r.get(1)?,
                filter_json: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }
    pub fn list_smart_queries(&self) -> Result<Vec<SmartQuery>> {
        let conn = self.connect()?;
        self.list_smart_queries_with_conn(&conn)
    }
    pub fn save_smart_query(&self, name: &str, filter_json: &str) -> Result<SmartQuery> {
        let name = name.trim();
        if name.is_empty() {
            return Err("El nombre del filtro no puede estar vacío".into());
        }
        if name.len() > 100 {
            return Err("El nombre del filtro no puede exceder 100 caracteres".into());
        }
        let _parsed: serde_json::Value = serde_json::from_str(filter_json)
            .map_err(|_| "El filtro guardado debe ser un JSON válido")?;
        let id = Uuid::new_v4().to_string();
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO smart_queries (id, name, filter_json) VALUES (?1, ?2, ?3)",
            params![id, name, filter_json],
        )?;
        let created_at: String = conn.query_row(
            "SELECT created_at FROM smart_queries WHERE id=?1",
            [&id],
            |r| r.get(0),
        )?;
        Ok(SmartQuery {
            id,
            name: name.to_string(),
            filter_json: filter_json.to_string(),
            created_at,
        })
    }
    pub fn delete_smart_query(&self, id: &str) -> Result<()> {
        let conn = self.connect()?;
        let count = conn.execute("DELETE FROM smart_queries WHERE id=?1", [id])?;
        if count == 0 {
            return Err("Filtro guardado no encontrado".into());
        }
        Ok(())
    }
    /// Any job left in `running` when the catalog opens did not finish cleanly.
    pub fn recover_interrupted_jobs(&self) -> Result<usize> {
        let conn = self.connect()?;
        let count = conn.execute(
            "UPDATE jobs SET status='interrupted', error='Interrumpido al cerrar la aplicación; reanuda para continuar', updated_at=CURRENT_TIMESTAMP WHERE status='running'",
            [],
        )?;
        Ok(count)
    }
    pub fn enqueue_scan_job(&self, root_id: &str) -> Result<Job> {
        let conn = self.connect()?;
        let exists: bool = conn
            .query_row("SELECT 1 FROM roots WHERE id=?1", [root_id], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !exists {
            return Err("Fuente no encontrada".into());
        }
        if let Some(id) = conn
            .query_row(
                "SELECT id FROM jobs WHERE root_id=?1 AND kind='scan' AND status IN ('queued','running') LIMIT 1",
                [root_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            return self
                .get_job_with_conn(&conn, &id)?
                .ok_or_else(|| "Trabajo no encontrado".into());
        }
        let id = Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO jobs (id, kind, root_id, status, priority, max_attempts) VALUES (?1, 'scan', ?2, 'queued', 0, 3)",
            params![id, root_id],
        )?;
        self.get_job_with_conn(&conn, &id)?
            .ok_or_else(|| "Trabajo no encontrado".into())
    }
    pub fn has_queued_job(&self) -> Result<bool> {
        let conn = self.connect()?;
        Ok(conn
            .query_row(
                "SELECT 1 FROM jobs WHERE status='queued' LIMIT 1",
                [],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false))
    }
    pub fn claim_next_job(&self) -> Result<Option<Job>> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let next_id: Option<String> = tx
            .query_row(
                "SELECT id FROM jobs WHERE status='queued' ORDER BY priority DESC, created_at ASC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = next_id else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE jobs SET status='running', attempts=attempts+1, error=NULL, started_at=COALESCE(started_at, CURRENT_TIMESTAMP), updated_at=CURRENT_TIMESTAMP WHERE id=?1",
            [&id],
        )?;
        let job = self.get_job_with_conn(&tx, &id)?;
        tx.commit()?;
        Ok(job)
    }
    pub fn update_job_progress(&self, job_id: &str, progress: &ScanProgress) -> Result<()> {
        let conn = self.connect()?;
        conn.execute(
            "UPDATE jobs SET indexed=?1, errors=?2, skipped=?3, current=?4, updated_at=CURRENT_TIMESTAMP WHERE id=?5",
            params![
                progress.indexed as i64,
                progress.errors as i64,
                progress.skipped as i64,
                progress.current,
                job_id
            ],
        )?;
        Ok(())
    }
    pub fn requeue_job_after_error(&self, job_id: &str, error: &str) -> Result<()> {
        let conn = self.connect()?;
        conn.execute(
            "UPDATE jobs SET status='queued', error=?1, updated_at=CURRENT_TIMESTAMP WHERE id=?2",
            params![error, job_id],
        )?;
        Ok(())
    }
    pub fn finish_job(
        &self,
        job_id: &str,
        status: &str,
        progress: Option<&ScanProgress>,
        error: Option<&str>,
    ) -> Result<()> {
        if !matches!(
            status,
            "completed" | "canceled" | "failed" | "paused" | "interrupted"
        ) {
            return Err("Estado de trabajo no válido".into());
        }
        let finished_at = matches!(status, "completed" | "canceled" | "failed");
        let conn = self.connect()?;
        if let Some(p) = progress {
            conn.execute(
                "UPDATE jobs SET status=?1, indexed=?2, errors=?3, skipped=?4, current=?5, error=?6, updated_at=CURRENT_TIMESTAMP, finished_at=CASE WHEN ?7 THEN CURRENT_TIMESTAMP ELSE NULL END WHERE id=?8",
                params![
                    status,
                    p.indexed as i64,
                    p.errors as i64,
                    p.skipped as i64,
                    p.current,
                    error,
                    finished_at,
                    job_id
                ],
            )?;
        } else {
            conn.execute(
                "UPDATE jobs SET status=?1, error=?2, updated_at=CURRENT_TIMESTAMP, finished_at=CASE WHEN ?3 THEN CURRENT_TIMESTAMP ELSE NULL END WHERE id=?4",
                params![status, error, finished_at, job_id],
            )?;
        }
        Ok(())
    }
    pub fn resume_paused_jobs(&self) -> Result<usize> {
        let conn = self.connect()?;
        let count = conn.execute(
            "UPDATE jobs SET status='queued', error=NULL, updated_at=CURRENT_TIMESTAMP WHERE status='paused'",
            [],
        )?;
        Ok(count)
    }
    pub fn retry_job(&self, job_id: &str) -> Result<Job> {
        let conn = self.connect()?;
        let count = conn.execute(
            "UPDATE jobs SET status='queued', attempts=0, error=NULL, finished_at=NULL, updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND status IN ('failed','canceled','interrupted','paused')",
            [job_id],
        )?;
        if count == 0 {
            return Err("Este trabajo no se puede reintentar en su estado actual".into());
        }
        self.get_job_with_conn(&conn, job_id)?
            .ok_or_else(|| "Trabajo no encontrado".into())
    }
    pub fn cancel_job(&self, job_id: &str) -> Result<()> {
        let conn = self.connect()?;
        let count = conn.execute(
            "UPDATE jobs SET status='canceled', finished_at=CURRENT_TIMESTAMP, updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND status IN ('queued','paused','interrupted')",
            [job_id],
        )?;
        if count == 0 {
            return Err("No se pudo cancelar el trabajo en su estado actual".into());
        }
        Ok(())
    }
    pub fn clear_finished_jobs(&self) -> Result<usize> {
        let conn = self.connect()?;
        let count = conn.execute(
            "DELETE FROM jobs WHERE status IN ('completed','canceled','failed')",
            [],
        )?;
        Ok(count)
    }
    fn get_job_with_conn(&self, conn: &Connection, id: &str) -> Result<Option<Job>> {
        conn.query_row(
            "SELECT j.id, j.kind, j.root_id, r.name, j.status, j.priority, j.attempts, j.max_attempts, j.indexed, j.errors, j.skipped, j.current, j.error, j.created_at, j.updated_at, j.started_at, j.finished_at \
             FROM jobs j LEFT JOIN roots r ON r.id = j.root_id WHERE j.id=?1",
            [id],
            map_job_row,
        )
        .optional()
        .map_err(Into::into)
    }
    pub fn list_jobs(&self) -> Result<Vec<Job>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT j.id, j.kind, j.root_id, r.name, j.status, j.priority, j.attempts, j.max_attempts, j.indexed, j.errors, j.skipped, j.current, j.error, j.created_at, j.updated_at, j.started_at, j.finished_at \
             FROM jobs j LEFT JOIN roots r ON r.id = j.root_id \
             ORDER BY CASE j.status WHEN 'running' THEN 0 WHEN 'queued' THEN 1 WHEN 'paused' THEN 2 WHEN 'interrupted' THEN 3 WHEN 'failed' THEN 4 ELSE 5 END, j.priority DESC, j.created_at DESC \
             LIMIT 100",
        )?;
        let rows = stmt.query_map([], map_job_row)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }
    pub fn index_duplicates(&self) -> Result<usize> {
        let mut conn = self.connect()?;
        // Reconcile hashes made by an earlier scan, including files changed while
        // the application was closed or removed from an offline source.
        let mut linked_stmt = conn.prepare(
            "SELECT f.id,f.size,f.mtime FROM file_contents fc JOIN files f ON f.id=fc.file_id",
        )?;
        let linked = linked_stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let invalid = linked
            .into_iter()
            .filter_map(|(id, size, mtime)| {
                let valid = self
                    .resolve(&id)
                    .and_then(|path| stamp(&path))
                    .is_ok_and(|current| current == (size, mtime));
                (!valid).then_some(id)
            })
            .collect::<Vec<_>>();
        drop(linked_stmt);
        if !invalid.is_empty() {
            let tx = conn.transaction()?;
            for id in invalid {
                tx.execute("DELETE FROM file_contents WHERE file_id=?1", [id])?;
            }
            tx.commit()?;
        }
        let mut stmt = conn.prepare(
            "SELECT f.id, f.size, f.mtime \
             FROM files f \
             WHERE f.status IN ('ready','unsupported') \
               AND f.size > 0 \
               AND f.size IN ( \
                   SELECT size FROM files WHERE status IN ('ready','unsupported') AND size > 0 GROUP BY size HAVING COUNT(*) > 1 \
               ) \
               AND f.id NOT IN (SELECT file_id FROM file_contents)",
        )?;
        let candidates = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        if candidates.is_empty() {
            return Ok(0);
        }

        let mut hashes = Vec::new();
        for (file_id, size, mtime) in candidates {
            let Ok(full_path) = self.resolve(&file_id) else {
                continue;
            };
            if stamp(&full_path).ok() != Some((size, mtime.clone())) {
                continue;
            }
            let digest = match hash_file(&full_path) {
                Ok(h) => h,
                Err(_) => continue,
            };
            if stamp(&full_path).ok() != Some((size, mtime)) {
                continue;
            }
            hashes.push((file_id, digest, size));
        }
        let tx = conn.transaction()?;
        for (file_id, digest, size) in &hashes {
            tx.execute(
                "INSERT OR IGNORE INTO contents (hash, size) VALUES (?1, ?2)",
                params![digest, size],
            )?;

            tx.execute(
                "INSERT INTO file_contents (file_id, hash) VALUES (?1, ?2) \
                 ON CONFLICT(file_id) DO UPDATE SET hash = excluded.hash",
                params![file_id, digest],
            )?;
        }
        tx.commit()?;
        Ok(hashes.len())
    }
    pub fn duplicate_summary(&self) -> Result<DuplicateSummary> {
        let conn = self.connect()?;
        let (files_count, groups_count, wasted_bytes): (i64, i64, i64) = conn
            .query_row(
                "SELECT \
                    COALESCE((SELECT COUNT(fc.file_id) FROM file_contents fc WHERE fc.hash IN (SELECT hash FROM file_contents GROUP BY hash HAVING COUNT(*) > 1)), 0), \
                    COALESCE((SELECT COUNT(*) FROM (SELECT hash FROM file_contents GROUP BY hash HAVING COUNT(*) > 1)), 0), \
                    COALESCE((SELECT SUM(c.size * (cnt - 1)) FROM (SELECT hash, COUNT(*) as cnt FROM file_contents GROUP BY hash HAVING cnt > 1) dup JOIN contents c ON c.hash = dup.hash), 0)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap_or((0, 0, 0));

        Ok(DuplicateSummary {
            duplicate_files_count: files_count,
            duplicate_groups_count: groups_count,
            wasted_bytes,
        })
    }
    pub fn get_file_duplicates(&self, file_id: &str) -> Result<Vec<DuplicateLocation>> {
        let mut conn = self.connect()?;
        let has_content: bool = conn
            .query_row(
                "SELECT 1 FROM file_contents WHERE file_id = ?1",
                [file_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);

        if !has_content {
            drop(conn);
            let _ = self.index_duplicates();
            conn = self.connect()?;
        }

        let mut stmt = conn.prepare(
            "SELECT f.id, f.root_id, r.name, f.relative_path, r.path, f.size \
             FROM file_contents fc \
             JOIN file_contents fc_target ON fc_target.hash = fc.hash \
             JOIN files f ON f.id = fc.file_id \
             JOIN roots r ON r.id = f.root_id \
             WHERE fc_target.file_id = ?1 AND f.id != ?1 \
             ORDER BY r.name COLLATE NOCASE, f.relative_path COLLATE NOCASE",
        )?;

        let rows = stmt.query_map([file_id], |r| {
            let root_path: String = r.get(4)?;
            let rel_path: String = r.get(3)?;
            let full_path = Path::new(&root_path)
                .join(&rel_path)
                .to_string_lossy()
                .into_owned();
            Ok(DuplicateLocation {
                file_id: r.get(0)?,
                root_id: r.get(1)?,
                root_name: r.get(2)?,
                relative_path: rel_path,
                full_path,
                size: r.get(5)?,
            })
        })?;

        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }
    fn list_tray_with_conn(&self, conn: &Connection, roots: &[Root]) -> Result<Vec<AudioFile>> {
        let mut stmt = conn.prepare(
            "SELECT f.id,f.root_id,f.name,f.relative_path,f.size,f.format,f.codec,f.duration,f.sample_rate,\
             f.channels,f.bit_depth,f.status,f.error,a.favorite,a.tags,a.notes,a.rating,a.status,\
             MAX(0, COALESCE((SELECT COUNT(*) - 1 FROM file_contents fc2 WHERE fc2.hash = (SELECT hash FROM file_contents fc WHERE fc.file_id = f.id)), 0)) \
             FROM tray_items t \
             JOIN files f ON f.id = t.file_id \
             JOIN annotations a ON a.file_id = f.id \
             ORDER BY t.position ASC, t.added_at ASC",
        )?;
        let mut items = stmt
            .query_map([], |r| {
                Ok(AudioFile {
                    id: r.get(0)?,
                    root_id: r.get(1)?,
                    name: r.get(2)?,
                    relative_path: r.get(3)?,
                    size: r.get(4)?,
                    format: r.get(5)?,
                    codec: r.get(6)?,
                    duration: r.get(7)?,
                    sample_rate: r.get(8)?,
                    channels: r.get(9)?,
                    bit_depth: r.get(10)?,
                    status: r.get(11)?,
                    error: r.get(12)?,
                    favorite: r.get(13)?,
                    tags: serde_json::from_str(&r.get::<_, String>(14)?).unwrap_or_default(),
                    notes: r.get(15)?,
                    rating: r.get(16)?,
                    user_status: r.get(17)?,
                    duplicate_count: r.get::<_, i64>(18)? as u32,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for file in &mut items {
            if roots.iter().any(|r| r.id == file.root_id && !r.online) {
                file.status = "offline".into();
            }
        }
        Ok(items)
    }
    pub fn add_to_tray(&self, file_ids: &[String]) -> Result<usize> {
        if file_ids.is_empty() {
            return Ok(0);
        }
        if file_ids.len() > 1000 {
            return Err("La bandeja admite hasta 1000 sonidos por operación".into());
        }
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        let mut next_pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM tray_items",
            [],
            |r| r.get(0),
        )?;
        let mut added = 0;
        for file_id in file_ids {
            let exists: bool = tx
                .query_row("SELECT 1 FROM files WHERE id=?1", [file_id], |_| Ok(true))
                .optional()?
                .unwrap_or(false);
            if !exists {
                return Err("Archivo no encontrado en el catálogo".into());
            }
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO tray_items (file_id, position) VALUES (?1, ?2)",
                params![file_id, next_pos],
            )?;
            if inserted > 0 {
                added += 1;
                next_pos += 1;
            }
        }
        tx.commit()?;
        Ok(added)
    }
    pub fn remove_from_tray(&self, file_ids: &[String]) -> Result<()> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        for file_id in file_ids {
            tx.execute("DELETE FROM tray_items WHERE file_id=?1", [file_id])?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn clear_tray(&self) -> Result<()> {
        let conn = self.connect()?;
        conn.execute("DELETE FROM tray_items", [])?;
        Ok(())
    }
    pub fn export(&self, ids: &[String], destination: &Path) -> Result<ExportResult> {
        self.export_with_progress(ids, destination, &AtomicBool::new(false), |_| {})
    }
    pub fn export_with_progress(
        &self,
        ids: &[String],
        destination: &Path,
        cancel: &AtomicBool,
        mut progress: impl FnMut(ExportProgress),
    ) -> Result<ExportResult> {
        if ids.is_empty() || ids.len() > 1000 {
            return Err("Selecciona entre 1 y 1000 archivos".into());
        }
        let destination = destination.canonicalize()?;
        if !destination.is_dir() {
            return Err("El destino elegido no es una carpeta válida".into());
        }
        let mut sources = Vec::with_capacity(ids.len());
        let mut total_bytes = 0u64;
        for source_id in ids {
            let source = self.resolve(source_id)?;
            let len = fs::metadata(&source)?.len();
            total_bytes = total_bytes.saturating_add(len);
            sources.push((source_id.clone(), source));
        }
        if let Ok(available) = available_disk_bytes(&destination) {
            ensure_export_space(available, total_bytes)?;
        }

        // A unique durable session folder prevents collisions with originals and other exports.
        let id = Uuid::new_v4().to_string();
        let directory = destination.join(format!("Audio Atlas {}", &id[..8]));
        fs::create_dir(&directory)?;
        let mut result = ExportResult {
            directory: directory.to_string_lossy().into_owned(),
            files: Vec::new(),
        };
        let total_files = sources.len();
        let mut copied_bytes = 0u64;
        for (source_id, source) in sources {
            if cancel.load(Ordering::Relaxed) {
                return finish_canceled_export(
                    &directory,
                    &result.files,
                    &mut progress,
                    total_files,
                    copied_bytes,
                    total_bytes,
                );
            }
            let current_name = source
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            progress(ExportProgress {
                completed_files: result.files.len(),
                total_files,
                copied_bytes,
                total_bytes,
                current: current_name.clone(),
                done: false,
                canceled: false,
            });
            let mut canceled_mid_file = false;
            let copied = (|| -> Result<Option<ExportItem>> {
                let before = stamp(&source)?;
                let filename = source
                    .file_name()
                    .ok_or("Nombre no válido")?
                    .to_string_lossy();
                let name = format!("{}-{}", &source_id[..8], filename);
                let mut input = File::open(&source)?;
                let mut output = tempfile::NamedTempFile::new_in(&directory)?;
                let mut hash = Sha256::new();
                let mut buffer = [0u8; 65536];
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        canceled_mid_file = true;
                        return Ok(None);
                    }
                    let n = input.read(&mut buffer)?;
                    if n == 0 {
                        break;
                    }
                    hash.update(&buffer[..n]);
                    output.write_all(&buffer[..n])?;
                    copied_bytes = copied_bytes.saturating_add(n as u64);
                }
                output.as_file().sync_all()?;
                let digest = format!("{:x}", hash.finalize());
                if stamp(&source)? != before || digest != hash_file(output.path())? {
                    return Err("El archivo cambió o la copia no se pudo verificar".into());
                }
                output.persist_noclobber(directory.join(&name))?;
                Ok(Some(ExportItem {
                    source_id: source_id.clone(),
                    source_path: source.to_string_lossy().into_owned(),
                    destination_name: name,
                    sha256: digest,
                }))
            })();
            if canceled_mid_file {
                return finish_canceled_export(
                    &directory,
                    &result.files,
                    &mut progress,
                    total_files,
                    copied_bytes,
                    total_bytes,
                );
            }
            match copied {
                Ok(Some(item)) => {
                    result.files.push(item);
                    progress(ExportProgress {
                        completed_files: result.files.len(),
                        total_files,
                        copied_bytes,
                        total_bytes,
                        current: current_name,
                        done: false,
                        canceled: false,
                    });
                }
                Ok(None) => {
                    return finish_canceled_export(
                        &directory,
                        &result.files,
                        &mut progress,
                        total_files,
                        copied_bytes,
                        total_bytes,
                    );
                }
                Err(error) => {
                    fs::write(
                        directory.join("export-error.json"),
                        serde_json::to_vec_pretty(
                            &serde_json::json!({"error":error.to_string(),"completed":result.files}),
                        )?,
                    )?;
                    return Err(
                        format!("Exportación parcial en {}: {error}", directory.display()).into(),
                    );
                }
            }
        }
        let manifest = serde_json::to_string_pretty(
            &serde_json::json!({"version":1,"transforms":[],"files":result.files}),
        )?;
        let mut manifest_file = tempfile::NamedTempFile::new_in(&directory)?;
        manifest_file.write_all(manifest.as_bytes())?;
        manifest_file.as_file().sync_all()?;
        manifest_file.persist_noclobber(directory.join("manifest.json"))?;
        self.connect()?.execute(
            "INSERT INTO exports(id,destination,manifest) VALUES (?1,?2,?3)",
            params![id, result.directory, manifest],
        )?;
        progress(ExportProgress {
            completed_files: result.files.len(),
            total_files,
            copied_bytes,
            total_bytes,
            current: String::new(),
            done: true,
            canceled: false,
        });
        Ok(result)
    }
}
fn refresh_search(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM search WHERE file_id=?1", [id])?;
    conn.execute("INSERT INTO search(file_id,name,path,tags,notes) SELECT f.id,f.name,f.relative_path,a.tags,a.notes FROM files f JOIN annotations a ON a.file_id=f.id WHERE f.id=?1",[id])?;
    Ok(())
}
fn map_job_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
    Ok(Job {
        id: r.get(0)?,
        kind: r.get(1)?,
        root_id: r.get(2)?,
        root_name: r.get(3)?,
        status: r.get(4)?,
        priority: r.get(5)?,
        attempts: r.get(6)?,
        max_attempts: r.get(7)?,
        indexed: r.get(8)?,
        errors: r.get(9)?,
        skipped: r.get(10)?,
        current: r.get(11)?,
        error: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
        started_at: r.get(15)?,
        finished_at: r.get(16)?,
    })
}
fn is_excluded(relative: &Path, patterns: &[String]) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let rel_str = relative.to_string_lossy().replace('\\', "/");
    let file_name = relative
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    patterns.iter().any(|raw| {
        let pattern = raw.trim().replace('\\', "/");
        if pattern.is_empty() {
            return false;
        }
        if pattern.contains('/') {
            let trimmed = pattern.trim_matches('/');
            glob_match(trimmed, &rel_str)
                || rel_str
                    .to_lowercase()
                    .starts_with(&format!("{}/", trimmed.to_lowercase()))
        } else {
            glob_match(&pattern, &file_name)
                || relative
                    .components()
                    .any(|c| glob_match(&pattern, &c.as_os_str().to_string_lossy()))
        }
    })
}
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut match_ti) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            match_ti = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}
const EXPORT_SAFETY_MARGIN_BYTES: u64 = 16 * 1024 * 1024;

fn ensure_export_space(available: u64, required: u64) -> Result<()> {
    let needed = required.saturating_add(EXPORT_SAFETY_MARGIN_BYTES);
    if available < needed {
        return Err(format!(
            "Espacio libre insuficiente en el destino ({:.1} MB disponibles, se requieren {:.1} MB)",
            available as f64 / 1_048_576.0,
            needed as f64 / 1_048_576.0
        )
        .into());
    }
    Ok(())
}

fn finish_canceled_export(
    directory: &Path,
    completed: &[ExportItem],
    progress: &mut impl FnMut(ExportProgress),
    total_files: usize,
    copied_bytes: u64,
    total_bytes: u64,
) -> Result<ExportResult> {
    progress(ExportProgress {
        completed_files: completed.len(),
        total_files,
        copied_bytes,
        total_bytes,
        current: String::new(),
        done: true,
        canceled: true,
    });
    if completed.is_empty() {
        let _ = fs::remove_dir(directory);
        Err("Exportación cancelada".into())
    } else {
        let _ = fs::write(
            directory.join("export-canceled.json"),
            serde_json::to_vec_pretty(
                &serde_json::json!({"canceled": true, "completed": completed}),
            )?,
        );
        Err(format!(
            "Exportación cancelada ({} copias verificadas conservadas en {})",
            completed.len(),
            directory.display()
        )
        .into())
    }
}

#[cfg(unix)]
fn available_disk_bytes(path: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut vfs) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let block_size = if vfs.f_frsize > 0 {
        vfs.f_frsize as u64
    } else {
        vfs.f_bsize as u64
    };
    #[allow(clippy::unnecessary_cast)]
    Ok((vfs.f_bavail as u64).saturating_mul(block_size))
}

#[cfg(not(unix))]
fn available_disk_bytes(_path: &Path) -> Result<u64> {
    Err("No soportado".into())
}

#[cfg(target_os = "macos")]
pub fn detect_volume_uuid(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    #[repr(C)]
    struct DarwinAttrList {
        bitmapcount: u16,
        reserved: u16,
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }
    #[repr(C)]
    struct VolUuidBuf {
        length: u32,
        uuid: [u8; 16],
    }
    extern "C" {
        fn getattrlist(
            path: *const libc::c_char,
            attr_list: *mut libc::c_void,
            attr_buf: *mut libc::c_void,
            attr_buf_size: libc::size_t,
            options: libc::c_ulong,
        ) -> libc::c_int;
    }
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut sfs: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c_path.as_ptr(), &mut sfs) } != 0 {
        return None;
    }
    let mut alist = DarwinAttrList {
        bitmapcount: 5,
        reserved: 0,
        commonattr: 0,
        volattr: 0x8000_0000 | 0x0004_0000, // ATTR_VOL_INFO | ATTR_VOL_UUID
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut buf = VolUuidBuf {
        length: 0,
        uuid: [0u8; 16],
    };
    let rc = unsafe {
        getattrlist(
            sfs.f_mntonname.as_ptr(),
            (&mut alist as *mut DarwinAttrList).cast(),
            (&mut buf as *mut VolUuidBuf).cast(),
            std::mem::size_of::<VolUuidBuf>(),
            0,
        )
    };
    if rc != 0 || (buf.length as usize) < std::mem::size_of::<VolUuidBuf>() {
        return None;
    }
    let b = buf.uuid;
    Some(format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    ))
}

#[cfg(not(target_os = "macos"))]
pub fn detect_volume_uuid(_path: &Path) -> Option<String> {
    None
}

fn validate_catalog_snapshot(path: &Path) -> Result<()> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let integrity: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let (required_tables, query) = match version {
        2 => (
            9,
            "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','view') AND name IN ('roots','files','annotations','collections','collection_items','smart_queries','contents','file_contents','search')",
        ),
        3 => (
            10,
            "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','view') AND name IN ('roots','files','annotations','collections','collection_items','smart_queries','contents','file_contents','search','jobs')",
        ),
        4 => (
            11,
            "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','view') AND name IN ('roots','files','annotations','collections','collection_items','smart_queries','contents','file_contents','search','jobs','tray_items')",
        ),
        _ => return Err("El archivo no es un respaldo válido del catálogo actual".into()),
    };
    let tables: i64 = conn.query_row(query, [], |r| r.get(0))?;
    let broken_references: i64 =
        conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })?;
    if integrity != "ok" || tables != required_tables || broken_references != 0 {
        return Err("El archivo no es un respaldo válido del catálogo actual".into());
    }
    Ok(())
}
fn stamp(path: &Path) -> Result<(i64, String)> {
    let m = fs::metadata(path)?;
    Ok((
        m.len() as i64,
        m.modified()?
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .to_string(),
    ))
}
pub fn hash_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
struct Metadata {
    duration: Option<f64>,
    sample_rate: Option<u32>,
    channels: Option<u32>,
    bit_depth: Option<u32>,
    codec: String,
}
fn probe(path: &Path) -> Result<Metadata> {
    let source = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe().format(
        &hint,
        source,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    )?;
    let params = &probed
        .format
        .default_track()
        .ok_or("No hay pista de audio compatible")?
        .codec_params;
    symphonia::default::get_codecs().make(params, &Default::default())?;
    let duration = params.n_frames.zip(params.time_base).map(|(frames, base)| {
        let t = base.calc_time(frames);
        t.seconds as f64 + t.frac
    });
    let codec = symphonia::default::get_codecs()
        .get_codec(params.codec)
        .map(|c| c.short_name.to_string())
        .unwrap_or_else(|| "desconocido".into());
    Ok(Metadata {
        duration,
        sample_rate: params.sample_rate,
        channels: params.channels.map(|c| c.count() as u32),
        bit_depth: params.bits_per_sample,
        codec,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wav(path: &Path) {
        wav_value(path, 0);
    }
    fn wav_value(path: &Path, value: i16) {
        let mut w = hound::WavWriter::create(
            path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 44100,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for _ in 0..44100 {
            w.write_sample(value).unwrap();
        }
        w.finalize().unwrap();
    }
    #[test]
    fn vertical_persists_searches_and_exports_without_touching_originals() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("sonidos ñ");
        fs::create_dir(&root).unwrap();
        let source = root.join("ambiente.wav");
        wav(&source);
        let before = hash_file(&source).unwrap();
        let db = temp.path().join("catalog.sqlite");
        let catalog = Catalog::open(db.clone()).unwrap();
        let root_id = catalog.add_root(&root).unwrap();
        fs::write(root.join("corrupto.wav"), "not audio").unwrap();
        let scan = catalog
            .scan(&root_id, &AtomicBool::new(false), |_| {})
            .unwrap();
        assert_eq!(scan.indexed, 2);
        assert_eq!(scan.errors, 1);
        let rows = catalog.query(Query::default()).unwrap();
        let file = rows
            .files
            .iter()
            .find(|f| f.name == "ambiente.wav")
            .unwrap();
        assert_eq!(file.sample_rate, Some(44100));
        assert_eq!(file.duration, Some(1.0));
        let id = file.id.clone();
        catalog
            .annotate(
                &id,
                Annotation {
                    favorite: true,
                    tags: vec!["atmósfera".into()],
                    notes: "bosque".into(),
                    rating: 5,
                    status: "listened".into(),
                },
            )
            .unwrap();
        drop(catalog);
        let catalog = Catalog::open(db).unwrap();
        let found = catalog
            .query(Query {
                text: "atmosfera bosque".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.files.len(), 1);
        assert!(found.files[0].favorite);
        assert_eq!(found.files[0].rating, 5);
        assert_eq!(found.files[0].user_status, "listened");
        catalog
            .scan(&root_id, &AtomicBool::new(false), |_| {})
            .unwrap();
        assert_eq!(catalog.query(Query::default()).unwrap().total, 2);
        let out = catalog
            .export(std::slice::from_ref(&id), temp.path())
            .unwrap();
        assert_eq!(hash_file(&source).unwrap(), before);
        assert_eq!(
            hash_file(&Path::new(&out.directory).join(&out.files[0].destination_name)).unwrap(),
            before
        );
        let out2 = catalog.export(&[id], temp.path()).unwrap();
        assert_ne!(out.directory, out2.directory);
        fs::rename(&root, temp.path().join("offline")).unwrap();
        let offline = catalog
            .query(Query {
                favorites: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(offline.files[0].status, "offline");
        assert_eq!(offline.files[0].tags, vec!["atmósfera"]);
    }
    #[test]
    fn rejects_overlapping_roots_and_escape_via_symlink() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        let source = root.join("a.wav");
        wav(&source);
        let catalog = Catalog::open(temp.path().join("db")).unwrap();
        let id = catalog.add_root(&root).unwrap();
        assert!(catalog.add_root(temp.path()).is_err());
        catalog.scan(&id, &AtomicBool::new(false), |_| {}).unwrap();
        let file_id = catalog.query(Query::default()).unwrap().files[0].id.clone();
        #[cfg(unix)]
        {
            let external = temp.path().join("outside.wav");
            fs::rename(&source, &external).unwrap();
            std::os::unix::fs::symlink(external, &source).unwrap();
            assert!(catalog.resolve(&file_id).is_err());
        }
    }
    #[test]
    fn cursor_pagination_and_search_syntax_are_bounded() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        for n in 0..105 {
            wav(&root.join(format!("sound-{n:03}.wav")));
        }
        let catalog = Catalog::open(temp.path().join("db")).unwrap();
        let id = catalog.add_root(&root).unwrap();
        catalog.scan(&id, &AtomicBool::new(false), |_| {}).unwrap();
        let first = catalog.query(Query::default()).unwrap();
        assert_eq!(first.files.len(), 100);
        let second = catalog
            .query(Query {
                after: first.next,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(second.files.len(), 5);
        assert!(second.next.is_none());
        assert!(catalog
            .query(Query {
                text: "\" OR * : -".into(),
                ..Default::default()
            })
            .is_ok());
    }
    #[test]
    fn test_migration_v1_to_v2_and_collections_smart_queries() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("v1_to_v2.sqlite");

        // 1. Inicializa manualmente en v1 con 001_catalog.sql
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(include_str!("../migrations/001_catalog.sql"))
                .unwrap();
            let v: i64 = conn
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
            assert_eq!(v, 1);
            conn.execute(
                "INSERT INTO roots (id, path, name) VALUES ('r1', '/tmp/fake', 'fake')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO files (id, root_id, relative_path, name, size, mtime, format, status) VALUES ('f1', 'r1', 'a.wav', 'a.wav', 100, '123', 'WAV', 'ready')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO annotations (file_id, favorite, tags, notes) VALUES ('f1', 1, '[\"kick\"]', 'good')",
                [],
            )
            .unwrap();
        }

        // 2. Abre con Catalog::open, aplicando migraciones 002, 003 y 004
        let catalog = Catalog::open(db.clone()).unwrap();
        {
            let conn = catalog.connect().unwrap();
            let v: i64 = conn
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
            assert_eq!(v, 4);
        }

        // 3. Verifica valores por defecto en registros migrados
        let lib = catalog.query(Query::default()).unwrap();
        assert_eq!(lib.files.len(), 1);
        assert_eq!(lib.files[0].rating, 0);
        assert_eq!(lib.files[0].user_status, "pending");

        // 4. Actualiza anotación con rating y status
        catalog
            .annotate(
                "f1",
                Annotation {
                    favorite: true,
                    tags: vec!["kick".into(), "punchy".into()],
                    notes: "tested".into(),
                    rating: 4,
                    status: "listened".into(),
                },
            )
            .unwrap();

        // 5. Consulta por min_rating
        let rated_match = catalog
            .query(Query {
                min_rating: Some(4),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(rated_match.files.len(), 1);
        assert_eq!(rated_match.files[0].rating, 4);

        let unrated_match = catalog
            .query(Query {
                min_rating: Some(5),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(unrated_match.files.len(), 0);

        // 6. Prueba Colecciones
        let col = catalog
            .create_collection("Favoritos Live", Some("#ff5500"))
            .unwrap();
        assert_eq!(col.name, "Favoritos Live");
        assert_eq!(col.count, 0);

        let added = catalog
            .add_to_collection(&col.id, &["f1".to_string()])
            .unwrap();
        assert_eq!(added, 1);

        let cols = catalog.list_collections().unwrap();
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].count, 1);

        let in_col = catalog
            .query(Query {
                collection_id: Some(col.id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(in_col.files.len(), 1);
        assert_eq!(in_col.files[0].id, "f1");

        // 7. Prueba Smart Queries
        let sq = catalog
            .save_smart_query("Kicks 4+ estrellas", r#"{"minRating":4,"text":"kick"}"#)
            .unwrap();
        assert_eq!(sq.name, "Kicks 4+ estrellas");

        let sqs = catalog.list_smart_queries().unwrap();
        assert_eq!(sqs.len(), 1);
        assert_eq!(sqs[0].id, sq.id);

        // 8. Quitar de colección
        catalog
            .remove_from_collection(&col.id, &["f1".to_string()])
            .unwrap();
        let cols_after = catalog.list_collections().unwrap();
        assert_eq!(cols_after[0].count, 0);

        // 9. Borrar colección y smart query
        catalog.delete_collection(&col.id).unwrap();
        assert_eq!(catalog.list_collections().unwrap().len(), 0);

        catalog.delete_smart_query(&sq.id).unwrap();
        assert_eq!(catalog.list_smart_queries().unwrap().len(), 0);
    }

    #[test]
    fn test_exact_duplicate_detection_by_streaming_hash() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("samples");
        fs::create_dir_all(root.join("subfolder")).unwrap();

        // 1. Create original kick and an exact duplicate in subfolder
        let kick1 = root.join("kick_orig.wav");
        wav(&kick1);
        let kick2 = root.join("subfolder").join("kick_copy.wav");
        fs::copy(&kick1, &kick2).unwrap();

        // 2. Create another sound (snare) with different duration/samples
        let snare = root.join("snare.wav");
        let mut w = hound::WavWriter::create(
            &snare,
            hound::WavSpec {
                channels: 1,
                sample_rate: 44100,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for _ in 0..22050 {
            w.write_sample(500i16).unwrap();
        }
        w.finalize().unwrap();

        let db = temp.path().join("catalog.sqlite");
        let catalog = Catalog::open(db).unwrap();
        let root_id = catalog.add_root(&root).unwrap();

        let scan = catalog
            .scan(&root_id, &AtomicBool::new(false), |_| {})
            .unwrap();
        assert_eq!(scan.indexed, 3);
        assert_eq!(scan.errors, 0);

        // Scan automatically indexes duplicates via streaming SHA-256
        let summary = catalog.duplicate_summary().unwrap();
        assert_eq!(summary.duplicate_files_count, 2);
        assert_eq!(summary.duplicate_groups_count, 1);
        assert_eq!(
            summary.wasted_bytes,
            fs::metadata(&kick1).unwrap().len() as i64
        );

        // Query duplicates only
        let dup_view = catalog
            .query(Query {
                duplicates_only: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(dup_view.matched, 2);
        assert_eq!(dup_view.files.len(), 2);
        assert_eq!(dup_view.duplicates, 2);
        assert_eq!(dup_view.files[0].duplicate_count, 1);
        assert_eq!(dup_view.files[1].duplicate_count, 1);

        // Get file duplicates for kick1
        let kick1_file = dup_view
            .files
            .iter()
            .find(|f| f.name == "kick_orig.wav")
            .unwrap();
        let dups = catalog.get_file_duplicates(&kick1_file.id).unwrap();
        assert_eq!(dups.len(), 1);
        assert_eq!(dups[0].relative_path, "subfolder/kick_copy.wav");
        assert_eq!(dups[0].size, kick1_file.size);

        // Non-duplicate snare has 0 duplicates
        let all_files = catalog.query(Query::default()).unwrap();
        let snare_file = all_files
            .files
            .iter()
            .find(|f| f.name == "snare.wav")
            .unwrap();
        assert_eq!(snare_file.duplicate_count, 0);
        let snare_dups = catalog.get_file_duplicates(&snare_file.id).unwrap();
        assert_eq!(snare_dups.len(), 0);
    }

    #[test]
    fn duplicate_hashes_follow_changed_missing_and_restored_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("samples");
        fs::create_dir(&root).unwrap();
        let first = root.join("first.wav");
        let second = root.join("second.wav");
        wav(&first);
        fs::copy(&first, &second).unwrap();
        let catalog = Catalog::open(temp.path().join("catalog.sqlite")).unwrap();
        let root_id = catalog.add_root(&root).unwrap();
        let scan = || {
            catalog
                .scan(&root_id, &AtomicBool::new(false), |_| {})
                .unwrap()
        };
        scan();
        assert_eq!(
            catalog.duplicate_summary().unwrap().duplicate_files_count,
            2
        );
        let first_id = catalog
            .query(Query::default())
            .unwrap()
            .files
            .into_iter()
            .find(|file| file.name == "first.wav")
            .unwrap()
            .id;
        catalog
            .annotate(
                &first_id,
                Annotation {
                    favorite: true,
                    ..Default::default()
                },
            )
            .unwrap();

        // Same byte length, different samples: the previous association must go.
        wav_value(&second, 1);
        catalog.index_duplicates().unwrap();
        assert_eq!(
            catalog.duplicate_summary().unwrap().duplicate_files_count,
            0
        );
        scan();
        assert_eq!(
            catalog.duplicate_summary().unwrap().duplicate_files_count,
            0
        );
        assert!(catalog.get_file_duplicates(&first_id).unwrap().is_empty());
        assert!(
            catalog
                .query(Query::default())
                .unwrap()
                .files
                .iter()
                .find(|f| f.id == first_id)
                .unwrap()
                .favorite
        );

        fs::copy(&first, &second).unwrap();
        scan();
        assert_eq!(
            catalog.duplicate_summary().unwrap().duplicate_files_count,
            2
        );

        fs::remove_file(&second).unwrap();
        scan();
        assert_eq!(
            catalog.duplicate_summary().unwrap().duplicate_files_count,
            0
        );
        assert!(catalog.get_file_duplicates(&first_id).unwrap().is_empty());

        fs::copy(&first, &second).unwrap();
        scan();
        assert_eq!(
            catalog.duplicate_summary().unwrap().duplicate_files_count,
            2
        );
    }

    #[test]
    fn backup_includes_committed_wal_and_can_restore_organization() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("sounds");
        fs::create_dir(&root).unwrap();
        let source = root.join("note.wav");
        wav(&source);
        let original_hash = hash_file(&source).unwrap();
        let catalog = Catalog::open(temp.path().join("catalog.sqlite")).unwrap();
        let root_id = catalog.add_root(&root).unwrap();
        catalog
            .scan(&root_id, &AtomicBool::new(false), |_| {})
            .unwrap();
        let id = catalog.query(Query::default()).unwrap().files[0].id.clone();
        catalog
            .annotate(
                &id,
                Annotation {
                    favorite: true,
                    tags: vec!["idea".into()],
                    notes: "mantener".into(),
                    rating: 4,
                    ..Default::default()
                },
            )
            .unwrap();
        let collection = catalog.create_collection("Ideas", None).unwrap();
        catalog
            .add_to_collection(&collection.id, std::slice::from_ref(&id))
            .unwrap();
        let destination = temp.path().join("backups");
        fs::create_dir(&destination).unwrap();
        let backup = catalog.backup_to(&destination).unwrap();
        let copy = Catalog::open(backup.clone()).unwrap();
        let restored = copy.query(Query::default()).unwrap();
        assert_eq!(restored.files.len(), 1);
        assert_eq!(restored.files[0].tags, vec!["idea"]);
        assert_eq!(restored.files[0].notes, "mantener");
        assert_eq!(restored.files[0].rating, 4);
        assert!(restored.files[0].favorite);
        assert_eq!(restored.collections[0].count, 1);

        let other_dir = temp.path().join("fresh-app");
        fs::create_dir(&other_dir).unwrap();
        let active = Catalog::open(other_dir.join("catalog.sqlite")).unwrap();
        active.create_collection("Actual", None).unwrap();
        fs::write(temp.path().join("invalid.sqlite"), "not a database").unwrap();
        assert!(Catalog::stage_restore(&temp.path().join("invalid.sqlite"), &other_dir).is_err());
        assert_eq!(active.list_collections().unwrap()[0].name, "Actual");
        Catalog::stage_restore(&backup, &other_dir).unwrap();
        assert_eq!(active.list_collections().unwrap()[0].name, "Actual");
        let recovery = Catalog::apply_pending_restore(&other_dir).unwrap().unwrap();
        let changed = Catalog::open(other_dir.join("catalog.sqlite")).unwrap();
        assert_eq!(changed.list_collections().unwrap()[0].name, "Ideas");
        assert_eq!(
            changed.query(Query::default()).unwrap().files[0].notes,
            "mantener"
        );
        let previous = Catalog::open(recovery).unwrap();
        assert_eq!(previous.list_collections().unwrap()[0].name, "Actual");
        assert!(!other_dir.join("catalog-restore-pending.sqlite").exists());
        fs::write(other_dir.join("catalog-restore-pending.sqlite"), "corrupt").unwrap();
        assert!(Catalog::apply_pending_restore(&other_dir).is_err());
        assert_eq!(changed.list_collections().unwrap()[0].name, "Ideas");
        assert_eq!(hash_file(&source).unwrap(), original_hash);
    }

    #[test]
    fn root_exclusions_filter_dirs_and_files_and_remove_root_preserves_originals() {
        let temp = tempfile::tempdir().unwrap();
        let root_a = temp.path().join("pack_a");
        let root_b = temp.path().join("pack_b");
        fs::create_dir_all(root_a.join("Backups")).unwrap();
        fs::create_dir_all(root_a.join("temp")).unwrap();
        fs::create_dir(&root_b).unwrap();

        let keep = root_a.join("kick.wav");
        let excluded_dir_file = root_a.join("Backups").join("old.wav");
        let excluded_glob_file = root_a.join("scratch.tmp.wav");
        let excluded_rel_file = root_a.join("temp").join("render.wav");
        let b_file = root_b.join("pad.wav");
        wav(&keep);
        wav(&excluded_dir_file);
        wav(&excluded_glob_file);
        wav(&excluded_rel_file);
        wav(&b_file);
        let keep_hash = hash_file(&keep).unwrap();

        let catalog = Catalog::open(temp.path().join("catalog.sqlite")).unwrap();
        let id_a = catalog.add_root(&root_a).unwrap();
        let id_b = catalog.add_root(&root_b).unwrap();

        let saved = catalog
            .update_root_exclusions(
                &id_a,
                &[
                    "  Backups  ".into(),
                    "*.tmp.wav".into(),
                    "temp/*".into(),
                    "backups".into(),
                    "".into(),
                ],
            )
            .unwrap();
        assert_eq!(saved, vec!["Backups", "*.tmp.wav", "temp/*"]);

        catalog
            .scan(&id_a, &AtomicBool::new(false), |_| {})
            .unwrap();
        catalog
            .scan(&id_b, &AtomicBool::new(false), |_| {})
            .unwrap();

        let lib = catalog.query(Query::default()).unwrap();
        let names: Vec<_> = lib.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["kick.wav", "pad.wav"]);
        assert_eq!(
            lib.roots.iter().find(|r| r.id == id_a).unwrap().exclusions,
            vec!["Backups", "*.tmp.wav", "temp/*"]
        );

        let col = catalog.create_collection("Set", None).unwrap();
        let kick_id = lib
            .files
            .iter()
            .find(|f| f.name == "kick.wav")
            .unwrap()
            .id
            .clone();
        catalog
            .add_to_collection(&col.id, std::slice::from_ref(&kick_id))
            .unwrap();

        // Removing a root with a running job must be rejected.
        let job = catalog.enqueue_scan_job(&id_a).unwrap();
        let claimed = catalog.claim_next_job().unwrap().unwrap();
        assert_eq!(claimed.id, job.id);
        assert!(catalog.remove_root(&id_a).is_err());
        catalog.finish_job(&job.id, "canceled", None, None).unwrap();

        // Removing root_a removes only its catalog records and never deletes originals.
        catalog.remove_root(&id_a).unwrap();
        assert_eq!(hash_file(&keep).unwrap(), keep_hash);
        assert!(excluded_dir_file.is_file());
        let after = catalog.query(Query::default()).unwrap();
        assert_eq!(after.roots.len(), 1);
        assert_eq!(after.roots[0].id, id_b);
        assert_eq!(after.total, 1);
        assert_eq!(after.collections[0].count, 0);
    }

    #[test]
    fn persistent_jobs_dedup_recover_retry_and_cancel() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lib");
        fs::create_dir(&root).unwrap();
        wav(&root.join("one.wav"));
        let db = temp.path().join("catalog.sqlite");
        let catalog = Catalog::open(db.clone()).unwrap();
        let root_id = catalog.add_root(&root).unwrap();

        let first = catalog.enqueue_scan_job(&root_id).unwrap();
        let dup = catalog.enqueue_scan_job(&root_id).unwrap();
        assert_eq!(first.id, dup.id);
        assert_eq!(catalog.query(Query::default()).unwrap().active_jobs, 1);

        let running = catalog.claim_next_job().unwrap().unwrap();
        assert_eq!(running.status, "running");
        assert_eq!(running.attempts, 1);

        // Simulate unexpected close while job is `running`: reopen must mark it `interrupted`.
        drop(catalog);
        let reopened = Catalog::open(db).unwrap();
        let jobs = reopened.list_jobs().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].status, "interrupted");
        assert!(jobs[0].finished_at.is_none());

        let retried = reopened.retry_job(&jobs[0].id).unwrap();
        assert_eq!(retried.status, "queued");
        assert_eq!(retried.attempts, 0);

        reopened.cancel_job(&retried.id).unwrap();
        let canceled = reopened.list_jobs().unwrap();
        assert_eq!(canceled[0].status, "canceled");
        assert!(canceled[0].finished_at.is_some());
        assert_eq!(reopened.query(Query::default()).unwrap().active_jobs, 0);
    }

    #[test]
    fn restore_accepts_legacy_v2_backup_and_migrates_to_v3() {
        let temp = tempfile::tempdir().unwrap();
        let v2_path = temp.path().join("legacy-v2.sqlite");
        {
            let conn = Connection::open(&v2_path).unwrap();
            conn.execute_batch(include_str!("../migrations/001_catalog.sql"))
                .unwrap();
            conn.execute_batch(include_str!("../migrations/002_phase1.sql"))
                .unwrap();
            conn.execute(
                "INSERT INTO collections (id, name) VALUES ('c1', 'Legado')",
                [],
            )
            .unwrap();
        }
        let app_dir = temp.path().join("app");
        fs::create_dir(&app_dir).unwrap();
        Catalog::stage_restore(&v2_path, &app_dir).unwrap();
        Catalog::apply_pending_restore(&app_dir).unwrap();
        let restored = Catalog::open(app_dir.join("catalog.sqlite")).unwrap();
        assert_eq!(restored.list_collections().unwrap()[0].name, "Legado");
        let version: i64 = restored
            .connect()
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, 4);
    }

    #[test]
    fn tray_persists_across_reopen_and_export_validates_space_and_cancellation() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("pack");
        let dest = temp.path().join("export");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&dest).unwrap();
        let a = root.join("a.wav");
        let b = root.join("b.wav");
        wav(&a);
        wav_value(&b, 120);

        let db = temp.path().join("catalog.sqlite");
        let catalog = Catalog::open(db.clone()).unwrap();
        let root_id = catalog.add_root(&root).unwrap();
        catalog
            .scan(&root_id, &AtomicBool::new(false), |_| {})
            .unwrap();

        let files = catalog.query(Query::default()).unwrap().files;
        let ids: Vec<String> = vec![files[1].id.clone(), files[0].id.clone()];
        assert_eq!(catalog.add_to_tray(&ids).unwrap(), 2);
        assert_eq!(catalog.add_to_tray(&ids).unwrap(), 0);

        drop(catalog);
        let reopened = Catalog::open(db).unwrap();
        let lib = reopened.query(Query::default()).unwrap();
        assert_eq!(lib.tray.len(), 2);
        assert_eq!(lib.tray[0].id, ids[0]);
        assert_eq!(lib.tray[1].id, ids[1]);

        #[cfg(target_os = "macos")]
        {
            let uuid = lib.roots[0].volume_uuid.clone();
            assert!(uuid.as_deref().is_some_and(|u| u.len() == 36));
            reopened
                .connect()
                .unwrap()
                .execute(
                    "UPDATE roots SET volume_uuid='00000000-0000-0000-0000-000000000000' WHERE id=?1",
                    [&root_id],
                )
                .unwrap();
            assert!(reopened
                .scan(&root_id, &AtomicBool::new(false), |_| {})
                .is_err());
            assert!(!reopened.query(Query::default()).unwrap().roots[0].online);
            reopened
                .connect()
                .unwrap()
                .execute(
                    "UPDATE roots SET volume_uuid=?1 WHERE id=?2",
                    params![uuid, root_id],
                )
                .unwrap();
        }

        // Free space validation rejects impossible quota without creating folders.
        assert!(ensure_export_space(10 * 1024 * 1024, 1024).is_err());
        assert!(ensure_export_space(20 * 1024 * 1024, 1024).is_ok());

        // Pre-canceled export removes empty session folder cleanly.
        let pre_canceled = AtomicBool::new(true);
        assert!(reopened
            .export_with_progress(&ids, &dest, &pre_canceled, |_| {})
            .is_err());
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);

        // Cancel after first file completes preserves verified first copy + report.
        let cancel_mid = AtomicBool::new(false);
        let res = reopened.export_with_progress(&ids, &dest, &cancel_mid, |p| {
            if p.completed_files == 1 {
                cancel_mid.store(true, Ordering::Relaxed);
            }
        });
        assert!(res.is_err());
        let export_dir = fs::read_dir(&dest).unwrap().next().unwrap().unwrap().path();
        assert!(export_dir.join("export-canceled.json").is_file());

        reopened.remove_from_tray(&[ids[0].clone()]).unwrap();
        assert_eq!(reopened.query(Query::default()).unwrap().tray.len(), 1);
        reopened.clear_tray().unwrap();
        assert!(reopened.query(Query::default()).unwrap().tray.is_empty());
    }
}
