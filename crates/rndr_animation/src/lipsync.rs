//! Anime viseme lip-sync tracks, procedural text/envelope lip-flap, blink cycles, and expressive facial rigs.
//!
//! Every primitive in this module is 100% headless, deterministic, and free of
//! wall-clock randomness so cutscene playback and offline frame captures remain
//! bit-reproducible.

use rndr_core::{Color, GradientStop};
use rndr_paint::{Canvas, Cap, Join, Path};
use serde::{Deserialize, Serialize};

use crate::cel::{CelFrame, CelPaint, CelShape, InkOutline};
use crate::cue::{SubtitleCue, SubtitleEmphasis};
use crate::math::{clamp01, hash_unit, lerp_color, scale_alpha, Vec2};
use crate::timing::{Cadence, FrameRate};

/// Discrete anime mouth shape (viseme) for cel-style lip-sync animation.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Viseme {
    /// Neutral closed mouth / silence / bilabial stop (`m`, `b`, `p`).
    #[default]
    Closed,
    /// Narrow horizontal opening (`ee`, `i`).
    SmallI,
    /// Mid-open conversational shape (`eh`, `e`).
    MediumE,
    /// Tall expressive anime shout (`ah`, `a`).
    WideA,
    /// Rounded open oval (`oh`, `o`).
    RoundO,
    /// Small pursed opening (`oo`, `u`, `w`).
    TightU,
    /// Upper teeth resting lightly on lower lip (`f`, `v`).
    FricativeFv,
    /// Clenched anime battle teeth (`s`, `z`, `ch`, `sh`, intense effort).
    Gritted,
}

impl Viseme {
    /// All eight anime viseme variants in canonical order.
    pub const ALL: [Self; 8] = [
        Self::Closed,
        Self::SmallI,
        Self::MediumE,
        Self::WideA,
        Self::RoundO,
        Self::TightU,
        Self::FricativeFv,
        Self::Gritted,
    ];
}

/// A single frame-stamped [`Viseme`] keyframe on a [`LipSyncTrack`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LipSyncKey {
    /// Timeline frame at which this mouth shape takes effect.
    pub frame: u64,
    /// Active anime mouth shape from [`Self::frame`] onward.
    pub viseme: Viseme,
}

impl LipSyncKey {
    /// Construct a lip-sync keyframe pairing `frame` with `viseme`.
    #[inline]
    pub const fn new(frame: u64, viseme: Viseme) -> Self {
        Self { frame, viseme }
    }
}

/// Frame-accurate stepped anime lip-sync track with configurable cel-hold cadence.
///
/// Keyframes are maintained sorted by [`LipSyncKey::frame`]. By default,
/// [`Self::cadence`] uses [`Cadence::OnTwos`] for classic 12-drawings/sec anime
/// lip-flap on a 24fps exposure sheet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LipSyncTrack {
    /// Chronologically sorted viseme keyframes.
    pub keys: Vec<LipSyncKey>,
    /// Cel-hold cadence quantizing mouth transitions (defaults to [`Cadence::OnTwos`]).
    pub cadence: Cadence,
}

impl Default for LipSyncTrack {
    fn default() -> Self {
        Self::new()
    }
}

impl LipSyncTrack {
    /// Construct an empty lip-sync track defaulting to [`Cadence::OnTwos`].
    #[inline]
    pub fn new() -> Self {
        Self {
            keys: Vec::new(),
            cadence: Cadence::OnTwos,
        }
    }

    /// Builder helper overriding [`Self::cadence`].
    #[inline]
    pub const fn with_cadence(mut self, cadence: Cadence) -> Self {
        self.cadence = cadence;
        self
    }

    /// Insert or replace the [`Viseme`] keyframe at `frame`, preserving sorted order.
    pub fn push(&mut self, frame: u64, viseme: Viseme) -> &mut Self {
        match self.keys.binary_search_by_key(&frame, |k| k.frame) {
            Ok(idx) => self.keys[idx].viseme = viseme,
            Err(idx) => self.keys.insert(idx, LipSyncKey::new(frame, viseme)),
        }
        self
    }

    /// Borrow all keyframes in the track.
    #[inline]
    pub fn keys(&self) -> &[LipSyncKey] {
        &self.keys
    }

    /// Returns `true` when the track contains no keyframes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Number of keyframes in the track.
    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Sample the active [`Viseme`] at `frame`, respecting [`Self::cadence`].
    ///
    /// Returns [`Viseme::Closed`] when the track is empty or before the first key.
    /// At or after the final key, returns that final key's viseme immediately so
    /// dialogue cutoffs land cleanly on their exact closing frame.
    pub fn sample(&self, frame: u64) -> Viseme {
        if self.keys.is_empty() {
            return Viseme::Closed;
        }
        let is_sorted = self.keys.windows(2).all(|w| w[0].frame <= w[1].frame);
        if is_sorted {
            sample_sorted_visemes(&self.keys, self.cadence, frame)
        } else {
            let mut sorted = self.keys.clone();
            sorted.sort_by_key(|k| k.frame);
            sample_sorted_visemes(&sorted, self.cadence, frame)
        }
    }

    /// Deterministically generate an anime lip-flap track from a [`SubtitleCue`].
    ///
    /// Maps English, Japanese romaji, kana, and CJK dialogue into expressive
    /// viseme transitions, inserts crisp [`Viseme::Closed`] pauses on punctuation
    /// (`...`, `,`, `.`, `!`, `?`, `…`, `、`, `。`), modulates mouth openness for
    /// [`SubtitleEmphasis`], and closes cleanly to [`Viseme::Closed`] at
    /// `cue.end_frame`.
    pub fn from_subtitle(cue: &SubtitleCue, fps: FrameRate, cadence: Cadence) -> Self {
        let mut track = Self::new().with_cadence(cadence);
        if cue.end_frame <= cue.start_frame {
            return track;
        }

        let duration = cue.end_frame - cue.start_frame;
        let fps_scale = (fps.fps() / 24.0).clamp(0.5, 2.5);
        let tokens = tokenize_dialogue(&cue.text, cue.emphasis, fps_scale);

        if tokens.is_empty() || tokens.iter().all(|(v, _)| *v == Viseme::Closed) {
            track.push(cue.start_frame, Viseme::Closed);
            track.push(cue.end_frame, Viseme::Closed);
            return track;
        }

        let step = cadence.step_size().max(1);
        let slot_count = ((duration - 1) / step + 1) as usize;
        let total_weight: u64 = tokens.iter().map(|&(_, w)| u64::from(w.max(1))).sum();

        let mut last_emitted: Option<Viseme> = None;
        for slot in 0..slot_count {
            let frame = cue
                .start_frame
                .saturating_add((slot as u64).saturating_mul(step));
            if frame >= cue.end_frame {
                break;
            }
            // Map the midpoint of each cadence slot proportionally across weighted tokens.
            let target =
                (((slot as u128) * 2 + 1) * (total_weight as u128)) / ((slot_count as u128) * 2);
            let viseme = select_weighted_token(&tokens, target as u64);
            if last_emitted != Some(viseme) {
                track.push(frame, viseme);
                last_emitted = Some(viseme);
            }
        }

        // Always terminate cleanly on Viseme::Closed at cue.end_frame.
        track.push(cue.end_frame, Viseme::Closed);
        track
    }

    /// Deterministically map normalized `0.0..=1.0` per-frame loudness amplitudes
    /// into stepped anime visemes starting at `start_frame`.
    ///
    /// Threshold bands:
    /// - `< 0.08` -> [`Viseme::Closed`]
    /// - `0.08..0.35` -> [`Viseme::SmallI`]
    /// - `0.35..0.70` -> [`Viseme::MediumE`]
    /// - `>= 0.70` -> [`Viseme::WideA`]
    ///
    /// Non-finite and out-of-range inputs are safely clamped to `0.0..=1.0`, and
    /// the track closes on [`Viseme::Closed`] at `start_frame + amplitudes.len()`.
    pub fn from_envelope(amplitudes: &[f32], start_frame: u64, cadence: Cadence) -> Self {
        let mut track = Self::new().with_cadence(cadence);
        if amplitudes.is_empty() {
            return track;
        }

        let step = cadence.step_size().clamp(1, usize::MAX as u64) as usize;
        let mut last_emitted: Option<Viseme> = None;

        let mut offset = 0usize;
        while offset < amplitudes.len() {
            let chunk_end = (offset + step).min(amplitudes.len());
            let peak = amplitudes[offset..chunk_end]
                .iter()
                .copied()
                .map(clamp01)
                .fold(0.0_f32, f32::max);
            let viseme = viseme_from_amplitude(peak);
            if last_emitted != Some(viseme) {
                let frame = start_frame.saturating_add(offset as u64);
                track.push(frame, viseme);
                last_emitted = Some(viseme);
            }
            offset = chunk_end;
        }

        let end_frame = start_frame.saturating_add(amplitudes.len() as u64);
        track.push(end_frame, Viseme::Closed);
        track
    }
}

fn sample_sorted_visemes(keys: &[LipSyncKey], cadence: Cadence, frame: u64) -> Viseme {
    let first = keys[0];
    if frame < first.frame {
        return Viseme::Closed;
    }
    let last = keys[keys.len() - 1];
    if frame >= last.frame {
        return last.viseme;
    }
    let quantized = first
        .frame
        .saturating_add(cadence.quantize(frame - first.frame));
    let idx = keys.partition_point(|k| k.frame <= quantized);
    if idx == 0 {
        first.viseme
    } else {
        keys[idx - 1].viseme
    }
}

