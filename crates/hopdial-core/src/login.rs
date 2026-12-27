//! Logins of the Xtream form: a server, a name and a password instead of a list.
//!
//! The form has no official description. Numbers arrive as text or as numbers, and anything can be null, so every
//! field takes whatever comes.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::address::{Address, AddressError};
use crate::playlist::{
    Builder, Catchup, CatchupKind, Entry, Kind, MOST_ENTRIES, MOST_GROUPS, Playlist,
};
use crate::text;

/// The most parts that are kept of one series.
const MOST_PARTS: usize = 20_000;

/// A login. Printing it gives the host and nothing else.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Login {
    /// The server, with a path that ends in a slash.
    pub server: Address,
    /// The name.
    pub user: String,
    /// The password.
    pub password: String,
}

impl fmt::Debug for Login {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Login({})", self.server)
    }
}

/// What can be asked of a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// The account itself.
    Account,
    /// The groups of a kind.
    Groups(Kind),
    /// The entries of a kind.
    Entries(Kind),
    /// The parts of a series.
    Series(u64),
}

/// Why a server gave no answer that can be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LoginError {
    /// Name or password are wrong.
    #[error("Name or password refused")]
    Refused,
    /// The account has ended or is blocked.
    #[error("The account is not active")]
    Inactive,
    /// The server speaks another language.
    #[error("Not a server for this kind of login")]
    NotAServer,
}

impl Login {
    /// Makes a login from what a person types. The server may be written without `http://`.
    pub fn new(server: &str, user: &str, password: &str) -> Result<Self, AddressError> {
        let server = server.trim();
        let server = if server.contains("://") {
            server.to_owned()
        } else {
            format!("http://{server}")
        };
        let mut url = url::Url::parse(&server).map_err(|_| AddressError::Malformed)?;
        if user.trim().is_empty() {
            return Err(AddressError::Malformed);
        }
        let path = url.path().trim_end_matches('/').to_owned();
        // People paste the address of the list or of the interface as the server.
        let path = path
            .strip_suffix("/get.php")
            .or_else(|| path.strip_suffix("/player_api.php"))
            .unwrap_or(&path)
            .to_owned();
        url.set_path(&format!("{path}/"));
        url.set_query(None);
        url.set_fragment(None);
        Ok(Self {
            server: Address::new(url.as_str())?,
            user: user.trim().to_owned(),
            password: password.trim().to_owned(),
        })
    }

    /// The login inside of an address such as `http://host/get.php?username=a&password=b`.
    pub fn from_address(address: &Address) -> Option<Self> {
        let url = url::Url::parse(address.reveal()).ok()?;
        if !(url.path().ends_with("/get.php") || url.path().ends_with("/player_api.php")) {
            return None;
        }
        let find = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        Self::new(address.reveal(), &find("username")?, &find("password")?).ok()
    }

    fn at(&self, path: &str) -> Result<Address, AddressError> {
        self.server.join(path)
    }

    fn escape(words: &str) -> String {
        percent_encoding::utf8_percent_encode(words, percent_encoding::NON_ALPHANUMERIC).to_string()
    }

    /// Where a question is asked.
    pub fn ask(&self, question: Question) -> Result<Address, AddressError> {
        let what = |kind| match kind {
            Kind::Live => "live",
            Kind::Film => "vod",
            Kind::Series | Kind::Episode => "series",
        };
        let action = match question {
            Question::Account => String::new(),
            Question::Groups(kind) => format!("&action=get_{}_categories", what(kind)),
            Question::Entries(Kind::Series | Kind::Episode) => "&action=get_series".to_owned(),
            Question::Entries(kind) => format!("&action=get_{}_streams", what(kind)),
            Question::Series(number) => format!("&action=get_series_info&series_id={number}"),
        };
        self.at(&format!(
            "player_api.php?username={}&password={}{action}",
            Self::escape(&self.user),
            Self::escape(&self.password)
        ))
    }

    /// Where the guide of the account is.
    pub fn guide(&self) -> Result<Address, AddressError> {
        self.at(&format!(
            "xmltv.php?username={}&password={}",
            Self::escape(&self.user),
            Self::escape(&self.password)
        ))
    }

