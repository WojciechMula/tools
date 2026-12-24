use crate::status::SourceStatusEntry;
use crate::status::TargetStatusEntry;
use clap::Parser;
use serde::Deserialize;
use sha2::Digest;
use sha2::Sha512;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

mod config;
use config::Config;

mod report;
use report::State;
use report::Table;

mod status;
use status::Status;

pub type Error = Box<dyn std::error::Error>;
pub type Result<T> = std::result::Result<T, Error>;

#[macro_export]
macro_rules! err {
    ($($arg:expr),*) => {
        Err(format!($($arg,)*).into())
    }
}

#[derive(Parser)]
struct Options {
    /// Path to configuration file
    #[arg(value_name = "TOML")]
    config: PathBuf,

    /// Path to status file (written by the tool)
    #[arg(value_name = "TOML")]
    status: PathBuf,

    /// Check current mirror status
    #[arg(long, default_value_t = false)]
    check: bool,

    /// Do not change anything
    #[arg(long)]
    dry_run: bool,
}

struct Application {
    options: Options,
    config: Config,
    status: SynchronizableStatus,
}

struct SynchronizableStatus {
    path: PathBuf,
    current: Status,
    saved: Status,
}

impl Application {
    fn new(options: Options) -> Result<Self> {
        let config: Config = load_toml(&options.config)?;
        let status = if options.status.exists() {
            load_toml(&options.status)?
        } else {
            Status::default()
        };

        Ok(Self {
            status: SynchronizableStatus::new(&options.status, status),
            options,
            config,
        })
    }

    fn sync(&mut self) -> Result<()> {
        let needs_hash = self.needs_hash();
        if needs_hash.is_empty() {
            println!("nothing to sync");
            return Ok(());
        }

        self.fingerprint_all(&needs_hash)?;

        let mut k = 0;
        for id in needs_hash {
            let entry = &self.config.entries[id];
            if !entry.source.is_dir() {
                continue;
            }

            for path in entry.targets.iter() {
                if path.is_dir() {
                    continue;
                }

                let Some(parent) = path.parent() else {
                    continue;
                };

                if parent.exists() {
                    println!("creating target dir {}", path.display());
                    if !self.options.dry_run {
                        std::fs::create_dir(path)?;
                    }
                }
            }

            let src_hash = self.status.get_source_hash(&entry.source);
            // in a dry run missing target dirs are not created, but still listed
            let available = |path: &&PathBuf| {
                path.is_dir() || (self.options.dry_run && path.parent().is_some_and(Path::is_dir))
            };
            for path in entry.targets.iter().filter(available) {
                let dst_hash = self.status.get_target_hash(path);
                if dst_hash != src_hash {
                    println!("syncing {} to {}", entry.name, path.display());
                    if !self.options.dry_run {
                        rsync(&entry.source, path)?;
                        self.status.mark_target_synced(path, src_hash.clone());
                        self.status.save()?;
                        k += 1;
                    }
                }
            }
        }

        if k > 0 {
            println!("{k} dirs synced");
        }

        Ok(())
    }

    fn check(&mut self) -> Result<()> {
        let needs_check = self.needs_check();

        self.fingerprint_all(&needs_check)?;

        let mut table = Table::default();
        for entry in self.config.entries.iter() {
            let source = self.status.get_source(&entry.source);

            table.add_row(&entry.name);
            for path in entry.targets.iter() {
                let state = match (source, self.status.get_target(path)) {
                    (Some(source), Some(target)) if target.hash == source.hash => State::Synced,
                    (Some(_), Some(target)) => State::Outdated(target.last_synced),
                    _ => State::NotSynced,
                };
                table.add_target(path, state);
            }
        }

        print!("{}", table.render());

        Ok(())
    }

    fn fingerprint_all(&mut self, ids: &[usize]) -> Result<()> {
        const MOVE_TO_COL1: &str = "\x1b[G";
        const ERASE_TO_EOL: &str = "\x1b[K";
        const CYAN: &str = "\x1b[36m";
        const RESET: &str = "\x1b[0m";

        for id in ids.iter() {
            let entry = &self.config.entries[*id];

            print!(
                "{MOVE_TO_COL1}fingerprinting {CYAN}{}{RESET}{ERASE_TO_EOL}{MOVE_TO_COL1}",
                entry.name
            );
            let _ = std::io::stdout().flush();

            let hash = fingerprint(&entry.source)?;
            self.status.update_source(&entry.source, hash);
            self.status.save()?;
        }

        print!("{MOVE_TO_COL1}{ERASE_TO_EOL}");
        let _ = std::io::stdout().flush();

        Ok(())
    }

