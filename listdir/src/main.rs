use clap::Parser;
use sha2::Digest;
use sha2::Sha512;
use std::fmt::Display;
use std::fmt::Formatter;
use std::fmt::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc::channel;

pub type Error = Box<dyn std::error::Error>;
pub type Result<T> = std::result::Result<T, Error>;

#[macro_export]
macro_rules! err {
    ($($arg:expr),*) => {
        Err(format!($($arg,)*).into())
    }
}

fn main() -> Result<()> {
    let opts = Options::parse();

    let update = opts.file.exists();
    let mut list = if update {
        println!("loading {}", opts.file.display());
        List::from_path(&opts.file)?
    } else {
        List::default()
    };

    let mut modified = false;
    if update {
        modified |= check_removed(&mut list, &opts)?;
    }

    modified |= update_hashes(&mut list, &opts)?;

    if modified {
        if update {
            println!("updating {}", opts.file.display());
        } else {
            println!("creating {}", opts.file.display());
        }
        std::fs::write(opts.file, list.to_string())?;
    }

    Ok(())
}

fn update_hashes(list: &mut List, opts: &Options) -> Result<bool> {
    let mut paths = Vec::<PathBuf>::new();
    collect_paths(&opts.dir, &mut paths)
        .map_err(|err| format!("loading {}: {err}", opts.dir.display()))?;
    paths.sort();

    let mut needs_sha512 = 0;

    for path in paths {
        let size = path.metadata()?.len();
        let rel = path.strip_prefix(&opts.dir)?;
        let path_str = rel.to_string_lossy().to_string();
        match list.get_mut(&path_str) {
            Some(entry) => {
                if entry.size != size {
                    entry.sha512 = String::new();
                    entry.size = size;
                    needs_sha512 += 1;
                }
            }
            None => {
                let entry = Entry {
                    path: path_str,
                    size,
                    sha512: String::new(),
                };

                list.add(entry);
                needs_sha512 += 1;
            }
        }
    }

    if needs_sha512 == 0 {
        return Ok(false);
    }

    let pool = threadpool::ThreadPool::new(opts.threads);
    let (tx, rx) = channel();

    for entry in list
        .entries
        .iter_mut()
        .filter(|entry| entry.sha512.is_empty())
    {
        let mut entry = entry.clone();
        let path = opts.dir.join(&entry.path);
        let tx = tx.clone();

        pool.execute(move || {
            let hash = sha512(&path).unwrap();
            entry.sha512 = hash;
            tx.send(entry).expect("receiver got disappeared");
        });
    }

    for i in 0..needs_sha512 {
        let entry = rx.recv().unwrap();
        println!("[{:3}/{needs_sha512:3}] {}", i + 1, entry.path);
        list.update(entry);
    }

    Ok(true)
}

fn check_removed(list: &mut List, opts: &Options) -> Result<bool> {
    let prev = list.entries.len();

    list.entries.retain(|entry| {
        let rel_path = Path::new(&entry.path);
        let path = opts.dir.join(&rel_path);

        if path.is_file() {
            !path.is_symlink()
        } else {
            false
        }
    });

    Ok(prev != list.entries.len())
}

fn sha512(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    let hash = Sha512::digest(bytes);

    let mut digest = String::new();
    for byte in hash {
        digest += &format!("{byte:02x}");
    }

    Ok(digest)
}

fn collect_paths(rootdir: &Path, output: &mut Vec<PathBuf>) -> Result<()> {
    if rootdir.is_dir() {
        for entry in rootdir.read_dir()? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                collect_paths(&path, output)?;
            } else if path.is_file() && !path.is_symlink() {
                output.push(path.to_path_buf());
            }
        }
    }

    Ok(())
}

#[derive(Parser, Debug)]
pub struct Options {
    /// Directory
    #[arg(value_name = "DIR")]
    pub dir: PathBuf,

    /// Path to list dir
    #[arg(value_name = "PATH")]
    pub file: PathBuf,

    /// Number of thread
    #[arg(long, value_name = "N", default_value_t = 8)]
    pub threads: usize,
}

#[derive(Debug, Clone)]
struct Entry {
    path: String,
    size: u64,
    sha512: String,
}

#[derive(Default)]
struct List {
    entries: Vec<Entry>,
}

impl List {
    fn to_string(&self) -> String {
        let mut text = String::new();
        for entry in &self.entries {
            let _ = writeln!(text, "{entry}");
        }

        text
    }
}

impl Entry {
    fn parse(s: &str) -> Result<Self> {
        let Some((sha512, rest)) = s.split_once(' ') else {
            return err!("missing sha512 checksum");
        };

        let s = rest.trim_start();
        let Some((size, rest)) = s.split_once(' ') else {
            return err!("missing size checksum");
        };

        let size = size
            .parse::<u64>()
            .map_err(|err| format!("invalid size: {err}"))?;

        let path = rest.trim_start();

        Ok(Self {
            path: path.to_owned(),
            size,
            sha512: sha512.to_owned(),
        })
    }
}

impl Display for Entry {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::result::Result<(), std::fmt::Error> {
        write!(f, "{} {:10} {}", self.sha512, self.size, self.path)
    }
}

impl List {
    fn from_path(path: &Path) -> Result<Self> {
        let mut entries = Vec::<Entry>::new();

        let s = std::fs::read_to_string(path)?;
        for (k, line) in s.lines().enumerate() {
            let entry = Entry::parse(line).map_err(|err| format!("line {k}: {err}"))?;
            entries.push(entry);
        }

        Ok(Self { entries })
    }

    fn add(&mut self, entry: Entry) {
        assert!(self.get(&entry.path).is_none());
        self.entries.push(entry);
    }

    fn update(&mut self, e: Entry) {
        match self.get_mut(&e.path) {
            Some(entry) => {
                entry.sha512 = e.sha512;
                entry.size = e.size;
            }
            None => {
                self.add(e);
            }
        }
    }

    fn get(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.path == path)
    }

    fn get_mut(&mut self, path: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.path == path)
    }
}
