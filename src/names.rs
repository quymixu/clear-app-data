use crate::catalog::App;
use regex::Regex;
use std::{path::Path, sync::LazyLock};

const PROTECTED: &str = "microsoft windows temp tmp cache caches logs log packages programs commonfiles applicationdata local roaming locallow appdata desktop documents downloads pictures music videos crashdumps d3dscache connecteddevicesplatform virtualstore packagecache installer history publishers fonts comms identities programdata users user system system32 syswow64 default public data config settings programfiles classes policies wow6432node clients registeredapplications odbc appdatalow uninstall sharedtools intel nvidia amd realtek apps app bin lib common shared tools updater update updates crashpad crashreports squirreltemp electron clearappdata";
const GENERIC: &str = "app application main launcher setup install installer uninstall uninst unins000 update updater helper service start run client msiexec rundll32 explorer cmd powershell";
const COMPANY: &str = "inc incorporated llc limited corp corporation co company gmbh ag sa sas srl sro bv nv ab as oy pty ltd plc kg spa software technologies technology studios games the";

fn listed(list: &str, value: &str) -> bool {
    list.split_ascii_whitespace().any(|word| word == value)
}
fn length(s: &str) -> usize {
    s.encode_utf16().count()
}
pub fn protected(key: &str) -> bool {
    key.is_empty() || listed(PROTECTED, key)
}
pub fn generic(key: &str) -> bool {
    listed(GENERIC, key)
}
pub fn normalize(raw: &str) -> String {
    static BRACKETS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\([^)]*\)|\[[^\]]*\]").unwrap());
    static BITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:64|32)[\s-]?bit\b").unwrap());
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bv?\d+(?:\.\d+)+[a-z0-9]*\b").unwrap());
    static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{Nd}]+").unwrap());
    let lc: String = raw
        .chars()
        .map(|c| {
            // Match UTF-16 code-unit semantics so surrogate pairs act as
            // separators even when the scalar is a letter or digit.
            if c.len_utf16() == 2 {
                ' '
            } else if c == 'İ' {
                c
            } else {
                c.to_lowercase().next().unwrap_or(c)
            }
        })
        .collect();
    let a = BRACKETS.replace_all(&lc, " ");
    let b = BITS.replace_all(&a, " ");
    let c = VERSION.replace_all(&b, " ").replace(['™', '®', '©'], "");
    WORDS
        .split(&c)
        .filter(|w| {
            !matches!(
                *w,
                "" | "x64" | "x86" | "amd64" | "arm64" | "win64" | "win32"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn compact(raw: &str) -> String {
    normalize(raw).replace(' ', "")
}
pub fn publisher_keys(s: &str) -> Vec<String> {
    let normalized = normalize(s);
    let words: Vec<_> = normalized
        .split_whitespace()
        .filter(|w| length(w) > 1 && !listed(COMPANY, w))
        .collect();
    let whole = words.concat();
    let mut result = Vec::new();
    if length(&whole) >= 3 {
        result.push(whole)
    }
    if words.len() > 1 && length(words[0]) >= 4 {
        result.push(words[0].to_string())
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Name,
    Exe,
    Reversed,
    Family,
}
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Reason {
    Contains,
    Family,
    Prefix,
    Reversed,
    Vendor,
    Exe,
    Exact,
    ByVendor,
    Config,
    Executable,
    Install,
}
impl Reason {
    pub fn strength(self) -> u8 {
        match self {
            Self::Contains | Self::Family => 1,
            Self::Prefix | Self::Reversed | Self::Vendor | Self::Exe => 2,
            Self::Exact | Self::ByVendor => 3,
            Self::Config | Self::Executable | Self::Install => 4,
        }
    }
    pub fn exact(self) -> bool {
        self.strength() >= 3 || self == Self::Exe
    }
}
#[derive(Debug, Clone)]
pub struct Names {
    keys: Vec<(String, Source)>,
    pub publisher: Vec<String>,
}
impl Names {
    pub fn new(app: &App) -> Self {
        let publishers = publisher_keys(&app.publisher);
        let mut keys = Vec::new();
        let mut add = |key: String, source: Source| {
            if length(&key) >= 3 && !protected(&key) && !keys.iter().any(|(k, _)| k == &key) {
                keys.push((key, source))
            }
        };
        let name = normalize(&app.name);
        add(name.replace(' ', ""), Source::Name);
        for publisher in &publishers {
            let mut prefix = String::new();
            for (i, _) in name.match_indices(' ') {
                prefix.clear();
                prefix.push_str(&name[..i].replace(' ', ""));
                if &prefix == publisher {
                    add(name[i + 1..].replace(' ', ""), Source::Name);
                    break;
                }
                if length(&prefix) >= length(publisher) {
                    break;
                }
            }
        }
        let install = normalize(
            app.install
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(""),
        );
        let key = install.replace(' ', "");
        if !publishers.contains(&key) {
            add(key, Source::Name)
        }
        let exe = normalize(app.exe.file_stem().and_then(|n| n.to_str()).unwrap_or(""));
        let exekey = exe.replace(' ', "");
        if !generic(&exekey) {
            add(exekey, Source::Exe)
        }
        let words = [&name, &install, &exe].map(|n| n.split_whitespace().collect::<Vec<_>>());
        for group in &words {
            if (2..=3).contains(&group.len()) && group.iter().all(|w| length(w) >= 3) {
                add(group.iter().rev().copied().collect(), Source::Reversed)
            }
        }
        for (idx, &word) in words[0].iter().enumerate() {
            if length(word) >= 5
                && !generic(word)
                && ((app.manual() && idx == 0 && words[0].len() > 1)
                    || words[1..].iter().any(|w| w.contains(&word))
                    || publishers.first().is_some_and(|s| s == word))
            {
                add(word.to_string(), Source::Family)
            }
        }
        Self {
            keys,
            publisher: publishers,
        }
    }

    pub fn empty(&self) -> bool {
        self.keys.is_empty()
    }
    pub fn primary(&self) -> impl Iterator<Item = &str> {
        self.keys
            .iter()
            .filter(|(_, s)| matches!(s, Source::Name | Source::Exe))
            .map(|(k, _)| k.as_str())
    }
    pub fn vendor(&self, name: &str) -> bool {
        !self.publisher.is_empty()
            && (self.publisher.contains(&compact(name))
                || publisher_keys(name)
                    .first()
                    .is_some_and(|k| self.publisher.contains(k)))
    }
    pub fn matches(&self, name: &str, folder: bool) -> Option<Reason> {
        let norm = normalize(name);
        let key = norm.replace(' ', "");
        if length(&key) < 3 || protected(&key) {
            return None;
        }
        let exact = self.keys.iter().find(|(k, _)| *k == key).map(|x| x.1);
        if exact == Some(Source::Name) {
            return Some(Reason::Exact);
        }
        if folder {
            if exact == Some(Source::Reversed) {
                return Some(Reason::Reversed);
            }
            let words = norm.split_whitespace().collect::<Vec<_>>();
            if self.keys.iter().any(|(k, s)| {
                words.contains(&k.as_str())
                    && (*s == Source::Family
                        || (words.len() > 1 && length(k) >= 5 && *s == Source::Name))
            }) {
                return Some(Reason::Family);
            }
        }
        if exact == Some(Source::Exe) {
            return Some(Reason::Exe);
        }
        if self.primary().any(|k| {
            (length(k) >= 4 && key.starts_with(k)) || (length(&key) >= 5 && k.starts_with(&key))
        }) {
            return Some(Reason::Prefix);
        }
        self.primary()
            .any(|k| length(k) >= 5 && key.contains(k))
            .then_some(Reason::Contains)
    }
}

pub fn clean(raw: &str) -> String {
    let p = raw.trim().trim_matches('"').trim().replace('/', r"\");
    if p.len() > 3 {
        p.trim_end_matches('\\').to_owned()
    } else {
        p
    }
}
pub fn exe_path(raw: &str) -> String {
    let p = raw.trim();
    let value = if let Some(s) = p.strip_prefix('"') {
        s.split('"').next().unwrap_or("")
    } else if let Some(i) = p.to_ascii_lowercase().find(".exe") {
        &p[..i + 4]
    } else {
        p.split(',').next().unwrap_or("")
    };
    let path = clean(value);
    if path.to_ascii_lowercase().ends_with(".exe") {
        path
    } else {
        String::new()
    }
}
pub fn same(a: &Path, b: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
    let (left, right) = (
        a.as_os_str().as_encoded_bytes(),
        b.as_os_str().as_encoded_bytes(),
    );
    if left.eq_ignore_ascii_case(right) {
        return true;
    }
    if left.is_ascii() && right.is_ascii() {
        return false;
    }
    let l: Vec<_> = a.as_os_str().encode_wide().collect();
    let r: Vec<_> = b.as_os_str().encode_wide().collect();
    // SAFETY: both immutable UTF-16 slices are live for the entire call.
    // Windows ordinal comparison does not expand a single letter to several.
    unsafe {
        CompareStringOrdinal(l.as_ptr(), l.len() as i32, r.as_ptr(), r.len() as i32, 1)
            == CSTR_EQUAL
    }
}
pub fn within(path: &Path, base: &Path) -> bool {
    !base.as_os_str().is_empty() && path.ancestors().any(|part| same(part, base))
}
pub fn overlaps(a: &Path, b: &Path) -> bool {
    within(a, b) || within(b, a)
}
pub fn clean_local(path: &Path) -> bool {
    let Some(s) = path.to_str() else { return false };
    let bytes = s.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && &bytes[1..3] == b":\\"
        && !s[3..].contains(['/', ':', '*', '?', '"', '<', '>', '|'])
        && !s.chars().any(char::is_control)
        && s[3..]
            .split('\\')
            .all(|x| !x.is_empty() && !x.ends_with(['.', ' ']))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalization() {
        for (s, expected) in [
            ("7-Zip 23.01 (x64)", "7 zip"),
            ("Mozilla Firefox (x64 en-US)", "mozilla firefox"),
            ("Notepad++ (64-bit x64)", "notepad"),
            ("VLC media player 3.0.21", "vlc media player"),
            ("Audacity® 3.6", "audacity"),
            ("Visual Studio Code v1.95.2", "visual studio code"),
            ("Ứng dụng Việt (x86)", "ứng dụng việt"),
            ("Bản 𝟙𝟚 𐐀版", "bản 版"),
            ("Việt𐐀Nam", "việt nam"),
            ("  ", ""),
        ] {
            assert_eq!(normalize(s), expected)
        }
        for (s, expected) in [
            ("Mozilla Corporation", "mozilla"),
            ("JetBrains s.r.o.", "jetbrains"),
            ("NVIDIA Corporation", "nvidia"),
            ("Spotify AB", "spotify"),
            ("Igor Pavlov", "igorpavlov"),
        ] {
            assert_eq!(publisher_keys(s)[0], expected)
        }
    }
    #[test]
    fn boundaries() {
        for p in [
            r"C:\Test\.\Other",
            r"C:\Test\..\Other",
            r"C:\Test\\Other",
            r"C:\work\out. ",
            r"C:\Test:x",
            r"\\share\foo",
            r"\\?\C:\X",
        ] {
            assert!(!clean_local(Path::new(p)), "{p}")
        }
        assert!(clean_local(Path::new(r"C:\Ứng dụng\Việt")));
        assert!(same(Path::new(r"C:\Dữ liệu"), Path::new(r"c:\DỮ LIỆU")));
        assert!(!same(Path::new(r"C:\Straße"), Path::new(r"C:\STRASSE")));
        assert!(within(Path::new(r"C:\HOME\Data"), Path::new(r"c:\Home")));
        assert!(!within(
            Path::new(r"C:\Home-old\Data"),
            Path::new(r"c:\Home")
        ));
        assert_eq!(
            exe_path(r#""C:\Test Name\file.EXE",1"#),
            r"C:\Test Name\file.EXE"
        );
    }
}
