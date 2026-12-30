//! The few things we need from manifest.xml.
use crate::{fail, Error, Res};

#[derive(Debug, Default, PartialEq)]
pub struct Manifest {
    pub package: String,
    pub version: String,
    pub title: String,
    pub api: Option<u32>,
    pub privileges: Vec<String>,
    /// Name and program of each component.
    pub components: Vec<(String, String)>,
}

/// "Desk Timer 0.2.0". Many apps from the store have no version.
pub fn full_name(title: &str, version: &str) -> String {
    format!("{title} {version}").trim().into()
}

type Attributes = Vec<(String, String)>;

fn plain(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Opening tags with their attributes, without name prefixes (`ml:`).
fn tags(mut text: &str) -> Res<Vec<(String, Attributes)>> {
    let bare = |n: &str| n.rsplit(':').next().unwrap_or("").to_string();
    let mut all = vec![];
    while let Some(i) = text.find('<') {
        text = &text[i + 1..];
        if let Some(rest) = text.strip_prefix("!--") {
            text = &rest[rest.find("-->").ok_or(Error("the manifest is cut off".into()))? + 3..];
            continue;
        }
        if text.starts_with(['?', '/']) {
            continue;
        }
        if text.starts_with('!') {
            return fail("the manifest has declarations, which this tool does not read");
        }
        let n = text.find(|c: char| c.is_whitespace() || c == '>' || c == '/').ok_or(Error("the manifest is cut off".into()))?;
        let (name, mut list) = (bare(&text[..n]), vec![]);
        text = text[n..].trim_start();
        while !text.starts_with(['>', '/']) {
            let (key, rest) = text.split_once('=').ok_or(Error("the manifest is broken".into()))?;
            let rest = rest.trim_start();
            let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\'')).ok_or(Error("the manifest is broken".into()))?;
            let (value, rest) = rest[1..].split_once(quote).ok_or(Error("the manifest is broken".into()))?;
            list.push((bare(key.trim()), plain(value)));
            text = rest.trim_start();
        }
        all.push((name, list));
    }
    Ok(all)
}

pub fn parse(data: &[u8]) -> Res<Manifest> {
    let text = std::str::from_utf8(data).map_err(|_| Error("the manifest is not UTF-8".into()))?;
    let mut m = Manifest::default();
    for (name, list) in tags(text)? {
        let get = |key: &str| list.iter().find(|a| a.0 == key).map(|a| a.1.clone()).unwrap_or_default();
        match &name[..] {
            "manifest" => (m.package, m.version) = (get("package"), get("version_name")),
            "application" => (m.title, m.api) = (get("visible_name"), get("min_api_level").parse().ok()),
            "uses-privilege" => m.privileges.push(get("name")),
            "component" => m.components.push((get("name"), get("binary_name"))),
            _ => {}
        }
    }
    if m.package.is_empty() { fail("the manifest names no package") } else { Ok(m) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_manifest() {
        let m = parse(b"<?xml version='1.0'?>\n<!-- <component/> --><manifest xmlns:ml=\"magicleap\" ml:package=\"a.b\" ml:version_name = '1.2'>
            <application ml:visible_name=\"You &amp; me\" ml:min_api_level=\"2\"><component ml:name=\".u\" ml:binary_name=\"bin/index.js\"><mode/></component>
            <uses-privilege ml:name=\"MagicScript\" /></application></manifest>").unwrap();
        assert_eq!(m, Manifest { package: "a.b".into(), version: "1.2".into(), title: "You & me".into(), api: Some(2), privileges: vec!["MagicScript".into()], components: vec![(".u".into(), "bin/index.js".into())] });
    }

    #[test]
    fn broken_ones_are_errors() {
        for bad in ["", "<manifest", "<manifest a", "<manifest a=", "<manifest a=\"x", "<!DOCTYPE x><manifest/>", "<!-- x", "<manifest/>"] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }
}
