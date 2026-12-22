#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrapper {
    Any,
    Window,
}

impl Wrapper {
    #[must_use]
    pub fn for_url(url_path: &str) -> Option<(Self, String)> {
        if let Some(base) = url_path.strip_suffix(".any.html") {
            return Some((
                Self::Any,
                base.trim_start_matches('/').to_owned() + ".any.js",
            ));
        }
        let base = url_path.strip_suffix(".window.html")?;
        Some((
            Self::Window,
            format!("{}.window.js", base.trim_start_matches('/')),
        ))
    }

    #[must_use]
    pub fn render(self, js_bytes: &[u8], js_url: &str) -> String {
        let metadata = metadata(js_bytes);
        let mut meta = String::new();
        let mut scripts = String::new();
        for (key, value) in &metadata {
            match key.as_str() {
                "timeout" if value == "long" => {
                    meta.push_str("<meta name=\"timeout\" content=\"long\">\n");
                }
                "title" => {
                    let escaped = value.replace('&', "&amp;").replace('<', "&lt;");
                    meta.push_str("<title>");
                    meta.push_str(&escaped);
                    meta.push_str("</title>\n");
                }
                "script" => {
                    let escaped = value.replace('&', "&amp;").replace('"', "&quot;");
                    scripts.push_str("<script src=\"");
                    scripts.push_str(&escaped);
                    scripts.push_str("\"></script>\n");
                }
                _ => {}
            }
        }
        let header = format!("<!doctype html>\n<meta charset=utf-8>\n{meta}");
        let harness = "<script src=\"/resources/testharness.js\"></script>\n\
                       <script src=\"/resources/testharnessreport.js\"></script>\n";
        match self {
            Self::Any => format!(
                "{header}\
                 <script>\n\
                 self.GLOBAL = {{\n\
                 \x20 isWindow: function() {{ return true; }},\n\
                 \x20 isWorker: function() {{ return false; }},\n\
                 \x20 isShadowRealm: function() {{ return false; }},\n\
                 }};\n\
                 </script>\n\
                 {harness}{scripts}<div id=log></div>\n\
                 <script src=\"{js_url}\"></script>\n"
            ),
            Self::Window => {
                format!(
                    "{header}{harness}{scripts}<div id=log></div>\n<script src=\"{js_url}\"></script>\n"
                )
            }
        }
    }
}

fn metadata(bytes: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some(rest) = line.strip_prefix("//") else {
            break;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix("META:") else {
            break;
        };
        let rest = rest.trim_start();
        let Some((key, value)) = rest.split_once('=') else {
            break;
        };
        out.push((key.to_owned(), value.to_owned()));
    }
    out
}
