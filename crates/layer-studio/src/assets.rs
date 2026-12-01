//! UI assets compiled into the binary. No filesystem reads at runtime.

/// One embedded file.
#[derive(Debug, Clone, Copy)]
pub struct Asset {
    pub path: &'static str,
    pub mime: &'static str,
    pub bytes: &'static [u8],
}

pub const INDEX: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/index.html"));
pub const STYLE: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/style.css"));
pub const APP: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/app.js"));
pub const VIEWER: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/viewer.js"));
pub const FAVICON: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/favicon.svg"));

pub const ASSETS: &[Asset] = &[
    Asset {
        path: "/",
        mime: "text/html; charset=utf-8",
        bytes: INDEX,
    },
    Asset {
        path: "/index.html",
        mime: "text/html; charset=utf-8",
        bytes: INDEX,
    },
    Asset {
        path: "/style.css",
        mime: "text/css; charset=utf-8",
        bytes: STYLE,
    },
    Asset {
        path: "/app.js",
        mime: "text/javascript; charset=utf-8",
        bytes: APP,
    },
    Asset {
        path: "/viewer.js",
        mime: "text/javascript; charset=utf-8",
        bytes: VIEWER,
    },
    Asset {
        path: "/favicon.svg",
        mime: "image/svg+xml",
        bytes: FAVICON,
    },
];

pub fn get(path: &str) -> Option<Asset> {
    ASSETS.iter().copied().find(|a| a.path == path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assets_are_embedded_and_nonempty() {
        for a in ASSETS {
            assert!(!a.bytes.is_empty(), "{} is empty", a.path);
            assert!(a.mime.contains('/'));
        }
        assert!(get("/").is_some());
        assert!(get("/app.js").is_some());
        assert!(get("/nope").is_none());
    }

    #[test]
    fn html_references_only_local_assets() {
        let html = std::str::from_utf8(INDEX).unwrap();
        assert!(html.contains("src=\"/app.js\""));
        assert!(html.contains("href=\"/style.css\""));
        assert!(!html.contains("https://"));
        assert!(!html.contains("http://"));
        assert!(!html.contains("cdn."));
    }

    #[test]
    fn assets_have_no_external_fetches() {
        for (name, bytes) in [
            ("app.js", APP),
            ("viewer.js", VIEWER),
            ("style.css", STYLE),
        ] {
            let text = std::str::from_utf8(bytes).unwrap();
            assert!(!text.contains("https://"), "{name} has an external URL");
            assert!(!text.contains("import("), "{name} has a dynamic import");
        }
    }
}
