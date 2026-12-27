use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use hopdial_core::state::{State, StateError};

/// Where things are kept.
#[derive(Debug, Clone)]
pub(crate) struct Files {
    data: PathBuf,
    cache: PathBuf,
}

/// Why what was remembered is not there.
#[derive(Debug)]
pub(crate) enum StateProblem {
    /// It is of no use to this version. It was left as it is, and nothing will be written.
    Newer,
    /// It could not be read. It was put aside under another name.
    Damaged(PathBuf),
    /// The disk does not give it.
    Storage(io::Error),
}

fn variable(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

impl Files {
    /// The folders of the system, or the ones the person set.
    pub(crate) fn of_the_system() -> Option<Self> {
        let home = std::env::home_dir().filter(|home| home.is_absolute());
        let (data, cache) = if cfg!(windows) {
            (
                variable("APPDATA"),
                variable("LOCALAPPDATA").map(|folder| folder.join("cache")),
            )
        } else if cfg!(target_os = "macos") {
            let library = home?.join("Library");
            (
                Some(library.join("Application Support")),
                Some(library.join("Caches")),
            )
        } else {
            let home = home?;
            (Some(home.join(".local/share")), Some(home.join(".cache")))
        };
        let data = variable("XDG_DATA_HOME").or(data)?.join("hopdial");
        let cache = variable("XDG_CACHE_HOME").or(cache)?.join("hopdial");
        Some(Self { data, cache })
    }

    #[cfg(test)]
    pub(crate) fn below(folder: &Path) -> Self {
        Self {
            data: folder.join("data"),
            cache: folder.join("cache"),
        }
    }

    fn state(&self) -> PathBuf {
        self.data.join("state.json")
    }

    /// A file of the cache.
    pub(crate) fn cached(&self, name: &str) -> PathBuf {
        self.cache.join(name)
    }

    pub(crate) fn read_state(&self) -> Result<State, StateProblem> {
        let path = self.state();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(State::default()),
            Err(error) => return Err(StateProblem::Storage(error)),
        };
        match State::read(&bytes) {
            Ok(state) => Ok(state),
            Err(StateError::Newer) => Err(StateProblem::Newer),
            Err(StateError::Damaged) => {
                let aside = (1..1000_u32)
                    .map(|number| self.data.join(format!("state-damaged-{number}.json")))
                    .find(|path| !path.exists());
                let aside = aside.unwrap_or_else(|| self.data.join("state-damaged.json"));
                fs::rename(&path, &aside).map_err(StateProblem::Storage)?;
                Err(StateProblem::Damaged(aside))
            }
        }
    }

    pub(crate) fn write_state(&self, state: &State) -> io::Result<()> {
        write(&self.state(), |file| {
            file.write_all(&state.write().map_err(io::Error::other)?)
        })
    }

    /// Removes what the cache has of a source.
    pub(crate) fn forget(&self, source: u32) {
        let Ok(files) = fs::read_dir(&self.cache) else {
            return;
        };
        let start = format!("{source}-");
        for file in files.flatten() {
            if file.file_name().to_string_lossy().starts_with(&start) {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

impl Files {
    /// Removes the oldest files of the cache that have `part` in their name, when there are more than `most`.
    pub(crate) fn keep_newest(&self, part: &str, most: usize) {
        let mut files: Vec<_> = fs::read_dir(&self.cache)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|file| file.file_name().to_string_lossy().contains(part))
            .filter_map(|file| Some((file.metadata().ok()?.modified().ok()?, file.path())))
            .collect();
        if files.len() > most {
            files.sort_unstable();
            for (_, path) in &files[..files.len() - most] {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Writes a file that only the owner can read, whole or not at all.
pub(crate) fn write(path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)?;
    let name = path
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_string_lossy();
    let part = folder.join(format!(".{name}.{}.part", std::process::id()));
    let _ = fs::remove_file(&part);
    let result = private(&part).and_then(|mut file| {
        fill(&mut file)?;
        file.sync_all()
    });
    let result = result.and_then(|()| fs::rename(&part, path));
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::Folder;

    #[test]
    fn remembers_across_starts() {
        let folder = Folder::new();
        let files = Files::below(folder.path());
        assert_eq!(files.read_state().unwrap(), State::default());
        let mut state = State::default();
        state.volume = 40;
        files.write_state(&state).unwrap();
        files.write_state(&state).unwrap();
        assert_eq!(files.read_state().unwrap(), state);
        assert_eq!(
            fs::read_dir(&files.data).unwrap().count(),
            1,
            "nothing is left behind"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(files.state()).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(&files.data).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
    }

    #[test]
    fn never_writes_over_what_it_cannot_read() {
        let folder = Folder::new();
        let files = Files::below(folder.path());
        files.write_state(&State::default()).unwrap();
        fs::write(files.state(), b"{\"version\":99}").unwrap();
        assert!(matches!(files.read_state(), Err(StateProblem::Newer)));
        assert_eq!(fs::read(files.state()).unwrap(), b"{\"version\":99}");
        fs::write(files.state(), b"half").unwrap();
        let Err(StateProblem::Damaged(aside)) = files.read_state() else {
            panic!("it was read")
        };
        assert_eq!(fs::read(aside).unwrap(), b"half");
        assert!(!files.state().exists());
    }

    #[test]
    fn a_write_that_fails_leaves_the_old_file() {
        let folder = Folder::new();
        let path = folder.path().join("file");
        write(&path, |file| file.write_all(b"old")).unwrap();
        assert!(write(&path, |_| Err(io::Error::other("full"))).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn forgets_one_source() {
        let folder = Folder::new();
        let files = Files::below(folder.path());
        for name in ["1-list", "1-guide", "12-list"] {
            write(&files.cached(name), |_| Ok(())).unwrap();
        }
        files.forget(1);
        assert!(!files.cached("1-list").exists() && files.cached("12-list").exists());
    }
}
