use rokan_collect::sites::domain_key;
use rokan_collect::stats::StatsKey;

pub(super) fn spider(ua: &str) -> Option<&'static str> {
    [
        "Googlebot",
        "bingbot",
        "Baiduspider",
        "YandexBot",
        "Sogou",
        "360Spider",
        "Bytespider",
        "PetalBot",
        "Applebot",
        "DuckDuckBot",
        "GPTBot",
        "ClaudeBot",
        "AhrefsBot",
        "SemrushBot",
        "MJ12bot",
        "GoogleOther",
        "AdsBot",
        "Amazonbot",
        "CCBot",
        "DotBot",
        "facebookexternalhit",
        "Twitterbot",
        "Slackbot",
        "Discordbot",
        "OAI-SearchBot",
        "ChatGPT-User",
        "Claude-SearchBot",
        "PerplexityBot",
        "crawler",
        "spider",
        "bot/",
    ]
    .into_iter()
    .find(|name| ua.contains(&name.to_ascii_lowercase()))
}
pub(super) fn client(ua: &str) -> String {
    let browser = if ua.contains("edg/") || ua.contains("edga/") || ua.contains("edgios/") {
        "Edge"
    } else if ua.contains("opr/") {
        "Opera"
    } else if ua.contains("firefox/") || ua.contains("fxios/") {
        "Firefox"
    } else if ua.contains("chrome/") || ua.contains("crios/") {
        "Chrome"
    } else if ua.contains("safari/") {
        "Safari"
    } else if ua.contains("curl/") {
        "curl"
    } else {
        "Other"
    };
    let os = if ua.contains("android") {
        "Android"
    } else if ua.contains("iphone") || ua.contains("ipad") || ua.contains("ipod") {
        "iOS"
    } else if ua.contains("windows") {
        "Windows"
    } else if ua.contains("mac os") {
        "macOS"
    } else if ua.contains("linux") {
        "Linux"
    } else {
        "Other"
    };
    format!("{browser} / {os}")
}
pub(super) fn page(path: &str, ct: &str) -> bool {
    if !ct.is_empty() && ct != "-" {
        return ct.to_ascii_lowercase().contains("text/html");
    }
    let Some((_, ext)) = path.rsplit('/').next().unwrap().rsplit_once('.') else {
        return true;
    };
    !matches!(
        ext.to_ascii_lowercase().as_str(),
        "css"
            | "js"
            | "mjs"
            | "map"
            | "json"
            | "xml"
            | "txt"
            | "wasm"
            | "ico"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "avif"
            | "tiff"
            | "bmp"
            | "woff"
            | "woff2"
            | "eot"
            | "ttf"
            | "otf"
            | "mp3"
            | "wav"
            | "flac"
            | "ogg"
            | "mp4"
            | "webm"
            | "mov"
            | "avi"
            | "m4a"
            | "m3u8"
            | "ts"
            | "pdf"
            | "gz"
            | "tar"
            | "xz"
            | "zip"
            | "rar"
            | "7z"
            | "bz2"
            | "dmg"
            | "exe"
            | "apk"
    )
}
pub(super) fn referrer(value: &str, domains: &[String]) -> Option<StatsKey> {
    if value.is_empty() || value == "-" {
        return Some(StatsKey::Direct);
    }
    let (_, url) = value.split_once("://")?;
    let authority = url.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = domain_key(if let Some(v) = authority.strip_prefix('[') {
        v.split_once(']')?.0
    } else {
        authority.split(':').next()?
    });
    if host.is_empty()
        || domains
            .iter()
            .any(|d| *d == host || d.strip_prefix('*').is_some_and(|tail| host.ends_with(tail)))
    {
        return None;
    }
    Some(StatsKey::Value { text: host })
}
