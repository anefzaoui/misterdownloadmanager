//! The finder against the lab server's pages: what is read, folded and left out, and which
//! hosts get the page's headers. No test asks anything outside this computer.

use super::*;
use mdm_labserver::{Config, LabServer};

/// A lab server and a runtime to ask it with.
struct Lab {
    rt: tokio::runtime::Runtime,
    server: LabServer,
}

impl Lab {
    fn new() -> Lab {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let server = rt.block_on(LabServer::start(Config::default())).unwrap();
        Lab { rt, server }
    }

    fn at(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.addr())
    }

    fn look(&self, page: &serde_json::Value) -> serde_json::Value {
        let page: Page = serde_json::from_value(page.clone()).unwrap();
        let found = self
            .rt
            .block_on(look(&page, mdm_engine::Options::default()));
        serde_json::to_value(&found).unwrap()
    }

    /// A page of the lab with these requests, and a player fed by a script.
    fn page(&self, asks: &[(&str, &str)]) -> serde_json::Value {
        let asks: Vec<_> = asks
            .iter()
            .map(|(kind, path)| {
                serde_json::json!({
                    "url": self.at(path), "kind": kind, "fetched": true,
                    "referer": self.at("/page?hls=1"),
                })
            })
            .collect();
        serde_json::json!({
            "page": self.at("/page?hls=1"),
            "title": "A film",
            "user_agent": "Phone/1",
            "asks": asks,
            "players": [{"streamed": true}],
        })
    }
}

/// The titles of the rows of the video at `i`.
fn titles(found: &serde_json::Value, i: usize) -> Vec<String> {
    found["videos"][i]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| plain(&r["title"]))
        .collect()
}

/// A text without the marks that set its direction.
fn plain(v: &serde_json::Value) -> String {
    v.as_str()
        .unwrap()
        .replace(['\u{2066}', '\u{2068}', '\u{2069}'], "")
}

#[test]
fn a_streams_qualities_come_with_their_sizes_and_its_own_playlists_are_folded_in() {
    let lab = Lab::new();
    // The quality's playlist asked for first, as a player that starts in the middle may.
    let found = lab.look(&lab.page(&[
        ("stream", "/hls/720p/index.m3u8"),
        ("stream", "/hls/master.m3u8"),
        ("stream", "/hls/audio/index.m3u8"),
    ]));
    assert_eq!(found["videos"].as_array().unwrap().len(), 1, "{found:#}");
    assert_eq!(titles(&found, 0), ["720p", "360p"]);
    assert_eq!(plain(&found["videos"][0]["detail"]), "0:12");
    let row = &found["videos"][0]["rows"][1];
    assert!(row["detail"].as_str().unwrap().contains("about"), "{row}");
    assert_eq!(row["take"]["height"], 360);
    assert_eq!(row["take"]["url"], lab.at("/hls/master.m3u8"));
    assert_eq!(found["videos"][0]["title"], "A film");
}

#[test]
fn playlists_with_no_type_in_their_address_are_known_by_their_text() {
    let lab = Lab::new();
    for path in ["/hls2/playlist?id=lab", "/dash2/manifest?id=lab"] {
        let found = lab.look(&lab.page(&[("maybe", "/hls2/config?id=lab"), ("maybe", path)]));
        assert_eq!(
            found["videos"].as_array().unwrap().len(),
            1,
            "{path}: {found:#}"
        );
        assert_eq!(titles(&found, 0), ["720p", "360p"], "{path}");
    }
    // Without a player that plays from a script, they aren't even asked for.
    lab.server.clear_log();
    let mut page = lab.page(&[("maybe", "/hls2/playlist?id=lab")]);
    page["players"] = serde_json::json!([]);
    assert_eq!(lab.look(&page)["videos"], serde_json::json!([]));
    assert!(lab.server.log().is_empty());
}

#[test]
fn a_protected_video_is_said_and_has_nothing_to_tap() {
    let lab = Lab::new();
    let found = lab.look(&lab.page(&[("stream", "/dash/protected.mpd")]));
    let video = &found["videos"][0];
    assert_eq!(video["protected"], true);
    assert_eq!(video["rows"], serde_json::json!([]));
    assert!(video["detail"].as_str().unwrap().contains("DRM"));
    // The player asked for a key, whatever its playlist says; or there is no playlist at all.
    for asks in [&[("stream", "/hls/master.m3u8")][..], &[]] {
        let mut page = lab.page(asks);
        page["players"][0]["keys"] = true.into();
        let found = lab.look(&page);
        assert_eq!(found["videos"].as_array().unwrap().len(), 1);
        assert_eq!(found["videos"][0]["protected"], true);
        assert_eq!(found["videos"][0]["rows"], serde_json::json!([]));
    }
}

