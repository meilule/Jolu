use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

use rusqlite::{types::Value, Connection};

use super::parsers::zcode::{zcode_child_session, zcode_child_sessions};
use super::source::{read_cwd, source_files};
use super::types::{SessionFilter, SessionItem, SessionList, UNATTRIBUTED};

/// 正文搜索跳过过大的源文件
pub(crate) const SEARCH_FILE_LIMIT: u64 = 32 * 1024 * 1024;
const SEARCH_CHUNK_BYTES: usize = 64 * 1024;

/// Antigravity 对话记录标题缓存：按文件修改时间失效，用于已入库但尚未 rescan 的会话即时展示标题
pub(crate) static AGY_TITLE_CACHE: LazyLock<Mutex<HashMap<PathBuf, (u64, Option<String>)>>> =
    LazyLock::new(Default::default);

pub(crate) fn cached_antigravity_title(path: &Path) -> Option<String> {
    if crate::validation::isolated() {
        return None;
    }
    let stamp = crate::sessions::source::file_mtime_secs(path)?;
    if let Some((cached, title)) = AGY_TITLE_CACHE.lock().ok()?.get(path) {
        if *cached == stamp {
            return title.clone();
        }
    }
    let title = crate::antigravity_usage::read_transcript_title(path);
    if let Ok(mut cache) = AGY_TITLE_CACHE.lock() {
        cache.insert(path.to_path_buf(), (stamp, title.clone()));
    }
    title
}

struct SearchScratch {
    buf: Vec<u8>,
    window: String,
    ascii_lower: Vec<u8>,
}

impl SearchScratch {
    fn new() -> Self {
        Self {
            buf: vec![0u8; SEARCH_CHUNK_BYTES + 4],
            window: String::with_capacity(SEARCH_CHUNK_BYTES + 256),
            ascii_lower: Vec::with_capacity(SEARCH_CHUNK_BYTES + 256),
        }
    }

    fn contains(&mut self, path: &Path, needle: &str) -> bool {
        if crate::validation::isolated() || needle.is_empty() {
            return false;
        }
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        if meta.len() > SEARCH_FILE_LIMIT {
            return false;
        }
        let Ok(mut file) = std::fs::File::open(path) else {
            return false;
        };
        let keep = needle.len().saturating_mul(4).max(64);
        let needle_is_ascii = needle.is_ascii();
        let needle_bytes = needle.as_bytes();
        let mut tail_len = 0usize;
        let mut overlap = String::new();

        loop {
            let n = match file.read(&mut self.buf[tail_len..tail_len + SEARCH_CHUNK_BYTES]) {
                Ok(n) => n,
                Err(_) => return false,
            };
            let total = tail_len + n;
            if n == 0 {
                return false;
            }
            let (valid_len, new_tail_len) = match std::str::from_utf8(&self.buf[..total]) {
                Ok(_) => (total, 0),
                Err(e) => {
                    if e.error_len().is_some() {
                        return false;
                    }
                    (e.valid_up_to(), total - e.valid_up_to())
                }
            };
            if n < SEARCH_CHUNK_BYTES && new_tail_len > 0 {
                let mut probe = [0u8; 1];
                match file.read(&mut probe) {
                    Ok(0) | Err(_) => return false,
                    Ok(1) => {
                        let chunk_valid = unsafe { std::str::from_utf8_unchecked(&self.buf[..valid_len]) };
                        if search_window(
                            &mut self.window,
                            &mut self.ascii_lower,
                            &overlap,
                            chunk_valid,
                            needle,
                            needle_is_ascii,
                            needle_bytes,
                        ) {
                            return true;
                        }
                        update_overlap(&mut overlap, chunk_valid, keep);
                        self.buf.copy_within(valid_len..total, 0);
                        self.buf[new_tail_len] = probe[0];
                        tail_len = new_tail_len + 1;
                        continue;
                    }
                    Ok(_) => unreachable!(),
                }
            }

            let chunk_valid = unsafe { std::str::from_utf8_unchecked(&self.buf[..valid_len]) };
            if search_window(
                &mut self.window,
                &mut self.ascii_lower,
                &overlap,
                chunk_valid,
                needle,
                needle_is_ascii,
                needle_bytes,
            ) {
                return true;
            }
            update_overlap(&mut overlap, chunk_valid, keep);
            if new_tail_len > 0 {
                self.buf.copy_within(valid_len..total, 0);
            }
            tail_len = new_tail_len;
        }
    }
}

