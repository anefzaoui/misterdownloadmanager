//! The picture codec asked of every video of a playlist (#3552): AV1, VP9 or H.264, beside the
//! quality. The videos of a list aren't looked up one by one, so the choice is written into
//! yt-dlp's format selector ([`with_codec`]): the quality in that codec first, then in H.264, then
//! as it was without the choice, so one old video never fails for want of a codec. The selector is
//! all a download keeps, across a restart too: which codec it asked for is read back from it
//! ([`wished`]), and once yt-dlp has chosen, a video that came in another one is told ([`instead`]).

use serde_json::Value;

/// A picture codec to prefer. A settings file from before has none: [`Codec::Any`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    /// No preference: yt-dlp's best, as before codecs could be chosen.
    #[default]
    Any,
    Av1,
    Vp9,
    /// With AAC sound where the site has it, as "Most compatible" (#1439).
    H264,
}

impl Codec {
    /// Every choice, in the order the lists show them.
    pub const ALL: [Codec; 4] = [Codec::Any, Codec::Av1, Codec::Vp9, Codec::H264];

    /// Its name as people know it, [`crate::resolve::codec_name`]'s; none for no preference.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Codec::Any => None,
            Codec::Av1 => Some("AV1"),
            Codec::Vp9 => Some("VP9"),
            Codec::H264 => Some("H.264"),
        }
    }

    /// As people write it on the command line (`av1`, `VP9`, `h264`, `H.264`, `any`).
    pub fn parse(s: &str) -> Option<Codec> {
        match s.trim().to_ascii_lowercase().as_str() {
            "any" => Some(Codec::Any),
            "av1" => Some(Codec::Av1),
            "vp9" => Some(Codec::Vp9),
            "h264" | "h.264" => Some(Codec::H264),
            _ => None,
        }
    }

    /// yt-dlp's filter for it: every way sites spell the codec (`av01`, `vp9` and `vp09`, `avc1`
    /// and `h264`). A format whose codec the site doesn't say never matches. No `/`, `+`, `[`
    /// or `]` in it: the selector is taken apart at them ([`crate::resolve::with_language`]).
    fn filter(self) -> Option<&'static str> {
        match self {
            Codec::Any => None,
            Codec::Av1 => Some("[vcodec~='^av0?1']"),
            Codec::Vp9 => Some("[vcodec~='^vp0?9']"),
            Codec::H264 => Some("[vcodec~='^(avc|h264|x264)']"),
        }
    }
}

/// AAC sound, as [`crate::resolve::compatible_selector`] asks for it.
const AAC: &str = "[acodec^=mp4a]";

/// `selector` with its pictures in `codec` first, at the same limits (`[height<=1080]`), then in
/// H.264, then as it was. The codec comes before the height: a video that has it only at 720p comes
/// at 720p. None when there is nothing to prefer: no codec asked for, a choice without a picture of
/// its own to choose (a sound, the subtitles), one that names its codec already ("Most compatible")
/// or its very format, and a selector too involved to take apart (groups, several downloads).
/// The sound's language goes in first ([`crate::resolve::with_language`], which then changes
/// nothing after): a sound in it beats AAC in another one.
pub fn with_codec(selector: &str, codec: Codec) -> Option<String> {
    let first = codec.filter()?;
    if selector.contains(['(', ')', ',', '\'', '"', ':']) || selector.contains("vcodec") {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    let mut add = |filter: &str, sounds: &[bool]| {
        for alt in selector.split('/') {
            for aac in sounds {
                if let Some(alt) = in_codec(alt, filter, *aac)
                    && !out.contains(&alt)
                {
                    out.push(alt);
                }
            }
        }
    };
    if codec != Codec::H264 {
        add(first, &[false]);
    }
    // AAC inside each alternative: the sound's language, asked in an earlier one, comes before it.
    add(Codec::H264.filter()?, &[true, false]);
    if out.is_empty() {
        return None;
    }
    out.push(selector.to_owned());
    Some(out.join("/"))
}

/// One alternative of a selector (`bv*[height<=720]+ba`) with `filter` on its picture and, `aac`,
/// AAC sound; none when it takes no best picture.
fn in_codec(alt: &str, filter: &str, aac: bool) -> Option<String> {
    const PICTURES: [&str; 8] = [
        "b",
        "b*",
        "bv",
        "bv*",
        "best",
        "best*",
        "bestvideo",
        "bestvideo*",
    ];
    let split = |part: &str| {
        let at = part.find('[').unwrap_or(part.len());
        (part[..at].trim().to_owned(), part[at..].to_owned())
    };
    let mut parts = alt.split('+');
    let (base, rest) = split(parts.next()?);
    if !PICTURES.contains(&base.as_str()) {
        return None;
    }
    let sounds: Vec<&str> = parts.collect();
    // A file of both has its own sound; a picture's comes from the parts after it.
    let own = if aac && sounds.is_empty() { AAC } else { "" };
    let mut out = format!("{base}{filter}{own}{rest}");
    for sound in sounds {
        let (base, rest) = split(sound);
        let aac = if aac && !rest.contains("acodec") {
            AAC
        } else {
            ""
        };
        // After the language, where `with_language` puts it too.
        out.push_str(&format!("+{base}{rest}{aac}"));
    }
    Some(out)
}

/// The codec `selector` asks for first, when [`with_codec`] made it.
pub fn wished(selector: &str) -> Option<Codec> {
    let first = selector.split('/').next()?;
    Codec::ALL
        .into_iter()
        .find(|c| c.filter().is_some_and(|f| first.contains(f)))
}

/// A video that came in another codec than the one asked for: it has none in it at the quality
/// chosen (it may have it above that height).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instead {
    pub wished: Codec,
    /// The codec taken, as people name it (`H.264`); none when the site doesn't say it, or yt-dlp
    /// gives a name MDM doesn't know.
    pub taken: Option<&'static str>,
}