    fn stream(&self, folder: &str, number: u64, extension: &str) -> Result<Address, AddressError> {
        let extension: String = extension
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(5)
            .collect();
        let extension = if extension.is_empty() {
            "mp4".to_owned()
        } else {
            extension
        };
        self.at(&format!(
            "{folder}/{}/{}/{number}.{extension}",
            Self::escape(&self.user),
            Self::escape(&self.password)
        ))
    }
}

/// What a server says about an account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    /// How many streams it allows at once, when it says so.
    pub connections: Option<u32>,
    /// When it ends, in seconds since 1970.
    pub ends: Option<i64>,
    /// The time zone in which the server names the past.
    pub zone: String,
}

/// A value of any type that is read as text.
#[derive(Debug, Default, Clone)]
struct Loose(String);

impl<'de> Deserialize<'de> for Loose {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Loose;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("anything")
            }
            fn visit_str<E>(self, value: &str) -> Result<Loose, E> {
                Ok(Loose(value.to_owned()))
            }
            fn visit_string<E>(self, value: String) -> Result<Loose, E> {
                Ok(Loose(value))
            }
            fn visit_bool<E>(self, value: bool) -> Result<Loose, E> {
                Ok(Loose(u8::from(value).to_string()))
            }
            fn visit_i64<E>(self, value: i64) -> Result<Loose, E> {
                Ok(Loose(value.to_string()))
            }
            fn visit_u64<E>(self, value: u64) -> Result<Loose, E> {
                Ok(Loose(value.to_string()))
            }
            fn visit_f64<E>(self, value: f64) -> Result<Loose, E> {
                Ok(Loose(value.to_string()))
            }
            fn visit_unit<E>(self) -> Result<Loose, E> {
                Ok(Loose::default())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut values: A) -> Result<Loose, A::Error> {
                let mut first = Loose::default();
                if let Some(value) = values.next_element::<Loose>()? {
                    first = value;
                }
                while values.next_element::<IgnoredAny>()?.is_some() {}
                Ok(first)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut values: A) -> Result<Loose, A::Error> {
                while values.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Loose::default())
            }
        }
        deserializer.deserialize_any(Any)
    }
}

