//! The messages, as the Firefox extension sends them.

use saganak_domain::request::{RequestOptions, StreamChoice, Subtitle};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Message {
    /// Bring the window to front.
    Show,
    Ping,
    Add(AddMessage),
    /// The person passed a bot check in the browser; its cookies and identity go back with the check's token.
    Verified {
        token: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        cookies: Option<String>,
        #[serde(default, rename = "userAgent")]
        user_agent: Option<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddMessage {
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub url: String,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub cookies: Option<String>,
    #[serde(default)]
    pub stream: Option<ItemStream>,
}

/// The extension's choice for a stream: the quality (a variant address), audio track names (none: all) and subtitles.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemStream {
    #[serde(default)]
    pub video: Option<String>,
    #[serde(default, deserialize_with = "number_or_text")]
    pub bandwidth: u64,
    #[serde(default)]
    pub audio: Option<Vec<String>>,
    #[serde(default)]
    pub subtitles: Vec<ItemSubtitle>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemSubtitle {
    pub url: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub selected: bool,
}

fn number_or_text<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Number(u64),
        Float(f64),
        Text(String),
        Nothing(()),
    }
    Ok(match Either::deserialize(d)? {
        Either::Number(n) => n,
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Either::Float(f) => f.max(0.0) as u64,
        Either::Text(t) => t.trim().parse().unwrap_or(0),
        Either::Nothing(()) => 0,
    })
}

/// The answer the app gives on the pipe, and the host gives the extension.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Reply {
    pub fn ok() -> Self {
        Self {
            ok: true,
            ..Self::default()
        }
    }

    pub fn error(reason: &str) -> Self {
        Self {
            ok: false,
            error: Some(reason.to_owned()),
            ..Self::default()
        }
    }
}

/// What the add window opens with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddRequest {
    pub text: String,
    pub options: RequestOptions,
    pub file_name: Option<String>,
    pub source: Option<String>,
    pub stream: Option<StreamChoice>,
    /// Subtitles on the page that can still be chosen.
    pub subtitle_options: Vec<Subtitle>,
}

fn host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_owned)
}

fn nonblank(s: Option<&String>) -> Option<String> {
    s.map(|s| s.trim()).filter(|s| !s.is_empty()).map(str::to_owned)
}

impl ItemSubtitle {
    fn subtitle(&self) -> Subtitle {
        Subtitle {
            url: self.url.clone(),
            label: nonblank(self.label.as_ref()),
            language: nonblank(self.language.as_ref()),
            is_default: false,
        }
    }
}

impl AddMessage {
    /// The add window's request; `None` without any address. Cookies go along only when every item is from the same
    /// server, so one server's cookies never reach another.
    pub fn request(&self) -> Option<AddRequest> {
        let items: Vec<&Item> = self.items.iter().filter(|i| !i.url.trim().is_empty()).collect();
        if items.is_empty() {
            return None;
        }
        let hosts: std::collections::BTreeSet<Option<String>> = items.iter().map(|i| host(&i.url)).collect();
        let referers: std::collections::BTreeSet<&str> = items
            .iter()
            .filter_map(|i| i.referer.as_deref())
            .filter(|r| !r.is_empty())
            .collect();
        let single = (items.len() == 1).then(|| items[0]);
        let stream = single.and_then(|i| i.stream.as_ref());
        Some(AddRequest {
            text: items.iter().map(|i| i.url.trim()).collect::<Vec<_>>().join("\n"),
            options: RequestOptions {
                user_agent: nonblank(self.user_agent.as_ref()),
                referer: (referers.len() == 1)
                    .then(|| referers.iter().next().map(|r| (*r).to_owned()))
                    .flatten(),
                cookies: if hosts.len() == 1 {
                    nonblank(items[0].cookies.as_ref())
                } else {
                    None
                },
                ..RequestOptions::default()
            },
            file_name: single.and_then(|i| nonblank(i.file_name.as_ref())),
            source: nonblank(self.title.as_ref()),
            stream: stream.map(|s| StreamChoice {
                video: nonblank(s.video.as_ref()),
                video_bandwidth: s.bandwidth,
                audio: s.audio.clone(),
                subtitles: s
                    .subtitles
                    .iter()
                    .filter(|t| t.selected)
                    .map(ItemSubtitle::subtitle)
                    .collect(),
            }),
            subtitle_options: stream
                .map_or_else(Vec::new, |s| s.subtitles.iter().map(ItemSubtitle::subtitle).collect()),
        })
    }