impl Instead {
    /// For the download's log and the command line, in English.
    pub fn english(&self) -> String {
        let wished = self.wished.name().unwrap_or_default();
        match self.taken {
            Some(taken) => {
                format!("This video has no {wished} at this quality: downloaded in {taken} instead")
            }
            None => {
                format!(
                    "The site lists no {wished} for this video at this quality: downloaded in the codec it has"
                )
            }
        }
    }
}

/// What came instead of the codec `selector` asks for, from the page (`info`, its `formats`) and
/// the `ids` of the formats yt-dlp chose there. None when that codec came, none was asked for, or
/// no picture is among them.
pub fn instead(selector: &str, info: &Value, ids: &[String]) -> Option<Instead> {
    let wished = wished(selector)?;
    // A page of one file has no list: its own fields are the format's.
    let own = std::slice::from_ref(info);
    let formats = info["formats"].as_array().map_or(own, Vec::as_slice);
    let picture = formats
        .iter()
        .filter(|f| {
            let id = f["format_id"].as_str();
            id.is_some_and(|id| ids.iter().any(|i| i == id))
        })
        .find(|f| f["vcodec"].as_str() != Some("none"))?;
    let taken = crate::resolve::codec_name(picture["vcodec"].as_str());
    (taken != wished.name()).then_some(Instead { wished, taken })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HD: &str = "bv*[height<=1080]+ba/b[height<=1080]";

    /// The codec first at the quality's height, then H.264 (AAC sound first), then the quality as
    /// it was.
    #[test]
    fn a_codec_then_h264_then_anything() {
        assert_eq!(
            with_codec(HD, Codec::Av1).unwrap(),
            [
                "bv*[vcodec~='^av0?1'][height<=1080]+ba",
                "b[vcodec~='^av0?1'][height<=1080]",
                "bv*[vcodec~='^(avc|h264|x264)'][height<=1080]+ba[acodec^=mp4a]",
                "bv*[vcodec~='^(avc|h264|x264)'][height<=1080]+ba",
                "b[vcodec~='^(avc|h264|x264)'][acodec^=mp4a][height<=1080]",
                "b[vcodec~='^(avc|h264|x264)'][height<=1080]",
                HD,
            ]
            .join("/")
        );
        let h264 = with_codec("b[height<=720]", Codec::H264).unwrap();
        assert_eq!(
            h264,
            "b[vcodec~='^(avc|h264|x264)'][acodec^=mp4a][height<=720]/b[vcodec~='^(avc|h264|x264)'][height<=720]/b[height<=720]",
            "without ffmpeg: files of both only"
        );
    }

    /// German only in Opus: H.264 with it comes before H.264 with AAC in another language, and
    /// the language asked again afterwards changes nothing.
    #[test]
    fn the_sounds_language_beats_aac() {
        const DE: &str = "[language^=de]";
        let asked = crate::resolve::with_language(HD, DE);
        for codec in [Codec::Av1, Codec::Vp9, Codec::H264] {
            let s = with_codec(&asked, codec).unwrap();
            let at = |sound: &str| {
                let alt = format!("bv*[vcodec~='^(avc|h264|x264)'][height<=1080]+{sound}");
                s.split('/').position(|a| a == alt).unwrap()
            };
            let order = [
                at("ba[language^=de][acodec^=mp4a]"),
                at("ba[language^=de]"),
                at("ba[acodec^=mp4a]"),
                at("ba"),
            ];
            assert!(order.is_sorted(), "{order:?} in {s}");
            assert_eq!(crate::resolve::with_language(&s, DE), s);
        }
    }

    /// Nothing to prefer: no codec, no picture, a codec or a format named already, a selector
    /// that can't be taken apart.
    #[test]
    fn what_has_no_codec_to_choose() {
        assert_eq!(with_codec(HD, Codec::Any), None);
        let compatible = crate::resolve::compatible_selector(true, None);
        for s in [
            "ba",
            "mp3:320",
            "opus:",
            "subs:",
            "thumb:",
            "137+140",
            compatible.as_str(),
            "(bv*+ba/b)[height<=720]",
            "bv*,ba",
        ] {
            for c in Codec::ALL {
                assert_eq!(with_codec(s, c), None, "{s} {c:?}");
            }
        }
    }

    /// The codec is read back from the selector a download keeps, also once the sound's language
    /// and MDM without ffmpeg have added their own to it; applying it twice changes nothing.
    #[test]
    fn a_selector_says_its_codec() {
        assert_eq!(wished(HD), None);
        assert_eq!(
            wished(&crate::resolve::compatible_selector(true, None)),
            None
        );
        for c in [Codec::Av1, Codec::Vp9, Codec::H264] {
            for quality in ["bv*+ba/b", HD, "b", "b[height<=480]"] {
                let s = with_codec(quality, c).unwrap();
                assert_eq!(wished(&s), Some(c), "{s}");
                assert_eq!(with_codec(&s, c), None, "{s}");
                let dubbed = crate::resolve::with_language(&s, "[language^=de]");
                assert_eq!(wished(&dubbed), Some(c), "{dubbed}");
                assert!(dubbed.ends_with(quality), "{dubbed}");
                let plain = crate::resolve::without_remuxing(&dubbed);
                assert_eq!(wished(&plain), Some(c), "{plain}");
            }
        }
    }

    /// Which codec came is told only when it isn't the one asked for.
    #[test]
    fn the_codec_that_came_instead() {
        let page = json!({"formats": [
            {"format_id": "140", "vcodec": "none", "acodec": "mp4a.40.2"},
            {"format_id": "137", "vcodec": "avc1.640028", "acodec": "none"},
            {"format_id": "248", "vcodec": "vp09.00.40.08", "acodec": "none"},
            {"format_id": "399", "vcodec": "av01.0.08M.08", "acodec": "none"},
            {"format_id": "0", "vcodec": null},
        ]});
        let took = |c: Codec, ids: &[&str]| {
            let ids: Vec<String> = ids.iter().map(|i| (*i).to_owned()).collect();
            instead(&with_codec(HD, c).unwrap(), &page, &ids)
        };
        assert_eq!(took(Codec::Av1, &["399", "140"]), None);
        assert_eq!(took(Codec::Vp9, &["248", "140"]), None);
        assert_eq!(took(Codec::H264, &["137", "140"]), None);
        let other = took(Codec::Av1, &["137", "140"]).unwrap();
        assert_eq!(other.taken, Some("H.264"));
        assert_eq!(
            other.english(),
            "This video has no AV1 at this quality: downloaded in H.264 instead"
        );
        let unsaid = took(Codec::Vp9, &["0"]).unwrap();
        assert_eq!((unsaid.wished, unsaid.taken), (Codec::Vp9, None));
        assert!(unsaid.english().contains("no VP9"), "{}", unsaid.english());
        assert_eq!(took(Codec::Av1, &["140"]), None, "no picture came");
        let ids = ["137".to_owned()];
        assert_eq!(instead(HD, &page, &ids), None, "no codec asked for");
        // A page of one file.
        let one = json!({"format_id": "v", "vcodec": "h264"});
        let ids = ["v".to_owned()];
        let s = with_codec("b", Codec::Av1).unwrap();
        assert_eq!(instead(&s, &one, &ids).unwrap().taken, Some("H.264"));
    }

    #[test]
    fn codecs_as_people_write_them() {
        for c in Codec::ALL {
            let saved = serde_json::to_string(&c).unwrap();
            assert_eq!(serde_json::from_str::<Codec>(&saved).unwrap(), c);
            assert_eq!(Codec::parse(saved.trim_matches('"')), Some(c));
            assert_eq!(c.name().and_then(Codec::parse), c.name().map(|_| c));
        }
        assert_eq!(Codec::parse("H.264"), Some(Codec::H264));
        assert_eq!(Codec::parse("hevc"), None);
    }
}