impl Loose {
    fn number<T: std::str::FromStr>(&self) -> Option<T> {
        self.0.trim().parse().ok()
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct User {
    auth: Option<Loose>,
    status: Loose,
    exp_date: Loose,
    max_connections: Loose,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Server {
    timezone: Loose,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Answer {
    user_info: Option<User>,
    server_info: Server,
}

/// Passes on the elements of a list one by one and keeps none of them, because a server can send any number.
fn each<'bytes, T: Deserialize<'bytes>>(
    bytes: &'bytes [u8],
    most: usize,
    take: impl FnMut(T),
) -> Result<(), LoginError> {
    struct Each<T, F>(usize, F, PhantomData<T>);
    impl<'de, T: Deserialize<'de>, F: FnMut(T)> Visitor<'de> for Each<T, F> {
        type Value = ();
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a list")
        }
        fn visit_seq<A: SeqAccess<'de>>(mut self, mut values: A) -> Result<(), A::Error> {
            for _ in 0..self.0 {
                let Some(value) = values.next_element()? else {
                    return Ok(());
                };
                (self.1)(value);
            }
            while values.next_element::<IgnoredAny>()?.is_some() {}
            Ok(())
        }
    }
    // An empty list is written as an object by some servers.
    if bytes.trim_ascii() == b"{}" {
        return Ok(());
    }
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    reader
        .deserialize_seq(Each(most, take, PhantomData))
        .and_then(|()| reader.end())
        .map_err(|_| LoginError::NotAServer)
}

/// Reads what a server says about an account.
pub fn account(bytes: &[u8]) -> Result<Account, LoginError> {
    let answer: Answer = serde_json::from_slice(bytes).map_err(|_| LoginError::NotAServer)?;
    let user = answer.user_info.ok_or(LoginError::NotAServer)?;
    if user
        .auth
        .is_some_and(|auth| auth.number::<u32>() == Some(0))
    {
        return Err(LoginError::Refused);
    }
    let status = user.status.0.trim().to_ascii_lowercase();
    if !matches!(status.as_str(), "" | "active" | "1") {
        return Err(LoginError::Inactive);
    }
    Ok(Account {
        connections: user.max_connections.number().filter(|count| *count > 0),
        ends: user.exp_date.number(),
        zone: text::name(&answer.server_info.timezone.0),
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Group {
    category_id: Loose,
    category_name: Loose,
}

/// The groups of a server: their numbers and their names.
pub fn groups(bytes: &[u8]) -> Result<Vec<(String, String)>, LoginError> {
    let mut groups = Vec::new();
    each(bytes, MOST_GROUPS, |group: Group| {
        groups.push((group.category_id.0, text::name(&group.category_name.0)));
    })?;
    Ok(groups)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Stream {
    name: Loose,
    #[serde(rename = "stream_id")]
    number: Loose,
    series_id: Loose,
    #[serde(rename = "stream_icon")]
    icon: Loose,
    cover: Loose,
    epg_channel_id: Loose,
    category_id: Loose,
    container_extension: Loose,
    tv_archive: Loose,
    tv_archive_duration: Loose,
}

/// Reads the entries of one kind into a list. `groups` is what [`groups`] gave for the same kind.
pub fn entries(
    login: &Login,
    kind: Kind,
    bytes: &[u8],
    groups: &[(String, String)],
    into: &mut Builder,
) -> Result<(), LoginError> {
    let known: std::collections::HashMap<&str, &str> = groups
        .iter()
        .map(|(number, name)| (number.as_str(), name.as_str()))
        .collect();
    each(bytes, MOST_ENTRIES, |stream: Stream| {
        let number = if kind == Kind::Series {
            &stream.series_id
        } else {
            &stream.number
        };
        let Some(number) = number.number::<u64>() else {
            into.skip(AddressError::Malformed);
            return;
        };
        let address = match kind {
            Kind::Live => login.stream("live", number, "ts"),
            Kind::Series => login.ask(Question::Series(number)),
            Kind::Film | Kind::Episode => {
                login.stream("movie", number, &stream.container_extension.0)
            }
        };
        let Ok(address) = address else {
            into.skip(AddressError::Malformed);
            return;
        };
        let picture = if stream.icon.0.is_empty() {
            &stream.cover.0
        } else {
            &stream.icon.0
        };
        let group = known
            .get(stream.category_id.0.as_str())
            .and_then(|name| into.group(name));
        let has_past = kind == Kind::Live
            && stream
                .tv_archive
                .number::<u32>()
                .is_some_and(|value| value > 0);
        let mut name = text::name(&stream.name.0);
        if name.is_empty() {
            name = number.to_string();
        }
        into.push(Entry {
            name: name.into(),
            address,
            groups: group.into_iter().collect(),
            kind,
            logo: Address::new(picture).ok(),
            guide: text::name(&stream.epg_channel_id.0).into(),
            shift: 0,
            catchup: has_past.then(|| {
                Box::new(Catchup {
                    kind: CatchupKind::Xtream,
                    source: "".into(),
                    days: stream
                        .tv_archive_duration
                        .number()
                        .unwrap_or(7)
                        .clamp(1, 60),
                })
            }),
            headers: None,
            number,
        });
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Part {
    id: Loose,
    title: Loose,
    episode_num: Loose,
    season: Loose,
    container_extension: Loose,
}

/// The parts of all seasons, which come under the names of the seasons or as a list of lists.
#[derive(Default)]
struct Parts(Vec<Part>);

/// Adds the parts of one season as long as there is room.
struct Season<'parts>(&'parts mut Vec<Part>, Option<String>);

impl<'de> DeserializeSeed<'de> for Season<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Season<'_> {
    type Value = ();
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the parts of a season")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut values: A) -> Result<(), A::Error> {
        while self.0.len() < MOST_PARTS {
            let Some(mut part) = values.next_element::<Part>()? else {
                return Ok(());
            };
            if let Some(name) = &self.1
                && part.season.number::<u32>().is_none()
            {
                part.season = Loose(name.clone());
            }
            self.0.push(part);
        }
        while values.next_element::<IgnoredAny>()?.is_some() {}
        Ok(())
    }
}

impl<'de> Deserialize<'de> for Parts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Seasons;
        impl<'de> Visitor<'de> for Seasons {
            type Value = Parts;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("the seasons")
            }
            fn visit_unit<E>(self) -> Result<Parts, E> {
                Ok(Parts::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut seasons: A) -> Result<Parts, A::Error> {
                let mut parts = Parts::default();
                while let Some(name) = seasons.next_key()? {
                    seasons.next_value_seed(Season(&mut parts.0, Some(name)))?;
                }
                Ok(parts)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seasons: A) -> Result<Parts, A::Error> {
                let mut parts = Parts::default();
                while seasons
                    .next_element_seed(Season(&mut parts.0, None))?
                    .is_some()
                {}
                Ok(parts)
            }
        }
        deserializer.deserialize_any(Seasons)
    }
}

#[derive(Deserialize)]
struct Series {
    #[serde(default)]
    episodes: Parts,
}

/// Reads the parts of a series, with a group for each season.
pub fn episodes(login: &Login, bytes: &[u8]) -> Result<Playlist, LoginError> {
    let series: Series = serde_json::from_slice(bytes).map_err(|_| LoginError::NotAServer)?;
    let mut parts = series.episodes.0;
    parts.sort_by_key(|part| {
        (
            part.season.number::<u32>().unwrap_or(0),
            part.episode_num.number::<u32>().unwrap_or(0),
        )
    });
    let mut builder = Builder::default();
    for part in parts {
        let Some(number) = part.id.number::<u64>() else {
            builder.skip(AddressError::Malformed);
            continue;
        };
        let Ok(address) = login.stream("series", number, &part.container_extension.0) else {
            builder.skip(AddressError::Malformed);
            continue;
        };
        let (season, episode) = (
            part.season.number::<u32>().unwrap_or(0),
            part.episode_num.number::<u32>().unwrap_or(0),
        );
        let title = text::name(&part.title.0);
        let group = builder.group(&format!("Season {season}"));
        builder.push(Entry {
            name: if title.is_empty() {
                format!("S{season:02}E{episode:02}")
            } else {
                title
            }
            .into(),
            address,
            groups: group.into_iter().collect(),
            kind: Kind::Episode,
            logo: None,
            guide: "".into(),
            shift: 0,
            catchup: None,
            headers: None,
            number,
        });
    }
    Ok(builder.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login() -> Login {
        let word = ["p", "w?"].join("/");
        Login::new("tv.example:8080", "na me", &word).unwrap()
    }

    #[test]
    fn a_login_never_prints_itself() {
        let text = format!("{:?}", login());
        assert_eq!(text, "Login(tv.example)");
    }

    #[test]
    fn escapes_what_stands_in_an_address() {
        assert_eq!(
            login().ask(Question::Entries(Kind::Live)).unwrap().reveal(),
            "http://tv.example:8080/player_api.php?username=na%20me&password=p%2Fw%3F&action=get_live_streams"
        );
        assert_eq!(
            login().stream("live", 5, "ts").unwrap().reveal(),
            "http://tv.example:8080/live/na%20me/p%2Fw%3F/5.ts"
        );
        assert_eq!(login().stream("movie", 5, "../x").unwrap().extension(), "x");
    }

    #[test]
    fn finds_the_login_in_a_pasted_address() {
        let address =
            Address::new("https://tv.example/x/get.php?username=a&password=b%20c&type=m3u_plus")
                .unwrap();
        let login = Login::from_address(&address).unwrap();
        assert_eq!(
            (login.server.reveal(), &*login.user, &*login.password),
            ("https://tv.example/x/", "a", "b c")
        );
        assert_eq!(
            Login::from_address(
                &Address::new("https://tv.example/list.m3u?username=a&password=b").unwrap()
            ),
            None
        );
        assert!(Login::new("", "a", &login.password).is_err());
        assert!(Login::new("tv.example", " ", &login.password).is_err());
    }

    #[test]
    fn reads_an_account_with_any_types() {
        let account = account(br#"{"user_info":{"auth":1,"status":"Active","exp_date":null,"max_connections":"1"},"server_info":{"timezone":"Europe/Amsterdam"}}"#).unwrap();
        assert_eq!(
            account,
            Account {
                connections: Some(1),
                ends: None,
                zone: "Europe/Amsterdam".into()
            }
        );
        assert_eq!(
            super::account(br#"{"user_info":{"auth":0}}"#),
            Err(LoginError::Refused)
        );
        assert_eq!(
            super::account(br#"{"user_info":{"auth":"1","status":"Expired"}}"#),
            Err(LoginError::Inactive)
        );
        assert_eq!(super::account(b"<html>"), Err(LoginError::NotAServer));
        assert_eq!(super::account(b"[]"), Err(LoginError::NotAServer));
    }

    #[test]
    fn reads_channels_with_any_types() {
        let names = groups(br#"[{"category_id":"7","category_name":"News"},{"category_id":8,"category_name":null}]"#).unwrap();
        let mut builder = Builder::default();
        entries(&login(), Kind::Live, br#"[
            {"name":"One","stream_id":"12","epg_channel_id":null,"category_id":7,"tv_archive":1,"tv_archive_duration":"3","stream_icon":["x"],"extra":{"a":[1]}},
            {"name":null,"stream_id":13,"category_id":null},
            {"name":"No number"}]"#, &names, &mut builder).unwrap();
        let list = builder.finish();
        assert_eq!((list.entries.len(), list.skipped.damaged), (2, 1));
        assert_eq!(&*list.groups[0], "News");
        assert_eq!(list.entries[0].catchup.as_ref().unwrap().days, 3);
        assert_eq!(&*list.entries[1].name, "13");
        assert!(entries(&login(), Kind::Live, b"{}", &[], &mut Builder::default()).is_ok());
        assert!(
            entries(
                &login(),
                Kind::Live,
                br#"{"user_info":{"auth":0}}"#,
                &[],
                &mut Builder::default()
            )
            .is_err()
        );
    }

    #[test]
    fn puts_the_parts_of_a_series_in_order() {
        let list = episodes(&login(), br#"{"episodes":{"10":[{"id":"3","episode_num":1,"title":"C"}],"2":[{"id":"2","episode_num":"2","title":"B"},{"id":1,"episode_num":1,"title":"","container_extension":"mkv"}]}}"#).unwrap();
        let names: Vec<&str> = list.entries.iter().map(|entry| &*entry.name).collect();
        assert_eq!(names, ["S02E01", "B", "C"]);
        assert_eq!(list.groups, ["Season 2".into(), "Season 10".into()]);
        assert_eq!(list.entries[0].address.extension(), "mkv");
        assert_eq!(
            episodes(
                &login(),
                br#"{"episodes":[[{"id":1,"season":1,"episode_num":1}]]}"#
            )
            .unwrap()
            .entries
            .len(),
            1
        );
        assert_eq!(
            episodes(&login(), br#"{"episodes":[]}"#)
                .unwrap()
                .entries
                .len(),
            0
        );
    }

    #[test]
    fn an_endless_answer_is_cut_off() {
        let many = |one: &str, count: usize| format!("[{}{one}]", format!("{one},").repeat(count));
        let kept = groups(many(r#"{"category_id":1,"category_name":"a"}"#, 30_000).as_bytes());
        assert_eq!(kept.unwrap().len(), MOST_GROUPS);
        let part = r#"{"id":"1","episode_num":2}"#;
        for seasons in [
            many(part, 30_000).replacen('[', r#"{"1":["#, 1) + "}",
            many(&format!("[{part}]"), 30_000),
        ] {
            let answer = format!("{{\"episodes\":{seasons}}}");
            let list = episodes(&login(), answer.as_bytes()).unwrap();
            assert_eq!(list.entries.len(), MOST_PARTS);
        }
        let nothing = episodes(&login(), br#"{"episodes":null}"#).unwrap();
        assert_eq!(nothing.entries, []);
        for broken in [&b"[{}"[..], b"[{}] x", b"\"a\"", b""] {
            assert_eq!(groups(broken), Err(LoginError::NotAServer));
        }
        // Deeper than any answer is.
        let deep = "[".repeat(200_000);
        assert_eq!(groups(deep.as_bytes()), Err(LoginError::NotAServer));
    }
}