#[test]
fn hls_keys_that_are_drm_and_one_that_is_not() {
    let at = Url::parse("https://site.test/v/a.m3u8").unwrap();
    let list =
        |key: &str| format!("#EXTM3U\n#EXT-X-KEY:{key}\n#EXTINF:9.5,\na.ts\n#EXT-X-ENDLIST\n");
    for (key, drm) in [
        ("METHOD=AES-128,URI=\"k.bin\"", false),
        ("METHOD=AES-128,URI=\"k.bin\",KEYFORMAT=\"identity\"", false),
        ("METHOD=NONE", false),
        ("METHOD=SAMPLE-AES,URI=\"skd://1\"", true),
        (
            "METHOD=SAMPLE-AES-CTR,URI=\"data:,x\",KEYFORMAT=\"urn:uuid:edef8ba9\"",
            true,
        ),
        (
            "METHOD=AES-128,URI=\"k\",KEYFORMAT=\"com.microsoft.playready\"",
            true,
        ),
    ] {
        let Some(Playlist::Video(v, _)) = read_playlist(&list(key), &at) else {
            panic!("{key}")
        };
        assert_eq!(v.protected, drm, "{key}");
        assert_eq!(v.length, Some(9.5));
    }
}

#[test]
fn a_live_stream_and_one_of_sound_alone() {
    let at = Url::parse("https://site.test/v/a.m3u8").unwrap();
    let Some(Playlist::Video(live, _)) = read_playlist("#EXTM3U\n#EXTINF:4,\na.ts\n", &at) else {
        panic!()
    };
    assert!(live.live && live.length.is_none());
    let sound = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=64000,CODECS=\"mp4a.40.2\"\na.m3u8\n";
    assert!(matches!(read_playlist(sound, &at), Some(Playlist::Nothing)));
    assert!(matches!(
        read_playlist("#EXTM3U\n", &at),
        Some(Playlist::Nothing)
    ));
    assert!(read_playlist("<html/>", &at).is_none());
}

#[test]
fn a_players_files_are_its_qualities_and_small_ones_are_left_out() {
    let lab = Lab::new();
    let (hd, sd, clip) = (
        lab.at("/gen/3M/film-hd.mp4"),
        lab.at("/gen/2M/film-sd.mp4"),
        lab.at("/gen/50K/blip.mp4"),
    );
    let page = serde_json::json!({
        "page": lab.at("/page"), "title": "Film",
        "asks": [
            {"url": hd, "kind": "file", "claimed": true},
            {"url": sd, "kind": "file", "claimed": true},
            {"url": clip, "kind": "file"},
            {"url": lab.at("/gen/500K/data.mp4"), "kind": "file", "fetched": true},
            {"url": lab.at("/status/404"), "kind": "file"},
        ],
        "players": [{"sources": [{"url": hd, "label": "1080p"}, {"url": sd, "label": "SD 480"}], "length": 95.0}],
    });
    let found = lab.look(&page);
    assert_eq!(found["videos"].as_array().unwrap().len(), 1, "{found:#}");
    assert_eq!(found["videos"][0]["title"], "film-hd.mp4");
    assert_eq!(titles(&found, 0), ["1080p", "480p"]);
    let take = &found["videos"][0]["rows"][0]["take"];
    assert_eq!(take["size"], 3 * 1024 * 1024);
    assert_eq!(take["stream"], false);
    // A few bytes were asked for each, never a whole file.
    lab.rt.block_on(lab.server.settled());
    assert!(
        lab.server
            .log()
            .iter()
            .all(|l| l.range.as_deref() == Some("bytes=0-0"))
    );
}