#[inline]
fn viseme_from_amplitude(amp: f32) -> Viseme {
    let a = clamp01(amp);
    if a < 0.08 {
        Viseme::Closed
    } else if a < 0.35 {
        Viseme::SmallI
    } else if a < 0.70 {
        Viseme::MediumE
    } else {
        Viseme::WideA
    }
}

fn select_weighted_token(tokens: &[(Viseme, u32)], target: u64) -> Viseme {
    let mut acc = 0u64;
    for &(viseme, weight) in tokens {
        acc = acc.saturating_add(u64::from(weight.max(1)));
        if target < acc {
            return viseme;
        }
    }
    tokens.last().map_or(Viseme::Closed, |&(v, _)| v)
}

fn tokenize_dialogue(text: &str, emphasis: SubtitleEmphasis, fps_scale: f64) -> Vec<(Viseme, u32)> {
    let chars: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let short_pause_w = (2.0 * fps_scale).round().clamp(1.0, 5.0) as u32;
    let long_pause_w = (3.5 * fps_scale).round().clamp(2.0, 8.0) as u32;
    let ellipsis_pause_w = (4.5 * fps_scale).round().clamp(3.0, 10.0) as u32;

    let mut out: Vec<(Viseme, u32)> = Vec::new();
    let mut i = 0usize;
    let mut word_break_pending = false;

    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let next2 = chars.get(i + 2).copied();

        // Ellipsis ("..." or Unicode '…')
        if c == '.' && next == Some('.') && next2 == Some('.') {
            push_pause(&mut out, ellipsis_pause_w);
            word_break_pending = false;
            i += 3;
            continue;
        }
        if c == '…' {
            push_pause(&mut out, ellipsis_pause_w);
            word_break_pending = false;
            i += 1;
            continue;
        }

        // Major sentence punctuation pauses.
        if matches!(c, '.' | '!' | '?' | '。' | '！' | '？') {
            if matches!(c, '!' | '！') && emphasis == SubtitleEmphasis::Dramatic {
                if let Some((last_v, last_w)) = out.last_mut() {
                    if *last_v != Viseme::Closed {
                        if *last_v == Viseme::MediumE {
                            *last_v = Viseme::WideA;
                        }
                        *last_w = last_w.saturating_add(1);
                    }
                }
            }
            push_pause(&mut out, long_pause_w);
            word_break_pending = false;
            i += 1;
            continue;
        }

        // Clause / breath punctuation pauses.
        if matches!(c, ',' | ';' | ':' | '—' | '–' | '、') {
            push_pause(&mut out, short_pause_w);
            word_break_pending = false;
            i += 1;
            continue;
        }

        if c.is_whitespace() {
            word_break_pending = true;
            i += 1;
            continue;
        }

        // Latin / romaji two-character clusters.
        if let Some(n) = next {
            if let Some((v1, w1, v2, w2)) = match_digraph(c, n) {
                push_speech_token(
                    &mut out,
                    apply_emphasis(v1, emphasis),
                    w1,
                    word_break_pending,
                );
                word_break_pending = false;
                if let Some(second) = v2 {
                    push_speech_token(&mut out, apply_emphasis(second, emphasis), w2, false);
                }
                i += 2;
                continue;
            }
        }

        // Single-character vowel, consonant, kana, or CJK mapping.
        if let Some((viseme, weight)) = match_single_char(c) {
            let shaped = apply_emphasis(viseme, emphasis);
            if shaped == Viseme::Closed {
                push_pause(&mut out, weight);
            } else {
                push_speech_token(&mut out, shaped, weight, word_break_pending);
            }
            word_break_pending = false;
        }

        i += 1;
    }

    out
}

fn push_pause(out: &mut Vec<(Viseme, u32)>, weight: u32) {
    if let Some((last_v, last_w)) = out.last_mut() {
        if *last_v == Viseme::Closed {
            *last_w = (*last_w).max(weight);
            return;
        }
    }
    out.push((Viseme::Closed, weight.max(1)));
}

fn push_speech_token(out: &mut Vec<(Viseme, u32)>, viseme: Viseme, weight: u32, word_break: bool) {
    if let Some(&(prev_v, _)) = out.last() {
        if prev_v == viseme && viseme != Viseme::Closed {
            // Insert a brief anime lip-flap dip between consecutive identical open shapes.
            let dip = if word_break {
                Viseme::Closed
            } else {
                Viseme::SmallI
            };
            if dip != viseme {
                out.push((dip, 1));
            } else {
                out.push((Viseme::Closed, 1));
            }
        }
    }
    out.push((viseme, weight.max(1)));
}

#[inline]
fn apply_emphasis(viseme: Viseme, emphasis: SubtitleEmphasis) -> Viseme {
    match emphasis {
        SubtitleEmphasis::Whisper => match viseme {
            Viseme::WideA => Viseme::MediumE,
            Viseme::Gritted => Viseme::SmallI,
            other => other,
        },
        SubtitleEmphasis::Dramatic => match viseme {
            Viseme::MediumE => Viseme::WideA,
            other => other,
        },
        SubtitleEmphasis::Normal | SubtitleEmphasis::TitleCard => viseme,
    }
}

fn match_digraph(a: char, b: char) -> Option<(Viseme, u32, Option<Viseme>, u32)> {
    match (a, b) {
        ('o', 'o') | ('o', 'u') | ('u', 'u') => Some((Viseme::TightU, 2, None, 0)),
        ('e', 'e') | ('e', 'a') | ('i', 'i') => Some((Viseme::SmallI, 2, None, 0)),
        ('o', 'h') | ('o', 'a') | ('a', 'u') | ('a', 'w') => Some((Viseme::RoundO, 2, None, 0)),
        ('a', 'h') | ('a', 'a') | ('a', 'r') => Some((Viseme::WideA, 2, None, 0)),
        ('a', 'i') | ('a', 'y') => Some((Viseme::WideA, 2, Some(Viseme::SmallI), 1)),
        ('o', 'i') | ('o', 'y') => Some((Viseme::RoundO, 2, Some(Viseme::SmallI), 1)),
        ('e', 'i') | ('e', 'h') | ('a', 'e') => Some((Viseme::MediumE, 2, None, 0)),
        ('p', 'h') => Some((Viseme::FricativeFv, 1, None, 0)),
        ('s', 'h') | ('c', 'h') | ('t', 's') | ('t', 'h') | ('d', 'z') | ('z', 'z') => {
            Some((Viseme::Gritted, 1, None, 0))
        }
        _ => None,
    }
}

fn match_single_char(c: char) -> Option<(Viseme, u32)> {
    match c {
        // Latin vowels (with common diacritics / romaji macrons).
        'a' | 'á' | 'à' | 'â' | 'ä' | 'ã' | 'ā' => Some((Viseme::WideA, 2)),
        'i' | 'y' | 'í' | 'ì' | 'î' | 'ï' | 'ī' => Some((Viseme::SmallI, 2)),
        'e' | 'é' | 'è' | 'ê' | 'ë' | 'ē' => Some((Viseme::MediumE, 2)),
        'o' | 'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ō' => Some((Viseme::RoundO, 2)),
        'u' | 'ú' | 'ù' | 'û' | 'ü' | 'ū' => Some((Viseme::TightU, 2)),
        'w' => Some((Viseme::TightU, 1)),
        // Labiodentals, bilabials, and sibilants.
        'f' | 'v' => Some((Viseme::FricativeFv, 1)),
        'm' | 'b' | 'p' => Some((Viseme::Closed, 1)),
        's' | 'z' | 'x' => Some((Viseme::Gritted, 1)),
        // Japanese Hiragana & Katakana vowels / syllables.
        'あ' | 'ぁ' | 'か' | 'が' | 'さ' | 'ざ' | 'た' | 'だ' | 'な' | 'は' | 'ば' | 'ぱ'
        | 'ま' | 'や' | 'ゃ' | 'ら' | 'わ' | 'ア' | 'ァ' | 'カ' | 'ガ' | 'サ' | 'ザ' | 'タ'
        | 'ダ' | 'ナ' | 'ハ' | 'バ' | 'パ' | 'マ' | 'ヤ' | 'ャ' | 'ラ' | 'ワ' => {
            Some((Viseme::WideA, 2))
        }
        'い' | 'ぃ' | 'き' | 'ぎ' | 'し' | 'じ' | 'ち' | 'ぢ' | 'に' | 'ひ' | 'び' | 'ぴ'
        | 'み' | 'り' | 'イ' | 'ィ' | 'キ' | 'ギ' | 'シ' | 'ジ' | 'チ' | 'ヂ' | 'ニ' | 'ヒ'
        | 'ビ' | 'ピ' | 'ミ' | 'リ' => Some((Viseme::SmallI, 2)),
        'ふ' | 'フ' => Some((Viseme::FricativeFv, 2)),
        'う' | 'ぅ' | 'く' | 'ぐ' | 'す' | 'ず' | 'つ' | 'づ' | 'ぬ' | 'ぶ' | 'ぷ' | 'む'
        | 'ゆ' | 'ゅ' | 'る' | 'ウ' | 'ゥ' | 'ク' | 'グ' | 'ス' | 'ズ' | 'ツ' | 'ヅ' | 'ヌ'
        | 'ブ' | 'プ' | 'ム' | 'ユ' | 'ュ' | 'ル' => Some((Viseme::TightU, 2)),
        'え' | 'ぇ' | 'け' | 'げ' | 'せ' | 'ぜ' | 'て' | 'で' | 'ね' | 'へ' | 'べ' | 'ぺ'
        | 'め' | 'れ' | 'エ' | 'ェ' | 'ケ' | 'ゲ' | 'セ' | 'ゼ' | 'テ' | 'デ' | 'ネ' | 'ヘ'
        | 'ベ' | 'ペ' | 'メ' | 'レ' => Some((Viseme::MediumE, 2)),
        'お' | 'ぉ' | 'こ' | 'ご' | 'そ' | 'ぞ' | 'と' | 'ど' | 'の' | 'ほ' | 'ぼ' | 'ぽ'
        | 'も' | 'よ' | 'ょ' | 'ろ' | 'を' | 'オ' | 'ォ' | 'コ' | 'ゴ' | 'ソ' | 'ゾ' | 'ト'
        | 'ド' | 'ノ' | 'ホ' | 'ボ' | 'ポ' | 'モ' | 'ヨ' | 'ョ' | 'ロ' | 'ヲ' => {
            Some((Viseme::RoundO, 2))
        }
        'ん' | 'ン' | 'っ' | 'ッ' => Some((Viseme::Closed, 1)),
        // CJK Unified Ideographs: deterministic syllabic vowel variety.
        '\u{4E00}'..='\u{9FFF}' => {
            const CJK_VOWELS: [Viseme; 5] = [
                Viseme::WideA,
                Viseme::SmallI,
                Viseme::MediumE,
                Viseme::RoundO,
                Viseme::TightU,
            ];
            let idx = ((c as u32).wrapping_mul(0x9E37_79B1) >> 24) as usize % CJK_VOWELS.len();
            Some((CJK_VOWELS[idx], 2))
        }
        _ => None,
    }
}

