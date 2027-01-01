use crate::{
    Context, Error, State,
    session::{self, Write},
};
use rusqlite::{Connection, OpenFlags, config::DbConfig, ffi, functions::FunctionFlags};
use std::{
    cmp::Ordering,
    collections::HashSet,
    fmt::Write as _,
    fs::OpenOptions,
    path::Path,
    sync::{Arc, Mutex},
    thread,
};
use tokio::sync::{mpsc, oneshot};

/// 无游标的首页包含最大编号，显式游标本身不参与倒序分页。
pub(crate) fn page_ceiling(before: Option<i64>) -> i64 {
    before.map_or(i64::MAX, |id| id.saturating_sub(1))
}

const READERS: usize = 4;
const QUEUE: usize = 128;

type Job<T> = Box<dyn FnOnce(&mut T) + Send>;

enum Task {
    Alone(Job<State>),
    Write(Write),
}

#[derive(Clone)]
pub struct Database {
    writer: mpsc::Sender<Task>,
    readers: mpsc::Sender<Job<Connection>>,
}

impl Database {
    pub fn start(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let lock = options.open(path)?;
        #[cfg(target_os = "macos")]
        let lock = {
            drop(lock);
            let mut name = path.canonicalize()?.into_os_string();
            name.push(".server.lock");
            options.open(name)?
        };
        #[cfg(windows)]
        lock_server_region(&lock)?;
        #[cfg(not(windows))]
        lock.try_lock()?;
        // 内存统计由全进程共用一把锁，并行读取会争用它。必须在首次打开数据库之前关闭。
        unsafe { ffi::sqlite3_config(ffi::SQLITE_CONFIG_MEMSTATUS, 0) };
        let mut db = Connection::open(path)?;
        configure(&db)?;
        // 索引让每次提交多写不少页面，默认的 1000 页会过于频繁地触发检查点。
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA wal_autocheckpoint=4000; PRAGMA foreign_keys=ON;",
        )?;
        let mut directory = path.canonicalize()?.into_os_string();
        directory.push(".archives");
        let directory = std::path::PathBuf::from(directory);
        register_functions(&db, Some(directory.clone()))?;
        initialize(&mut db)?;
        let (readers, queue) = mpsc::channel(QUEUE);
        let threads = start_readers(path, &directory, queue)?;
        let (writer, jobs) = mpsc::channel(QUEUE);
        thread::Builder::new()
            .name("chat-db".into())
            .spawn(move || {
                let _lock = lock;
                let state = &mut State::new(db);
                run_writer(state, jobs);
                // 写连接最后关闭，才能把日志合并回数据库文件。
                for reader in threads {
                    let _ = reader.join();
                }
            })?;
        Ok(Self { writer, readers })
    }

    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut State) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let (reply, result) = oneshot::channel();
        submit(&self.writer, Task::Alone(answer(work, reply)), result).await
    }

    /// 以某个连接的身份执行写请求，排队的多个请求会合并提交。
    pub async fn write<T: Send + 'static>(
        &self,
        id: u64,
        work: impl FnOnce(&mut Context<'_>) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let (reply, result) = oneshot::channel();
        submit(
            &self.writer,
            Task::Write(session::write(id, work, reply)),
            result,
        )
        .await
    }

    pub async fn read<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let (reply, result) = oneshot::channel();
        submit(&self.readers, answer(work, reply), result).await
    }
}

fn answer<S, T: Send + 'static>(
    work: impl FnOnce(&mut S) -> Result<T, Error> + Send + 'static,
    reply: oneshot::Sender<Result<T, Error>>,
) -> Job<S> {
    Box::new(move |target| {
        if !reply.is_closed() {
            let _ = reply.send(work(target));
        }
    })
}

async fn submit<J, T>(
    queue: &mpsc::Sender<J>,
    job: J,
    result: oneshot::Receiver<Result<T, Error>>,
) -> Result<T, Error> {
    queue.send(job).await.map_err(|_| Error::Server)?;
    result.await.map_err(|_| Error::Server)?
}

