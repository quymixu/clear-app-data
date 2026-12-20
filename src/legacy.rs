//! Import the limited, path-bound UTF-16 `.reg` backup format.
use crate::{files::invalid, registry::Snapshot, scan::Item};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::io;

fn wide(bytes: &[u8]) -> io::Result<String> {
    if !bytes.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let u: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| u16::from_le_bytes(*v))
        .collect();
    String::from_utf16(&u).map_err(|_| invalid())
}
fn quoted(s: &str) -> io::Result<(String, &str)> {
    let s = s.strip_prefix('"').ok_or_else(invalid)?;
    let mut escape = false;
    let mut result = String::new();
    for (i, c) in s.char_indices() {
        if escape {
            if !matches!(c, '\\' | '"') {
                return Err(invalid());
            }
            result.push(c);
            escape = false
        } else if c == '\\' {
            escape = true
        } else if c == '"' {
            return Ok((result, &s[i + 1..]));
        } else {
            result.push(c)
        }
    }
    Err(invalid())
}
fn value(s: &str) -> io::Result<(u8, Value)> {
    if s.starts_with('"') {
        let (text, tail) = quoted(s)?;
        if !tail.is_empty() {
            return Err(invalid());
        }
        return Ok((1, json!(text)));
    }
    let (ty, raw) = s.split_once(':').ok_or_else(invalid)?;
    let hex = |s: &str| u8::from_str_radix(s, 16).map_err(|_| invalid());
    if ty == "dword" {
        return Ok((
            4,
            json!(u32::from_str_radix(raw, 16).map_err(|_| invalid())? as i32),
        ));
    }
    let bytes = if raw.is_empty() {
        Vec::new()
    } else {
        raw.split(',').map(hex).collect::<io::Result<Vec<_>>>()?
    };
    match ty {
        "hex" => Ok((3, json!(STANDARD.encode(bytes)))),
        "hex(1)" | "hex(2)" => Ok((
            if ty == "hex(1)" { 1 } else { 2 },
            json!(wide(&bytes)?.trim_end_matches('\0')),
        )),
        "hex(4)" => Ok((
            4,
            json!(i32::from_le_bytes(bytes.try_into().map_err(|_| invalid())?)),
        )),
        "hex(7)" => Ok((
            7,
            json!(
                wide(&bytes)?
                    .split('\0')
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            ),
        )),
        "hex(b)" => Ok((
            11,
            json!(i64::from_le_bytes(bytes.try_into().map_err(|_| invalid())?)),
        )),
        _ => Err(invalid()),
    }
}
fn node(name: &str) -> Value {
    json!({"Name":name,"Fields":[],"Children":[]})
}
pub fn parse(item: &Item, raw: &[u8]) -> io::Result<Snapshot> {
    let text = wide(raw.strip_prefix(&[0xff, 0xfe]).ok_or_else(invalid)?)?;
    if text.contains('\0') {
        return Err(invalid());
    }
    let mut lines = text.lines();
    if lines.next() != Some("Windows Registry Editor Version 5.00") {
        return Err(invalid());
    }
    let expected = item
        .path
        .to_str()
        .ok_or_else(invalid)?
        .replacen("HKCU\\", "HKEY_CURRENT_USER\\", 1)
        .replacen("HKLM\\", "HKEY_LOCAL_MACHINE\\", 1);
    let mut root = node("");
    let mut at: Vec<usize> = vec![];
    let mut seen = false;
    while let Some(s) = lines.next() {
        if s.is_empty() {
            continue;
        }
        if let Some(key) = s.strip_prefix('[').and_then(|a| a.strip_suffix(']')) {
            at.clear();
            if key.eq_ignore_ascii_case(&expected) {
                seen = true;
                continue;
            }
            let Some(tail) = key.get(expected.len()..).and_then(|p| p.strip_prefix('\\')) else {
                return Err(invalid());
            };
            if !seen || !key[..expected.len()].eq_ignore_ascii_case(&expected) {
                return Err(invalid());
            }
            let mut current = &mut root;
            for name in tail.split('\\') {
                if name.is_empty() || at.len() >= 24 {
                    return Err(invalid());
                }
                let children = current["Children"].as_array_mut().ok_or_else(invalid)?;
                let idx = children
                    .iter()
                    .position(|c| c["Name"] == name)
                    .unwrap_or_else(|| {
                        children.push(node(name));
                        children.len() - 1
                    });
                at.push(idx);
                current = &mut children[idx];
            }
            continue;
        }
        if !seen {
            return Err(invalid());
        }
        let (name, tail) = if let Some(v) = s.strip_prefix('@') {
            (String::new(), v)
        } else {
            quoted(s)?
        };
        let mut data = tail.strip_prefix('=').ok_or_else(invalid)?.to_owned();
        while data.ends_with('\\') {
            data.pop();
            data.push_str(
                lines
                    .next()
                    .and_then(|l| l.strip_prefix("  "))
                    .ok_or_else(invalid)?,
            );
        }
        let (kind, data) = value(&data)?;
        let mut current = &mut root;
        for &i in &at {
            current = &mut current["Children"][i]
        }
        current["Fields"]
            .as_array_mut()
            .ok_or_else(invalid)?
            .push(json!({"Name":name,"Kind":kind,"Data":data}));
    }
    if !seen {
        return Err(invalid());
    }
    serde_json::from_value(json!({"Path":item.path,"ValueName":null,"Root":root}))
        .map_err(|_| invalid())
}