    /// Links given on the command line.
    pub fn of_urls(urls: impl IntoIterator<Item = String>) -> Self {
        Self {
            items: urls.into_iter().map(|url| Item { url, ..Item::default() }).collect(),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_extensions_add_message() {
        let json = r#"{"type":"add","items":[{"url":"https://cdn.example.com/master.m3u8","fileName":"Bölüm 1",
            "referer":"https://site.example/watch","cookies":"a=1; b=2",
            "stream":{"video":"https://cdn.example.com/720.m3u8","bandwidth":2400000,"audio":["Türkçe"],
            "subtitles":[{"url":"https://cdn.example.com/tr.vtt","label":"Türkçe","language":"tr","selected":true},
                         {"url":"https://cdn.example.com/en.vtt","label":null,"language":"en","selected":false}]}}],
            "userAgent":"Mozilla/5.0 Firefox/150.0","title":"Dizi"}"#;
        let Ok(Message::Add(add)) = serde_json::from_str::<Message>(json) else {
            panic!("not an add message")
        };
        let r = add.request().unwrap_or_default();
        assert_eq!(r.text, "https://cdn.example.com/master.m3u8");
        assert_eq!(r.file_name.as_deref(), Some("Bölüm 1"));
        assert_eq!(r.source.as_deref(), Some("Dizi"));
        assert_eq!(r.options.cookies.as_deref(), Some("a=1; b=2"));
        assert_eq!(r.options.referer.as_deref(), Some("https://site.example/watch"));
        assert_eq!(r.options.user_agent.as_deref(), Some("Mozilla/5.0 Firefox/150.0"));
        let s = r.stream.unwrap_or_default();
        assert_eq!(
            (s.video_bandwidth, s.audio),
            (2_400_000, Some(vec!["Türkçe".to_owned()]))
        );
        assert_eq!(s.subtitles.len(), 1);
        assert_eq!(r.subtitle_options.len(), 2);
    }

    #[test]
    fn cookies_stay_with_their_own_server() {
        let add = AddMessage {
            items: vec![
                Item {
                    url: "https://a.example/1".into(),
                    cookies: Some("x=1".into()),
                    ..Item::default()
                },
                Item {
                    url: "https://b.example/2".into(),
                    cookies: Some("y=2".into()),
                    ..Item::default()
                },
            ],
            ..AddMessage::default()
        };
        let r = add.request().unwrap_or_default();
        assert_eq!(r.options.cookies, None);
        assert_eq!(r.file_name, None);
        assert!(AddMessage::default().request().is_none());
    }

    #[test]
    fn reads_the_verified_message_and_odd_numbers() {
        let json = r#"{"type":"verified","token":"t1","url":"https://x.example/f","cookies":"cf=1","userAgent":"UA"}"#;
        let m: Message = serde_json::from_str(json).unwrap_or(Message::Ping);
        assert_eq!(
            m,
            Message::Verified {
                token: "t1".into(),
                url: Some("https://x.example/f".into()),
                cookies: Some("cf=1".into()),
                user_agent: Some("UA".into()),
            }
        );
        let s: ItemStream = serde_json::from_str(r#"{"bandwidth":"1200"}"#).unwrap_or_default();
        assert_eq!(s.bandwidth, 1200);
        let s: ItemStream = serde_json::from_str(r#"{"bandwidth":null}"#).unwrap_or_default();
        assert_eq!(s.bandwidth, 0);
        assert_eq!(
            serde_json::to_string(&Reply::ok()).unwrap_or_default(),
            r#"{"ok":true}"#
        );
    }
}