fn run_writer(state: &mut State, mut tasks: mpsc::Receiver<Task>) {
    let mut next = None;
    while let Some(task) = next.take().or_else(|| tasks.blocking_recv()) {
        match task {
            Task::Alone(job) => job(state),
            Task::Write(first) => {
                let more = || match tasks.try_recv().ok()? {
                    Task::Write(work) => Some(Ok(work)),
                    Task::Alone(job) => Some(Err(job)),
                };
                next = match state.batch(first, more) {
                    Ok(left) => left.map(Task::Alone),
                    Err(error) => {
                        eprintln!("SQLite: {error}");
                        None
                    }
                };
            }
        }
    }
}

fn start_readers(
    path: &Path,
    archives: &Path,
    queue: mpsc::Receiver<Job<Connection>>,
) -> Result<Vec<thread::JoinHandle<()>>, Box<dyn std::error::Error>> {
    let queue = Arc::new(Mutex::new(queue));
    let mut threads = Vec::with_capacity(READERS);
    for _ in 0..READERS {
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_URI,
        )?;
        configure(&db)?;
        register_functions(&db, Some(archives.to_owned()))?;
        let queue = queue.clone();
        threads.push(
            thread::Builder::new()
                .name("chat-read".into())
                .spawn(move || {
                    let next = || queue.lock().ok()?.blocking_recv();
                    while let Some(job) = next() {
                        job(&mut db);
                    }
                })?,
        );
    }
    Ok(threads)
}

fn configure(db: &Connection) -> rusqlite::Result<()> {
    // 查询计划不依赖绑定值，缓存的语句换参数后才不必重新编译。
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, true)?;
    db.set_prepared_statement_cache_capacity(64);
    Ok(())
}

pub(crate) fn register_functions(
    db: &Connection,
    directory: Option<std::path::PathBuf>,
) -> rusqlite::Result<()> {
    db.create_collation("chat_natural", natural)?;
    db.create_scalar_function(
        "chat_lower",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<Option<String>>(0)?.as_deref().map(lower)),
    )?;
    db.create_scalar_function(
        "chat_search_tokens",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            Ok(ctx
                .get::<Option<String>>(0)?
                .map(|text| search_tokens(&text, usize::MAX, " ")))
        },
    )?;
    let cache = std::cell::RefCell::new(None::<(String, Connection)>);
    db.create_scalar_function(
        "chat_archive_body",
        2,
        FunctionFlags::SQLITE_UTF8,
        move |ctx| {
            let key = ctx.get::<String>(0)?;
            if key.len() != 32 || !key.bytes().all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f')) {
                return Err(rusqlite::Error::UserFunctionError(
                    "Invalid archive key".into(),
                ));
            }
            let mut open = cache.borrow_mut();
            if open.as_ref().is_none_or(|(cached, _)| *cached != key) {
                let directory = directory
                    .as_ref()
                    .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
                let month = Connection::open_with_flags(
                    directory.join(format!("{key}.sqlite3")),
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
                )?;
                *open = Some((key, month));
            }
            let (_, archive) = open.as_ref().ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            archive
                .prepare_cached("SELECT body FROM messages WHERE id=?")?
                .query_row([ctx.get::<i64>(1)?], |r| r.get::<_, String>(0))
        },
    )?;
    Ok(())
}

#[cfg(test)]
pub fn test_database() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    configure(&db).unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    register_functions(&db, None).unwrap();
    initialize(&mut db).unwrap();
    db
}

