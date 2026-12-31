//! One DuckDB shell, kept open, that answers one statement at a time.
//!
//! DuckDB runs as a program of its own. So the engine stays free of C++, a plugin without SQL does not carry it,
//! and work that nobody waits for any more is stopped by ending the program.

use std::io::{BufRead, BufReader, ErrorKind, PipeReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;

use crate::query::text;

/// The one version that results are made with. Another could give other rows.
pub const DUCKDB: &str = "2.0.1";

/// DuckDB on this computer. It is a program of its own, and whoever does not run steps needs none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuckDb {
    pub program: PathBuf,
    /// Its Excel reader, for `read_xlsx`.
    pub excel: Option<PathBuf>,
}

impl DuckDb {
    /// What `plugin/duckdb.mjs` put into `folder`.
    pub fn at(folder: &Path) -> DuckDb {
        let excel = folder.join("excel.duckdb_extension");
        DuckDb {
            program: folder.join(if cfg!(windows) { "duckdb.exe" } else { "duckdb" }),
            excel: excel.is_file().then_some(excel),
        }
    }

    /// In `duckdb` beside this program, as a plugin ships it with a folder for each kind of computer, or in a
    /// `.duckdb` above it, as in a repository.
    pub fn find() -> Option<DuckDb> {
        let program = std::env::current_exe().ok()?;
        let shipped = program.parent()?.join("duckdb");
        let above = program.ancestors().map(|above| above.join(".duckdb"));
        let mut folders = [shipped.join(DuckDb::system()), shipped].into_iter().chain(above);
        let folder = folders.find(|folder| DuckDb::at(folder).program.is_file())?;
        Some(DuckDb::at(&folder))
    }

    /// The kind of this computer in DuckDB's words, such as `linux_amd64`. An extension is for one kind only.
    pub fn system() -> String {
        let system = match std::env::consts::OS {
            "macos" => "osx",
            other => other,
        };
        let chip = match std::env::consts::ARCH {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            other => other,
        };
        format!("{system}_{chip}")
    }
}

/// Where things are, and how much DuckDB may take.
#[derive(Clone, Debug)]
pub struct Options {
    /// The project folder. Queries read files in it and nowhere else.
    pub root: PathBuf,
    /// Where the rows of steps are kept between runs. All of it can be deleted.
    pub store: PathBuf,
    /// Where results are handed over.
    pub results: PathBuf,
    /// Where the paths of files start that a step saves for people. The project folder, if nothing else is said.
    pub files: PathBuf,
    /// The folder of `results` has the results of one plan only. A run then takes away those that no step gives any more.
    pub only_these: bool,
    pub duckdb: DuckDb,
    /// Such as `4GB`. DuckDB takes up to 80% of the memory without it, and uses the disk beyond that.
    pub memory: Option<String>,
    /// How many bytes of earlier rows to keep, so that going back to them is instant.
    pub keep: u64,
}

impl Options {
    pub fn new(root: &Path, store: &Path, results: &Path, duckdb: DuckDb) -> Options {
        Options {
            root: root.into(),
            store: store.into(),
            results: results.into(),
            files: root.into(),
            only_these: false,
            duckdb,
            memory: None,
            keep: 2 << 30,
        }
    }
}

/// What DuckDB said was wrong.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    /// DuckDB's own word for it, such as `Binder` or `Conversion`. Empty when the program itself stopped.
    pub kind: String,
    pub message: String,
    /// Where in the statement, in bytes.
    pub at: Option<usize>,
    /// What it could not find.
    pub name: Option<String>,
    /// What it found instead.
    pub near: Option<String>,
}

impl Said {
    fn stopped(message: impl Into<String>) -> Said {
        Said { message: message.into(), ..Said::default() }
    }
}

/// Ends a session from another thread.
#[derive(Clone)]
pub struct Killer(Arc<Mutex<Child>>);

impl Killer {
    pub fn kill(&self) {
        let _ = self.0.lock().unwrap_or_else(PoisonError::into_inner).kill();
    }
}