#[test]
fn an_advertisement_a_moments_clip_and_a_silent_loop_are_left_out_beside_a_video() {
    let video = |length: Option<f64>, quiet: bool| Video {
        length,
        quiet,
        ..Default::default()
    };
    let lengths = |v: Vec<Video>| tidy(v).iter().map(|v| v.length).collect::<Vec<_>>();
    assert_eq!(
        lengths(vec![
            video(Some(30.0), false),
            video(Some(1500.0), false),
            video(Some(1.0), false),
            video(Some(1400.0), true),
            video(Some(400.0), false),
        ]),
        [Some(1500.0), Some(400.0)]
    );
    // A short film alone, and a silent one alone, are the page's video.
    assert_eq!(lengths(vec![video(Some(30.0), false)]), [Some(30.0)]);
    assert_eq!(lengths(vec![video(Some(30.0), true)]), [Some(30.0)]);
    // Beside a protected one it is still an advertisement.
    let mut film = video(Some(5400.0), false);
    film.protected = true;
    assert_eq!(
        lengths(vec![video(Some(20.0), false), film]),
        [Some(5400.0)]
    );
}

/// A page's stream on a host that serves it only to that page's Origin and Referer.
#[test]
fn a_stream_kept_to_its_page_is_read_with_the_pages_own_headers() {
    let lab = Lab::new();
    let mut page = lab.page(&[("stream", "/hlsg/site.test:8/master.m3u8")]);
    page["asks"][0]["referer"] = "http://site.test:8/".into();
    page["asks"][0]["origin"] = "http://site.test:8".into();
    let found = lab.look(&page);
    assert_eq!(titles(&found, 0), ["720p", "360p"], "{found:#}");
    let take = &found["videos"][0]["rows"][0]["take"];
    assert_eq!(take["origin"], "http://site.test:8");
    assert_eq!(take["referer"], "http://site.test:8/");
}

fn page_at(page: &str, asks: Vec<Ask>) -> Page {
    Page {
        page: page.into(),
        asks,
        ..Default::default()
    }
}

#[test]
fn cookies_go_on_the_pages_own_site_only() {
    let ask = |url: &str, referer: Option<&str>, claimed: bool| Ask {
        url: url.into(),
        kind: Kind::Stream,
        cookies: Some("sid=1".into()),
        referer: referer.map(str::to_owned),
        claimed,
        ..Default::default()
    };
    let page = page_at("https://www.site.test/watch/1", Vec::new());
    let reader = Reader::new(
        &page,
        Url::parse(&page.page).unwrap(),
        mdm_engine::Options::default(),
    );
    let cookies = |a: &Ask, to: &str| reader.cookies(a, &Url::parse(to).unwrap());
    let own = ask(
        "https://cdn.site.test/a.m3u8",
        Some("https://www.site.test/"),
        false,
    );
    assert!(cookies(&own, "https://cdn.site.test/a.m3u8").is_some());
    // The same request's redirect, or a quality's playlist, on another host.
    assert!(cookies(&own, "https://other.test/a.m3u8").is_none());
    assert!(cookies(&own, "https://www.site.test/a.m3u8").is_none());
    // Another site's cookies, which the browser keeps from a page's requests too.
    for from in ["https://www.site.test/", "https://cdn.test/"] {
        let other = ask("https://cdn.test/a.m3u8", Some(from), false);
        assert!(cookies(&other, "https://cdn.test/a.m3u8").is_none());
    }
    // The page's own site, asked by another site's frame, or by nobody knows whom.
    for from in [Some("https://ads.test/"), Some("about:blank"), None] {
        let framed = ask("https://www.site.test/a.m3u8", from, false);
        assert!(cookies(&framed, "https://www.site.test/a.m3u8").is_none());
    }
    // An address only a script names: from its own origin's frame alone.
    let url = "https://www.site.test/a.m3u8";
    let from = |r| ask(url, Some(r), true);
    assert!(cookies(&from("https://www.site.test/"), url).is_some());
    assert!(cookies(&from("https://ads.test/"), url).is_none());
}

#[test]
fn one_site_is_what_the_public_suffix_list_says() {
    let same = |a: &str, b: &str| same_site(&Url::parse(a).unwrap(), &Url::parse(b).unwrap());
    assert!(same("https://www.site.test/", "https://cdn.site.test/"));
    assert!(same("https://a.example.co.uk/", "https://example.co.uk/"));
    assert!(same("https://one.github.io/a", "https://one.github.io/b"));
    assert!(same("http://127.0.0.1:1/", "http://127.0.0.1:2/"));
    assert!(!same("https://one.github.io/", "https://two.github.io/"));
    assert!(!same("https://github.io/", "https://two.github.io/"));
    assert!(!same("https://one.co.uk/", "https://two.co.uk/"));
    assert!(!same("https://site.test/", "https://ads.test/"));
    assert!(!same("http://127.0.0.1/", "http://127.0.0.2/"));
}

