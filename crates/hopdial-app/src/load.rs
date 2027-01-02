use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use hopdial_core::address::Address;
use hopdial_core::guide::{Guide, GuideWriter, Wanted, plain_name};
use hopdial_core::login::{self, Account, Login, Question};
use hopdial_core::playlist::{self, Builder, Kind, Playlist};
use hopdial_core::search::Index;
use hopdial_core::state::{Key, Place, Source, keys};
use hopdial_core::{text, xmltv};
use hopdial_net::{Download, DownloadError, Reach, Web};

use crate::files::{Files, write};

const LARGEST_LIST: u64 = 192 * 1024 * 1024;
/// What a server with a login answers is read as a whole.
const LARGEST_ANSWER: u64 = 128 * 1024 * 1024;
const LARGEST_GUIDE: u64 = 2 * 1024 * 1024 * 1024;
/// Something in the cache that is older than this is fetched again.
const FRESH: Duration = Duration::from_hours(12);
const DAY: i64 = 86_400;

/// A list with everything that is made of it once.
pub(crate) struct Loaded {
    pub(crate) list: Playlist,
    pub(crate) keys: Vec<Key>,
    pub(crate) index: Index,
    pub(crate) account: Option<Account>,
    /// Whether it came from the cache and is old.
    pub(crate) is_old: bool,
    /// Whether the first answer came from the network at home, when it was asked now.
    pub(crate) is_home: Option<bool>,
}

pub(crate) type OpenGuide = Guide<BufReader<File>>;

/// Loads one source.
#[derive(Clone)]
pub(crate) struct Loader {
    pub(crate) web: Arc<Web>,
    pub(crate) files: Files,
    pub(crate) source: Source,
}

fn is_fresh(path: &Path) -> bool {
    let changed = fs::metadata(path).and_then(|data| data.modified()).ok();
    changed
        .and_then(|changed| SystemTime::now().duration_since(changed).ok())
        .is_some_and(|age| age < FRESH)
}

fn say(error: &DownloadError) -> String {
    error.to_string()
}

impl Loader {
    fn cached(&self, name: &str) -> PathBuf {
        self.files.cached(&format!("{}-{name}", self.source.number))
    }

    /// How far the first question of a source may lead. A source that answered from the internet once may never be
    /// answered from the network at home.
    fn own_reach(&self) -> Reach {
        if self.source.is_home == Some(false) {
            Reach::Internet
        } else {
            Reach::Anywhere
        }
    }

    /// How far a list of this source may lead: into the network at home only when it comes from there or from a file.
    /// A name that is written as one of the internet counts as home for itself when it answered from there.
    pub(crate) fn reach(&self, entry: &Address) -> Reach {
        let from = match &self.source.place {
            Place::File(_) => return Reach::Anywhere,
            Place::Web(address) => address,
            Place::Login(login) => &login.server,
        };
        if from.is_written_as_local()
            || self.source.is_home == Some(true) && from.host() == entry.host()
        {
            Reach::Anywhere
        } else {
            Reach::Internet
        }
    }