fn search_window(
    window: &mut String,
    ascii_lower: &mut Vec<u8>,
    overlap: &str,
    chunk: &str,
    needle: &str,
    needle_is_ascii: bool,
    needle_bytes: &[u8],
) -> bool {
    if needle_is_ascii && overlap.is_ascii() && chunk.is_ascii() {
        ascii_lower.clear();
        ascii_lower.extend(overlap.as_bytes().iter().map(u8::to_ascii_lowercase));
        ascii_lower.extend(chunk.as_bytes().iter().map(u8::to_ascii_lowercase));
        return ascii_lower
            .windows(needle_bytes.len())
            .any(|w| w == needle_bytes);
    }
    window.clear();
    window.push_str(overlap);
    window.push_str(chunk);
    window.to_lowercase().contains(needle)
}

fn update_overlap(overlap: &mut String, chunk: &str, keep: usize) {
    if chunk.len() >= keep {
        let mut start = chunk.len() - keep;
        while start < chunk.len() && !chunk.is_char_boundary(start) {
            start += 1;
        }
        overlap.clear();
        overlap.push_str(&chunk[start..]);
    } else {
        overlap.push_str(chunk);
        if overlap.len() > keep {
            let mut start = overlap.len() - keep;
            while start < overlap.len() && !overlap.is_char_boundary(start) {
                start += 1;
            }
            overlap.drain(..start);
        }
    }
}

#[cfg(test)]
pub(crate) fn file_contains(path: &Path, needle: &str) -> bool {
    SearchScratch::new().contains(path, needle)
}

fn filter_search_candidates(items: Vec<(SessionItem, Option<PathBuf>)>, needle: &str) -> Vec<(SessionItem, Option<PathBuf>)> {
    let mut direct_hits = vec![false; items.len()];
    let mut file_indices = Vec::new();
    for (idx, (item, file)) in items.iter().enumerate() {
        let text_hit = item.session_id.to_lowercase().contains(needle)
            || item.title.as_deref().is_some_and(|t| t.to_lowercase().contains(needle));
        if text_hit {
            direct_hits[idx] = true;
        } else if file.is_some() {
            file_indices.push(idx);
        }
    }
    let mut file_hits = vec![false; items.len()];
    if file_indices.len() >= 4 {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 8)
            .min(file_indices.len());
        let cursor = AtomicUsize::new(0);
        let hits_atomic: Vec<std::sync::atomic::AtomicBool> =
            (0..items.len()).map(|_| std::sync::atomic::AtomicBool::new(false)).collect();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    let mut scratch = SearchScratch::new();
                    loop {
                        let pos = cursor.fetch_add(1, Ordering::Relaxed);
                        if pos >= file_indices.len() {
                            break;
                        }
                        let idx = file_indices[pos];
                        if let Some(p) = &items[idx].1 {
                            if scratch.contains(p, needle) {
                                hits_atomic[idx].store(true, Ordering::Relaxed);
                            }
                        }
                    }
                });
            }
        });
        for (i, flag) in hits_atomic.into_iter().enumerate() {
            file_hits[i] = flag.into_inner();
        }
    } else if !file_indices.is_empty() {
        let mut scratch = SearchScratch::new();
        for idx in file_indices {
            if let Some(p) = &items[idx].1 {
                file_hits[idx] = scratch.contains(p, needle);
            }
        }
    }
    items
        .into_iter()
        .enumerate()
        .filter(|(idx, _)| direct_hits[*idx] || file_hits[*idx])
        .map(|(_, pair)| pair)
        .collect()
}