    fn needs_hash(&self) -> Vec<usize> {
        let mut result = Vec::new();
        for (id, entry) in self.config.entries.iter().enumerate() {
            if !entry.source.is_dir() {
                continue;
            }
            for target in &entry.targets {
                // a missing target is created by sync() if its parent exists
                if target.is_dir() || target.parent().is_some_and(Path::is_dir) {
                    result.push(id);
                    break;
                }
            }
        }

        result
    }

    fn needs_check(&self) -> Vec<usize> {
        let mut result = Vec::new();
        for (id, entry) in self.config.entries.iter().enumerate() {
            if entry.source.is_dir() {
                result.push(id);
            }
        }

        result
    }

    fn save(&mut self) -> Result<()> {
        self.status.save()
    }
}

fn main() -> Result<()> {
    let opts = Options::parse();
    let sync = !opts.check;
    let mut app = Application::new(opts)?;

    if sync {
        app.sync()?;
        app.save()
    } else {
        app.check()
    }
}

fn rsync(src: &Path, dst: &Path) -> Result<()> {
    // rsync -rlptv --hard-links --delete-after --info=progress2
    let status = Command::new("rsync")
        .arg("-rlptv")
        .arg("--hard-links")
        .arg("--delete-after")
        .arg("--info=progress2")
        .arg(format!("{}/", src.display()))
        .arg(format!("{}/", dst.display()))
        .status()
        .map_err(|err| format!("rsync invocation: {err}"))?;

    if !status.success() {
        return err!(
            "rsync {} to {} failed: {status}",
            src.display(),
            dst.display()
        );
    }

    Ok(())
}

impl SynchronizableStatus {
    fn new(path: &Path, status: Status) -> Self {
        Self {
            path: path.to_path_buf(),
            current: status.clone(),
            saved: status,
        }
    }

    fn update_source(&mut self, path: &Path, hash: String) {
        self.current.sources.update(path, hash);
    }

    fn mark_target_synced(&mut self, path: &Path, hash: String) {
        self.current.targets.mark_target_synced(path, hash);
    }

    fn get_source(&self, path: &Path) -> Option<&SourceStatusEntry> {
        self.current.sources.get(path)
    }

    fn get_source_hash(&self, path: &Path) -> String {
        self.get_source(path)
            .map(|entry| entry.hash.clone())
            .unwrap_or_default()
    }

    fn get_target(&self, path: &Path) -> Option<&TargetStatusEntry> {
        self.current.targets.get(path)
    }

    fn get_target_hash(&self, path: &Path) -> String {
        self.get_target(path)
            .map(|entry| entry.hash.clone())
            .unwrap_or_default()
    }

    fn save(&mut self) -> Result<()> {
        if self.saved == self.current {
            return Ok(());
        }

        let s = toml::to_string(&self.current)?;
        println!("saving {}", self.path.display());
        std::fs::write(&self.path, &s)?;

        self.saved = self.current.clone();

        Ok(())
    }
}

fn load_toml<T: for<'a> Deserialize<'a>>(path: &Path) -> Result<T> {
    let contents = std::fs::read_to_string(path)
        .map_err(|err| format!("reading {}: {}", path.display(), err))?;

    let val: T = toml::from_str(contents.as_str())
        .map_err(|err| format!("parsing {}: {}", path.display(), err))?;

    Ok(val)
}

fn fingerprint(rootdir: &Path) -> Result<String> {
    let mut sha512 = Sha512::new();

    visit_paths(rootdir, &mut sha512)?;

    let hash = sha512.finalize();

    let mut digest = String::new();
    for byte in hash {
        digest += &format!("{byte:02x}");
    }

    Ok(digest)
}

fn visit_paths(rootdir: &Path, sha512: &mut Sha512) -> Result<()> {
    if rootdir.is_dir() {
        for entry in rootdir.read_dir()? {
            let entry = entry?;
            let path = entry.path();

            sha512.update(format!("{}", path.display()));
            if path.exists() {
                let md = path.metadata()?;

                sha512.update(format!("{}", md.len()));
            } else if path.is_symlink() {
                sha512.update(b"broken symlink");
            }

            if path.is_dir() {
                visit_paths(&path, sha512)?;
            }
        }
    }

    Ok(())
}
