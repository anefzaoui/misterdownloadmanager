//! The Codec box of a playlist in Download video from a page (#3552): the words of its choices
//! (mdm_tools::codec), what a video without the chosen codec comes in, and the note a download
//! that came in another codec gets.

use egui::Ui;
use mdm_tools::codec::{Codec, Instead};

use crate::winui;

/// The choices as the box and the phone's list show them, in [`Codec::ALL`]'s order.
pub fn labels() -> Vec<&'static str> {
    Codec::ALL
        .into_iter()
        .map(|c| {
            c.name()
                // i18n: first choice of the Codec list in Download video for a playlist (then AV1, VP9, H.264): no preference, the best the site has
                .unwrap_or_else(|| crate::i18n::t("Any codec"))
        })
        .collect()
}

/// The box's place in [`Codec::ALL`].
pub fn place(codec: Codec) -> usize {
    Codec::ALL.iter().position(|c| *c == codec).unwrap_or(0)
}

/// The box's width: as wide as its widest choice.
pub fn width(p: &egui::Painter) -> f32 {
    winui::combo_fit_width(p, &["Any codec", "AV1", "VP9", "H.264"], 84.0, 130.0)
}

/// The box in `rc` (on screen), greyed when the quality has no codec to choose (`can` false: it
/// then shows no preference, the choice stays). The codec chosen this frame.
pub fn codec_box(ui: &mut Ui, rc: egui::Rect, codec: Codec, can: bool) -> Option<Codec> {
    let shown = if can { codec } else { Codec::Any };
    let picked = winui::combo_light_named(
        ui,
        rc,
        &labels(),
        place(shown),
        can,
        "playlist-codec",
        // i18n: the name of the drop-down after Quality in Download video for a playlist: the video codec (AV1, VP9, H.264)
        "Codec",
    );
    let tip = ui.interact(
        rc,
        egui::Id::unique("playlist-codec-tip"),
        egui::Sense::hover(),
    );
    let tip = winui::why_disabled(
        tip,
        !can,
        // i18n: why the Codec list is greyed in Download video for a playlist: the quality chosen is a sound alone, or "Most compatible (H.264 + AAC)", which names its codec
        "This quality has no codec to choose",
    );
    if can {
        tip.on_hover_text(crate::i18n::t(
            // i18n: tooltip of the Codec list in Download video for a playlist; keep AV1, VP9 and H.264 as they are
            "AV1 and VP9 files are smaller; H.264 plays on the most devices",
        ));
    }
    picked.and_then(|i| Codec::ALL.get(i).copied())
}

/// What a video without `codec` comes in, for the line above the list; none without a preference.
pub fn fallback(codec: Codec) -> Option<String> {
    let name = crate::i18n::ltr(codec.name()?);
    let text = if codec == Codec::H264 {
        // i18n: in Download video for a playlist, a codec chosen: what is downloaded for a video that doesn't have it; {codec} = H.264
        crate::i18n::t("A video without {codec} comes in the codec it has")
    } else {
        // i18n: in Download video for a playlist, a codec chosen: what is downloaded for a video that doesn't have it; {codec} = AV1 or VP9; keep H.264 as it is
        crate::i18n::t("A video without {codec} comes in H.264, or else in the codec it has")
    };
    Some(crate::i18n::fmt(text, &[("codec", &name)]))
}

/// A finished video that came in another codec than the one chosen for its playlist: which one,
/// for its log and Download complete.
pub fn notice(i: &Instead) -> String {
    let wished = crate::i18n::ltr(i.wished.name().unwrap_or_default());
    match i.taken {
        Some(taken) => crate::i18n::fmt(
            // i18n: after a video download: the playlist's codec was {codec} (AV1), which this video doesn't have at the quality chosen (it may have it at a higher one), so it came in {taken} (H.264)
            crate::i18n::t(
                "This video has no {codec} at this quality: it was downloaded in {taken}.",
            ),
            &[("codec", &wished), ("taken", &crate::i18n::ltr(taken))],
        ),
        None => crate::i18n::fmt(
            // i18n: after a video download: the playlist's codec was {codec} (AV1); the site lists none in it for this video at the quality chosen, and doesn't say which codec it has
            crate::i18n::t(
                "The site lists no {codec} for this video at this quality: it was downloaded in the codec it has.",
            ),
            &[("codec", &wished)],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every codec says what a video without it comes in, no preference says nothing.
    #[test]
    fn what_a_video_without_the_codec_comes_in() {
        assert_eq!(fallback(Codec::Any), None);
        for c in [Codec::Av1, Codec::Vp9] {
            let said = fallback(c).unwrap();
            assert!(
                said.contains(c.name().unwrap()) && said.contains("H.264"),
                "{said}"
            );
        }
        let h264 = fallback(Codec::H264).unwrap();
        assert_eq!(h264.matches("H.264").count(), 1, "{h264}");
        assert_eq!(labels().len(), Codec::ALL.len());
        for (i, c) in Codec::ALL.into_iter().enumerate() {
            assert_eq!(place(c), i);
        }
    }

    #[test]
    fn a_video_in_another_codec_says_which() {
        let said = notice(&Instead {
            wished: Codec::Av1,
            taken: Some("H.264"),
        });
        assert!(said.contains("AV1") && said.contains("H.264"), "{said}");
        let unsaid = notice(&Instead {
            wished: Codec::Vp9,
            taken: None,
        });
        assert!(unsaid.contains("VP9"), "{unsaid}");
    }
}