/// Eye aperture and expressive silhouette state for an anime character.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EyeState {
    /// Standard open anime eye with full iris and twin catchlights.
    #[default]
    Open,
    /// Mid-blink transitional half-lid squash.
    HalfBlink,
    /// Gently closed eyelid lash arc.
    Closed,
    /// Enlarged sclera with shrunken pinpoint iris and concentric shock rings.
    WideShock,
    /// Joyful upturned crescent smile eyes (`^ ^`).
    HappyArc,
    /// Narrowed, inward-slanted battle glare with intense brow shadow.
    Glare,
}

impl EyeState {
    /// All six eye state variants in canonical order.
    pub const ALL: [Self; 6] = [
        Self::Open,
        Self::HalfBlink,
        Self::Closed,
        Self::WideShock,
        Self::HappyArc,
        Self::Glare,
    ];
}

/// Eyebrow pose conveying character mood and attitude.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BrowMood {
    /// Relaxed, gently arched neutral brows.
    #[default]
    Neutral,
    /// Steep inward-slanted battle brows with furrow lines.
    Fierce,
    /// Inner ends lifted in concern or hesitation.
    Worried,
    /// High-lifted arched brows for surprise or shock.
    Surprised,
    /// Asymmetric confident smirk (one brow lowered, one arched).
    Smirk,
}

impl BrowMood {
    /// All five eyebrow mood variants in canonical order.
    pub const ALL: [Self; 5] = [
        Self::Neutral,
        Self::Fierce,
        Self::Worried,
        Self::Surprised,
        Self::Smirk,
    ];
}

/// Complete snapshot of an anime character's facial expression at a single frame.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FacialExpression {
    /// Active mouth viseme.
    pub viseme: Viseme,
    /// Active eye state.
    pub eyes: EyeState,
    /// Active eyebrow mood.
    pub brows: BrowMood,
    /// Render stylized manga cheek blush glow and hatch lines.
    pub blush: bool,
    /// Render iconic glossy anime temple sweat-drop.
    pub sweat_drop: bool,
    /// Render luminous four-point anime eye sparkle / battle glint.
    pub eye_glint: bool,
}

impl FacialExpression {
    /// Construct a neutral default facial expression.
    #[inline]
    pub const fn new() -> Self {
        Self {
            viseme: Viseme::Closed,
            eyes: EyeState::Open,
            brows: BrowMood::Neutral,
            blush: false,
            sweat_drop: false,
            eye_glint: false,
        }
    }

    /// Builder helper setting [`Self::viseme`].
    #[inline]
    pub const fn with_viseme(mut self, viseme: Viseme) -> Self {
        self.viseme = viseme;
        self
    }

    /// Builder helper setting [`Self::eyes`].
    #[inline]
    pub const fn with_eyes(mut self, eyes: EyeState) -> Self {
        self.eyes = eyes;
        self
    }

    /// Builder helper setting [`Self::brows`].
    #[inline]
    pub const fn with_brows(mut self, brows: BrowMood) -> Self {
        self.brows = brows;
        self
    }

    /// Builder helper setting [`Self::blush`].
    #[inline]
    pub const fn with_blush(mut self, blush: bool) -> Self {
        self.blush = blush;
        self
    }

    /// Builder helper setting [`Self::sweat_drop`].
    #[inline]
    pub const fn with_sweat_drop(mut self, sweat_drop: bool) -> Self {
        self.sweat_drop = sweat_drop;
        self
    }

    /// Builder helper setting [`Self::eye_glint`].
    #[inline]
    pub const fn with_eye_glint(mut self, eye_glint: bool) -> Self {
        self.eye_glint = eye_glint;
        self
    }
}

/// Explicit eye-state override covering the half-open frame range `[start_frame, end_frame)`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EyeOverride {
    /// First timeline frame where [`Self::state`] applies (inclusive).
    pub start_frame: u64,
    /// Timeline frame where the override ends (exclusive).
    pub end_frame: u64,
    /// Forced eye state during `[start_frame, end_frame)`.
    pub state: EyeState,
}

impl EyeOverride {
    /// Construct an eye override over `[start_frame, end_frame)`.
    #[inline]
    pub const fn new(start_frame: u64, end_frame: u64, state: EyeState) -> Self {
        Self {
            start_frame,
            end_frame,
            state,
        }
    }

    /// Returns `true` when `frame` falls inside `[start_frame, end_frame)`.
    #[inline]
    pub const fn contains(&self, frame: u64) -> bool {
        frame >= self.start_frame && frame < self.end_frame
    }
}

/// A frame-stamped [`BrowMood`] keyframe on a [`BlinkTrack`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowKey {
    /// Timeline frame where [`Self::mood`] takes effect.
    pub frame: u64,
    /// Eyebrow mood held from [`Self::frame`] onward.
    pub mood: BrowMood,
}

impl BrowKey {
    /// Construct an eyebrow mood keyframe at `frame`.
    #[inline]
    pub const fn new(frame: u64, mood: BrowMood) -> Self {
        Self { frame, mood }
    }
}

/// Deterministic natural anime blink scheduler with explicit eye overrides and
/// eyebrow mood keyframes.
///
/// Each blink cycle spans [`Self::interval_frames`] frames and places one
/// organic, seed-jittered blink lasting [`Self::blink_duration_frames`] frames
/// (default `4`: `HalfBlink -> Closed -> Closed -> HalfBlink -> Open`).
/// Explicit [`Self::eye_overrides`] always take precedence over automatic blinks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlinkTrack {
    /// Nominal spacing in frames between automatic blinks (e.g., `72` @ 24fps).
    /// Setting `0` disables automatic blinking while preserving explicit overrides.
    pub interval_frames: u32,
    /// Duration of each automatic blink in frames (defaults to `4`).
    pub blink_duration_frames: u32,
    /// Deterministic seed driving organic timing jitter across blink cycles.
    pub seed: u64,
    /// Explicit `[start_frame, end_frame)` eye overrides (later entries win on overlap).
    pub eye_overrides: Vec<EyeOverride>,
    /// Chronologically sorted eyebrow mood keyframes.
    pub brow_keys: Vec<BrowKey>,
}

impl Default for BlinkTrack {
    fn default() -> Self {
        Self::new(72, 0xB11A_C0DE)
    }
}

impl BlinkTrack {
    /// Create a deterministic blink track with `interval_frames` nominal cycle
    /// spacing, 4-frame anime blinks, and jitter `seed`.
    pub fn new(interval_frames: u32, seed: u64) -> Self {
        Self {
            interval_frames,
            blink_duration_frames: 4,
            seed,
            eye_overrides: Vec::new(),
            brow_keys: Vec::new(),
        }
    }

    /// Builder helper overriding [`Self::blink_duration_frames`].
    #[inline]
    pub const fn with_blink_duration(mut self, blink_duration_frames: u32) -> Self {
        self.blink_duration_frames = blink_duration_frames;
        self
    }

    /// Builder helper appending an explicit [`EyeState`] override over `[start, end)`.
    pub fn with_eye_override(mut self, start: u64, end: u64, state: EyeState) -> Self {
        self.push_eye_override(start, end, state);
        self
    }

    /// Append an explicit [`EyeState`] override over `[start, end)`.
    pub fn push_eye_override(&mut self, start: u64, end: u64, state: EyeState) -> &mut Self {
        self.eye_overrides.push(EyeOverride::new(start, end, state));
        self
    }

    /// Builder helper inserting or replacing a [`BrowMood`] keyframe at `frame`.
    pub fn with_brow_key(mut self, frame: u64, mood: BrowMood) -> Self {
        self.push_brow_key(frame, mood);
        self
    }

    /// Insert or replace a [`BrowMood`] keyframe at `frame`, keeping keys sorted.
    pub fn push_brow_key(&mut self, frame: u64, mood: BrowMood) -> &mut Self {
        match self.brow_keys.binary_search_by_key(&frame, |k| k.frame) {
            Ok(idx) => self.brow_keys[idx].mood = mood,
            Err(idx) => self.brow_keys.insert(idx, BrowKey::new(frame, mood)),
        }
        self
    }