pub fn list(conn: &Connection, f: &SessionFilter) -> rusqlite::Result<SessionList> {
    let mut sql = String::from(
        "SELECT ss.platform, ss.session_id, ss.first_ts, ss.last_ts, ss.req_count,
                ss.fresh_input_sum, ss.fresh_input_known_count,
                ss.cache_read_sum, ss.cache_read_known_count,
                ss.cache_write_sum, ss.cache_write_known_count,
                ss.output_sum, ss.output_known_count,
                ss.null_conn_count, ss.min_conn, ss.max_conn,
                s.title, s.activity_state, s.cwd, s.activity_updated_ms,
                ss.zcode_native_count
         FROM session_summary ss
         LEFT JOIN sessions s ON s.platform = ss.platform AND s.session_id = ss.session_id
         WHERE COALESCE(s.is_subagent, 0) = 0",
    );
    let mut args: Vec<Value> = Vec::new();
    if let Some(p) = &f.platform {
        sql.push_str(" AND ss.platform = ?");
        args.push(Value::Text(p.clone()));
    }
    if let Some(ids) = &f.session_ids {
        if ids.is_empty() {
            return Ok(SessionList { sessions: Vec::new(), files: 0 });
        }
        sql.push_str(&format!(" AND ss.session_id IN ({})", vec!["?"; ids.len()].join(",")));
        args.extend(ids.iter().cloned().map(Value::Text));
    }
    if let Some(since) = f.since {
        sql.push_str(" AND ss.last_ts >= ?");
        args.push(Value::Integer(since));
    }
    match f.connection.as_deref() {
        Some(UNATTRIBUTED) => {
            sql.push_str(" AND (ss.null_conn_count > 0 OR ss.min_conn IS NULL OR ss.min_conn <> ss.max_conn)");
        }
        Some(id) => {
            sql.push_str(" AND ss.null_conn_count = 0 AND ss.min_conn = ? AND ss.max_conn = ?");
            args.push(Value::Text(id.to_string()));
            args.push(Value::Text(id.to_string()));
        }
        None => {}
    }

    let files = source_files(conn)?;
    let zcode_children = zcode_child_sessions();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
        let req_count: i64 = r.get(4)?;
        let known = |sum_col: usize, cnt_col: usize| -> rusqlite::Result<Option<i64>> {
            let cnt: i64 = r.get(cnt_col)?;
            Ok(if cnt == req_count { Some(r.get(sum_col)?) } else { None })
        };
        let platform: String = r.get(0)?;
        let nulls: i64 = r.get(13)?;
        let min_conn: Option<String> = r.get(14)?;
        let max_conn: Option<String> = r.get(15)?;
        Ok((
            SessionItem {
                session_id: r.get(1)?,
                first_ts: r.get(2)?,
                last_ts: r.get(3)?,
                requests: req_count,
                fresh_input: known(5, 6)?,
                cache_read: known(7, 8)?,
                cache_write: known(9, 10)?,
                output: known(11, 12)?,
                connection_id: if nulls == 0 && min_conn == max_conn { min_conn } else { None },
                title: r.get::<_, Option<String>>(16)?.filter(|t| !t.trim().is_empty()),
                cwd: r.get::<_, Option<String>>(18)?.filter(|c| !c.trim().is_empty()),
                status: String::new(),
                has_source: false,
                platform,
            },
            r.get::<_, Option<String>>(17)?,
            r.get::<_, Option<i64>>(19)?,
            r.get::<_, i64>(20)? > 0,
        ))
    })?;

    let mut agy_roots = None;
    let needle = f.search.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut candidates: Vec<(SessionItem, Option<PathBuf>)> = Vec::new();

    for row in rows {
        let (mut item, activity, activity_updated, zcode_native) = row?;
        if zcode_child_session(zcode_children.as_ref(), &item.platform, &item.session_id) {
            continue;
        }
        let file: Option<PathBuf> = if item.platform == "antigravity" {
            files
                .get(&(item.platform.clone(), item.session_id.clone()))
                .cloned()
                .or_else(|| {
                    let roots = agy_roots.get_or_insert_with(|| {
                        (!crate::validation::isolated())
                            .then(crate::creds::home)
                            .flatten()
                            .map(|h| crate::antigravity_usage::discover_roots(&h))
                            .unwrap_or_default()
                    });
                    crate::antigravity_usage::find_transcript_in(roots, &item.session_id)
                })
        } else {
            files.get(&(item.platform.clone(), item.session_id.clone())).cloned()
        };
        let file_exists = file.as_deref().is_some_and(|p| p.exists());
        item.has_source = file_exists;
        if item.platform == "antigravity" && item.title.is_none() && file_exists {
            if let Some(p) = file.as_deref() {
                item.title = cached_antigravity_title(p);
            }
        }
        if item.platform != "antigravity" && file_exists {
            if let Some(from_file) = file.as_deref().and_then(read_cwd) {
                item.cwd = Some(from_file);
            }
        }
        if let Some(project) = &f.project {
            if item.cwd.as_deref().unwrap_or("") != project {
                continue;
            }
        }
        let database_activity = item.platform == "zcode" && zcode_native && activity_updated.is_some();
        item.status = if !item.has_source && !database_activity {
            if crate::platforms::native(&item.platform) { "recent".into() } else { "usage_only".into() }
        } else if database_activity {
            crate::native_sources::zcode_observed_state(activity.as_deref(), activity_updated, now_ms).into()
        } else if item.platform == "antigravity" && activity.as_deref() == Some("running") {
            crate::native_sources::zcode_observed_state(activity.as_deref(), activity_updated, now_ms).into()
        } else {
            match activity.as_deref() {
                Some("running") => "running".into(),
                Some("failed") => "failed".into(),
                Some("done") => "done".into(),
                _ => "recent".into(),
            }
        };
        candidates.push((item, file));
    }

    if let Some(q) = &needle {
        candidates = filter_search_candidates(candidates, q);
    }

    let mut used = std::collections::HashSet::new();
    let mut sessions = Vec::with_capacity(candidates.len());
    for (item, file) in candidates {
        if item.has_source {
            if let Some(p) = file {
                used.insert(p);
            }
        }
        sessions.push(item);
    }
    append_external_sessions(conn, f, &mut sessions);
    sessions.sort_by(|a, b| b.last_ts.cmp(&a.last_ts));
    Ok(SessionList { files: used.len() as i64, sessions })
}