    /// Fetches something into a file of the cache. It is only replaced when all of it arrived and `check` agrees.
    async fn fetch(
        &self,
        address: &Address,
        path: &Path,
        largest: u64,
        reach: Reach,
        check: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<bool, String> {
        let what = Download {
            address: address.clone(),
            headers: None,
            reach,
            largest,
            is_patient: false,
        };
        let part = path.with_extension("new");
        let mut last = String::new();
        // A stream of the same provider goes first. Then this waits and starts again.
        for _ in 0..5 {
            let mut file = None;
            write(&part, |made| {
                file = Some(made.try_clone()?);
                Ok(())
            })
            .map_err(|error| format!("Cannot be stored: {error}"))?;
            let Some(mut file) = file else {
                return Err("Cannot be stored".to_owned());
            };
            match self.web.download_noting(&what, &mut file, |_| ()).await {
                Ok((_, is_home)) => {
                    drop(file);
                    let result = check(&part);
                    return match result {
                        Ok(()) => fs::rename(&part, path)
                            .map(|()| is_home)
                            .map_err(|error| format!("Cannot be stored: {error}")),
                        Err(error) => {
                            let _ = fs::remove_file(&part);
                            Err(error)
                        }
                    };
                }
                Err(error) => {
                    let _ = fs::remove_file(&part);
                    last = say(&error);
                    if !matches!(error, DownloadError::Displaced) {
                        break;
                    }
                }
            }
        }
        Err(last)
    }

    /// Loads the list from the cache, if it is there.
    pub(crate) fn cached_list(&self) -> Option<Loaded> {
        match &self.source.place {
            Place::File(_) => None,
            Place::Web(address) => {
                let path = self.cached("list.m3u");
                let list = read_list(&path, Some(address)).ok()?;
                Some(self.loaded(list, None, !is_fresh(&path)))
            }
            Place::Login(login) => {
                let account = login::account(&fs::read(self.cached("account.json")).ok()?).ok();
                let list = self.read_login(login).ok()?;
                Some(self.loaded(list, account, !is_fresh(&self.cached("account.json"))))
            }
        }
    }

    /// Loads the list from where it comes from.
    pub(crate) async fn new_list(&self) -> Result<Loaded, String> {
        match &self.source.place {
            Place::File(path) => {
                let list = read_list(path, None)?;
                Ok(self.loaded(list, None, false))
            }
            Place::Web(address) => {
                let path = self.cached("list.m3u");
                let is_home = self
                    .fetch(address, &path, LARGEST_LIST, self.own_reach(), |path| {
                        read_list(path, Some(address)).map(drop)
                    })
                    .await?;
                let mut loaded = self.loaded(read_list(&path, Some(address))?, None, false);
                loaded.is_home = Some(is_home);
                Ok(loaded)
            }
            Place::Login(login) => {
                let (account, is_home) = self.fetch_login(login).await?;
                let mut loaded = self.loaded(self.read_login(login)?, Some(account), false);
                loaded.is_home = Some(is_home);
                Ok(loaded)
            }
        }
    }

    fn loaded(&self, list: Playlist, account: Option<Account>, is_old: bool) -> Loaded {
        let index = Index::new(list.entries.iter().map(|entry| &*entry.name));
        Loaded {
            keys: keys(self.source.number, &list),
            index,
            list,
            account,
            is_old,
            is_home: None,
        }
    }

    async fn fetch_login(&self, login: &Login) -> Result<(Account, bool), String> {
        let ask = |question| login.ask(question).map_err(|error| error.to_string());
        let path = self.cached("account.new");
        let mut account = Err("The server does not answer".to_owned());
        let is_home = self
            .fetch(
                &ask(Question::Account)?,
                &path,
                1024 * 1024,
                self.own_reach(),
                |path| {
                    let bytes = fs::read(path).map_err(|error| error.to_string())?;
                    account = login::account(&bytes).map_err(|error| error.to_string());
                    Ok(())
                },
            )
            .await?;
        let account = account?;
        let mut known = self.clone();
        known.source.is_home.get_or_insert(is_home);
        for (kind, name) in KINDS {
            for (question, part) in [
                (Question::Groups(kind), "groups"),
                (Question::Entries(kind), "entries"),
            ] {
                let path = self.cached(&format!("{name}-{part}.json"));
                let address = ask(question)?;
                let reach = known.reach(&address);
                known
                    .fetch(&address, &path, LARGEST_ANSWER, reach, |path| {
                        let bytes = fs::read(path).map_err(|error| error.to_string())?;
                        let is_right = if part == "groups" {
                            login::groups(&bytes).map(drop)
                        } else {
                            login::entries(login, kind, &bytes, &[], &mut Builder::default())
                        };
                        is_right.map_err(|error| error.to_string())
                    })
                    .await?;
            }
        }
        // Last, so that it says how old all of it is.
        fs::rename(&path, self.cached("account.json")).map_err(|error| error.to_string())?;
        Ok((account, is_home))
    }

    fn read_login(&self, login: &Login) -> Result<Playlist, String> {
        let read = |name: String| fs::read(self.cached(&name)).map_err(|error| error.to_string());
        let mut builder = Builder::default();
        for (kind, name) in KINDS {
            let groups = login::groups(&read(format!("{name}-groups.json"))?)
                .map_err(|error| error.to_string())?;
            let bytes = read(format!("{name}-entries.json"))?;
            login::entries(login, kind, &bytes, &groups, &mut builder)
                .map_err(|error| error.to_string())?;
        }
        Ok(builder.finish())
    }

    /// Fetches the parts of a series.
    pub(crate) async fn series(&self, address: &Address) -> Result<Playlist, String> {
        let Place::Login(login) = &self.source.place else {
            return Err("Only for a login".to_owned());
        };
        let what = Download {
            address: address.clone(),
            headers: None,
            reach: self.reach(address),
            largest: 16 * 1024 * 1024,
            is_patient: false,
        };
        let mut bytes = Vec::new();
        self.web
            .download(&what, &mut bytes, |_| ())
            .await
            .map_err(|error| say(&error))?;
        login::episodes(login, &bytes).map_err(|error| error.to_string())
    }

    fn guides(&self, list: &Playlist) -> Vec<Address> {
        if let Some(address) = &self.source.guide {
            return vec![address.clone()];
        }
        match &self.source.place {
            Place::Login(login) => login.guide().into_iter().collect(),
            _ => list.guides.clone(),
        }
    }

    /// The guide from the cache, and whether it should be fetched again.
    pub(crate) fn guide_from_cache(&self) -> (Option<OpenGuide>, bool) {
        let path = self.cached("guide.bin");
        (open_guide(&path).ok(), !is_fresh(&path))
    }

    /// Fetches every guide of the list and keeps what belongs to its channels.
    pub(crate) async fn guide(
        &self,
        list: &Playlist,
        now: i64,
    ) -> Result<Option<OpenGuide>, String> {
        let guides = self.guides(list);
        if guides.is_empty() {
            return Ok(None);
        }
        let mut parts = Vec::new();
        let mut problem = None;
        for (place, address) in guides.iter().enumerate() {
            let path = self.cached(&format!("guide-{place}.xml"));
            match self
                .fetch(address, &path, LARGEST_GUIDE, self.reach(address), |_| {
                    Ok(())
                })
                .await
            {
                Ok(_) => parts.push(path),
                Err(error) => problem = Some(error),
            }
        }
        let wanted = wanted(list, now);
        let path = self.cached("guide.bin");
        let made = tokio::task::block_in_place(|| build_guide(&parts, &wanted, &path));
        for part in &parts {
            let _ = fs::remove_file(part);
        }
        match (made, problem) {
            (Ok(0), Some(problem)) | (Err(problem), _) => Err(problem),
            (Ok(_), _) => open_guide(&path).map(Some),
        }
    }
}

const KINDS: [(Kind, &str); 3] = [
    (Kind::Live, "live"),
    (Kind::Film, "films"),
    (Kind::Series, "series"),
];

fn read_list(path: &Path, base: Option<&Address>) -> Result<Playlist, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    if length > LARGEST_LIST {
        return Err("The list is too large".to_owned());
    }
    let mut bytes = Vec::new();
    file.take(LARGEST_LIST)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    playlist::parse(&bytes, base).map_err(|error| error.to_string())
}

