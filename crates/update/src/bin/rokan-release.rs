//! Keep stdout byte-exact for redirection to appcast.xml. Match package.sh's note
//! names, language tags and UTC publication date. Replace feeds only after a complete write.
//! `appcast` writes one item for each `--url`, with the `--file` and `--os` at the same place among theirs. `--os` can
//! be left out of a feed with one item, which then says nothing about systems.

use base64::{Engine, prelude::BASE64_STANDARD as BASE64};
use quick_xml::escape::{escape, partial_escape};
use rokan_update::{Version, public_key, sign_feed, sign_file};
use std::{
    env,
    error::Error,
    fmt::Write as _,
    fs,
    io::{self, Write},
    path::Path,
};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn seed(path: &str) -> Result<Zeroizing<[u8; 32]>> {
    let text = Zeroizing::new(fs::read_to_string(path)?);
    let mut bytes = Zeroizing::new([0; 32]);
    if BASE64.decode_slice(text.trim(), &mut *bytes) != Ok(32) {
        return Err("expected a base64-encoded 32-byte seed".into());
    }
    Ok(bytes)
}

fn appcast(args: &[String]) -> Result<Vec<u8>> {
    let (pairs, rest) = args.as_chunks::<2>();
    let all = |name: &str| -> Vec<&str> { pairs.iter().filter(|[flag, _]| flag == name).map(|[_, value]| value.as_str()).collect() };
    let (urls, files, systems) = (all("--url"), all("--file"), all("--os"));
    let named = systems.len() == urls.len() || (systems.is_empty() && urls.len() == 1);
    if urls.is_empty() || files.len() != urls.len() || !named || pairs.len() != 4 + 2 * urls.len() + systems.len() || !rest.is_empty() {
        return Err("unexpected appcast arguments".into());
    }
    let option = |name: &str| all(name).first().copied().ok_or_else(|| format!("missing {name}"));
    let version = option("--version")?.parse::<Version>().map_err(|_| "expected x.y.z")?;
    let dir = Path::new(option("--notes-dir")?);
    let minimum = escape(option("--minimum-system")?);
    let seed_path = option("--seed")?;
    let notes = |lang: &str| -> Result<String> {
        let path = dir.join(format!("{version}.{lang}.md"));
        let text = fs::read_to_string(&path)?;
        if text.trim().is_empty() {
            return Err(format!("empty notes: {}", path.display()).into());
        }
        Ok(partial_escape(text.trim_end_matches(['\r', '\n'])).into_owned())
    };
    let zh = notes("zh-Hans")?;
    let en = notes("en")?;
    let published = jiff::Timestamp::now().strftime("%a, %d %b %Y %H:%M:%S +0000").to_string();
    let seed = seed(seed_path)?;
    let mut items = String::new();
    for (i, (url, file)) in urls.iter().zip(files).enumerate() {
        let url = escape(*url);
        let os = systems.get(i).map(|os| format!(r#" sparkle:os="{}""#, escape(*os))).unwrap_or_default();
        let signature = sign_file(&seed, &fs::read(file)?);
        write!(
            items,
            r#"    <item>
      <title>Rokan {version}</title>
      <pubDate>{published}</pubDate>
      <sparkle:version>{version}</sparkle:version>
      <sparkle:minimumSystemVersion>{minimum}</sparkle:minimumSystemVersion>
      <description sparkle:format="markdown" xml:lang="zh-Hans">{zh}</description>
      <description sparkle:format="markdown" xml:lang="en">{en}</description>
      <enclosure url="{url}"{os} type="application/octet-stream" {signature}/>
    </item>
"#
        )?;
    }
    let xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Rokan</title>
{items}  </channel>
</rss>
"#
    );
    Ok(sign_feed(&seed, xml.as_bytes()))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, key] if cmd == "public-key" => println!("{}", public_key(&*seed(key)?)),
        [cmd, key, file] if cmd == "sign-file" => println!("{}", sign_file(&*seed(key)?, &fs::read(file)?)),
        [cmd, key, file] if cmd == "sign-feed" => {
            let signed = sign_feed(&*seed(key)?, &fs::read(file)?);
            let mut tmp = tempfile::NamedTempFile::new_in(Path::new(file).parent().ok_or("missing filename")?)?;
            tmp.write_all(&signed)?;
            tmp.persist(file)?;
        }
        [cmd, args @ ..] if cmd == "appcast" => io::stdout().lock().write_all(&appcast(args)?)?,
        _ => return Err("expected public-key <seed>, sign-file <seed> <file>, sign-feed <seed> <xml>, or appcast".into()),
    }
    Ok(())
}