#[cfg(test)]
pub(crate) fn file_contains_legacy(path: &Path, needle: &str) -> bool {
    if crate::validation::isolated() { return false; }
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if meta.len() > SEARCH_FILE_LIMIT {
        return false;
    }
    let mut text = String::new();
    std::fs::File::open(path).and_then(|mut f| f.read_to_string(&mut text)).is_ok() && text.to_lowercase().contains(needle)
}

#[cfg(test)]
pub(crate) fn list_legacy(conn: &Connection, f: &SessionFilter) -> rusqlite::Result<SessionList> {
    let mut sql = String::from(
        "SELECT r.platform, r.session_id, MIN(r.ts), MAX(r.ts), COUNT(*),
                SUM(CASE r.input_semantics WHEN 'includes_cache' THEN max(r.input_tokens - r.cache_read_tokens, 0) WHEN 'excludes_cache' THEN r.input_tokens ELSE 0 END),
                MIN(CASE r.input_semantics WHEN 'includes_cache' THEN r.input_known * r.cache_read_known WHEN 'excludes_cache' THEN r.input_known ELSE 0 END),
                SUM(r.cache_read_tokens), MIN(r.cache_read_known), SUM(r.cache_write_tokens), MIN(r.cache_write_known),
                SUM(r.output_tokens), MIN(r.output_known),
                MIN(r.connection_id), MAX(r.connection_id), SUM(r.connection_id IS NULL),
                s.title, s.activity_state, s.cwd, s.activity_updated_ms,
                MAX(CASE WHEN r.source LIKE 'native:zcode:%' THEN 1 ELSE 0 END)
         FROM requests r LEFT JOIN sessions s ON s.platform = r.platform AND s.session_id = r.session_id
         WHERE r.session_id IS NOT NULL AND r.session_id <> '' AND COALESCE(s.is_subagent, 0) = 0",
    );
    let mut args: Vec<Value> = Vec::new();
    if let Some(p) = &f.platform {
        sql.push_str(" AND r.platform = ?");
        args.push(Value::Text(p.clone()));
    }
    if let Some(ids) = &f.session_ids {
        if ids.is_empty() {
            return Ok(SessionList { sessions: Vec::new(), files: 0 });
        }
        sql.push_str(&format!(" AND r.session_id IN ({})", vec!["?"; ids.len()].join(",")));
        args.extend(ids.iter().cloned().map(Value::Text));
    }
    sql.push_str(" GROUP BY r.platform, r.session_id");
    let files = source_files(conn)?;
    let agy_roots = (!crate::validation::isolated())
        .then(crate::creds::home)
        .flatten()
        .map(|h| crate::antigravity_usage::discover_roots(&h))
        .unwrap_or_default();
    let zcode_children = zcode_child_sessions();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
        let known = |sum: usize, flag: usize| -> rusqlite::Result<Option<i64>> {
            Ok(if r.get::<_, Option<i64>>(flag)?.unwrap_or(0) != 0 { r.get(sum)? } else { None })
        };
        let platform: String = r.get(0)?;
        let min_conn: Option<String> = r.get(13)?;
        let max_conn: Option<String> = r.get(14)?;
        let nulls: i64 = r.get(15)?;
        Ok((
            SessionItem {
                session_id: r.get(1)?,
                first_ts: r.get(2)?,
                last_ts: r.get(3)?,
                requests: r.get(4)?,
                fresh_input: known(5, 6)?,
                cache_read: known(7, 8)?,
                cache_write: known(9, 10)?,
                output: known(11, 12)?,
                connection_id: if nulls == 0 && min_conn == max_conn { min_conn } else { None },
                title: r.get::<_, Option<String>>(16)?.filter(|t| !t.trim().is_empty()),
                cwd: r.get::<_, Option<String>>(18)?.filter(|c| !c.trim().is_empty()),
                status: String::new(),
                has_source: false,
                platform,
            },
            r.get::<_, Option<String>>(17)?,
            r.get::<_, Option<i64>>(19)?,
            r.get::<_, i64>(20)? != 0,
        ))
    })?;
    let needle = f.search.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    let mut used = std::collections::HashSet::new();
    let mut sessions = Vec::new();
    for row in rows {
        let (mut item, activity, activity_updated, zcode_native) = row?;
        if zcode_child_session(zcode_children.as_ref(), &item.platform, &item.session_id) {
            continue;
        }
        if f.since.is_some_and(|since| item.last_ts < since) {
            continue;
        }
        match f.connection.as_deref() {
            Some(UNATTRIBUTED) if item.connection_id.is_some() => continue,
            Some(id) if id != UNATTRIBUTED && item.connection_id.as_deref() != Some(id) => continue,
            _ => {}
        }
        let agy_file = (item.platform == "antigravity")
            .then(|| {
                files
                    .get(&(item.platform.clone(), item.session_id.clone()))
                    .cloned()
                    .or_else(|| crate::antigravity_usage::find_transcript_in(&agy_roots, &item.session_id))
            })
            .flatten();
        let file = agy_file
            .as_ref()
            .or_else(|| files.get(&(item.platform.clone(), item.session_id.clone())));
        item.has_source = file.is_some_and(|p| p.exists());
        if item.platform == "antigravity" && item.title.is_none() {
            if let Some(p) = file.filter(|_| item.has_source) {
                item.title = cached_antigravity_title(p);
            }
        }
        if item.platform != "antigravity" {
            if let Some(from_file) = file.filter(|_| item.has_source).and_then(|p| read_cwd(p)) {
                item.cwd = Some(from_file);
            }
        }
        if let Some(project) = &f.project {
            if item.cwd.as_deref().unwrap_or("") != project {
                continue;
            }
        }
        let database_activity = item.platform == "zcode" && zcode_native && activity_updated.is_some();
        item.status = if !item.has_source && !database_activity {
            if crate::platforms::native(&item.platform) { "recent".into() } else { "usage_only".into() }
        } else if database_activity {
            crate::native_sources::zcode_observed_state(activity.as_deref(), activity_updated, chrono::Utc::now().timestamp_millis()).into()
        } else if item.platform == "antigravity" && activity.as_deref() == Some("running") {
            crate::native_sources::zcode_observed_state(activity.as_deref(), activity_updated, chrono::Utc::now().timestamp_millis()).into()
        } else {
            match activity.as_deref() {
                Some("running") => "running".into(),
                Some("failed") => "failed".into(),
                Some("done") => "done".into(),
                _ => "recent".into(),
            }
        };
        if let Some(q) = &needle {
            let hit = item.session_id.to_lowercase().contains(q)
                || item.title.as_deref().is_some_and(|t| t.to_lowercase().contains(q))
                || file.is_some_and(|p| file_contains_legacy(p, q));
            if !hit {
                continue;
            }
        }
        if let Some(p) = file.filter(|_| item.has_source) {
            used.insert(p.clone());
        }
        sessions.push(item);
    }
    append_external_sessions(conn, f, &mut sessions);
    sessions.sort_by(|a, b| b.last_ts.cmp(&a.last_ts));
    Ok(SessionList { files: used.len() as i64, sessions })
}