    /// Sample the deterministic [`EyeState`] at `frame`.
    pub fn sample_eyes(&self, frame: u64) -> EyeState {
        // Explicit overrides take precedence (latest authored override wins).
        for ov in self.eye_overrides.iter().rev() {
            if ov.contains(frame) {
                return ov.state;
            }
        }

        if self.interval_frames == 0 || self.blink_duration_frames == 0 {
            return EyeState::Open;
        }

        let dur = u64::from(self.blink_duration_frames);
        let min_interval = dur.saturating_add(2);
        let interval = u64::from(self.interval_frames).max(min_interval);

        let cycle = frame / interval;
        let local = frame % interval;

        let slack = interval.saturating_sub(dur);
        let margin = if slack == 0 {
            0
        } else {
            (slack / 4).clamp(1, slack)
        };
        let span = slack.saturating_sub(margin);
        let jitter = (hash_unit(self.seed, cycle) * (span as f32)) as u64;
        let blink_start = margin.saturating_add(jitter.min(span));

        if local < blink_start || local >= blink_start.saturating_add(dur) {
            return EyeState::Open;
        }

        let offset = local - blink_start;
        match dur {
            1 => EyeState::Closed,
            2 => {
                if offset == 0 {
                    EyeState::Closed
                } else {
                    EyeState::HalfBlink
                }
            }
            _ => {
                if offset == 0 || offset == dur - 1 {
                    EyeState::HalfBlink
                } else {
                    EyeState::Closed
                }
            }
        }
    }

    /// Sample the stepped [`BrowMood`] at `frame`.
    ///
    /// Returns [`BrowMood::Neutral`] before the first brow keyframe or when empty.
    pub fn sample_brows(&self, frame: u64) -> BrowMood {
        if self.brow_keys.is_empty() {
            return BrowMood::Neutral;
        }
        let is_sorted = self.brow_keys.windows(2).all(|w| w[0].frame <= w[1].frame);
        if is_sorted {
            let idx = self.brow_keys.partition_point(|k| k.frame <= frame);
            if idx == 0 {
                BrowMood::Neutral
            } else {
                self.brow_keys[idx - 1].mood
            }
        } else {
            self.brow_keys
                .iter()
                .filter(|k| k.frame <= frame)
                .max_by_key(|k| k.frame)
                .map_or(BrowMood::Neutral, |k| k.mood)
        }
    }

    /// Combine eye blinks, eyebrow mood, and an optional [`LipSyncTrack`] into a
    /// [`FacialExpression`] for `frame`.
    pub fn sample_expression(
        &self,
        frame: u64,
        lip_sync: Option<&LipSyncTrack>,
    ) -> FacialExpression {
        FacialExpression {
            viseme: lip_sync.map_or(Viseme::Closed, |track| track.sample(frame)),
            eyes: self.sample_eyes(frame),
            brows: self.sample_brows(frame),
            blush: false,
            sweat_drop: false,
            eye_glint: false,
        }
    }
}

/// Configurable colors and facial proportions for [`AnimeFaceRig`].
///
/// Paint-only configuration struct (not serialized because [`Color`] is a
/// runtime paint value).
#[derive(Clone, Debug, PartialEq)]
pub struct AnimeFaceStyle {
    /// Primary iris cel color.
    pub eye_color: Color,
    /// Luminous lower-iris bounce light / highlight color.
    pub iris_highlight: Color,
    /// Sclera (eye white) fill color.
    pub sclera_color: Color,
    /// Soft skin shadow tone used for eyelid shading, lower lip ticks, and blush base.
    pub skin_shadow: Color,
    /// Deep interior mouth cavity color.
    pub mouth_interior: Color,
    /// Warm tongue cel fill color.
    pub tongue_color: Color,
    /// Bright ivory teeth fill color.
    pub teeth_color: Color,
    /// Crisp dark anime ink contour style.
    pub ink: InkOutline,
    /// Center-to-center horizontal spacing between left and right eyes in local units.
    pub eye_spacing: f32,
    /// Nominal `(width, height)` of a single open eye in local units.
    pub eye_size: Vec2,
    /// Center offset of the mouth relative to the eye-bridge origin `(0, 0)`.
    pub mouth_offset: Vec2,
    /// Uniform scale multiplier applied to mouth geometry.
    pub mouth_scale: f32,
}

impl Default for AnimeFaceStyle {
    fn default() -> Self {
        Self {
            eye_color: crate::style::FACE_EYE,
            iris_highlight: crate::style::FACE_IRIS_HIGHLIGHT,
            sclera_color: crate::style::FACE_SCLERA,
            skin_shadow: crate::style::FACE_SKIN_SHADOW,
            mouth_interior: crate::style::FACE_MOUTH_INTERIOR,
            tongue_color: crate::style::FACE_TONGUE,
            teeth_color: crate::style::FACE_TEETH,
            ink: InkOutline::new(crate::style::FACE_INK, 2.4),
            eye_spacing: 46.0,
            eye_size: Vec2::new(22.0, 26.0),
            mouth_offset: Vec2::new(0.0, 34.0),
            mouth_scale: 1.0,
        }
    }
}

/// Expressive vector anime face cel rig projecting any [`FacialExpression`]
/// into a layered [`CelFrame`] or directly onto a [`Canvas`].
///
/// The face is authored in local y-down units with `(0.0, 0.0)` centered on the
/// nose bridge between the eyes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimeFaceRig {
    /// Visual palette and geometric proportions for this face rig.
    pub style: AnimeFaceStyle,
}

impl AnimeFaceRig {
    /// Construct a face rig using the given [`AnimeFaceStyle`].
    #[inline]
    pub const fn new(style: AnimeFaceStyle) -> Self {
        Self { style }
    }

    /// Builder helper replacing [`Self::style`].
    #[inline]
    pub fn with_style(mut self, style: AnimeFaceStyle) -> Self {
        self.style = style;
        self
    }

    /// Build a vector [`CelFrame`] representing `expr` (blush, eyes, brows,
    /// mouth viseme, and optional sweat-drop).
    pub fn build_cel(&self, expr: FacialExpression) -> CelFrame {
        let m = FaceMetrics::from_style(&self.style);
        let mut frame = CelFrame::new();

        if expr.blush {
            push_blush(&mut frame, &self.style, &m);
        }

        for side in [-1.0_f32, 1.0_f32] {
            push_eye(&mut frame, &self.style, &m, side, expr.eyes, expr.eye_glint);
        }

        for side in [-1.0_f32, 1.0_f32] {
            push_brow(&mut frame, &self.style, &m, side, expr.brows);
        }

        if expr.brows == BrowMood::Fierce {
            push_fierce_furrows(&mut frame, &self.style, &m);
        }

        push_mouth(&mut frame, &self.style, &m, expr.viseme);

        if expr.sweat_drop {
            push_sweat_drop(&mut frame, &self.style, &m);
        }

        frame
    }

    /// Paint `expr` directly onto `canvas` with `opacity` and optional `tint`.
    pub fn paint(
        &self,
        expr: FacialExpression,
        canvas: &mut Canvas,
        opacity: f32,
        tint: Option<Color>,
    ) {
        self.build_cel(expr).paint(canvas, opacity, tint);
    }
}

struct FaceMetrics {
    half_spacing: f32,
    eye_w: f32,
    eye_h: f32,
    mouth_center: Vec2,
    mouth_scale: f32,
    ink_w: f32,
}

impl FaceMetrics {
    fn from_style(style: &AnimeFaceStyle) -> Self {
        let eye_spacing = finite_pos(style.eye_spacing, 46.0);
        let eye_w = finite_pos(style.eye_size.x, 22.0);
        let eye_h = finite_pos(style.eye_size.y, 26.0);
        let mouth_center = Vec2::new(
            finite_or(style.mouth_offset.x, 0.0),
            finite_or(style.mouth_offset.y, 34.0),
        );
        let mouth_scale = finite_pos(style.mouth_scale, 1.0);
        let ink_w = finite_pos(style.ink.width, 2.4);
        Self {
            half_spacing: eye_spacing * 0.5,
            eye_w,
            eye_h,
            mouth_center,
            mouth_scale,
            ink_w,
        }
    }
}

#[inline]
fn finite_pos(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v > 1.0e-3 {
        v
    } else {
        fallback
    }
}

#[inline]
fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

#[inline]
fn darken_color(color: Color, factor: f32) -> Color {
    lerp_color(
        color,
        crate::style::FACE_DARKEN_TARGET.with_alpha(color.a),
        factor,
    )
}

#[inline]
fn ink_with_width(ink: InkOutline, width: f32) -> InkOutline {
    InkOutline::new(ink.color, width.max(0.5))
        .with_cap(ink.cap)
        .with_join(ink.join)
}

fn push_blush(frame: &mut CelFrame, style: &AnimeFaceStyle, m: &FaceMetrics) {
    let glow_color = scale_alpha(
        lerp_color(style.skin_shadow, crate::style::FACE_BLUSH_GLOW, 0.65),
        0.48,
    );
    let hatch_ink = InkOutline::new(crate::style::FACE_BLUSH_HATCH, (m.ink_w * 0.55).max(0.8));

    for side in [-1.0_f32, 1.0_f32] {
        let cx = side * (m.half_spacing + m.eye_w * 0.22);
        let cy = m.eye_h * 0.68;
        let rx = m.eye_w * 0.54;
        let ry = m.eye_h * 0.24;

        frame.push_shape(CelShape::new(Path::ellipse([cx, cy], [rx, ry])).with_fill(glow_color));

        // Three iconic slanted anime manga blush hatch lines.
        for k in [-1_i32, 0, 1] {
            let ox = cx + (k as f32) * (rx * 0.44);
            let top = [ox + side * 2.2, cy - ry * 0.62];
            let bot = [ox - side * 2.2, cy + ry * 0.62];
            frame.push_shape(CelShape::new(Path::line(top, bot)).with_outline(hatch_ink));
        }
    }
}