fn open_guide(path: &Path) -> Result<OpenGuide, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    Guide::open(BufReader::with_capacity(4096, file)).map_err(|error| error.to_string())
}

fn wanted(list: &Playlist, now: i64) -> Wanted {
    let live = || list.entries.iter().filter(|entry| entry.kind == Kind::Live);
    Wanted {
        guides: live()
            .map(|entry| text::fold(&entry.guide))
            .filter(|name| !name.is_empty())
            .collect(),
        names: live()
            .flat_map(|entry| [plain_name(&entry.name), plain_name(&entry.guide)])
            .filter(|name| !name.is_empty())
            .collect(),
        from: now - 8 * DAY,
        until: now + 10 * DAY,
    }
}

/// Reads guides, packed or not, and writes what is wanted. Gives how many programmes there are.
fn build_guide(parts: &[PathBuf], wanted: &Wanted, path: &Path) -> Result<usize, String> {
    let mut problem = None;
    let mut count = 0;
    let result = write(path, |file| {
        let mut writer = GuideWriter::new(io::BufWriter::new(file), wanted)?;
        for part in parts {
            let mut source = File::open(part)?;
            let mut start = [0; 2];
            let is_packed = source.read_exact(&mut start).is_ok() && start == [0x1f, 0x8b];
            source.seek(SeekFrom::Start(0))?;
            let source: Box<dyn Read> = if is_packed {
                Box::new(flate2::read::MultiGzDecoder::new(source))
            } else {
                Box::new(source)
            };
            match xmltv::read(BufReader::with_capacity(256 * 1024, source), |item| {
                writer.take(item)
            }) {
                Ok(_) => count += 1,
                Err(error) => problem = Some(error.to_string()),
            }
        }
        if count == 0 {
            return Err(io::Error::other("nothing to keep"));
        }
        writer.finish()?.flush()
    });
    match (result, problem) {
        (Err(_), Some(problem)) => Err(problem),
        (Err(error), None) => Err(format!("Cannot be stored: {error}")),
        (Ok(()), _) => Ok(count),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_beyond_the_largest_is_refused_and_not_cut_off() {
        let folder = crate::model::tests::Folder::new();
        let path = folder.path().join("large.m3u");
        let file = File::create(&path).unwrap();
        file.set_len(LARGEST_LIST + 1).unwrap();
        assert_eq!(read_list(&path, None).unwrap_err(), "The list is too large");
    }
}