pub(crate) fn append_external_sessions(conn: &Connection, f: &SessionFilter, sessions: &mut Vec<SessionItem>) {
    let mut seen_keys: std::collections::HashSet<(String, String)> = sessions
        .iter()
        .map(|s| (s.platform.clone(), s.session_id.clone()))
        .collect();
    let mut db_ingested = std::collections::HashSet::new();
    for plat in ["kimi", "pi", "dsh"] {
        let has_any = conn
            .prepare_cached("SELECT 1 FROM requests WHERE platform = ?1 LIMIT 1")
            .and_then(|mut q| q.exists([plat]))
            .unwrap_or(false);
        if has_any {
            db_ingested.insert(plat.to_string());
        }
    }
    let external: Vec<SessionItem> = if f.connection.is_none() && !f.skip_external {
        match f.platform.as_deref() {
            None => crate::creds::home()
                .map(|home| {
                    let mut all = Vec::new();
                    if !db_ingested.contains("kimi") {
                        all.extend(crate::kimi_sessions::sessions(&home, f.since));
                    }
                    if !db_ingested.contains("pi") {
                        all.extend(crate::pi_sessions::sessions(&home, f.since));
                    }
                    if !db_ingested.contains("dsh") {
                        all.extend(crate::dsh_sessions::sessions(&home, f.since));
                    }
                    all
                })
                .unwrap_or_default(),
            Some("kimi") if !db_ingested.contains("kimi") => crate::creds::home()
                .map(|h| crate::kimi_sessions::sessions(&h, f.since))
                .unwrap_or_default(),
            Some("pi") if !db_ingested.contains("pi") => crate::creds::home()
                .map(|h| crate::pi_sessions::sessions(&h, f.since))
                .unwrap_or_default(),
            Some("dsh") if !db_ingested.contains("dsh") => crate::creds::home()
                .map(|h| crate::dsh_sessions::sessions(&h, f.since))
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    for item in external {
        if let Some(ids) = &f.session_ids {
            if !ids.contains(&item.session_id) {
                continue;
            }
        }
        if seen_keys.insert((item.platform.clone(), item.session_id.clone())) {
            sessions.push(item);
        }
    }
}