#[test]
fn a_playlist_of_a_hundred_thousand_addresses_is_cut_short() {
    let long = format!("https://site.test/{}/a.m3u8", "x".repeat(8000));
    let at = Url::parse(&long).unwrap();
    let mut text = String::from("#EXTM3U\n");
    let mut n = 0;
    while text.len() < MAX_TEXT {
        n += 1;
        text.push_str(&format!(
            "#EXT-X-MEDIA:URI=\"s{n}\"\n#EXT-X-STREAM-INF:RESOLUTION=1x{n}\n{n}\n"
        ));
    }
    // Said after the last address taken, it still counts.
    text.push_str("#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"skd://1\"\n");
    let Some(Playlist::Video(video, listed)) = read_playlist(&text, &at) else {
        panic!()
    };
    assert_eq!(listed.len(), 2 * MAX_LISTED);
    assert_eq!(video.qualities.len(), MAX_QUALITIES);
    assert!(video.protected);
    // An address too long to join others to.
    let at = Url::parse(&format!("https://site.test/{}", "x".repeat(MAX_ADDRESS))).unwrap();
    assert!(read_playlist(&text, &at).is_none());
}

#[test]
fn the_referer_is_what_a_browser_sends() {
    let page = page_at("https://site.test/watch/1?a=2#t", Vec::new());
    let reader = Reader::new(
        &page,
        Url::parse(&page.page).unwrap(),
        mdm_engine::Options::default(),
    );
    let ask = Ask {
        url: "https://site.test/a.m3u8".into(),
        kind: Kind::Stream,
        ..Default::default()
    };
    let to = |ask: &Ask, u: &str| reader.referer(ask, &Url::parse(u).unwrap());
    assert_eq!(
        to(&ask, "https://site.test/a.m3u8").as_deref(),
        Some("https://site.test/watch/1?a=2")
    );
    assert_eq!(
        to(&ask, "https://cdn.test/a").as_deref(),
        Some("https://site.test/")
    );
    assert_eq!(to(&ask, "http://cdn.test/a"), None);
    // The frame's, as it was sent; its origin alone anywhere else.
    let framed = Ask {
        referer: Some("https://player.test/e/9".into()),
        ..ask
    };
    assert_eq!(
        to(&framed, "https://site.test/a.m3u8").as_deref(),
        Some("https://player.test/e/9")
    );
    assert_eq!(
        to(&framed, "https://cdn.test/a").as_deref(),
        Some("https://player.test/")
    );
}

/// A redirect, and a quality's playlist, on a host the page never used: read, with nothing of the
/// page. (`localhost` is another host than `127.0.0.1`, where the server listens.)
#[test]
fn a_host_the_page_never_used_gets_nothing_of_the_page() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut head = Vec::new();
            let mut buf = [0u8; 2048];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            // The engine tries a name's addresses before it asks (`localhost` has two): a
            // connection it closes with nothing sent.
            if head.is_empty() {
                continue;
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            let body = if head.starts_with("get /master") {
                format!(
                    "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nhttp://localhost:{port}/v.m3u8\n"
                )
            } else {
                "#EXTM3U\n#EXTINF:20,\na.ts\n#EXT-X-ENDLIST\n".to_owned()
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            if tx.send(head).is_err() {
                return;
            }
        }
    });
    let master = format!("http://127.0.0.1:{port}/master.m3u8");
    let page = page_at(
        &format!("http://127.0.0.1:{port}/watch"),
        vec![Ask {
            url: master,
            kind: Kind::Stream,
            cookies: Some("sid=1".into()),
            referer: Some(format!("http://127.0.0.1:{port}/watch")),
            ..Default::default()
        }],
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let found = rt.block_on(look(&page, mdm_engine::Options::default()));
    assert_eq!(found.videos.len(), 1);
    let first = rx.recv().unwrap();
    assert!(
        first.contains("cookie: sid=1") && first.contains("referer: "),
        "{first}"
    );
    let second = rx.recv().unwrap();
    assert!(second.contains("get /v.m3u8"), "{second}");
    for header in ["cookie:", "referer:", "origin:"] {
        assert!(!second.contains(header), "{second}");
    }
}