pub struct Session {
    child: Killer,
    to: ChildStdin,
    from: BufReader<PipeReader>,
    asked: u64,
    pub dead: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut child = self.child.0.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Session {
    pub fn open(options: &Options, spill: &Path) -> Result<Session, Said> {
        let failed = |err: std::io::Error| match err.kind() {
            ErrorKind::NotFound => {
                Said::stopped(format!("DuckDB is not at {}.", options.duckdb.program.display()))
            }
            _ => Said::stopped(format!("DuckDB did not start. {err}")),
        };
        // Errors come through the same pipe as rows, so that each is read with its own statement.
        let (from, out) = std::io::pipe().map_err(failed)?;
        let mut command = Command::new(&options.duckdb.program);
        command
            .args(["-no-agent", "-batch", "-jsonlines", "-init"])
            .arg(if cfg!(windows) { "NUL" } else { "/dev/null" })
            .current_dir(&options.root)
            .env_clear()
            .stdin(Stdio::piped())
            .stderr(out.try_clone().map_err(failed)?)
            .stdout(out);
        for kept in ["SystemRoot", "TEMP", "TMP"] {
            if let Some(value) = std::env::var_os(kept) {
                command.env(kept, value);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(NO_WINDOW);
        }
        let mut child = command.spawn().map_err(failed)?;
        // It holds this side's copy of the pipe, and the end of the program would never show.
        drop(command);
        let to = child.stdin.take().ok_or_else(|| Said::stopped("DuckDB did not start."))?;
        let mut session = Session {
            child: Killer(Arc::new(Mutex::new(child))),
            to,
            from: BufReader::new(from),
            asked: 0,
            dead: false,
        };
        session.prepare(options, spill)?;
        Ok(session)
    }

    fn prepare(&mut self, options: &Options, spill: &Path) -> Result<(), Said> {
        self.ask("set errors_as_json = true")?;
        let version = self.ask("select version() as v")?;
        let version = version.first().and_then(|row| row["v"].as_str()).unwrap_or_default();
        if version.trim_start_matches('v') != DUCKDB {
            return Err(Said::stopped(format!(
                "This needs DuckDB {DUCKDB}, and the one here is {version}."
            )));
        }
        if let Some(excel) = &options.duckdb.excel {
            self.ask(&format!("load {}", text(&excel.to_string_lossy())))?;
        }
        if let Some(memory) = &options.memory {
            self.ask(&format!("set memory_limit = {}", text(memory)))?;
        }
        let places = [&options.root, &options.store, &options.results];
        let places: Vec<String> = places.iter().map(|p| text(&folder(p))).collect();
        for line in [
            // The same rows on every computer.
            "set TimeZone = 'UTC'".to_string(),
            format!("set temp_directory = {}", text(&spill.to_string_lossy())),
            "set enable_progress_bar = false".into(),
            // Rows can always be made again, so nobody waits for the disk.
            "set fsync_mode = 'NONE'".into(),
            "set autoinstall_known_extensions = false".into(),
            "set autoload_known_extensions = false".into(),
            format!("set allowed_directories = [{}]", places.join(", ")),
            // It cannot be turned on again, nor the folders changed. Steps are queries and set nothing anyway.
            "set enable_external_access = false".into(),
        ] {
            self.ask(&line)?;
        }
        Ok(())
    }

    pub fn killer(&self) -> Killer {
        self.child.clone()
    }

    /// Run one statement and give back its rows. It has to be one: see `query::whole`.
    pub fn ask(&mut self, sql: &str) -> Result<Vec<Value>, Said> {
        self.asked += 1;
        let end = format!("--step-run {}--", self.asked);
        let sent = self
            .to
            .write_all(format!("{sql}\n;\n.print {end}\n").as_bytes())
            .and_then(|()| self.to.flush());
        let (mut rows, mut words, mut error) = (Vec::new(), String::new(), None);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = self.from.read_until(b'\n', &mut line);
            if sent.is_err() || !matches!(read, Ok(1..)) {
                self.dead = true;
                let words = words.trim();
                return Err(Said::stopped(match words {
                    "" => "DuckDB stopped.".to_string(),
                    words => format!("DuckDB stopped. {words}"),
                }));
            }
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end_matches(['\r', '\n']);
            if text == end {
                break;
            }
            match serde_json::from_str::<Value>(text) {
                Ok(said) if said.get("exception_type").is_some() => error = Some(read_error(&said)),
                Ok(row) if row.is_object() => rows.push(row),
                _ => {
                    words.push_str(text);
                    words.push('\n');
                }
            }
        }
        match error {
            Some(error) => Err(error),
            None if words.trim().is_empty() => Ok(rows),
            None => Err(plain_error(&words)),
        }
    }

    /// For the few statements that talk about more than their rows.
    pub fn tell(&mut self, sql: &str) -> Result<(), Said> {
        match self.ask(sql) {
            Err(said) if self.dead => Err(said),
            _ => Ok(()),
        }
    }
}

fn folder(path: &Path) -> String {
    let mut path = path.to_string_lossy().into_owned();
    if !path.ends_with(['/', '\\']) {
        path.push('/');
    }
    path
}

fn read_error(said: &Value) -> Said {
    let word = |key: &str| said.get(key).and_then(Value::as_str).map(str::to_string);
    Said {
        kind: word("exception_type").unwrap_or_default(),
        message: word("exception_message").unwrap_or_default(),
        at: word("position").and_then(|at| at.parse().ok()),
        name: word("name"),
        near: word("candidates"),
    }
}

/// Errors of the parser come as text: `Parser Error: …`, and then the line with a mark below it.
fn plain_error(words: &str) -> Said {
    let words = words.trim();
    let (kind, rest) = words.split_once(" Error: ").unwrap_or(("", words));
    let message = rest.split("\n\nLINE ").next().unwrap_or(rest).trim();
    Said { kind: kind.into(), message: message.into(), ..Said::default() }
}