#[cfg(windows)]
fn lock_server_region(file: &std::fs::File) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Storage::FileSystem::{LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx},
        System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0},
    };

    let mut region = OVERLAPPED {
        Anonymous: OVERLAPPED_0 {
            Anonymous: OVERLAPPED_0_0 {
                OffsetHigh: 0x100,
                Offset: 0,
            },
        },
        ..Default::default()
    };
    let flags = LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY;
    if unsafe { LockFileEx(file.as_raw_handle(), flags, 0, 1, 0, &mut region) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn initialize(db: &mut Connection) -> Result<(), Box<dyn std::error::Error>> {
    const VERSION: i64 = 5;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let empty = !db.prepare("SELECT 1 FROM sqlite_schema")?.exists([])?;
    if !matches!((version, empty), (0, true) | (VERSION, _)) {
        return Err(
            format!("Unsupported database schema version {version}, reset the database").into(),
        );
    }
    let tx = db.transaction()?;
    tx.execute_batch(include_str!("../../../common/sql/server.sql"))?;
    tx.pragma_update(None, "user_version", VERSION)?;
    tx.commit()?;
    Ok(())
}

fn lowered(s: &str) -> impl Iterator<Item = char> {
    s.chars().map(|c| c.to_lowercase().next().unwrap_or(c))
}

pub(crate) fn lower(s: &str) -> String {
    lowered(s).collect()
}

/// 每两个相邻字符合成一个检索词，去除重复，最多取 limit 个。
pub(crate) fn search_tokens(text: &str, limit: usize, separator: &str) -> String {
    let mut chars = lowered(text);
    let Some(mut previous) = chars.next() else {
        return String::new();
    };
    let capacity = text.len().saturating_sub(1).min(limit).min(64);
    let mut known = HashSet::with_capacity(capacity);
    let mut tokens = String::with_capacity(capacity * 8);
    for current in chars {
        if known.len() == limit {
            break;
        }
        let first = std::mem::replace(&mut previous, current);
        if known.insert((first, current)) {
            if known.len() > 1 {
                tokens.push_str(separator);
            }
            write!(tokens, "{:x}x{:x}", first as u32, current as u32).unwrap();
        }
    }
    tokens
}

fn natural(left: &str, right: &str) -> Ordering {
    let (a, b) = (lower(left), lower(right));
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    while let (Some(l), Some(r)) = (x.first(), y.first()) {
        let order = if l.is_ascii_digit() && r.is_ascii_digit() {
            let (u, v) = (digits(&mut x), digits(&mut y));
            u.len().cmp(&v.len()).then_with(|| u.cmp(v))
        } else {
            x = &x[1..];
            y = &y[1..];
            l.cmp(r)
        };
        if !order.is_eq() {
            return order;
        }
    }
    x.len().cmp(&y.len()).then_with(|| left.cmp(right))
}

fn digits<'a>(input: &mut &'a [u8]) -> &'a [u8] {
    let n = input.iter().take_while(|c| c.is_ascii_digit()).count();
    let (digits, rest) = input.split_at(n);
    *input = rest;
    &digits[digits.iter().take_while(|&&c| c == b'0').count()..]
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use rusqlite::StatementStatus;

    #[test]
    fn only_one_server_can_own_a_database() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("chat.sqlite");
        let _server = super::Database::start(&path).unwrap();
        assert!(super::Database::start(&path).is_err());
        #[cfg(unix)]
        {
            let alias = directory.path().join("alias");
            std::os::unix::fs::symlink(directory.path(), &alias).unwrap();
            assert!(super::Database::start(&alias.join("chat.sqlite")).is_err());
        }
    }

    proptest! {
        #[test]
        fn tokens_preserve_first_occurrence_order(
            chars in prop::collection::vec(prop_oneof![any::<char>(), Just('A'), Just('a'), Just('发')], 0..160),
            limit in 0usize..80,
        ) {
            let text: String = chars.into_iter().collect();
            let lowered: Vec<_> = super::lower(&text).chars().collect();
            let mut expected = Vec::new();
            for pair in lowered.windows(2) {
                let word = format!("{:x}x{:x}", pair[0] as u32, pair[1] as u32);
                if !expected.contains(&word) {
                    expected.push(word);
                }
            }
            for sep in [" ", "\" AND \""] {
                prop_assert_eq!(super::search_tokens(&text, usize::MAX, sep), expected.join(sep));
                let prefix = &expected[..limit.min(expected.len())];
                prop_assert_eq!(super::search_tokens(&text, limit, sep), prefix.join(sep));
            }
        }
    }

    #[test]
    fn cached_statement_is_not_recompiled_for_new_parameters() {
        let db = super::test_database();
        let mut page = db
            .prepare(
                "SELECT id FROM messages WHERE conversation_id=?1 AND id<=?2 ORDER BY id DESC LIMIT 50",
            )
            .unwrap();
        for conversation in 1..=10 {
            assert!(!page.exists([conversation, i64::MAX]).unwrap());
        }
        assert_eq!(page.get_status(StatementStatus::RePrepare), 0);
    }
}