#[test]
fn a_page_on_the_web_cannot_name_an_address_on_this_network() {
    let lab = Lab::new();
    let mut page = lab.page(&[("stream", "/hls/master.m3u8"), ("file", "/gen/3M/film.mp4")]);
    page["asks"][1]["fetched"] = false.into();
    let film = lab.at("/gen/3M/film.mp4");
    page["players"] = serde_json::json!([{"sources": [{"url": film, "label": "720p"}]}]);
    page["page"] = "https://site.test/watch".into();
    let found = lab.look(&page);
    assert!(lab.server.log().is_empty(), "nothing was asked");
    assert_eq!(found["videos"], serde_json::json!([]), "nor offered");
}

/// Another site's frame asks for an address of the page's site, and the browser has that site's
/// cookies: they are sent when the page asks, never when the frame does.
#[test]
fn a_foreign_frames_request_is_repeated_without_the_pages_cookies() {
    let lab = Lab::new();
    for (from, sent) in [
        (lab.at("/page?hls=1"), true),
        ("http://ads.test/".to_owned(), false),
    ] {
        let mut page = lab.page(&[("stream", "/hls/master.m3u8"), ("file", "/gen/3M/film.mp4")]);
        page["asks"][1]["fetched"] = false.into();
        for i in 0..2 {
            page["asks"][i]["cookies"] = "sid=1".into();
            page["asks"][i]["referer"] = from.clone().into();
        }
        let found = lab.look(&page);
        let videos = found["videos"].as_array().unwrap();
        assert_eq!(videos.len(), 2, "{found:#}");
        // The browser's cookies go on to the download or not, as they went with the look.
        for row in videos.iter().flat_map(|v| v["rows"].as_array().unwrap()) {
            assert_eq!(row["take"]["cookies"] == "sid=1", sent, "{from}: {row}");
        }
    }
}

#[test]
fn a_row_tapped_becomes_the_command() {
    let take = Take {
        url: "https://cdn.test/a.m3u8".into(),
        stream: true,
        height: Some(720),
        referer: Some("https://site.test/".into()),
        origin: Some("https://site.test".into()),
        title: "A film".into(),
        page: "https://site.test/watch".into(),
        private: true,
        ..Default::default()
    };
    let cmd = take.clone().command();
    assert_eq!(cmd.video_page.as_deref(), Some("https://cdn.test/a.m3u8"));
    assert_eq!(cmd.video_height, Some(720));
    assert_eq!(cmd.origin.as_deref(), Some("https://site.test"));
    assert!(cmd.private && cmd.url.is_none() && !cmd.silent);
    // The height stays inside MDM: no message can carry it.
    assert!(
        !serde_json::to_string(&cmd)
            .unwrap()
            .contains("video_height")
    );
    // The captions the sheet put in come back whole.
    let captions = serde_json::json!([{"url": "https://cdn.test/en.vtt", "track": true}]);
    let mut json = serde_json::to_value(&take).unwrap();
    assert!(json.get("captions").is_none());
    json["captions"] = captions.clone();
    let back: Take = serde_json::from_value(json).unwrap();
    assert_eq!(serde_json::Value::Array(back.captions), captions);
    let file = Take {
        stream: false,
        name: Some("a.mp4".into()),
        ..take
    };
    let cmd = file.command();
    assert_eq!(cmd.url.as_deref(), Some("https://cdn.test/a.m3u8"));
    assert_eq!(cmd.name.as_deref(), Some("a.mp4"));
    assert!(cmd.silent && cmd.video_page.is_none());
}

#[test]
fn lengths_and_attributes_as_manifests_write_them() {
    assert_eq!(iso_seconds("PT1H2M3.5S"), Some(3723.5));
    assert_eq!(iso_seconds("P0Y0M0DT0H3M30.000S"), Some(210.0));
    assert_eq!(iso_seconds("P1Y"), None);
    assert_eq!(iso_seconds("12"), None);
    let a = attributes("BANDWIDTH=1,CODECS=\"avc1,mp4a\",RESOLUTION=2x4");
    assert_eq!(attribute(&a, "CODECS"), Some("avc1,mp4a"));
    assert_eq!(attribute(&a, "RESOLUTION"), Some("2x4"));
    // Never ends a loop on a broken line.
    assert!(attributes(&"=\"".repeat(5000)).len() <= 64);
}