fn push_eye(
    frame: &mut CelFrame,
    style: &AnimeFaceStyle,
    m: &FaceMetrics,
    side: f32,
    state: EyeState,
    glint: bool,
) {
    let cx = side * m.half_spacing;
    let hw = m.eye_w * 0.5;
    let hh = m.eye_h * 0.5;

    match state {
        EyeState::Open => {
            let sclera = almond_eye_path(cx, 0.0, hw, hh, side, 0.0);
            let upper_shadow = Path::ellipse([cx, -hh * 0.62], [hw * 1.15, hh * 0.52]);
            frame.push_shape(
                CelShape::new(sclera)
                    .with_fill(style.sclera_color)
                    .with_cel_shadow(upper_shadow, scale_alpha(style.skin_shadow, 0.65)),
            );

            push_iris_and_pupil(
                frame,
                style,
                m,
                Vec2::new(cx, hh * 0.06),
                Vec2::new(hw * 0.64, hh * 0.76),
                side,
                glint,
            );

            // Heavy tapered upper lash arch with upturned anime wing flick.
            let lash_band = upper_lash_band_path(cx, 0.0, hw, hh, side, m.ink_w * 1.55);
            frame.push_shape(CelShape::new(lash_band).with_fill(style.ink.color));

            // Delicate lower lash curve.
            let mut lower = Path::builder();
            lower
                .move_to([cx - side * hw * 0.58, hh * 0.76])
                .quad_to([cx, hh * 0.96], [cx + side * hw * 0.68, hh * 0.66]);
            frame.push_shape(
                CelShape::new(lower.build())
                    .with_outline(ink_with_width(style.ink, m.ink_w * 0.55)),
            );

            // Subtle upper eyelid crease.
            let mut crease = Path::builder();
            crease
                .move_to([cx - side * hw * 0.66, -hh * 1.02])
                .quad_to([cx, -hh * 1.24], [cx + side * hw * 0.72, -hh * 0.96]);
            frame.push_shape(
                CelShape::new(crease.build())
                    .with_outline(ink_with_width(style.ink, m.ink_w * 0.42)),
            );
        }
        EyeState::HalfBlink => {
            let squashed_h = hh * 0.46;
            let cy = hh * 0.14;
            let sclera = almond_eye_path(cx, cy, hw * 0.98, squashed_h, side, 0.0);
            let lid_shadow =
                Path::ellipse([cx, cy - squashed_h * 0.48], [hw * 1.1, squashed_h * 0.62]);
            frame.push_shape(
                CelShape::new(sclera)
                    .with_fill(style.sclera_color)
                    .with_cel_shadow(lid_shadow, scale_alpha(style.skin_shadow, 0.85)),
            );

            push_iris_and_pupil(
                frame,
                style,
                m,
                Vec2::new(cx, cy + squashed_h * 0.08),
                Vec2::new(hw * 0.56, squashed_h * 0.72),
                side,
                glint,
            );

            // Heavy lowered upper lid bar.
            let mut lid = Path::builder();
            lid.move_to([cx - side * hw * 1.04, cy - squashed_h * 0.18])
                .quad_to(
                    [cx, cy - squashed_h * 0.68],
                    [cx + side * hw * 1.12, cy - squashed_h * 0.34],
                );
            frame.push_shape(
                CelShape::new(lid.build()).with_outline(ink_with_width(style.ink, m.ink_w * 1.6)),
            );

            // Lower rim stroke.
            let mut lower = Path::builder();
            lower
                .move_to([cx - side * hw * 0.56, cy + squashed_h * 0.74])
                .quad_to(
                    [cx, cy + squashed_h * 0.94],
                    [cx + side * hw * 0.66, cy + squashed_h * 0.64],
                );
            frame.push_shape(
                CelShape::new(lower.build()).with_outline(ink_with_width(style.ink, m.ink_w * 0.5)),
            );
        }
        EyeState::Closed => {
            let cy = hh * 0.22;
            // Soft downward-bowed closed eyelash curve.
            let mut lash = Path::builder();
            lash.move_to([cx - side * hw * 0.92, cy - hh * 0.10])
                .cubic_to(
                    [cx - side * hw * 0.32, cy + hh * 0.34],
                    [cx + side * hw * 0.36, cy + hh * 0.34],
                    [cx + side * hw * 1.02, cy - hh * 0.16],
                );
            frame.push_shape(
                CelShape::new(lash.build()).with_outline(ink_with_width(style.ink, m.ink_w * 1.45)),
            );

            // Soft under-lid crease shadow.
            let mut shadow_line = Path::builder();
            shadow_line
                .move_to([cx - side * hw * 0.54, cy + hh * 0.26])
                .quad_to(
                    [cx, cy + hh * 0.42],
                    [cx + side * hw * 0.54, cy + hh * 0.22],
                );
            frame.push_shape(
                CelShape::new(shadow_line.build())
                    .with_outline(InkOutline::new(style.skin_shadow, (m.ink_w * 0.7).max(0.8))),
            );
        }
        EyeState::WideShock => {
            let sw = hw * 1.12;
            let sh = hh * 1.16;
            let sclera = Path::ellipse([cx, 0.0], [sw, sh]);
            frame.push_shape(
                CelShape::new(sclera)
                    .with_fill(style.sclera_color)
                    .with_outline(ink_with_width(style.ink, m.ink_w * 1.15)),
            );

            // Shrunken trembling iris & concentric anime shock rings.
            let irx = hw * 0.30;
            let iry = hh * 0.34;
            frame.push_shape(
                CelShape::new(Path::ellipse([cx, 0.0], [irx, iry]))
                    .with_fill(style.eye_color)
                    .with_outline(ink_with_width(style.ink, m.ink_w * 0.65)),
            );
            frame.push_shape(
                CelShape::new(Path::ellipse([cx, 0.0], [irx * 0.48, iry * 0.48]))
                    .with_fill(style.ink.color),
            );
            frame.push_shape(
                CelShape::new(Path::ellipse(
                    [cx - irx * 0.35, -iry * 0.35],
                    [irx * 0.22, iry * 0.22],
                ))
                .with_fill(Color::WHITE),
            );

            // Two concentric shock rings radiating around the contracted iris.
            let ring_ink = ink_with_width(style.ink, m.ink_w * 0.42);
            frame.push_shape(
                CelShape::new(Path::ellipse([cx, 0.0], [irx * 1.65, iry * 1.65]))
                    .with_outline(ring_ink),
            );
            frame.push_shape(
                CelShape::new(Path::ellipse([cx, 0.0], [irx * 2.25, iry * 2.25])).with_outline(
                    InkOutline::new(
                        scale_alpha(style.ink.color, 0.55),
                        (m.ink_w * 0.35).max(0.5),
                    ),
                ),
            );

            if glint {
                push_eye_glint(frame, cx, 0.0, hw * 0.52);
            }
        }
        EyeState::HappyArc => {
            let cy = hh * 0.14;
            // Joyful upturned `^` crescent smile arc.
            let mut arc = Path::builder();
            arc.move_to([cx - side * hw * 0.92, cy + hh * 0.18])
                .cubic_to(
                    [cx - side * hw * 0.36, cy - hh * 0.68],
                    [cx + side * hw * 0.36, cy - hh * 0.68],
                    [cx + side * hw * 0.98, cy + hh * 0.14],
                );
            frame.push_shape(
                CelShape::new(arc.build()).with_outline(ink_with_width(style.ink, m.ink_w * 1.65)),
            );

            // Cheerful cheek-push accent underline.
            let mut under = Path::builder();
            under
                .move_to([cx - side * hw * 0.45, cy + hh * 0.26])
                .quad_to(
                    [cx, cy + hh * 0.08],
                    [cx + side * hw * 0.45, cy + hh * 0.24],
                );
            frame.push_shape(CelShape::new(under.build()).with_outline(InkOutline::new(
                style.skin_shadow,
                (m.ink_w * 0.65).max(0.8),
            )));
        }
        EyeState::Glare => {
            let gh = hh * 0.52;
            let slant = hh * 0.24;
            let sclera = almond_eye_path(cx, 0.0, hw * 1.04, gh, side, slant);
            let shadow = Path::ellipse([cx, -gh * 0.56], [hw * 1.2, gh * 0.68]);
            frame.push_shape(
                CelShape::new(sclera)
                    .with_fill(style.sclera_color)
                    .with_cel_shadow(shadow, scale_alpha(style.ink.color, 0.24)),
            );

            push_iris_and_pupil(
                frame,
                style,
                m,
                Vec2::new(cx - side * hw * 0.05, gh * 0.04),
                Vec2::new(hw * 0.52, gh * 0.78),
                side,
                glint,
            );

            // Sharp inward-slanted battle lid lash.
            let mut top_lash = Path::builder();
            top_lash
                .move_to([cx - side * hw * 1.08, -gh * 0.18 + slant])
                .line_to([cx + side * hw * 1.12, -gh * 0.78 - slant * 0.45]);
            frame.push_shape(
                CelShape::new(top_lash.build())
                    .with_outline(ink_with_width(style.ink, m.ink_w * 1.85)),
            );

            // Crisp lower tension rim.
            let mut bot_lash = Path::builder();
            bot_lash
                .move_to([cx - side * hw * 0.78, gh * 0.68 + slant * 0.25])
                .quad_to([cx, gh * 0.92], [cx + side * hw * 0.84, gh * 0.44]);
            frame.push_shape(
                CelShape::new(bot_lash.build())
                    .with_outline(ink_with_width(style.ink, m.ink_w * 0.75)),
            );
        }
    }
}

