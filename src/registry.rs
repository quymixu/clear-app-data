use crate::{
    catalog::{App, text_value},
    names::*,
    scan::{Context, Item, Mode, Place, leaf, storage_field},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    io,
    path::{Path, PathBuf},
};
use winreg::{RegKey, RegValue, enums::*};

const USER: &str = "HKEY_CURRENT_USER";
const MACHINE: &str = "HKEY_LOCAL_MACHINE";
const DEPTH: usize = 24;
fn reserved(key: &str) -> bool {
    matches!(
        key,
        "class"
            | "classes"
            | "clsid"
            | "appid"
            | "capabilities"
            | "registeredapplications"
            | "shell"
            | "shellex"
            | "command"
            | "com"
            | "typelib"
            | "interface"
            | "extensions"
            | "run"
            | "runonce"
            | "startup"
            | "apppaths"
            | "registration"
            | "productid"
            | "productcode"
            | "displayicon"
            | "modifypath"
    ) || [
        "install",
        "licen",
        "activat",
        "service",
        "serial",
        "credential",
        "password",
        "token",
        "secret",
        "apikey",
        "privatekey",
        "productkey",
    ]
    .iter()
    .any(|p| key.contains(p))
}
fn restricted_field(name: &str) -> bool {
    let key = alphanumeric(name);
    reserved(&key)
        || [
            "path",
            "location",
            "directory",
            "dir",
            "executable",
            "exe",
            "exe32",
            "exe64",
        ]
        .iter()
        .any(|p| key.ends_with(p))
}
fn program_field(name: &str) -> bool {
    let f = alphanumeric(name);
    for suffix in ["path", "location", "directory", "dir"] {
        if let Some(s) = f.strip_suffix(suffix) {
            return matches!(
                s,
                "install"
                    | "installation"
                    | "app"
                    | "application"
                    | "binary"
                    | "exe"
                    | "exe32"
                    | "exe64"
            ) || s.ends_with("program")
                || s.ends_with("executable");
        }
    }
    matches!(
        f.as_str(),
        "exe" | "exe32" | "exe64" | "executable" | "mainexe" | "mainexecutable"
    )
}
fn linked(app: &App, paths: &[PathBuf]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|p| {
            clean_local(p)
                && (same(p, &app.exe)
                    || app.storage_base().is_some_and(|dir| {
                        same(p, dir)
                            || (!app.install.as_os_str().is_empty()
                                && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                                && within(p, dir))
                    }))
        })
}
fn blocked(name: &str) -> bool {
    matches!(
        compact(name).as_str(),
        "classes"
            | "policies"
            | "clients"
            | "registeredapplications"
            | "odbc"
            | "wow6432node"
            | "appdatalow"
            | "windows"
    )
}
fn preference(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control) && !restricted_field(value)
}
fn installer_field(name: &str) -> bool {
    let key = alphanumeric(name);
    key.ends_with("dll") || key.contains("shortcut")
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Registry item is invalid or has changed",
    )
}
pub fn parts<'a>(path: &'a Path, place: Place, value: Option<&str>) -> io::Result<&'a str> {
    let path = path.to_str().ok_or_else(invalid)?;
    let (hive, sub) = path.split_once('\\').ok_or_else(invalid)?;
    if path.trim() != path
        || path.contains('/')
        || path.chars().any(char::is_control)
        || !match place {
            Place::UserRegistry => {
                hive.eq_ignore_ascii_case(USER) || hive.eq_ignore_ascii_case("HKCU")
            }
            Place::MachineRegistry => {
                hive.eq_ignore_ascii_case(MACHINE) || hive.eq_ignore_ascii_case("HKLM")
            }
            _ => false,
        }
        || value.is_some_and(|v| place != Place::UserRegistry || !preference(v))
    {
        return Err(invalid());
    }
    let mut names = sub.split('\\');
    if !names
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("Software"))
    {
        return Err(invalid());
    }
    let mut rest = names.collect::<Vec<_>>();
    if place == Place::MachineRegistry
        && rest
            .first()
            .is_some_and(|s| s.eq_ignore_ascii_case("WOW6432Node"))
    {
        rest.remove(0);
    }
    if !(1..=2).contains(&rest.len())
        || rest.iter().any(|s| matches!(*s, "" | "." | ".."))
        || blocked(rest[0])
        || protected(&compact(rest.last().unwrap_or(&"")))
    {
        return Err(invalid());
    }
    Ok(sub)
}
pub fn hive(place: Place) -> RegKey {
    RegKey::predef(if place == Place::UserRegistry {
        HKEY_CURRENT_USER
    } else {
        HKEY_LOCAL_MACHINE
    })
}
struct Info {
    values: Vec<String>,
    children: Vec<String>,
    programs: Vec<PathBuf>,
}
fn value_names(key: &RegKey) -> io::Result<Vec<String>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS},
        System::Registry::RegEnumValueW,
    };
    let mut names = Vec::new();
    let mut buf = vec![0u16; 128];
    loop {
        let mut n = buf.len() as u32;
        // SAFETY: a live key and writable UTF-16 name buffer. No value data is requested.
        let code = unsafe {
            RegEnumValueW(
                key.raw_handle(),
                names.len() as u32,
                buf.as_mut_ptr(),
                &mut n,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        match code {
            0 => names.push(String::from_utf16(&buf[..n as usize]).map_err(|_| invalid())?),
            ERROR_MORE_DATA if buf.len() < 16384 => buf.resize(16384, 0),
            ERROR_NO_MORE_ITEMS => return Ok(names),
            _ => return Err(io::Error::from_raw_os_error(code as i32)),
        }
    }
}
impl Info {
    fn read(key: &RegKey) -> io::Result<Self> {
        let children = key.enum_keys().collect::<io::Result<Vec<_>>>()?;
        let values = value_names(key)?;
        let programs = values
            .iter()
            .filter(|s| program_field(s))
            .map(|s| {
                text_value(key, s)
                    .map(|v| PathBuf::from(clean(&v)))
                    .ok_or_else(invalid)
            })
            .collect::<io::Result<_>>()?;
        Ok(Self {
            children,
            values,
            programs,
        })
    }
    fn registration(&self, k: &RegKey, depth: usize) -> bool {
        depth > DEPTH
            || self
                .values
                .iter()
                .any(|v| restricted_field(v) || installer_field(v))
            || self.children.iter().any(|name| {
                let key = alphanumeric(name);
                reserved(&key)
                    || matches!(key.as_str(), "setup" | "components")
                    || k.open_subkey(name)
                        .and_then(|sub| Ok(Info::read(&sub)?.registration(&sub, depth + 1)))
                        .unwrap_or(true)
            })
    }
}

pub fn scan(ctx: &Context<'_>, items: &mut Vec<Item>) {
    for (place, prefix, base) in [
        (Place::UserRegistry, USER, "Software"),
        (Place::MachineRegistry, MACHINE, "SOFTWARE"),
        (Place::MachineRegistry, MACHINE, r"SOFTWARE\WOW6432Node"),
    ] {
        if ctx.stopped() || (ctx.app.package_family().is_some() && place == Place::MachineRegistry)
        {
            return;
        }
        let h = hive(place);
        scan_view(ctx, items, &h, place, prefix, base);
    }
}
pub(crate) fn scan_view(
    ctx: &Context<'_>,
    items: &mut Vec<Item>,
    h: &RegKey,
    place: Place,
    prefix: &str,
    base: &str,
) {
    let Ok(root) = h.open_subkey(base) else {
        return;
    };
    let search_links = ctx.mode == Mode::Deep
        && (!ctx.app.exe.as_os_str().is_empty() || !ctx.app.install.as_os_str().is_empty());
    let mut candidates = BTreeMap::new();
    for name in root.enum_keys().flatten() {
        if ctx.stopped() {
            return;
        }
        if blocked(&name) {
            continue;
        }
        let path = format!(r"{base}\{name}");
        let vendor = ctx.names.vendor(&name);
        let reason = ctx.names.matches(&name, false);
        let exact = reason == Some(Reason::Exact) && !(vendor && ctx.shared);
        if (!vendor || exact)
            && let Some(r) = reason
        {
            candidates.insert(path.clone(), r);
        }
        let add_link = |map: &mut BTreeMap<String, Reason>, p: &str| {
            if search_links
                && !map.contains_key(p)
                && let Ok(k) = h.open_subkey(p)
                && let Ok(info) = Info::read(&k)
                && linked(ctx.app, &info.programs)
            {
                map.insert(p.to_string(), Reason::Install);
            }
        };
        if !vendor || !ctx.shared {
            add_link(&mut candidates, &path)
        }
        // A manual lookup has no publisher metadata. Search one level below
        // the publisher branch so leftovers such as Software\Vendor\Product
        // remain discoverable after the uninstall entry is gone.
        if !vendor && !ctx.app.manual() {
            continue;
        }
        let Ok(k) = root.open_subkey(&name) else {
            continue;
        };
        for child in k.enum_keys().flatten() {
            let sub = format!(r"{path}\{child}");
            if !exact
                && let Some(r) = (vendor && ctx.vendor_product(&child))
                    .then_some(Reason::ByVendor)
                    .or_else(|| ctx.names.matches(&child, false))
            {
                candidates.insert(
                    sub.clone(),
                    if r == Reason::Exact && !ctx.app.manual() {
                        Reason::ByVendor
                    } else {
                        r
                    },
                );
            }
            add_link(&mut candidates, &sub);
        }
    }
    for (sub, reason) in &candidates {
        if ctx.stopped() {
            return;
        }
        let path = PathBuf::from(format!(r"{prefix}\{sub}"));
        if parts(&path, place, None).is_err()
            || ctx.other.contains(&compact(leaf(&path)))
            || candidates
                .keys()
                .any(|p| p != sub && within(Path::new(p), Path::new(sub)))
        {
            continue;
        }
        let Ok(k) = h.open_subkey(sub) else { continue };
        let Ok(info) = Info::read(&k) else { continue };
        let ownership = if info.programs.is_empty()
            || (ctx.app.manual()
                && reason.exact()
                && info
                    .programs
                    .iter()
                    .all(|p| matches!(p.try_exists(), Ok(false))))
        {
            *reason
        } else {
            if !linked(ctx.app, &info.programs)
                || ctx
                    .apps
                    .iter()
                    .any(|a| a.id != ctx.app.id && linked(a, &info.programs))
            {
                continue;
            }
            if info.programs.iter().any(|p| same(p, &ctx.app.exe)) {
                Reason::Executable
            } else {
                Reason::Install
            }
        };
        if !ownership.exact() {
            continue;
        }
        if ctx.mode == Mode::Deep && matches!(ownership, Reason::Executable | Reason::Install) {
            for field_name in info
                .values
                .iter()
                .filter(|v| storage_field(&alphanumeric(v)))
            {
                if let Some(value) = text_value(&k, field_name) {
                    let path = PathBuf::from(clean(&value));
                    if clean_local(&path) {
                        ctx.configured.borrow_mut().push(path);
                    }
                }
            }
        }
        let item = Item {
            path,
            place,
            reason: ownership,
            value: None,
            profile: None,
            review: false,
            auto: false,
            size: None,
        };
        if info.registration(&k, 0) {
            if ctx.app.manual() && ownership.strength() >= 3 {
                items.push(item)
            } else if ctx.mode == Mode::Deep
                && place == Place::UserRegistry
                && ownership.strength() >= 3
            {
                // User preferences can sit beside installer and shell keys.
                if ownership == Reason::Exact && ctx.app.package_family().is_none() {
                    for name in &info.children {
                        let path = item.path.join(name);
                        if matches!(
                            alphanumeric(name).as_str(),
                            "general" | "preferences" | "options"
                        ) && parts(&path, place, None).is_ok()
                            && let Ok(sub) = k.open_subkey(name)
                            && let Ok(data) = Info::read(&sub)
                            && !data.values.is_empty()
                            && !data.registration(&sub, 0)
                        {
                            items.push(Item {
                                path,
                                ..item.clone()
                            });
                        }
                    }
                }
                for v in info.values.into_iter().filter(|v| {
                    preference(v)
                        && !installer_field(v)
                        && !v.eq_ignore_ascii_case("Version")
                        && !v.eq_ignore_ascii_case("DisplayVersion")
                }) {
                    items.push(Item {
                        value: Some(v),
                        ..item.clone()
                    })
                }
            }
        } else {
            items.push(item)
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
struct Field {
    name: String,
    kind: i32,
    data: Value,
}
#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
struct Branch {
    name: String,
    fields: Vec<Field>,
    children: Vec<Branch>,
}
#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Snapshot {
    path: PathBuf,
    value_name: Option<String>,
    root: Branch,
}
fn utf16(raw: &[u8]) -> io::Result<String> {
    if !raw.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let data = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| u16::from_le_bytes(*v))
        .collect::<Vec<_>>();
    String::from_utf16(&data).map_err(|_| invalid())
}
fn encode(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}
impl Field {
    fn read(k: &RegKey, name: String) -> io::Result<Self> {
        if restricted_field(&name) {
            return Err(invalid());
        }
        let v = k.get_raw_value(&name)?;
        let b = &*v.bytes;
        let data = match v.vtype {
            REG_SZ | REG_EXPAND_SZ => json!(utf16(b)?.trim_end_matches('\0')),
            REG_MULTI_SZ => json!(
                utf16(b)?
                    .split('\0')
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            ),
            REG_BINARY => json!(STANDARD.encode(b)),
            REG_DWORD => json!(i32::from_le_bytes(b.try_into().map_err(|_| invalid())?)),
            REG_QWORD => json!(i64::from_le_bytes(b.try_into().map_err(|_| invalid())?)),
            _ => return Err(invalid()),
        };
        let field = Self {
            name,
            kind: v.vtype as i32,
            data,
        };
        if &*field.raw()?.bytes != b {
            return Err(invalid());
        }
        Ok(field)
    }
    fn raw(&self) -> io::Result<RegValue<'static>> {
        let (vtype, bytes) = match self.kind {
            1 | 2 => (
                if self.kind == 1 {
                    REG_SZ
                } else {
                    REG_EXPAND_SZ
                },
                encode(self.data.as_str().ok_or_else(invalid)?),
            ),
            3 => (
                REG_BINARY,
                STANDARD
                    .decode(self.data.as_str().ok_or_else(invalid)?)
                    .map_err(|_| invalid())?,
            ),
            4 => (
                REG_DWORD,
                (i32::try_from(self.data.as_i64().ok_or_else(invalid)?).map_err(|_| invalid())?)
                    .to_le_bytes()
                    .to_vec(),
            ),
            7 => {
                let mut bytes = Vec::new();
                for v in self.data.as_array().ok_or_else(invalid)? {
                    bytes.extend(encode(v.as_str().ok_or_else(invalid)?))
                }
                bytes.extend([0, 0]);
                (REG_MULTI_SZ, bytes)
            }
            11 => (
                REG_QWORD,
                self.data
                    .as_i64()
                    .ok_or_else(invalid)?
                    .to_le_bytes()
                    .to_vec(),
            ),
            _ => return Err(invalid()),
        };
        Ok(RegValue {
            vtype,
            bytes: Cow::Owned(bytes),
        })
    }
}
impl Branch {
    fn read(k: &RegKey, name: String, value: Option<&str>, depth: usize) -> io::Result<Self> {
        if depth > DEPTH || reserved(&alphanumeric(&name)) {
            return Err(invalid());
        }
        let (mut keys, mut fields) = if let Some(v) = value {
            (vec![], vec![v.to_string()])
        } else {
            let i = Info::read(k)?;
            (i.children, i.values)
        };
        keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        fields.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        Ok(Self {
            name,
            fields: fields
                .into_iter()
                .map(|n| Field::read(k, n))
                .collect::<io::Result<_>>()?,
            children: keys
                .into_iter()
                .map(|n| Self::read(&k.open_subkey(&n)?, n, None, depth + 1))
                .collect::<io::Result<_>>()?,
        })
    }
    fn validate(&self, depth: usize) -> io::Result<()> {
        if depth > DEPTH
            || (depth == 0) != self.name.is_empty()
            || self.name.contains(['\\', '/', '\0'])
            || reserved(&alphanumeric(&self.name))
            || matches!(self.name.as_str(), "." | "..")
        {
            return Err(invalid());
        }
        let mut seen = HashSet::new();
        for f in &self.fields {
            if !seen.insert(f.name.to_uppercase())
                || f.name.contains('\0')
                || restricted_field(&f.name)
            {
                return Err(invalid());
            }
            f.raw()?;
        }
        seen.clear();
        for sub in &self.children {
            if !seen.insert(sub.name.to_uppercase()) {
                return Err(invalid());
            }
            sub.validate(depth + 1)?
        }
        Ok(())
    }
    fn write(&self, k: &RegKey) -> io::Result<()> {
        for f in &self.fields {
            k.set_raw_value(&f.name, &f.raw()?)?
        }
        for sub in &self.children {
            sub.write(&k.create_subkey(&sub.name)?.0)?
        }
        Ok(())
    }
}
fn check_owner(key: &RegKey, item: &Item, app: &App) -> io::Result<()> {
    let hints = Info::read(key)?.programs;
    if (matches!(item.reason, Reason::Install | Reason::Executable) || !hints.is_empty())
        && !linked(app, &hints)
    {
        return Err(invalid());
    }
    Ok(())
}
pub fn capture(h: &RegKey, item: &Item, app: Option<&App>) -> io::Result<Snapshot> {
    let key = h.open_subkey(parts(&item.path, item.place, item.value.as_deref())?)?;
    if item.value.is_some()
        && let Some(app) = app
    {
        check_owner(&key, item, app)?;
    }
    let root = Branch::read(&key, String::new(), item.value.as_deref(), 0)?;
    root.validate(0)?;
    Ok(Snapshot {
        path: item.path.clone(),
        value_name: item.value.clone(),
        root,
    })
}
pub fn remove(h: &RegKey, item: &Item, app: &App, saved: &Snapshot) -> io::Result<()> {
    let sub = parts(&item.path, item.place, item.value.as_deref())?;
    if &capture(h, item, Some(app))? != saved {
        return Err(invalid());
    }
    if let Some(name) = &item.value {
        h.open_subkey_with_flags(sub, KEY_SET_VALUE)?
            .delete_value(name)
    } else {
        h.delete_subkey_all(sub)
    }
}
pub fn restore(h: &RegKey, item: &Item, copy: &Snapshot, app: &App) -> io::Result<()> {
    let sub = parts(&item.path, item.place, item.value.as_deref())?;
    if copy.path != item.path || copy.value_name != item.value {
        return Err(invalid());
    }
    copy.root.validate(0)?;
    if let Some(name) = &item.value {
        if !copy.root.children.is_empty()
            || copy.root.fields.len() != 1
            || copy.root.fields[0].name != *name
        {
            return Err(invalid());
        }
        let (key, _) = h.create_subkey(sub)?;
        check_owner(&key, item, app)?;
        return copy.root.write(&key);
    }
    let previous = match capture(h, item, None) {
        Ok(v) => Some(v),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if previous.is_some() {
        h.delete_subkey_all(sub)?
    }
    if let Err(e) = h.create_subkey(sub).and_then(|(k, _)| copy.root.write(&k)) {
        let _ = h.delete_subkey_all(sub);
        if let Some(old) = previous {
            old.root.write(&h.create_subkey(sub)?.0)?
        }
        return Err(e);
    }
    Ok(())
}