fn push_iris_and_pupil(
    frame: &mut CelFrame,
    style: &AnimeFaceStyle,
    m: &FaceMetrics,
    center: Vec2,
    radii: Vec2,
    side: f32,
    glint: bool,
) {
    let cx = center.x;
    let cy = center.y;
    let rx = radii.x;
    let ry = radii.y;
    let iris_top = darken_color(style.eye_color, 0.52);
    let iris_grad = CelPaint::linear(
        Vec2::new(cx, cy - ry),
        Vec2::new(cx, cy + ry),
        vec![
            GradientStop::new(0.0, iris_top),
            GradientStop::new(0.55, style.eye_color),
            GradientStop::new(1.0, style.iris_highlight),
        ],
    );

    let lower_glow = Path::ellipse([cx, cy + ry * 0.48], [rx * 0.72, ry * 0.36]);
    frame.push_shape(
        CelShape::new(Path::ellipse([cx, cy], [rx, ry]))
            .with_gradient(iris_grad)
            .with_rim_highlight(lower_glow, scale_alpha(style.iris_highlight, 0.72))
            .with_outline(ink_with_width(style.ink, m.ink_w * 0.55)),
    );

    // Deep centered pupil.
    frame.push_shape(
        CelShape::new(Path::ellipse([cx, cy + ry * 0.04], [rx * 0.46, ry * 0.48]))
            .with_fill(style.ink.color),
    );

    // Twin anime catchlights (large upper-left, pinpoint lower-right).
    let primary_c = [cx - rx * 0.34, cy - ry * 0.36];
    let secondary_c = [cx + side * rx * 0.32, cy + ry * 0.34];
    frame.push_shape(
        CelShape::new(Path::ellipse(primary_c, [rx * 0.28, ry * 0.24])).with_fill(Color::WHITE),
    );
    frame.push_shape(
        CelShape::new(Path::ellipse(secondary_c, [rx * 0.13, ry * 0.12])).with_fill(Color::WHITE),
    );

    if glint {
        push_eye_glint(frame, cx, cy, rx.max(ry) * 1.15);
    }
}

fn push_eye_glint(frame: &mut CelFrame, cx: f32, cy: f32, radius: f32) {
    let r = radius.max(2.0);
    let inner = r * 0.18;
    let star = Path::polygon(&[
        [cx, cy - r],
        [cx + inner, cy - inner],
        [cx + r, cy],
        [cx + inner, cy + inner],
        [cx, cy + r],
        [cx - inner, cy + inner],
        [cx - r, cy],
        [cx - inner, cy - inner],
    ]);
    frame.push_shape(CelShape::new(star).with_fill(crate::style::FACE_SPECULAR_WHITE));
}

fn almond_eye_path(cx: f32, cy: f32, hw: f32, hh: f32, side: f32, inner_drop: f32) -> Path {
    let inner_x = cx - side * hw;
    let outer_x = cx + side * hw;
    let mut b = Path::builder();
    b.move_to([inner_x, cy + hh * 0.08 + inner_drop])
        .cubic_to(
            [cx - side * hw * 0.35, cy - hh * 1.08 + inner_drop * 0.4],
            [cx + side * hw * 0.45, cy - hh * 1.06],
            [outer_x, cy - hh * 0.08],
        )
        .cubic_to(
            [cx + side * hw * 0.48, cy + hh * 1.02],
            [cx - side * hw * 0.38, cy + hh * 0.98 + inner_drop * 0.3],
            [inner_x, cy + hh * 0.08 + inner_drop],
        )
        .close();
    b.build()
}

fn upper_lash_band_path(cx: f32, cy: f32, hw: f32, hh: f32, side: f32, thickness: f32) -> Path {
    let inner_x = cx - side * hw * 1.04;
    let outer_x = cx + side * hw * 1.14;
    let wing_x = cx + side * hw * 1.24;
    let mut b = Path::builder();
    b.move_to([inner_x, cy + hh * 0.02])
        .cubic_to(
            [cx - side * hw * 0.35, cy - hh * 1.16 - thickness],
            [cx + side * hw * 0.48, cy - hh * 1.14 - thickness * 1.15],
            [wing_x, cy - hh * 0.34 - thickness * 0.3],
        )
        .line_to([outer_x, cy - hh * 0.06])
        .cubic_to(
            [cx + side * hw * 0.44, cy - hh * 0.92],
            [cx - side * hw * 0.34, cy - hh * 0.94],
            [inner_x, cy + hh * 0.02],
        )
        .close();
    b.build()
}

fn push_brow(
    frame: &mut CelFrame,
    style: &AnimeFaceStyle,
    m: &FaceMetrics,
    side: f32,
    mood: BrowMood,
) {
    let cx = side * m.half_spacing;
    let hw = m.eye_w * 0.62;
    let base_y = -m.eye_h * 0.84;

    let inner_x = cx - side * hw;
    let outer_x = cx + side * hw * 1.08;

    let (p0, ctrl, p1, width_mul) = match mood {
        BrowMood::Neutral => (
            [inner_x, base_y + 1.5],
            [cx, base_y - 4.5],
            [outer_x, base_y + 0.5],
            0.95,
        ),
        BrowMood::Fierce => (
            [inner_x, base_y + m.eye_h * 0.24],
            [cx - side * hw * 0.12, base_y + m.eye_h * 0.04],
            [outer_x, base_y - m.eye_h * 0.18],
            1.35,
        ),
        BrowMood::Worried => (
            [inner_x, base_y - m.eye_h * 0.16],
            [cx, base_y - m.eye_h * 0.02],
            [outer_x, base_y + m.eye_h * 0.18],
            0.9,
        ),
        BrowMood::Surprised => (
            [inner_x, base_y - m.eye_h * 0.18],
            [cx, base_y - m.eye_h * 0.46],
            [outer_x, base_y - m.eye_h * 0.14],
            0.95,
        ),
        BrowMood::Smirk => {
            if side < 0.0 {
                // Confident lowered brow on viewer's left.
                (
                    [inner_x, base_y + m.eye_h * 0.10],
                    [cx, base_y + m.eye_h * 0.02],
                    [outer_x, base_y - m.eye_h * 0.04],
                    1.1,
                )
            } else {
                // Cocked high brow on viewer's right.
                (
                    [inner_x, base_y - m.eye_h * 0.04],
                    [cx, base_y - m.eye_h * 0.36],
                    [outer_x, base_y - m.eye_h * 0.08],
                    1.05,
                )
            }
        }
    };

    let mut b = Path::builder();
    b.move_to(p0).quad_to(ctrl, p1);
    frame.push_shape(
        CelShape::new(b.build())
            .with_outline(ink_with_width(style.ink, m.ink_w * width_mul).with_cap(Cap::Round)),
    );
}

fn push_fierce_furrows(frame: &mut CelFrame, style: &AnimeFaceStyle, m: &FaceMetrics) {
    let y0 = -m.eye_h * 0.72;
    let y1 = -m.eye_h * 0.42;
    let furrow_ink = ink_with_width(style.ink, m.ink_w * 0.58);
    for side in [-1.0_f32, 1.0_f32] {
        let x = side * (m.half_spacing * 0.16).max(2.5);
        frame.push_shape(
            CelShape::new(Path::line([x * 1.15, y0], [x * 0.75, y1])).with_outline(furrow_ink),
        );
    }
}

fn push_mouth(frame: &mut CelFrame, style: &AnimeFaceStyle, m: &FaceMetrics, viseme: Viseme) {
    let cx = m.mouth_center.x;
    let cy = m.mouth_center.y;
    let mw = 18.0 * m.mouth_scale;
    let mh = 14.0 * m.mouth_scale;
    let outline = ink_with_width(style.ink, m.ink_w * 0.92).with_join(Join::Round);

    match viseme {
        Viseme::Closed => {
            let mut lip = Path::builder();
            lip.move_to([cx - mw * 0.62, cy - mh * 0.04]).cubic_to(
                [cx - mw * 0.22, cy + mh * 0.10],
                [cx + mw * 0.22, cy + mh * 0.10],
                [cx + mw * 0.62, cy - mh * 0.04],
            );
            frame.push_shape(CelShape::new(lip.build()).with_outline(outline));

            // Subtle anime lower-lip shadow tick.
            let tick = Path::line(
                [cx - mw * 0.18, cy + mh * 0.24],
                [cx + mw * 0.18, cy + mh * 0.24],
            );
            frame.push_shape(CelShape::new(tick).with_outline(InkOutline::new(
                style.skin_shadow,
                (m.ink_w * 0.55).max(0.7),
            )));
        }
        Viseme::SmallI => {
            let rx = mw * 0.74;
            let ry = mh * 0.24;
            let silhouette = anime_mouth_arch(cx, cy, rx, ry, 0.12);
            let upper_teeth = Path::ellipse([cx, cy - ry * 0.82], [rx * 0.86, ry * 0.65]);
            frame.push_shape(
                CelShape::new(silhouette)
                    .with_fill(style.mouth_interior)
                    .with_rim_highlight(upper_teeth, style.teeth_color)
                    .with_outline(outline),
            );
        }
        Viseme::MediumE => {
            let rx = mw * 0.84;
            let ry = mh * 0.54;
            let silhouette = anime_mouth_arch(cx, cy, rx, ry, 0.18);
            let tongue = Path::ellipse([cx, cy + ry * 0.68], [rx * 0.72, ry * 0.58]);
            let upper_teeth = Path::ellipse([cx, cy - ry * 0.86], [rx * 0.88, ry * 0.46]);
            frame.push_shape(
                CelShape::new(silhouette)
                    .with_fill(style.mouth_interior)
                    .with_cel_shadow(tongue, style.tongue_color)
                    .with_rim_highlight(upper_teeth, style.teeth_color)
                    .with_outline(outline),
            );
        }
        Viseme::WideA => {
            let rx = mw * 0.96;
            let ry = mh * 1.06;
            let silhouette = anime_mouth_arch(cx, cy + ry * 0.12, rx, ry, 0.24);
            let tongue = Path::ellipse([cx, cy + ry * 0.72], [rx * 0.78, ry * 0.62]);
            let upper_teeth = Path::ellipse([cx, cy - ry * 0.68], [rx * 0.92, ry * 0.42]);
            frame.push_shape(
                CelShape::new(silhouette)
                    .with_fill(style.mouth_interior)
                    .with_cel_shadow(tongue, style.tongue_color)
                    .with_rim_highlight(upper_teeth, style.teeth_color)
                    .with_outline(ink_with_width(style.ink, m.ink_w * 1.02)),
            );
        }
        Viseme::RoundO => {
            let rx = mw * 0.54;
            let ry = mh * 0.74;
            let silhouette = Path::ellipse([cx, cy + mh * 0.08], [rx, ry]);
            let tongue = Path::ellipse([cx, cy + ry * 0.78], [rx * 0.74, ry * 0.52]);
            frame.push_shape(
                CelShape::new(silhouette)
                    .with_fill(style.mouth_interior)
                    .with_cel_shadow(tongue, style.tongue_color)
                    .with_outline(outline),
            );
        }
        Viseme::TightU => {
            let rx = mw * 0.34;
            let ry = mh * 0.40;
            let silhouette = Path::ellipse([cx, cy + mh * 0.04], [rx, ry]);
            let inner_tongue = Path::ellipse([cx, cy + ry * 0.68], [rx * 0.65, ry * 0.46]);
            frame.push_shape(
                CelShape::new(silhouette)
                    .with_fill(style.mouth_interior)
                    .with_cel_shadow(inner_tongue, style.tongue_color)
                    .with_outline(outline),
            );

            // Subtle pursed corner dimple.
            let dimple = Path::line(
                [cx + rx * 1.32, cy - ry * 0.22],
                [cx + rx * 1.46, cy + ry * 0.24],
            );
            frame.push_shape(CelShape::new(dimple).with_outline(InkOutline::new(
                style.skin_shadow,
                (m.ink_w * 0.52).max(0.7),
            )));
        }
        Viseme::FricativeFv => {
            let rx = mw * 0.86;
            let ry = mh * 0.34;
            let silhouette = anime_mouth_arch(cx, cy, rx, ry, 0.06);
            // Prominent upper teeth biting gently over the lower lip line.
            let upper_teeth = Path::ellipse([cx, cy - ry * 0.34], [rx * 0.88, ry * 0.84]);
            frame.push_shape(
                CelShape::new(silhouette)
                    .with_fill(style.mouth_interior)
                    .with_rim_highlight(upper_teeth, style.teeth_color)
                    .with_outline(outline),
            );

            // Crisp lower-lip tuck curve beneath the teeth.
            let mut lip_tuck = Path::builder();
            lip_tuck
                .move_to([cx - rx * 0.82, cy + ry * 0.55])
                .quad_to([cx, cy + ry * 0.16], [cx + rx * 0.82, cy + ry * 0.55]);
            frame.push_shape(
                CelShape::new(lip_tuck.build())
                    .with_outline(ink_with_width(style.ink, m.ink_w * 0.72)),
            );
        }
        Viseme::Gritted => {
            let rx = mw * 1.06;
            let ry = mh * 0.50;
            let silhouette = gritted_teeth_path(cx, cy, rx, ry);
            let tooth_shadow = Path::ellipse([cx, cy - ry * 0.92], [rx * 1.05, ry * 0.52]);
            frame.push_shape(
                CelShape::new(silhouette)
                    .with_fill(style.teeth_color)
                    .with_cel_shadow(tooth_shadow, scale_alpha(style.skin_shadow, 0.45))
                    .with_outline(ink_with_width(style.ink, m.ink_w * 1.08)),
            );

            // Clenched bite seam + vertical tooth separation ticks.
            let bite_ink = ink_with_width(style.ink, m.ink_w * 0.65);
            let mut bite = Path::builder();
            bite.move_to([cx - rx * 0.86, cy + ry * 0.04])
                .quad_to([cx, cy - ry * 0.10], [cx + rx * 0.86, cy + ry * 0.04]);
            frame.push_shape(CelShape::new(bite.build()).with_outline(bite_ink));

            let tick_ink = ink_with_width(style.ink, m.ink_w * 0.45);
            for frac in [-0.52_f32, -0.18, 0.18, 0.52] {
                let tx = cx + rx * frac;
                frame.push_shape(
                    CelShape::new(Path::line([tx, cy - ry * 0.72], [tx, cy + ry * 0.72]))
                        .with_outline(tick_ink),
                );
            }
        }
    }
}

fn anime_mouth_arch(cx: f32, cy: f32, rx: f32, ry: f32, arch_lift: f32) -> Path {
    let lift = ry * arch_lift;
    let mut b = Path::builder();
    b.move_to([cx - rx, cy - ry * 0.12])
        .cubic_to(
            [cx - rx * 0.42, cy - ry - lift],
            [cx + rx * 0.42, cy - ry - lift],
            [cx + rx, cy - ry * 0.12],
        )
        .cubic_to(
            [cx + rx * 0.82, cy + ry * 1.04],
            [cx - rx * 0.82, cy + ry * 1.04],
            [cx - rx, cy - ry * 0.12],
        )
        .close();
    b.build()
}

fn gritted_teeth_path(cx: f32, cy: f32, rx: f32, ry: f32) -> Path {
    let mut b = Path::builder();
    b.move_to([cx - rx, cy - ry * 0.44])
        .quad_to([cx, cy - ry * 0.82], [cx + rx, cy - ry * 0.44])
        .cubic_to(
            [cx + rx * 1.06, cy + ry * 0.10],
            [cx + rx * 0.94, cy + ry * 0.72],
            [cx + rx * 0.72, cy + ry * 0.80],
        )
        .quad_to([cx, cy + ry * 0.96], [cx - rx * 0.72, cy + ry * 0.80])
        .cubic_to(
            [cx - rx * 0.94, cy + ry * 0.72],
            [cx - rx * 1.06, cy + ry * 0.10],
            [cx - rx, cy - ry * 0.44],
        )
        .close();
    b.build()
}

fn push_sweat_drop(frame: &mut CelFrame, style: &AnimeFaceStyle, m: &FaceMetrics) {
    let cx = m.half_spacing + m.eye_w * 0.96;
    let top_y = -m.eye_h * 1.18;
    let h = m.eye_h * 0.86;
    let w = m.eye_w * 0.42;

    let mut drop_path = Path::builder();
    drop_path
        .move_to([cx, top_y])
        .cubic_to(
            [cx + w * 0.55, top_y + h * 0.42],
            [cx + w, top_y + h * 0.82],
            [cx, top_y + h],
        )
        .cubic_to(
            [cx - w, top_y + h * 0.82],
            [cx - w * 0.55, top_y + h * 0.42],
            [cx, top_y],
        )
        .close();

    let drop_grad = CelPaint::linear(
        Vec2::new(cx, top_y),
        Vec2::new(cx, top_y + h),
        vec![
            GradientStop::new(0.0, crate::style::FACE_SWEAT_TOP),
            GradientStop::new(0.6, crate::style::FACE_SWEAT_MID),
            GradientStop::new(1.0, crate::style::FACE_SWEAT_BOT),
        ],
    );

    frame.push_shape(
        CelShape::new(drop_path.build())
            .with_gradient(drop_grad)
            .with_outline(ink_with_width(style.ink, m.ink_w * 0.78)),
    );

    // Glossy white specular highlight inside the bulb.
    frame.push_shape(
        CelShape::new(Path::ellipse(
            [cx - w * 0.24, top_y + h * 0.66],
            [w * 0.18, h * 0.13],
        ))
        .with_fill(crate::style::FACE_SPECULAR_WHITE),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_paint::Op;
    use std::collections::HashSet;

    fn assert_balanced_canvas_ops(ops: &[Op]) {
        let mut transform_depth = 0_i32;
        let mut layer_depth = 0_i32;
        for op in ops {
            match op {
                Op::PushTransform(_) => transform_depth += 1,
                Op::PopTransform => {
                    transform_depth -= 1;
                    assert!(transform_depth >= 0, "unmatched PopTransform");
                }
                Op::PushLayer(_) => layer_depth += 1,
                Op::PopLayer => {
                    layer_depth -= 1;
                    assert!(layer_depth >= 0, "unmatched PopLayer");
                }
                _ => {}
            }
        }
        assert_eq!(transform_depth, 0, "unbalanced PushTransform/PopTransform");
        assert_eq!(layer_depth, 0, "unbalanced PushLayer/PopLayer");
    }

    #[test]
    fn from_subtitle_produces_varied_visemes_pauses_utf8_and_closes_at_end() {
        let cue = SubtitleCue::new("Kono sekai wa... owaranai, fight!", 10, 74);
        let track = LipSyncTrack::from_subtitle(&cue, FrameRate::FPS_24, Cadence::OnTwos);

        assert!(!track.is_empty());
        assert_eq!(track.cadence, Cadence::OnTwos);
        assert!(track.keys().windows(2).all(|w| w[0].frame < w[1].frame));

        // Closed before dialogue begins and strictly closed on/after end_frame.
        assert_eq!(track.sample(0), Viseme::Closed);
        assert_eq!(track.sample(9), Viseme::Closed);
        assert_eq!(track.sample(cue.end_frame), Viseme::Closed);
        assert_eq!(track.sample(cue.end_frame + 24), Viseme::Closed);

        // Produces meaningful viseme variation during the dialogue window.
        let mut seen = HashSet::new();
        let mut saw_internal_pause = false;
        let mut saw_open_before_pause = false;
        let mut saw_open_after_pause = false;
        for f in cue.start_frame..cue.end_frame {
            let v = track.sample(f);
            seen.insert(v);
            if v != Viseme::Closed {
                if saw_internal_pause {
                    saw_open_after_pause = true;
                } else {
                    saw_open_before_pause = true;
                }
            } else if saw_open_before_pause && !saw_open_after_pause {
                saw_internal_pause = true;
            }
        }
        assert!(
            seen.len() >= 4,
            "expected varied anime visemes, got {:?}",
            seen
        );
        assert!(
            saw_internal_pause && saw_open_after_pause,
            "expected punctuation pause between speech phrases"
        );

        // Deterministic across repeated calls.
        let track_repeat = LipSyncTrack::from_subtitle(&cue, FrameRate::FPS_24, Cadence::OnTwos);
        assert_eq!(track, track_repeat);

        // UTF-8 Japanese kana, kanji, accented Latin, and emoji never panic.
        let utf8_cue = SubtitleCue::new("いくぞ！剣を抜け… Café ⚔️🔥", 5, 55);
        let utf8_track = LipSyncTrack::from_subtitle(&utf8_cue, FrameRate::FPS_24, Cadence::OnTwos);
        assert!(!utf8_track.is_empty());
        assert_eq!(utf8_track.sample(4), Viseme::Closed);
        assert_eq!(utf8_track.sample(55), Viseme::Closed);
        let utf8_open = (utf8_cue.start_frame..utf8_cue.end_frame)
            .any(|f| utf8_track.sample(f) != Viseme::Closed);
        assert!(utf8_open, "expected active visemes for Japanese/UTF-8 cue");
    }

    #[test]
    fn from_envelope_maps_loudness_bands_cleanly_and_handles_non_finite() {
        let amps = [
            0.0,
            0.03,
            0.18,
            0.25,
            0.52,
            0.60,
            0.88,
            1.25,
            f32::NAN,
            -0.5,
        ];
        let track = LipSyncTrack::from_envelope(&amps, 20, Cadence::OnTwos);

        assert_eq!(track.sample(19), Viseme::Closed);
        assert_eq!(track.sample(20), Viseme::Closed);
        assert_eq!(track.sample(21), Viseme::Closed);
        assert_eq!(track.sample(22), Viseme::SmallI);
        assert_eq!(track.sample(23), Viseme::SmallI);
        assert_eq!(track.sample(24), Viseme::MediumE);
        assert_eq!(track.sample(25), Viseme::MediumE);
        assert_eq!(track.sample(26), Viseme::WideA);
        assert_eq!(track.sample(27), Viseme::WideA);
        assert_eq!(track.sample(28), Viseme::Closed);
        assert_eq!(track.sample(29), Viseme::Closed);
        assert_eq!(track.sample(30), Viseme::Closed);
        assert_eq!(track.sample(100), Viseme::Closed);

        // OnOnes preserves frame-by-frame envelope fidelity.
        let ones = LipSyncTrack::from_envelope(&[0.0, 0.2, 0.5, 0.9], 0, Cadence::OnOnes);
        assert_eq!(ones.sample(0), Viseme::Closed);
        assert_eq!(ones.sample(1), Viseme::SmallI);
        assert_eq!(ones.sample(2), Viseme::MediumE);
        assert_eq!(ones.sample(3), Viseme::WideA);
        assert_eq!(ones.sample(4), Viseme::Closed);
    }

    #[test]
    fn blink_track_produces_natural_blink_cycles_and_honors_overrides_and_brows() {
        let track = BlinkTrack::new(72, 1337)
            .with_eye_override(150, 170, EyeState::WideShock)
            .with_eye_override(200, 220, EyeState::Glare)
            .with_brow_key(0, BrowMood::Neutral)
            .with_brow_key(150, BrowMood::Surprised)
            .with_brow_key(200, BrowMood::Fierce);

        // Scan first two automatic blink cycles (frames 0..=144) for exact
        // Open -> HalfBlink -> Closed -> Closed -> HalfBlink -> Open transitions.
        let states: Vec<EyeState> = (0..145).map(|f| track.sample_eyes(f)).collect();
        let blink_sequences = states
            .windows(6)
            .filter(|w| {
                *w == [
                    EyeState::Open,
                    EyeState::HalfBlink,
                    EyeState::Closed,
                    EyeState::Closed,
                    EyeState::HalfBlink,
                    EyeState::Open,
                ]
            })
            .count();
        assert_eq!(
            blink_sequences, 2,
            "expected one clean 4-frame anime blink per 72-frame cycle"
        );

        // Explicit overrides take precedence over automatic schedule.
        for f in 150..170 {
            assert_eq!(track.sample_eyes(f), EyeState::WideShock);
            assert_eq!(track.sample_brows(f), BrowMood::Surprised);
        }
        for f in 200..220 {
            assert_eq!(track.sample_eyes(f), EyeState::Glare);
            assert_eq!(track.sample_brows(f), BrowMood::Fierce);
        }

        // Combined sample_expression pulls lip_sync viseme cleanly.
        let mut lips = LipSyncTrack::new().with_cadence(Cadence::OnOnes);
        lips.push(205, Viseme::Gritted);
        let expr = track.sample_expression(205, Some(&lips));
        assert_eq!(expr.eyes, EyeState::Glare);
        assert_eq!(expr.brows, BrowMood::Fierce);
        assert_eq!(expr.viseme, Viseme::Gritted);

        // Deterministic across repeated sampling.
        for f in 0..240 {
            assert_eq!(track.sample_eyes(f), track.sample_eyes(f));
        }
    }

    #[test]
    fn anime_face_rig_builds_and_paints_all_expression_combinations_cleanly() {
        let rig = AnimeFaceRig::default();

        for viseme in Viseme::ALL {
            for eyes in EyeState::ALL {
                for brows in BrowMood::ALL {
                    let expr = FacialExpression::new()
                        .with_viseme(viseme)
                        .with_eyes(eyes)
                        .with_brows(brows)
                        .with_blush(viseme == Viseme::TightU)
                        .with_sweat_drop(brows == BrowMood::Worried)
                        .with_eye_glint(eyes == EyeState::Glare || eyes == EyeState::Open);

                    let cel = rig.build_cel(expr);
                    assert!(
                        !cel.shapes.is_empty(),
                        "expected shapes for ({viseme:?}, {eyes:?}, {brows:?})"
                    );

                    let mut canvas = Canvas::new();
                    rig.paint(expr, &mut canvas, 1.0, None);
                    let ops = &canvas.scene().commands;
                    assert!(
                        !ops.is_empty(),
                        "expected paint ops for ({viseme:?}, {eyes:?}, {brows:?})"
                    );
                    assert_balanced_canvas_ops(ops);
                }
            }
        }

        // Zero opacity emits no canvas ops.
        let mut empty = Canvas::new();
        rig.paint(FacialExpression::default(), &mut empty, 0.0, None);
        assert!(empty.scene().commands.is_empty());

        // Decorations add extra shapes when enabled.
        let plain = rig.build_cel(FacialExpression::default());
        let decorated = rig.build_cel(
            FacialExpression::default()
                .with_blush(true)
                .with_sweat_drop(true)
                .with_eye_glint(true),
        );
        assert!(decorated.shapes.len() > plain.shapes.len());
    }

    #[test]
    fn serde_round_trip_for_tracks_and_expressions() {
        let mut lips = LipSyncTrack::new();
        lips.push(0, Viseme::WideA);
        lips.push(4, Viseme::RoundO);
        lips.push(8, Viseme::Closed);

        let lips_json = serde_json::to_string(&lips).expect("serialize LipSyncTrack");
        let lips_back: LipSyncTrack =
            serde_json::from_str(&lips_json).expect("deserialize LipSyncTrack");
        assert_eq!(lips, lips_back);

        let blink = BlinkTrack::new(72, 42)
            .with_eye_override(10, 20, EyeState::HappyArc)
            .with_brow_key(10, BrowMood::Smirk);
        let blink_json = serde_json::to_string(&blink).expect("serialize BlinkTrack");
        let blink_back: BlinkTrack =
            serde_json::from_str(&blink_json).expect("deserialize BlinkTrack");
        assert_eq!(blink, blink_back);

        let expr = FacialExpression::new()
            .with_viseme(Viseme::Gritted)
            .with_eyes(EyeState::Glare)
            .with_brows(BrowMood::Fierce)
            .with_blush(true)
            .with_sweat_drop(true)
            .with_eye_glint(true);
        let expr_json = serde_json::to_string(&expr).expect("serialize FacialExpression");
        let expr_back: FacialExpression =
            serde_json::from_str(&expr_json).expect("deserialize FacialExpression");
        assert_eq!(expr, expr_back);
    }
}
